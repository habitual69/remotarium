//! Other Remotariums that this app is paired with, and the windows that show them.
use super::{
    drives::Lent,
    parcel,
    port::{SIGN_IN_PORT, Way, lead},
    talk::{Facts, Here, LARGEST, PICTURE, SAY, Say, There, own_port},
    viewer::Viewer,
    wire::{self, Around, Ask},
};
use crate::{
    backend::Tasks,
    canvas::Canvas,
    desktop::{
        notify::{Answer, Message, News},
        pick::Want,
    },
    peek::{
        Found,
        player::{Ask as Play, Player},
    },
    state::{State, sentence},
};
use eframe::egui::{Context, TextureId, ViewportId};
use quinn::{RecvStream, SendStream};
use rt_core::{
    handover::Remotes,
    link::{
        Book, Caller, Found as Near, Link, LinkError, Nearby, Peer, hear, hear_as, say, say_as,
    },
    mpv::{CAN_INSTALL, Mpv, Open},
    streams,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Notify, mpsc, watch},
    task::{AbortHandle, JoinSet},
};

/// The keys of other computers, in the order that they were opened in. The last one is first.
const RECENT_KEY: &str = "recent_servers";

/// How long after a click something may open. rclone needs a moment for a sign-in.
const ASKED: Duration = Duration::from_secs(30);

pub enum Status {
    Connecting,
    /// The interface is in this window.
    On,
    /// Another device shows it.
    Elsewhere(String),
    /// Tries again by itself.
    Lost(LinkError),
    /// Trying again would not help.
    Failed(LinkError),
}

/// What the window and the network share.
pub(super) struct Shared {
    pub viewer: Viewer,
    pub arrived: Vec<Vec<u8>>,
    pub status: Status,
    pub around: Around,
    /// The next picture is the first of a new connection.
    pub fresh: bool,
    /// How many were shown.
    pub pictures: u64,
    pub out: Option<mpsc::UnboundedSender<Ask>>,
    /// Goes up with every conversation about the screen.
    pub talks: u64,
    /// Files on their way: how many bytes, and of how many.
    pub sending: Option<(u64, u64)>,
    pub film: Option<Arc<Film>>,
    pub link: Option<Link>,
    mpv: Option<Mpv>,
    /// A picture came that was not answered yet. An honest server waits for that.
    pub waits: bool,
    /// When the person last clicked or typed there. One thing may be opened here for that.
    touched: Option<Instant>,
}

/// Plays here what the other side shows a frame for.
pub(super) struct Film {
    player: Player,
    texture: Mutex<Option<Canvas>>,
}

impl Film {
    /// The newest picture.
    pub fn texture(&self, ctx: &Context) -> Option<TextureId> {
        let mut texture = lock(&self.texture);
        if let Some(f) = self.player.frame() {
            let image = eframe::egui::ColorImage::from_rgba_premultiplied(f.size, &f.pixels);
            match &mut *texture {
                Some(t) => t.set(ctx, image),
                None => *texture = Some(Canvas::new(ctx, image)),
            }
        }
        texture.as_ref().map(Canvas::id)
    }
}

/// A connection to another computer, which shows its interface here.
pub struct Session {
    pub id: u64,
    pub key: String,
    pub name: String,
    pub(super) shared: Mutex<Shared>,
    /// The person wants it to try at once.
    pub(super) again: Notify,
    pub(super) tasks: Tasks,
    exe: PathBuf,
    work: Mutex<Option<AbortHandle>>,
}

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Session {
    pub(super) fn lock(&self) -> MutexGuard<'_, Shared> {
        lock(&self.shared)
    }
    fn redraw(&self) {
        self.tasks.redraw([ViewportId::ROOT]);
    }
    fn set(&self, status: Status) {
        self.lock().status = status;
        self.redraw();
    }
    pub(super) fn say(&self, ask: Ask) {
        if let Some(out) = &self.lock().out {
            let _ = out.send(ask);
        }
    }

    /// Sends files that were dropped on the window.
    pub(super) fn send_files(self: &Arc<Self>, paths: Vec<PathBuf>) {
        let s = self.clone();
        self.tasks.run(async move {
            let link = s.lock().link.clone();
            let r = async {
                let link = link.ok_or(LinkError::Unreachable)?;
                let (mut send, _recv) = link.open(&There::Drop, 0).await?;
                s.send(&mut send, paths).await
            };
            let r = r.await;
            s.lock().sending = None;
            s.redraw();
            move |s: &mut State| {
                if let Err(e) = r {
                    s.complain(format!("The files were not sent: {e}"));
                }
            }
        });
    }

    async fn send(&self, send: &mut SendStream, paths: Vec<PathBuf>) -> Result<(), LinkError> {
        let last = Mutex::new(0);
        let tell = |done: u64, total: u64| {
            // Often enough to look smooth.
            let part = done * 200 / total.max(1);
            if std::mem::replace(&mut *lock(&last), part) != part {
                self.lock().sending = Some((done, total));
                self.redraw();
            }
        };
        let r = parcel::send(send, paths, tell).await;
        let _ = send.finish();
        // Closing the conversation at once would cut off its end.
        let _ = send.stopped().await;
        self.lock().sending = None;
        self.redraw();
        r
    }
}

