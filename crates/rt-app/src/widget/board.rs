//! What the widget says. Made from what the app knows, and then drawn somewhere else.
use crate::{
    dashboard::{Silent, Space, WRAPPERS, Why, news, when},
    format,
    state::job_title,
    traffic::Speeds,
    widgets::{
        charts::{part, percent},
        job_row,
    },
};
use egui_phosphor::regular as icon;
use jiff::ZonedDateTime;
use rt_core::{
    jobs::{Job, JobState},
    location::Location,
    network::Network,
    remotes::RemoteInfo,
    tasks::Task,
    watching::sides,
};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
    /// Something is being transferred.
    Busy,
    #[default]
    Quiet,
}

/// One place, and how it is doing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    /// `None` for all places together.
    pub at: Option<Location>,
    pub name: String,
    pub glyph: &'static str,
    /// From 0 to 1. `None` if the place can't say.
    pub full: Option<f32>,
    /// Of the ring.
    pub tone: Tone,
    /// The line in color, long and short.
    pub status: String,
    pub brief: String,
    pub said: Tone,
    pub note: String,
    /// To the place, and from it.
    pub speeds: [Option<String>; 2],
}

impl Row {
    pub fn percent(&self) -> String {
        self.full.map_or("–".into(), percent)
    }
    /// In the middle of a large ring: a sign, if there is no number.
    pub fn said_large(&self) -> String {
        self.full.map_or(self.glyph.into(), percent)
    }
}

/// Something that goes on, or will.
#[derive(Debug, Clone, PartialEq)]
pub struct Doing {
    pub glyph: &'static str,
    pub text: String,
    pub more: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Board {
    pub rows: Vec<Row>,
    /// Everything that says how full it is, together.
    pub all: Row,
    /// Instead of all the rest, if there is nothing to show yet.
    pub message: Option<&'static str>,
    pub network: Network,
    pub speeds: Speeds,
    pub samples: VecDeque<Speeds>,
    pub paused: bool,
    pub running: usize,
    /// At least one, and at most three.
    pub doing: Vec<Doing>,
}

/// Everything that the app knows and the widget needs.
pub struct Facts<'a> {
    pub message: Option<&'static str>,
    pub remotes: &'a [RemoteInfo],
    pub spaces: &'a [Space],
    /// Places that do not say how full they are.
    pub silent: &'a [Silent],
    /// The places are still being asked how full they are.
    pub asking: bool,
    pub jobs: &'a [Job],
    pub tasks: &'a [Task],
    pub paused: bool,
    pub network: Network,
    pub speeds: Speeds,
    pub samples: &'a VecDeque<Speeds>,
    /// Transfers that run and files in use.
    pub doing: Vec<Doing>,
    pub drives: bool,
    pub now: &'a ZonedDateTime,
}

/// From here on a place is nearly full.
const NEARLY: f32 = 0.9;
const FULL: f32 = 0.97;
/// How long a failure is worth a line.
const DAY: i64 = 86_400;

fn glyph(kind: &str) -> &'static str {
    match kind {
        "drive" => icon::GOOGLE_DRIVE_LOGO,
        "google photos" => icon::GOOGLE_PHOTOS_LOGO,
        "dropbox" => icon::DROPBOX_LOGO,
        "local" => icon::HARD_DRIVE,
        "s3" | "b2" | "azureblob" | "google cloud storage" | "swift" => icon::DATABASE,
        "sftp" | "ftp" | "smb" | "hdfs" => icon::HARD_DRIVES,
        "webdav" | "http" => icon::GLOBE,
        _ => icon::CLOUD,
    }
}

pub fn tone(full: Option<f32>) -> Tone {
    match full {
        Some(f) if f >= FULL => Tone::Bad,
        Some(f) if f >= NEARLY => Tone::Warn,
        Some(_) => Tone::Good,
        None => Tone::Quiet,
    }
}

