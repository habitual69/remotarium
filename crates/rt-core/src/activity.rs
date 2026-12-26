//! What is read from and written to storage without being a transfer of ours: films that play,
//! and files on mounted drives and shares.
//!
//! rclone counts all of that together, in a group of its own. A file is often read in many
//! short pieces, and each of them counts as a transfer there.
use crate::{daemon::DaemonState, location::Location, store::Store};
use jiff::ZonedDateTime;
use rt_rc::{
    Client, RcError,
    types::{Stats, Transferred},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::{Duration, Instant},
};
use tokio::{sync::watch, time::sleep};

const GROUP: &str = "global_stats";
const BUSY: Duration = Duration::from_secs(1);
const IDLE: Duration = Duration::from_secs(3);
const SAVE: Duration = Duration::from_secs(10);
/// A player that has read enough for now goes on after a moment.
const PAUSE: Duration = Duration::from_secs(5);
const KEPT: usize = 50;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Way {
    #[default]
    Received,
    Sent,
    /// It stays on this computer or in the network at home.
    Local,
}

/// A file that is or was in use.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Use {
    /// The storage as rclone has it open: a mounted, shared or played folder.
    pub at: Location,
    /// The path in it.
    pub name: String,
    pub way: Way,
    /// Everything that was read, also if it was read twice.
    pub bytes: i64,
    /// 0 if it is not known.
    pub size: i64,
    pub speed: f64,
    pub active: bool,
    /// Only an upload can fail. A program that stops reading is nothing special.
    pub failed: bool,
    /// Seconds since 1970.
    pub last: i64,
}

struct Track {
    u: Use,
    /// In pieces that ended.
    done: i64,
    moved: Instant,
}

/// Places as rclone writes them. `{…}` stands for options that differ from the usual ones.
fn place(fs: &str) -> Option<Location> {
    let mut plain = String::new();
    let mut inside = false;
    for c in fs.chars() {
        match c {
            '{' => inside = true,
            '}' if inside => inside = false,
            _ if inside => {}
            c => plain.push(c),
        }
    }
    let plain = plain.strip_prefix(":local:").unwrap_or(&plain);
    Location::parse(plain)
}

fn way(from: &str, to: &str) -> Option<(Location, Way)> {
    let from = place(from);
    if let Some(to) = place(to) {
        let way = if to.is_local() { Way::Local } else { Way::Sent };
        return Some((to, way));
    }
    let from = from?;
    let way = if from.is_local() {
        Way::Local
    } else {
        Way::Received
    };
    Some((from, way))
}

/// Turns what rclone counts into what was new since the last look.
#[derive(Default)]
struct Meter {
    uses: Vec<Track>,
    /// Pieces that ended and are counted, as long as rclone still lists them, and how many
    /// look the same: several can begin in one moment.
    seen: HashMap<([String; 4], i64), usize>,
    total: i64,
    /// In pieces that ended: sent, and not sent anywhere.
    known: [i64; 2],
    /// Reported so far: sent, received.
    counted: [i64; 2],
}

impl Meter {
    /// rclone started anew, and counts from zero.
    fn restart(&mut self) {
        for t in &mut self.uses {
            (t.done, t.u.active, t.u.speed) = (t.u.bytes, false, 0.0);
        }
        self.seen.clear();
        (self.total, self.known, self.counted) = Default::default();
    }

    fn entry(&mut self, name: &str, at: Location, way: Way, now: Instant) -> usize {
        let same = |t: &Track| t.u.name == name && t.u.way == way && t.u.at == at;
        self.uses.iter().position(same).unwrap_or_else(|| {
            let u = Use {
                at,
                name: name.into(),
                way,
                ..Use::default()
            };
            let (done, moved) = (0, now);
            self.uses.push(Track { u, done, moved });
            self.uses.len() - 1
        })
    }