impl Session {
    /// Whether the other computer is on the screen now, and not a message about it.
    pub fn is_shown(&self) -> bool {
        let shared = self.lock();
        matches!(shared.status, Status::On) && !shared.viewer.is_empty()
    }
    pub fn pictures(&self) -> u64 {
        self.lock().pictures
    }
    pub fn is_connected(&self) -> bool {
        self.lock().link.is_some()
    }
    pub fn plays(&self) -> bool {
        self.lock().film.is_some()
    }

    /// The person did something there, so what comes next may be what they wanted.
    pub fn touch(&self) {
        self.lock().touched = Some(Instant::now());
    }
    /// Whether the other computer may open something here now. It must not do that by itself.
    fn may_open(&self) -> bool {
        let last = self.lock().touched.take();
        last.is_some_and(|t| t.elapsed() < ASKED)
    }

    /// Hangs up.
    fn end(&self) {
        if let Some(w) = lock(&self.work).take() {
            w.abort();
        }
        let mut shared = self.lock();
        (shared.out, shared.film) = (None, None);
        if let Some(link) = shared.link.take() {
            link.close();
        }
    }
}

/// Everything about other computers that this app knows.
#[derive(Default)]
pub struct Links {
    book: Option<Arc<Book>>,
    caller: Option<Arc<Caller>>,
    nearby: Option<Nearby>,
    pub open: Vec<Arc<Session>>,
    /// The one that is in the window now, instead of this computer. Others stay connected.
    pub shown: Option<u64>,
    pub(super) lent: Lent,
    recent: Option<Vec<String>>,
    /// What clicks on messages of others mean there.
    answers: Vec<(u64, Answer)>,
    facts: Facts,
    /// Leads to a sign-in that waits on another computer. There is only one port for them.
    pub(crate) sign_in: Option<Way>,
    /// Holds playlists, and disappears with us.
    films: Option<tempfile::TempDir>,
}

impl Links {
    /// The other computer that is in the window now.
    pub fn in_window(&self) -> Option<Arc<Session>> {
        let id = self.shown?;
        self.open.iter().find(|s| s.id == id).cloned()
    }
    pub fn known(&self) -> Vec<Peer> {
        self.book.as_ref().map(|b| b.list()).unwrap_or_default()
    }
    pub fn found(&self) -> Vec<Near> {
        let all = self.nearby.as_ref().map(|n| n.found().borrow().clone());
        all.unwrap_or_default()
    }
}

impl State {
    /// Reads who is known, once.
    pub(super) fn prepare_links(&mut self) -> Result<(Arc<Book>, Arc<Caller>), String> {
        if let (Some(b), Some(c)) = (&self.links.book, &self.links.caller) {
            return Ok((b.clone(), c.clone()));
        }
        let _inside = self.tasks.enter();
        let book = Book::open(self.data.join("servers.json")).map_err(|e| e.to_string())?;
        let caller = Caller::new(&self.data, wire::VERSION).map_err(|e| e.to_string())?;
        let (book, caller) = (Arc::new(book), Arc::new(caller));
        self.links.book = Some(book.clone());
        self.links.caller = Some(caller.clone());
        Ok((book, caller))
    }