fn row(at: Location, kind: &str, f: &Facts) -> Row {
    let mine = |l: &Location| l.same_drive(&at);
    let space = f.spaces.iter().find(|s| mine(&s.at));
    let full = space.and_then(|s| Some(part(s.used, s.total?)));
    let free = space.and_then(Space::free).map(format::size);
    let used = space.map(|s| format::size(s.used));
    let touches = |j: &&Job| mine(&j.spec.from) || mine(&j.spec.to);
    let runs = |j: &&Job| j.state == JobState::Running && touches(j);
    let running: Vec<_> = f.jobs.iter().filter(runs).collect();
    let ended = f.jobs.iter().filter(|j| touches(j) && !j.spec.dry_run);
    let last = ended.max_by_key(|j| j.finished_at);
    let failed = last.filter(|j| {
        let bad = matches!(j.state, JobState::Failed | JobState::Interrupted) && !j.again;
        let now = f.now.timestamp().as_second();
        bad && j.finished_at.is_some_and(|t| now - (t as i64) < DAY)
    });
    let (said, status, brief) = if let Some(job) = running.first() {
        let done = job_row::percent(job_row::fraction(job));
        let left = job.stats.eta.map(|e| format!(", {}", format::eta(e)));
        let status = format!(
            "{} · {done}{}",
            job_title(&job.spec),
            left.unwrap_or_default()
        );
        (Tone::Busy, status, format!("{done} done"))
    } else if let Some(job) = failed {
        let status = format!("{} did not finish", job_title(&job.spec));
        (Tone::Bad, status, "Transfer failed".into())
    } else if let Some(free) = free {
        let brief = format!("{free} free");
        match tone(full) {
            Tone::Bad => (Tone::Bad, format!("Full, only {brief}"), brief),
            Tone::Warn => (Tone::Warn, format!("Nearly full, {brief}"), brief),
            tone => (tone, brief.clone(), brief),
        }
    } else if let Some(used) = &used {
        let text = format!("{used} used");
        (Tone::Quiet, text.clone(), text)
    } else if f.asking {
        (
            Tone::Quiet,
            "Asking how full it is…".into(),
            "Asking…".into(),
        )
    } else {
        let (text, brief) = match f.silent.iter().find(|s| mine(&s.at)).map(|s| &s.why) {
            Some(Why::Mute) => ("Open Remotarium to count its files", "Not counted yet"),
            Some(Why::SignIn) => ("Open Remotarium to sign in again", "Sign in again"),
            _ => ("Doesn't say how full it is", "Size unknown"),
        };
        (Tone::Quiet, text.into(), brief.into())
    };
    let mut note = vec![];
    if let Some((used, total)) = used.zip(space.and_then(|s| s.total)) {
        note.push(format!("{used} of {}", format::size(total)));
    }
    let next = f.tasks.iter().filter_map(|t| {
        let schedule = t.schedule.as_ref().filter(|s| s.covers(&t.spec))?;
        (mine(&t.spec.from) || mine(&t.spec.to)).then(|| schedule.next(f.now))?
    });
    if let Some(next) = next.min() {
        note.push(format!("next run {}", when(&next, f.now)));
    } else if (f.tasks.iter()).any(|t| follows(t) && sides(&t.spec).iter().any(mine)) {
        note.push("watched for changes".into());
    }
    if note.is_empty() {
        note.push("Nothing planned".into());
    }
    let speed = |here: fn(&Job) -> &Location| {
        let all = running.iter().filter(|j| mine(here(j)));
        let sum: f64 = all.map(|j| j.stats.speed).sum();
        (sum >= 1.0).then(|| format::speed(sum))
    };
    Row {
        name: at.root_name().to_owned(),
        glyph: glyph(kind),
        full,
        tone: tone(full),
        status,
        brief,
        said,
        note: note.join(" · "),
        speeds: [speed(|j| &j.spec.to), speed(|j| &j.spec.from)],
        at: Some(at),
    }
}

/// Whether it runs when files change.
fn follows(t: &Task) -> bool {
    let schedule = t.schedule.as_ref().filter(|s| s.covers(&t.spec));
    schedule.is_some_and(|s| s.watches().is_some())
}

/// All places that say how full they are, as one.
fn together(rows: &[Row], f: &Facts) -> Row {
    let shown = |s: &&Space| rows.iter().any(|r| r.at.as_ref() == Some(&s.at));
    let known: Vec<_> = f.spaces.iter().filter(shown).collect();
    let sum = |of: fn(&Space) -> Option<i64>| known.iter().filter_map(|s| of(s)).sum::<i64>();
    let total = sum(|s| s.total);
    let used = sum(|s| s.total.map(|_| s.used));
    let full = (total > 0).then(|| part(used, total));
    let running = f.jobs.iter().filter(|j| j.state == JobState::Running);
    let running = running.count();
    let free = format!("{} free", format::size(total - used));
    let (said, status) = match (running, full) {
        (0, None) if f.asking => (Tone::Quiet, "Asking…".into()),
        (0, None) => (Tone::Quiet, "Size unknown".into()),
        (0, _) => (tone(full), free.clone()),
        (n, _) => (Tone::Busy, format::count(n, "transfer")),
    };
    Row {
        at: None,
        name: "All storage".into(),
        glyph: icon::CLOUD,
        full,
        tone: tone(full),
        brief: status.clone(),
        status,
        said,
        note: full.map(|_| free).unwrap_or_default(),
        ..Row::default()
    }
}