    /// Returns the bytes that were sent and received since the last time, `gap` ago.
    /// `ended` was asked for after `stats`.
    fn note(
        &mut self,
        stats: &Stats,
        ended: &[Transferred],
        now: Instant,
        gap: Duration,
    ) -> [i64; 2] {
        if stats.bytes < self.total {
            self.restart();
        }
        self.total = stats.bytes;
        let before: Vec<_> = self.uses.iter().map(|t| t.u.bytes).collect();
        let (mut seen, mut just) = (HashMap::new(), HashSet::new());
        for p in ended {
            let key = [&p.name, &p.src_fs, &p.dst_fs, &p.started_at].map(Clone::clone);
            let key = (key, p.bytes);
            let known = self.seen.get(&key).copied().unwrap_or(0);
            let so_many = seen.entry(key).or_insert(0);
            *so_many += 1;
            if *so_many > known {
                just.insert((&p.name, &p.src_fs, &p.dst_fs));
                let Some((at, way)) = way(&p.src_fs, &p.dst_fs) else {
                    continue;
                };
                match way {
                    Way::Sent => self.known[0] += p.bytes,
                    Way::Local => self.known[1] += p.bytes,
                    Way::Received => {}
                }
                let i = self.entry(&p.name, at, way, now);
                let t = &mut self.uses[i];
                t.done += p.bytes;
                t.u.size = p.size.max(0);
                t.u.failed = way == Way::Sent && !p.error.is_empty();
            }
        }
        if !ended.is_empty() {
            self.seen = seen;
        }
        let mut open = self.known;
        let mut running = vec![0; self.uses.len()];
        let mut listed = vec![false; self.uses.len()];
        for p in &stats.transferring {
            // It ended between the two questions, and is counted above.
            if just.contains(&(&p.name, &p.src_fs, &p.dst_fs)) {
                continue;
            }
            let Some((at, way)) = way(&p.src_fs, &p.dst_fs) else {
                continue;
            };
            match way {
                Way::Sent => open[0] += p.bytes,
                Way::Local => open[1] += p.bytes,
                Way::Received => {}
            }
            let i = self.entry(&p.name, at, way, now);
            let u = &mut self.uses[i].u;
            (u.size, u.failed) = (p.size.max(0), false);
            running.resize(self.uses.len(), 0);
            listed.resize(self.uses.len(), false);
            running[i] += p.bytes;
            listed[i] = true;
        }
        let clock = jiff::Timestamp::now().as_second();
        for (i, t) in self.uses.iter_mut().enumerate() {
            let u = &mut t.u;
            let old = before.get(i).copied().unwrap_or(0);
            // Two programs that read the same file look like one until they are done.
            u.bytes = (t.done + running.get(i).copied().unwrap_or(0)).max(old);
            u.speed = (u.bytes - old) as f64 / gap.as_secs_f64().max(0.1);
            if u.bytes > old || u.last == 0 {
                (t.moved, u.last) = (now, clock);
            }
            let is_listed = listed.get(i).copied().unwrap_or(false);
            u.active = is_listed || now.saturating_duration_since(t.moved) < PAUSE;
        }
        // rclone also lists who only asked whether a file is there.
        self.uses.retain(|t| t.u.bytes > 0 || t.u.active);
        // The newest first, and what is in use before all others.
        self.uses
            .sort_by_key(|t| (!t.u.active, std::cmp::Reverse(t.u.last)));
        let keep = self.uses.iter().filter(|t| t.u.active).count().max(KEPT);
        self.uses.truncate(keep);

        // What rclone does not list yet, such as a second reader, is in the total already.
        let all = [open[0], self.total - open[0] - open[1]];
        let mut new = [0; 2];
        for i in 0..2 {
            new[i] = (all[i] - self.counted[i]).max(0);
            self.counted[i] = self.counted[i].max(all[i]);
        }
        new
    }
}

#[derive(Default)]
struct Now {
    meter: Meter,
    speeds: [f64; 2],
    unsaved: [i64; 2],
    /// How often something was saved.
    saves: u64,
}

struct Inner {
    client: Client,
    store: Arc<Store>,
    now: Mutex<Now>,
    changed: watch::Sender<u64>,
}

#[derive(Clone)]
pub struct Activity(Arc<Inner>);

impl Activity {
    /// Must run inside tokio.
    pub fn new(client: Client, daemon: watch::Receiver<DaemonState>, store: Arc<Store>) -> Self {
        let this = Self(Arc::new(Inner {
            client,
            store,
            now: Mutex::default(),
            changed: watch::Sender::new(0),
        }));
        tokio::spawn(follow(Arc::downgrade(&this.0), daemon));
        this
    }