    /// Looks for others in the network, while the dialog is open.
    pub fn look_around(&mut self, on: bool) {
        if !on {
            self.links.nearby = None;
        } else if self.links.nearby.is_none() {
            let _inside = self.tasks.enter();
            // Without it the address can be typed.
            self.links.nearby = Nearby::look().ok();
            if let Some(n) = &self.links.nearby {
                self.tasks.repaint_on(n.found());
            }
        }
    }

    pub fn known_servers(&mut self) -> Result<Vec<Peer>, String> {
        self.prepare_links().map(|(b, _)| b.list())
    }

    pub fn forget_server(&mut self, key: &str) {
        self.stop_lending(key);
        self.end_sessions(|s| s.key == key);
        if let Some(b) = &self.links.book
            && let Err(e) = b.keep(|p| p.key != key)
        {
            self.complain(e.to_string());
        }
    }

    /// Gets to know a server with its code, then shows it. `found` are its addresses, if it was
    /// found in the network. `then` hears how it went.
    pub fn pair_with(
        &mut self,
        found: Option<Vec<std::net::SocketAddr>>,
        address: String,
        code: String,
        then: impl FnOnce(&mut Self, Result<(), String>) + Send + 'static,
    ) {
        let (book, caller) = match self.prepare_links() {
            Ok(both) => both,
            Err(e) => return then(self, Err(e)),
        };
        self.tasks.run(async move {
            let r = async {
                let at = match found {
                    Some(at) => at,
                    None => rt_core::link::addresses(&address).await?,
                };
                caller.pair(&at, &code).await
            };
            let r = r.await.map_err(|e| sentence(&e.to_string()));
            move |s: &mut Self| match r {
                Ok(link) => {
                    let saved = book.add(link.peer.clone());
                    let peer = link.peer.clone();
                    s.open_session(peer, Some(link));
                    then(s, saved.map_err(|e| e.to_string()));
                }
                Err(e) => then(s, Err(e)),
            }
        });
    }

    /// Shows a server that is known already.
    pub fn connect_to(&mut self, key: &str) {
        let known = self.known_servers().unwrap_or_default();
        if let Some(p) = known.into_iter().find(|p| p.key == key) {
            self.open_session(p, None);
        }
    }

    /// Other computers, and whether each is connected now. The one that was open last is first.
    pub fn recent_servers(&mut self) -> Vec<(Peer, bool)> {
        if self.links.recent.is_none() {
            // Reads who is known, too. This is asked for with every picture.
            self.servers_to_send_to();
            let saved = self.store.setting(RECENT_KEY).ok().flatten();
            let saved = saved.and_then(|s| serde_json::from_str(&s).ok());
            self.links.recent = Some(saved.unwrap_or_default());
        }
        let order = self.links.recent.as_deref().unwrap_or_default();
        let mut all = self.links.known();
        all.sort_by_key(|p| {
            let at = order.iter().position(|k| *k == p.key);
            (at.unwrap_or(usize::MAX), std::cmp::Reverse(p.since))
        });
        let on = |p: &Peer| {
            let mut open = self.links.open.iter();
            open.any(|s| s.key == p.key && s.is_connected())
        };
        all.iter().map(|p| (p.clone(), on(p))).collect()
    }

    fn note_recent(&mut self, key: &str) {
        let mut all: Vec<String> = self.recent_servers().into_iter().map(|p| p.0.key).collect();
        all.retain(|k| k != key);
        all.insert(0, key.to_owned());
        let text = serde_json::to_string(&all).expect("only plain values");
        self.links.recent = Some(all);
        if let Err(e) = self.store.set_setting(RECENT_KEY, Some(&text)) {
            self.complain(e.to_string());
        }
    }

    /// Those that this app is paired with, for a choice among them.
    pub(crate) fn servers_to_send_to(&mut self) -> Vec<Peer> {
        // Without any, this app needs no identity yet.
        match self.data.join("servers.json").is_file() {
            true => self.known_servers().unwrap_or_default(),
            false => vec![],
        }
    }

    /// The way to a server, whether its window is open or not.
    pub(crate) fn way_to(&mut self, key: &str) -> Result<WayTo, String> {
        let (book, caller) = self.prepare_links()?;
        let peer = book.list().into_iter().find(|p| p.key == key);
        let peer = peer.ok_or("this app is no longer paired with it")?;
        let open = self.links.open.iter().find(|s| s.key == key);
        let link = open.and_then(|s| s.lock().link.clone());
        let link = link.filter(|l| l.connection.close_reason().is_none());
        Ok(WayTo { peer, link, caller })
    }