impl Board {
    pub fn new(f: Facts) -> Self {
        let own = |r: &&RemoteInfo| !WRAPPERS.contains(&r.kind.as_str());
        let remotes = f.remotes.iter().filter(own);
        let mut rows: Vec<_> = remotes
            .map(|r| row(Location::remote(&r.name), &r.kind, &f))
            .collect();
        if f.drives {
            let local = f.spaces.iter().filter(|s| s.at.is_local());
            rows.extend(local.map(|s| row(s.at.clone(), "local", &f)));
        }
        // The fullest first, and last those that can't say.
        rows.sort_by(|a, b| {
            let full = |r: &Row| r.full.unwrap_or(-1.0);
            full(b).total_cmp(&full(a)).then(a.name.cmp(&b.name))
        });
        let message = f.message.or_else(|| {
            rows.is_empty()
                .then_some("Add your cloud storage in Remotarium")
        });
        let mut next: Vec<_> = f
            .tasks
            .iter()
            .filter_map(|t| {
                let schedule = t.schedule.as_ref().filter(|s| s.covers(&t.spec))?;
                Some((schedule.next(f.now)?, &t.name))
            })
            .collect();
        next.sort();
        let next = next.into_iter().map(|(at, name)| Doing {
            glyph: icon::CLOCK,
            text: name.clone(),
            more: when(&at, f.now),
        });
        let watched = f.tasks.iter().filter(|t| follows(t)).map(|t| Doing {
            glyph: icon::LIGHTNING,
            text: t.name.clone(),
            more: "on changes".into(),
        });
        let next: Vec<_> = next.chain(watched).collect();
        let mut doing = f.doing.clone();
        if doing.is_empty() {
            let text = news(f.jobs, f.paused, None, f.now).swap_remove(0);
            let glyph = if f.paused { icon::PAUSE } else { icon::CHECK };
            let more = String::new();
            doing.push(Doing { glyph, text, more });
        }
        // Two that run leave room for what comes next.
        let keep = if !next.is_empty() { 2 } else { 3 };
        doing.truncate(keep);
        doing.extend(next);
        doing.truncate(3);
        let running = f.jobs.iter().filter(|j| j.state == JobState::Running);
        Self {
            all: together(&rows, &f),
            rows,
            message,
            network: f.network,
            speeds: f.speeds,
            samples: f.samples.clone(),
            paused: f.paused,
            running: running.count(),
            doing,
        }
    }