    /// What is in use, then what was, the newest first.
    pub fn list(&self) -> Vec<Use> {
        let now = self.0.lock();
        now.meter.uses.iter().map(|t| t.u.clone()).collect()
    }
    /// Bytes a second: sent, received.
    pub fn speeds(&self) -> [f64; 2] {
        self.0.lock().speeds
    }
    /// How often something was saved, and the bytes sent and received since then.
    pub fn unsaved(&self) -> (u64, [i64; 2]) {
        let now = self.0.lock();
        (now.saves, now.unsaved)
    }
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }
    /// Asks a last time and saves everything.
    pub async fn flush(&self) {
        let _ = self.0.look(BUSY).await;
        self.0.save();
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self) {
        // Locked meanwhile, so that nobody sees it saved and unsaved at once.
        let mut now = self.lock();
        let [sent, received] = now.unsaved;
        if sent + received == 0 {
            return;
        }
        let today = ZonedDateTime::now().date();
        if self.store.add_traffic(today, sent, received).is_ok() {
            now.unsaved = [0; 2];
            now.saves += 1;
        }
    }

    /// Asks rclone. Returns whether something is going on.
    async fn look(&self, gap: Duration) -> Result<bool, RcError> {
        let stats = self.client.stats(GROUP).await?;
        let quiet = {
            let now = self.lock();
            let was = now.meter.uses.iter().any(|t| t.u.active);
            !was && stats.bytes == now.meter.total && stats.transferring.is_empty()
        };
        if quiet {
            return Ok(false);
        }
        let ended = self.client.transferred(GROUP).await?;
        let busy = {
            let mut now = self.lock();
            let new = now.meter.note(&stats, &ended, Instant::now(), gap);
            let second = gap.as_secs_f64().max(0.1);
            now.speeds = new.map(|n| n as f64 / second);
            now.unsaved = [now.unsaved[0] + new[0], now.unsaved[1] + new[1]];
            now.meter.uses.iter().any(|t| t.u.active)
        };
        self.changed.send_modify(|n| *n += 1);
        Ok(busy)
    }
}