    fn open_session(&mut self, peer: Peer, link: Option<Link>) {
        self.note_recent(&peer.key);
        if let Some(s) = self.links.open.iter().find(|s| s.key == peer.key) {
            self.links.shown = Some(s.id);
            // It would be kept, and later take the window away from another device.
            if !matches!(s.lock().status, Status::On | Status::Connecting) {
                s.again.notify_one();
            }
            return;
        }
        let Ok((book, caller)) = self.prepare_links() else {
            return;
        };
        if matches!(self.mpv, Found::Unknown) {
            self.look_for_mpv();
        }
        let id = self.next_id();
        let session = Arc::new(Session {
            id,
            key: peer.key.clone(),
            name: peer.name.clone(),
            shared: Mutex::new(Shared {
                viewer: Viewer::default(),
                arrived: vec![],
                status: Status::Connecting,
                around: Around::default(),
                fresh: true,
                pictures: 0,
                out: None,
                talks: 0,
                sending: None,
                film: None,
                link: None,
                mpv: None,
                waits: false,
                touched: None,
            }),
            again: Notify::new(),
            tasks: self.tasks.clone(),
            exe: self.decoder.clone(),
            work: Mutex::default(),
        });
        self.links.open.push(session.clone());
        self.links.shown = Some(id);
        self.links.facts = self.facts();
        self.share_mpv();
        let keep = keep(session.clone(), peer, link, book, caller);
        let work = self.tasks.run(async move {
            keep.await;
            |_: &mut State| {}
        });
        *lock(&session.work) = Some(work);
    }

    /// Shows this computer again. The other one stays connected, so that files on their way there
    /// arrive, and its messages are seen.
    pub fn come_back(&mut self) {
        self.links.shown = None;
        self.tasks.redraw([ViewportId::ROOT]);
    }

    fn end_sessions(&mut self, which: impl Fn(&Session) -> bool) {
        for s in self.links.open.extract_if(.., |s| which(s)) {
            s.end();
        }
    }

    fn share_mpv(&self) {
        let mpv = match &self.mpv {
            Found::Ready(m) => Some(m.clone()),
            _ => None,
        };
        for s in &self.links.open {
            s.lock().mpv = mpv.clone();
        }
    }

    /// Tells the others once mpv is there. Called on every frame.
    pub(crate) fn tick_links(&mut self) {
        self.tick_drives();
        if self.links.open.is_empty() {
            return;
        }
        let facts = self.facts();
        if facts != self.links.facts && self.mpv_progress.is_none() {
            self.links.facts = facts.clone();
            self.share_mpv();
            for s in &self.links.open {
                s.say(Ask::Facts(facts.clone()));
            }
        }
    }

    fn get_mpv_for_others(&mut self) {
        // They wait for an answer, even if it is the same again.
        self.links.facts = Facts::default();
        match (&self.mpv, CAN_INSTALL) {
            (Found::Ready(_), _) => {}
            (_, true) => self.install_mpv(),
            _ => self.look_for_mpv(),
        }
    }

    /// Shows a message of another computer. A click on it leads there.
    fn news_from(&mut self, session: u64, news: News) {
        let Some(name) = self
            .links
            .open
            .iter()
            .find(|s| s.id == session)
            .map(|s| s.name.clone())
        else {
            return;
        };
        let news = match news {
            News::Show(m) => {
                let mut there = |a: Answer| {
                    self.links.answers.push((session, a));
                    Answer::There(self.links.answers.len() - 1)
                };
                let open = there(m.open);
                let buttons = m.buttons.into_iter().map(|(t, a)| (t, there(a)));
                News::Show(Message {
                    title: format!("{name}: {}", m.title),
                    buttons: buttons.collect(),
                    open,
                    about: m.about.map(|j| far_job(session, j)),
                    ..m
                })
            }
            News::Over(j) => News::Over(far_job(session, j)),
            News::Bye => return,
        };
        if let Some(notify) = &self.desktop.notify {
            notify(news);
        }
    }