    /// What the small size shows.
    pub fn picked(&self, pick: Option<&str>) -> &Row {
        let named = pick.and_then(|p| self.rows.iter().find(|r| r.name == p));
        match (named, &self.rows[..]) {
            (Some(r), _) => r,
            // Its name says more.
            (None, [only]) => only,
            _ => &self.all,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{civil::date, tz::TimeZone};
    use rt_core::{
        jobs::{JobKind, JobSpec},
        schedule::Schedule,
    };
    use serde_json::json;

    const GB: i64 = 1 << 30;

    fn noon() -> ZonedDateTime {
        let noon = date(2026, 12, 26).at(12, 0, 0, 0);
        noon.to_zoned_datetime(TimeZone::UTC).unwrap()
    }
    fn info(name: &str, kind: &str) -> RemoteInfo {
        RemoteInfo {
            name: name.into(),
            kind: kind.into(),
        }
    }
    fn space(name: &str, used: i64, total: Option<i64>) -> Space {
        Space {
            at: Location::remote(name),
            used: used * GB,
            total: total.map(|t| t * GB),
        }
    }
    fn spec(from: &str, to: &str) -> JobSpec {
        let (a, b) = (Location::remote(from), Location::remote(to));
        let mut spec = JobSpec::new(JobKind::Copy, a, vec![], b);
        spec.whole = true;
        spec
    }
    fn job(from: &str, to: &str, state: JobState, ago: i64) -> Job {
        serde_json::from_value(json!({
            "id": 1, "spec": spec(from, to), "state": state, "failures": [], "error": null,
            "stats": { "bytes": 42, "totalBytes": 100, "eta": 118, "speed": 2048.0 },
            "finished_at": state.is_finished().then(|| noon().timestamp().as_second() - ago),
        }))
        .unwrap()
    }
    fn task(name: &str, cron: &str, to: &str) -> Task {
        let spec = spec("a", to);
        Task {
            id: 1,
            name: name.into(),
            schedule: Schedule::new(cron, &spec, String::new(), None, &noon()).ok(),
            spec,
            last_run: None,
        }
    }

    struct Given {
        remotes: Vec<RemoteInfo>,
        spaces: Vec<Space>,
        jobs: Vec<Job>,
        tasks: Vec<Task>,
        paused: bool,
        drives: bool,
        asking: bool,
    }
    impl Given {
        fn new() -> Self {
            Self {
                remotes: vec![
                    info("a", "drive"),
                    info("b", "s3"),
                    info("c", "dropbox"),
                    info("d", "ftp"),
                    info("secret", "crypt"),
                ],
                spaces: vec![
                    space("a", 50, Some(100)),
                    space("b", 5, None),
                    space("c", 95, Some(100)),
                ],
                jobs: vec![],
                tasks: vec![],
                paused: false,
                drives: false,
                asking: false,
            }
        }
        fn board(&self) -> Board {
            Board::new(Facts {
                message: None,
                remotes: &self.remotes,
                spaces: &self.spaces,
                silent: &[],
                asking: self.asking,
                jobs: &self.jobs,
                tasks: &self.tasks,
                paused: self.paused,
                network: Network::Online,
                speeds: [0.0; 2],
                samples: &VecDeque::new(),
                doing: vec![],
                drives: self.drives,
                now: &noon(),
            })
        }
        fn row(&self, name: &str) -> Row {
            let board = self.board();
            board.rows.iter().find(|r| r.name == name).unwrap().clone()
        }
    }

    #[test]
    fn the_fullest_place_is_first_and_nothing_is_made_up() {
        let given = Given::new();
        let board = given.board();
        let names: Vec<_> = board.rows.iter().map(|r| r.name.as_str()).collect();
        // The encrypted remote is another view of one of these.
        assert_eq!(names, ["c", "a", "b", "d"]);
        let said = |n: &str| {
            let r = given.row(n);
            (r.percent(), r.status, r.said, r.tone)
        };
        use Tone::*;
        assert_eq!(said("a"), ("50%".into(), "50.0 GB free".into(), Good, Good));
        let nearly = "Nearly full, 5.0 GB free";
        assert_eq!(said("c"), ("95%".into(), nearly.into(), Warn, Warn));
        assert_eq!(said("b"), ("–".into(), "5.0 GB used".into(), Quiet, Quiet));
        let unknown = "Doesn't say how full it is";
        assert_eq!(said("d"), ("–".into(), unknown.into(), Quiet, Quiet));
        assert_eq!(given.row("a").note, "50.0 GB of 100 GB");
        assert_eq!(given.row("d").note, "Nothing planned");
        // Only those with a known size can be added up.
        assert_eq!((board.all.percent(), board.all.said), ("72%".into(), Good));
        assert_eq!(board.all.status, "55.0 GB free");
    }

    #[test]
    fn a_full_place_is_red() {
        let mut given = Given::new();
        given.spaces[0].used = 98 * GB;
        let r = given.row("a");
        assert_eq!(
            (r.tone, r.status.as_str()),
            (Tone::Bad, "Full, only 2.0 GB free")
        );
    }

    #[test]
    fn what_runs_is_told_at_both_places() {
        let mut given = Given::new();
        given.jobs = vec![job("a", "c", JobState::Running, 0)];
        let (a, c) = (given.row("a"), given.row("c"));
        for r in [&a, &c] {
            assert_eq!(r.said, Tone::Busy);
            assert_eq!(r.status, "Copy everything in a · 42%, 2 min left");
            assert_eq!(r.brief, "42% done");
        }
        // How full it is stays visible meanwhile.
        assert_eq!((a.tone, c.tone), (Tone::Good, Tone::Warn));
        assert_eq!(a.speeds, [None, Some("2.0 KB/s".into())]);
        assert_eq!(c.speeds, [Some("2.0 KB/s".into()), None]);
        assert_eq!(given.row("b").said, Tone::Quiet);
        let board = given.board();
        assert_eq!(
            (board.running, board.all.status.as_str()),
            (1, "1 transfer")
        );
    }

    #[test]
    fn a_failure_is_told_until_something_works_again() {
        let mut given = Given::new();
        given.jobs = vec![job("a", "c", JobState::Failed, 600)];
        assert_eq!(given.row("a").status, "Copy everything in a did not finish");
        assert_eq!(given.row("a").said, Tone::Bad);
        given.jobs.push(job("a", "b", JobState::Succeeded, 60));
        assert_eq!(given.row("a").said, Tone::Good);
        assert_eq!(given.row("c").said, Tone::Bad);
        given.jobs = vec![job("a", "c", JobState::Failed, DAY + 1)];
        assert_eq!(given.row("a").said, Tone::Good);
        // It is about to be tried again.
        given.jobs = vec![job("a", "c", JobState::Failed, 60)];
        given.jobs[0].again = true;
        assert_eq!(given.row("a").said, Tone::Good);
    }

    #[test]
    fn schedules_are_told_in_their_order() {
        let mut given = Given::new();
        given.tasks = vec![
            task("Late", "0 23 * * *", "c"),
            task("Soon", "0 13 * * *", "b"),
            task("Morning", "0 6 * * *", "b"),
            task("Never", "0 6 30 2 *", "b"),
        ];
        assert_eq!(given.row("b").note, "next run 13:00 today");
        assert!(given.row("c").note.ends_with("GB · next run 23:00 today"));
        let doing = given.board().doing;
        let lines: Vec<_> = doing.iter().map(|d| (&*d.text, &*d.more)).collect();
        assert_eq!(
            lines,
            [
                ("Nothing is being transferred.", ""),
                ("Soon", "13:00 today"),
                ("Late", "23:00 today")
            ]
        );
    }

    #[test]
    fn what_runs_on_changes_is_told_after_times() {
        let mut given = Given::new();
        given.tasks = vec![task("Inbox", "changes/5", "b")];
        // Only where files are read from.
        assert!(given.row("a").note.ends_with("watched for changes"));
        assert_eq!(given.row("b").note, "Nothing planned");
        given.tasks.push(task("Soon", "0 13 * * *", "b"));
        let doing = given.board().doing;
        let lines: Vec<_> = doing.iter().map(|d| (&*d.text, &*d.more)).collect();
        assert_eq!(
            lines[1..],
            [("Soon", "13:00 today"), ("Inbox", "on changes")]
        );
        given.tasks.truncate(1);
        given.tasks[0].schedule.as_mut().unwrap().on = false;
        assert!(!given.row("a").note.contains("watched"));
    }

    #[test]
    fn a_paused_queue_is_told() {
        let mut given = Given::new();
        given.jobs = vec![job("a", "c", JobState::Queued, 0)];
        given.paused = true;
        let board = given.board();
        assert!(board.paused);
        let text = "The queue is paused, with 1 transfer in it.";
        assert_eq!(board.doing[0].text, text);
    }

    #[test]
    fn without_remotes_it_says_what_to_do() {
        let mut given = Given::new();
        given.remotes.clear();
        let board = given.board();
        assert_eq!(board.message, Some("Add your cloud storage in Remotarium"));
        assert_eq!(board.all.percent(), "–");
    }

    #[test]
    fn drives_of_this_computer_only_if_wanted() {
        let mut given = Given::new();
        given.spaces.push(Space {
            at: Location {
                fs: "D:/".into(),
                path: String::new(),
            },
            used: GB,
            total: Some(2 * GB),
        });
        assert_eq!(given.board().rows.len(), 4);
        given.drives = true;
        let board = given.board();
        assert_eq!(board.rows.len(), 5);
        assert!(board.rows.iter().any(|r| r.glyph == icon::HARD_DRIVE));
    }

    #[test]
    fn the_small_size_shows_what_was_picked() {
        let mut given = Given::new();
        let board = given.board();
        assert_eq!(board.picked(None).name, "All storage");
        assert_eq!(board.picked(Some("a")).name, "a");
        // It was deleted meanwhile.
        assert_eq!(board.picked(Some("gone")).name, "All storage");
        given.remotes.truncate(1);
        assert_eq!(given.board().picked(None).name, "a");
    }

    #[test]
    fn places_that_were_not_asked_yet_say_so() {
        let mut given = Given::new();
        given.spaces.clear();
        given.asking = true;
        assert_eq!(given.row("a").status, "Asking how full it is…");
        assert_eq!(given.board().all.status, "Asking…");
    }
}