async fn follow(inner: Weak<Inner>, mut daemon: watch::Receiver<DaemonState>) {
    let (mut asked, mut saved) = (Instant::now(), Instant::now());
    loop {
        let ready = |s: &DaemonState| matches!(s, DaemonState::Ready { .. });
        if daemon.wait_for(ready).await.is_err() {
            return;
        }
        match inner.upgrade() {
            Some(i) => i.lock().meter.restart(),
            None => return,
        }
        loop {
            let Some(i) = inner.upgrade() else { return };
            let gap = asked.elapsed();
            asked = Instant::now();
            let busy = i.look(gap).await.unwrap_or(false);
            if !busy || saved.elapsed() > SAVE {
                i.save();
                saved = Instant::now();
            }
            drop(i);
            tokio::select! {
                () = sleep(if busy { BUSY } else { IDLE }) => {}
                r = daemon.changed() => {
                    if r.is_err() {
                        return;
                    }
                    let gone = !ready(&daemon.borrow());
                    if gone {
                        break;
                    }
                }
            }
        }
        // Nothing moves without rclone.
        let Some(i) = inner.upgrade() else { return };
        {
            let mut now = i.lock();
            now.speeds = [0.0; 2];
            now.meter.restart();
        }
        i.save();
        i.changed.send_modify(|n| *n += 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_rc::types::Transferring;

    const S: Duration = Duration::from_secs(1);

    fn open(name: &str, from: &str, to: &str, bytes: i64) -> Transferring {
        Transferring {
            name: name.into(),
            bytes,
            size: 100,
            src_fs: from.into(),
            dst_fs: to.into(),
            ..Default::default()
        }
    }
    fn stats(bytes: i64, transferring: Vec<Transferring>) -> Stats {
        Stats {
            bytes,
            transferring,
            ..Default::default()
        }
    }
    fn piece(name: &str, from: &str, to: &str, bytes: i64, at: &str) -> Transferred {
        let o = open(name, from, to, bytes);
        Transferred {
            name: o.name,
            error: String::new(),
            bytes,
            size: 100,
            src_fs: o.src_fs,
            dst_fs: o.dst_fs,
            started_at: at.into(),
        }
    }

    #[test]
    fn pieces_of_one_file_are_added_up_once() {
        let (mut m, now) = (Meter::default(), Instant::now());
        let film = |b| open("film.mkv", "vault:sub", "", b);
        assert_eq!(m.note(&stats(10, vec![film(10)]), &[], now, S), [0, 10]);
        assert_eq!((m.uses[0].u.speed, m.uses[0].u.active), (10.0, true));
        let one = piece("film.mkv", "vault:sub", "", 40, "1");
        let next = stats(45, vec![film(5)]);
        // The new piece is mistaken for the one that just ended, but only once.
        assert_eq!(m.note(&next, std::slice::from_ref(&one), now, S), [0, 35]);
        assert_eq!(m.uses[0].u.bytes, 40);
        assert_eq!(m.note(&next, std::slice::from_ref(&one), now, S), [0, 0]);
        let two = piece("film.mkv", "vault:sub", "", 20, "2");
        assert_eq!(m.note(&stats(60, vec![]), &[one, two], now, S), [0, 15]);
        assert_eq!((m.uses.len(), m.uses[0].u.bytes), (1, 60));
        assert_eq!(m.uses[0].u.at, Location::remote("vault").join("sub"));
    }

    #[test]
    fn pieces_that_began_at_once_all_count() {
        // The clock of Windows is coarse, and rclone lists an empty piece with each file.
        let (mut m, now) = (Meter::default(), Instant::now());
        let up = |b| piece("a.txt", "C:/cache", "box:", b, "1");
        let mut ended = vec![up(0), up(40)];
        assert_eq!(m.note(&stats(40, vec![]), &ended, now, S), [40, 0]);
        assert_eq!(m.uses[0].u.bytes, 40);
        ended.push(up(40));
        assert_eq!(m.note(&stats(80, vec![]), &ended, now, S), [40, 0]);
        assert_eq!(m.note(&stats(80, vec![]), &ended, now, S), [0, 0]);
        assert_eq!(m.uses[0].u.bytes, 80);
    }

    #[test]
    fn directions_follow_the_places() {
        let (mut m, now) = (Meter::default(), Instant::now());
        let cache = ":local{R5KD5}://?/C:/Temp/cache/vfs/vault/sub";
        let cache = if cfg!(windows) { cache } else { "/tmp/cache" };
        let home = if cfg!(windows) { "C:/films" } else { "/films" };
        let all = stats(
            111,
            vec![
                open("up.bin", cache, "vault{a1}:sub", 1),
                open("b", home, "", 10),
                open("c", "vault:sub", "", 100),
            ],
        );
        assert_eq!(m.note(&all, &[], now, S), [1, 100]);
        let way = |n: &str| m.uses.iter().find(|t| t.u.name == n).unwrap().u.way;
        assert_eq!(way("up.bin"), Way::Sent);
        assert_eq!((way("b"), way("c")), (Way::Local, Way::Received));
        let up = m.uses.iter().find(|t| t.u.name == "up.bin").unwrap();
        assert_eq!(up.u.at.full(), "vault:sub");
    }

    #[test]
    fn a_second_reader_of_the_same_file_counts_too() {
        let (mut m, now) = (Meter::default(), Instant::now());
        // rclone lists only one of them, but its total has both.
        let both = stats(30, vec![open("a", "box:", "", 10)]);
        assert_eq!(m.note(&both, &[], now, S), [0, 30]);
        let ended = [
            piece("a", "box:", "", 50, "1"),
            piece("a", "box:", "", 50, "2"),
        ];
        assert_eq!(m.note(&stats(100, vec![]), &ended, now, S), [0, 70]);
        assert_eq!(m.uses[0].u.bytes, 100);
    }

    #[test]
    fn a_new_rclone_starts_from_zero() {
        let (mut m, now) = (Meter::default(), Instant::now());
        m.note(&stats(50, vec![open("a", "box:", "", 50)]), &[], now, S);
        let less = stats(20, vec![open("a", "box:", "", 20)]);
        assert_eq!(m.note(&less, &[], now, S), [0, 20]);
        assert_eq!(m.uses[0].u.bytes, 70);
        // Faster than the old one ever got.
        m.restart();
        assert_eq!(m.note(&stats(90, vec![]), &[], now, S), [0, 90]);
    }

    #[test]
    fn a_pause_is_not_the_end() {
        let (mut m, now) = (Meter::default(), Instant::now());
        let ended = [
            piece("a", "box:", "", 50, "1"),
            piece("none", "box:", "", 0, "1"),
        ];
        m.note(&stats(50, vec![]), &ended, now, S);
        assert!(m.uses[0].u.active);
        m.note(&stats(50, vec![]), &ended, now + 6 * S, S);
        assert!(!m.uses[0].u.active && m.uses[0].u.speed == 0.0);
        // Someone only asked for the other.
        assert_eq!(m.uses.len(), 1);
    }
}