    /// The person clicked on a message of another computer.
    pub(crate) fn answered_there(&mut self, at: usize) {
        let Some((id, answer)) = self.links.answers.get(at).copied() else {
            return;
        };
        let Some(s) = self.links.open.iter().find(|s| s.id == id) else {
            return;
        };
        s.touch();
        s.say(Ask::Answered(answer));
        if !matches!(answer, Answer::NotNow(_)) {
            self.links.shown = Some(id);
            self.show_window();
        }
    }
}

pub(crate) struct WayTo {
    peer: Peer,
    /// Of an open window.
    link: Option<Link>,
    caller: Arc<Caller>,
}

impl WayTo {
    /// Adds remotes to those there.
    /// Returns how many were not there yet.
    pub async fn give(self, remotes: &Remotes) -> Result<usize, LinkError> {
        let link = match &self.link {
            Some(l) => l.clone(),
            None => {
                let at = self.peer.address.as_deref().unwrap_or_default();
                let at = rt_core::link::addresses(at).await?;
                self.caller.call(&at, &self.peer.key).await?
            }
        };
        let r = async {
            let (mut send, mut recv) = link.open(&There::Remotes, 0).await?;
            say_as(&mut send, remotes).await?;
            hear_as::<Result<usize, String>>(&mut recv).await
        };
        let r = r.await;
        if self.link.is_none() {
            link.close();
        }
        r?.map_err(LinkError::There)
    }
}

/// A number that none of our own transfers has.
fn far_job(session: u64, job: rt_core::jobs::JobId) -> rt_core::jobs::JobId {
    (session as rt_core::jobs::JobId + 1) << 40 | job
}

enum End {
    Broken,
    Elsewhere(String),
}

/// Calls a computer where it was the last time, and where it is found now.
pub(super) async fn reach(
    address: &Option<String>,
    near: &[Near],
    caller: &Caller,
    key: &str,
) -> Result<Link, LinkError> {
    let mut at = match address {
        Some(a) => rt_core::link::addresses(a).await.unwrap_or_default(),
        None => vec![],
    };
    for a in near.iter().filter(|n| n.is(key)).flat_map(|n| &n.addresses) {
        if !at.contains(a) {
            at.push(*a);
        }
    }
    caller.call(&at, key).await
}

/// Stays connected until somebody ends it.
async fn keep(
    s: Arc<Session>,
    peer: Peer,
    mut link: Option<Link>,
    book: Arc<Book>,
    caller: Arc<Caller>,
) {
    let nearby = Nearby::look().ok();
    let mut found = match &nearby {
        Some(n) => n.found(),
        None => watch::channel(vec![]).1,
    };
    let mut address = peer.address.clone();
    let mut pause = 1;
    loop {
        s.set(Status::Connecting);
        let got = match link.take() {
            Some(l) => Ok(l),
            None => {
                let near = found.borrow_and_update().clone();
                reach(&address, &near, &caller, &peer.key).await
            }
        };
        match got {
            Ok(l) => {
                let shown = s.pictures();
                if l.peer.address != address || l.peer.name != peer.name {
                    address.clone_from(&l.peer.address);
                    let _ = book.add(Peer {
                        since: peer.since,
                        ..l.peer.clone()
                    });
                }
                s.lock().link = Some(l.clone());
                loop {
                    let end = attend(&s, &l).await;
                    {
                        let mut shared = s.lock();
                        (shared.out, shared.film) = (None, None);
                    }
                    match end {
                        End::Broken => break,
                        End::Elsewhere(who) => {
                            s.set(Status::Elsewhere(who));
                            tokio::select! {
                                () = s.again.notified() => {}
                                _ = l.connection.closed() => {
                                    // It is asked for again before it takes the window away
                                    // from the other device.
                                    s.again.notified().await;
                                    break;
                                }
                            }
                        }
                    }
                }
                s.lock().link = None;
                l.close();
                // One that breaks off before the first picture would do so again at once.
                if s.pictures() == shown {
                    tokio::time::sleep(Duration::from_secs(pause)).await;
                    pause = (pause * 2).min(15);
                } else {
                    pause = 1;
                }
            }
            Err(
                e @ (LinkError::Unpaired | LinkError::TheyAreOlder(_) | LinkError::TheyAreNewer(_)),
            ) => {
                s.set(Status::Failed(e));
                s.again.notified().await;
            }
            Err(e) => {
                s.set(Status::Lost(e));
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(pause)) => {}
                    () = s.again.notified() => {}
                    // It may just have come back, with another address.
                    Ok(()) = found.changed() => {}
                }
                pause = (pause * 2).min(15);
            }
        }
    }
}

/// Shows the interface until the connection ends, or somebody else wants to see it.
async fn attend(s: &Arc<Session>, link: &Link) -> End {
    let facts = {
        let (tx, rx) = tokio::sync::oneshot::channel();
        s.tasks.send(move |s: &mut State| {
            let _ = tx.send(s.facts());
        });
        rx.await.unwrap_or_default()
    };
    let Ok((mut send, mut recv)) = link.open(&There::Screen(facts), 10).await else {
        return End::Broken;
    };
    let (out, mut asks) = mpsc::unbounded_channel::<Ask>();
    {
        let mut shared = s.lock();
        shared.arrived.clear();
        (shared.out, shared.fresh, shared.waits) = (Some(out), true, false);
        shared.talks += 1;
    }
    s.set(Status::On);
    let write = async {
        while let Some(a) = asks.recv().await {
            if say(&mut send, &a.send()).await.is_err() {
                break;
            }
        }
        // Reading tells what happened.
        std::future::pending::<()>().await;
    };
    let read = async {
        while let Ok(mut m) = hear(&mut recv, LARGEST).await {
            match m.first() {
                Some(&PICTURE) => {
                    m.remove(0);
                    let mut shared = s.lock();
                    if std::mem::replace(&mut shared.waits, true) {
                        break;
                    }
                    shared.arrived.push(m);
                    drop(shared);
                    s.redraw();
                }
                Some(&SAY) => match serde_json::from_slice(&m[1..]) {
                    Ok(Say::Taken(who)) => return End::Elsewhere(who),
                    Ok(Say::News(news)) => {
                        let id = s.id;
                        s.tasks.send(move |s: &mut State| s.news_from(id, news));
                    }
                    Ok(Say::GetMpv) if s.may_open() => {
                        s.tasks.send(State::get_mpv_for_others);
                    }
                    Ok(Say::Back) => s.tasks.send(State::come_back),
                    Ok(Say::Drives) if s.may_open() => {
                        let (key, name) = (s.key.clone(), s.name.clone());
                        s.tasks.send(move |s: &mut State| s.ask_to_lend(key, name));
                    }
                    Ok(Say::GetMpv | Say::Drives) => {}
                    Err(_) => {}
                },
                _ => {}
            }
        }
        End::Broken
    };
    let others = async {
        // They end with this window.
        let mut all = JoinSet::new();
        loop {
            match link.accept::<Here>().await {
                Ok((what, send, recv)) => {
                    let (s, link) = (s.clone(), link.clone());
                    all.spawn(async move { answer(&s, link, what, send, recv).await });
                }
                Err(_) if link.connection.close_reason().is_some() => break,
                Err(_) => {}
            }
            while all.try_join_next().is_some() {}
        }
    };
    tokio::select! {
        () = write => End::Broken,
        end = read => end,
        () = others => End::Broken,
    }
}

/// Does what belongs to the computer that the person sits at.
async fn answer(
    s: &Arc<Session>,
    link: Link,
    what: Here,
    mut send: SendStream,
    mut recv: RecvStream,
) -> Result<(), LinkError> {
    match what {
        Here::Pick { want, many } => {
            let files = want.open(many).await;
            s.send(&mut send, files).await
        }
        Here::Save(want) => {
            // Only a name. A path could lead to another computer already in the dialog.
            let name = want
                .name
                .as_deref()
                .and_then(|n| n.rsplit(['/', '\\']).next());
            let name = name.map(str::to_owned);
            let to = Want { name, ..want }.save().await;
            say_as(&mut send, &to.as_ref().map(|p| p.display().to_string())).await?;
            let Some(to) = to else { return Ok(()) };
            let text = hear(&mut recv, 1 << 30).await?;
            let written = tokio::fs::write(&to, text).await;
            say_as(&mut send, &written.err().map(|e| e.to_string())).await?;
            let _ = send.finish();
            let _ = send.stopped().await;
            Ok(())
        }
        Here::Play { name, address } => {
            if !s.may_open() {
                return Err(LinkError::Broken("nobody asked for a film".into()));
            }
            let led = lead(&link, &address).await;
            let (address, way) = led.map_err(|e| LinkError::Broken(e.to_string()))?;
            let play = move |s: &mut State| s.play_here(name, address);
            s.tasks.send(play);
            // The player asks for more of the file whenever it needs it.
            link.connection.closed().await;
            drop(way);
            Ok(())
        }
        Here::Film(open) => film(s, link, open, send, recv).await,
        // They have a connection of their own.
        Here::Drives => Ok(()),
    }
}

async fn film(
    s: &Arc<Session>,
    link: Link,
    open: Open,
    mut send: SendStream,
    mut recv: RecvStream,
) -> Result<(), LinkError> {
    let bad = |e: String| LinkError::Broken(e);
    let led = lead(&link, &open.address).await;
    let (address, _way) = led.map_err(|e| bad(e.to_string()))?;
    let mpv = s.lock().mpv.clone();
    let mpv = mpv.ok_or_else(|| bad("mpv is not there".into()))?;
    let changed = Arc::new(Notify::new());
    let (bell, window) = (changed.clone(), Arc::downgrade(s));
    let tell = move || {
        bell.notify_one();
        if let Some(s) = window.upgrade() {
            s.redraw();
        }
    };
    let open = Open { address, ..open };
    let player = Player::open(&s.exe, &mpv, open, tell).map_err(bad)?;
    let film = Arc::new(Film {
        player,
        texture: Mutex::default(),
    });
    s.lock().film = Some(film.clone());
    let write = async {
        let mut last = None;
        loop {
            let now = Some(film.player.now());
            if now != last {
                say_as(&mut send, &now).await?;
                last = now;
            }
            changed.notified().await;
        }
    };
    let read = async {
        while let Ok(ask) = hear_as::<Play>(&mut recv).await {
            film.player.ask(ask);
        }
        Ok(())
    };
    let r = tokio::select! { r = write => r, r = read => r };
    let mut shared = s.lock();
    if shared.film.as_ref().is_some_and(|f| Arc::ptr_eq(f, &film)) {
        shared.film = None;
    }
    r
}

impl Session {
    /// Opens a page that the other computer wants to show. One of its own, such as a sign-in that
    /// waits there, is led through.
    pub(super) fn open_page(self: &Arc<Self>, state: &mut State, url: String) {
        if !self.may_open() {
            return state.complain(format!(
                "{} wanted to open a page by itself: {url}",
                self.name
            ));
        }
        if own_port(&url).is_none() {
            if url.starts_with("https://") || url.starts_with("http://") {
                self.tasks.open_url(url);
            }
            return;
        }
        let Some(link) = self.lock().link.clone() else {
            return;
        };
        let signs_in = own_port(&url).is_some_and(|(port, _)| port == SIGN_IN_PORT);
        if signs_in {
            // The last one may have been cancelled there. It is in the way of this one.
            state.links.sign_in = None;
        }
        self.tasks.clone().run(async move {
            let led = lead(&link, &url).await;
            let open = led.map_err(|e| {
                format!("The page can't be opened, because its port is in use here: {e}")
            });
            move |s: &mut State| match open {
                Ok((url, way)) if signs_in => {
                    s.tasks.open_url(url);
                    s.links.sign_in = Some(way);
                }
                Ok((url, way)) => {
                    s.tasks.open_url(url);
                    s.tasks.run(async move {
                        hold(way, &link).await;
                        |_: &mut State| {}
                    });
                }
                Err(e) => s.complain(e),
            }
        });
    }
}

async fn hold(way: Way, link: &Link) {
    link.connection.closed().await;
    drop(way);
}

impl State {
    /// Plays a film of another computer in the person's own player.
    fn play_here(&mut self, name: String, address: String) {
        let Some(player) = self.player() else {
            return self.complain("Install a player such as VLC from videolan.org to play this.");
        };
        let mut play = || {
            if self.links.films.is_none() {
                self.links.films = Some(tempfile::tempdir()?);
            }
            let folder = self.links.films.as_ref().expect("made above");
            streams::write_playlist(folder.path(), &name, &address)
        };
        let done = play().map_err(|e| e.to_string());
        let done = done.and_then(|f| streams::play(&player, &f).map_err(|e| e.to_string()));
        if let Err(e) = done {
            self.complain(sentence(&e));
        }
    }
}
