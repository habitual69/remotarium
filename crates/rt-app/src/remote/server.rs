//! Remotarium without a window: goes on with everything, and lets one device at a time look.
use super::{
    control,
    drives::{self, Doors, Guests},
    parcel,
    port::Told,
    stage::Stage,
    talk::{Facts, Here, PICTURE, Say, There},
    wire::{self, Ask},
};
use crate::{
    App,
    desktop::instance::Instance,
    dialogs::Dialog,
    state::{Screen, State},
};
use eframe::egui::{
    DragAndDrop, Event as Did, Modifiers, PointerButton, Pos2, RawInput, ViewportId, ViewportInfo,
};
use quinn::{RecvStream, SendStream};
use rt_core::{
    handover,
    jobs::{JobSpec, JobState},
    link::{Guest, Host, How, Link, LinkError, hear, hear_as, say, say_as},
    location::Location,
    streams::Streams,
};
use std::{
    collections::BTreeMap,
    error::Error,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// Nobody sees more pictures than this.
const FRAME: Duration = Duration::from_millis(16);
/// Looks after everything at least this often, even if nothing asks for it.
const OFTEN: Duration = Duration::from_secs(5);
/// For what is unfinished, when the program ends.
const PATIENCE: Duration = Duration::from_secs(45);
/// Of what the app with the window says at once.
const LONGEST: usize = 16 << 20;

pub enum Event {
    /// Something wants to be drawn, after this time.
    Wake(Duration),
    Came(Box<Visitor>),
    Said(u64, Box<Ask>),
    Left(u64),
    Do(Box<dyn FnOnce(&mut App) + Send>),
    Stop,
}

/// Somebody who looks at the interface.
pub struct Visitor {
    id: u64,
    pub link: Link,
    pub facts: Facts,
    /// Pictures and messages for the window.
    out: mpsc::UnboundedSender<Vec<u8>>,
}

impl Visitor {
    pub fn say(&self, what: &Say) {
        let _ = self.out.send(what.message());
    }
}

/// What the app knows about its life without a window.
pub struct Far {
    pub host: Arc<Host>,
    pub visitor: Option<Visitor>,
    /// Ports that visitors may use.
    pub told: Told,
    pub guests: Guests,
}

pub struct Options {
    pub data: PathBuf,
    pub port: u16,
    pub announce: bool,
    /// For drives and folders that other users may open. `None` if they are only for this one.
    pub mounts: Option<PathBuf>,
}

/// Reaches the running program from other threads.
#[derive(Clone)]
pub struct Handle {
    tx: Sender<Event>,
    pub host: Arc<Host>,
}

impl Handle {
    pub fn stop(&self) {
        let _ = self.tx.send(Event::Stop);
    }
    /// Does something with the app, between two pictures.
    pub fn with(&self, what: impl FnOnce(&mut App) + Send + 'static) {
        let _ = self.tx.send(Event::Do(Box::new(what)));
    }
    /// The same, and waits for its result.
    pub fn ask<T: Send + 'static>(
        &self,
        what: impl FnOnce(&mut State) -> T + Send + 'static,
    ) -> Option<T> {
        let (tx, rx) = channel();
        self.with(move |app| {
            let _ = tx.send(what(&mut app.state));
        });
        rx.recv().ok()
    }
}

pub struct Server {
    stage: Stage,
    rx: Receiver<Event>,
    handle: Handle,
    begun: Instant,
    /// What the window told since the last picture, and how it is.
    input: RawInput,
    /// A picture is on its way, and nobody has seen it yet.
    waits: bool,
    /// Whoever looks has nothing yet.
    new: bool,
    /// The input is not in any picture yet.
    dirty: bool,
    due: Option<Instant>,
    drawn: Instant,
}

type Failure = Box<dyn Error + Send + Sync>;

impl Server {
    pub fn start(options: Options, instance: Option<Instance>) -> Result<Self, Failure> {
        let data = options.data;
        let (from, mounts) = (data.clone(), options.mounts);
        let stage = Stage::new(|ctx| App::headless(ctx, from, mounts))?;
        Self::with(stage, data, options.port, options.announce, instance)
    }

    /// With an app that is there already, for tests.
    pub fn with(
        mut stage: Stage,
        data: PathBuf,
        port: u16,
        announce: bool,
        instance: Option<Instance>,
    ) -> Result<Self, Failure> {
        let (tx, rx) = channel();
        let to = tx.clone();
        stage.ctx.set_request_repaint_callback(move |info| {
            if info.viewport_id == ViewportId::ROOT {
                let _ = to.send(Event::Wake(info.delay));
            }
        });
        // The window follows its own keys for this, and its scale comes with the input.
        stage.ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let tasks = stage.app.state.tasks.clone();
        let _inside = tasks.enter();
        let how = How {
            port,
            announce,
            version: wire::VERSION,
        };
        let (host, guests) = Host::open(&data, how)?;
        let told = Told::default();
        let handle = Handle {
            tx: tx.clone(),
            host: host.clone(),
        };
        stage.app.state.far = Some(Far {
            host,
            visitor: None,
            told: told.clone(),
            guests: Guests::open(&stage.app.state.store),
        });
        tokio::spawn(welcome(guests, tx, told, data));
        if let Some(i) = instance {
            let handle = handle.clone();
            i.answer(move |stream| control::serve(stream, &handle));
        }
        let now = Instant::now();
        Ok(Self {
            stage,
            rx,
            handle,
            begun: now,
            input: RawInput::default(),
            waits: false,
            new: false,
            dirty: false,
            due: Some(now),
            drawn: now,
        })
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }

    fn far(&mut self) -> &mut Far {
        self.stage.app.state.far.as_mut().expect("set at the start")
    }

    /// Runs until somebody stops it.
    pub fn run(mut self) {
        loop {
            let wait = self.wait();
            let mut next = match self.rx.recv_timeout(wait) {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            while let Some(e) = next {
                if matches!(e, Event::Stop) {
                    return self.end();
                }
                self.take(e);
                next = self.rx.try_recv().ok();
            }
            self.go_on();
        }
    }

    fn wait(&self) -> Duration {
        let looks = self.visitor().is_some();
        if looks && self.waits {
            return OFTEN;
        }
        let now = Instant::now();
        let mut wait = self.due.map_or(OFTEN, |d| d.saturating_duration_since(now));
        if self.dirty && looks && self.input.screen_rect.is_some() {
            wait = Duration::ZERO;
        }
        if looks && !self.new {
            wait = wait.max((self.drawn + FRAME).saturating_duration_since(now));
        }
        wait.min(OFTEN)
    }

    fn visitor(&self) -> Option<&Visitor> {
        self.stage.app.state.far.as_ref()?.visitor.as_ref()
    }

    fn is_visitor(&self, id: u64) -> bool {
        self.visitor().is_some_and(|v| v.id == id)
    }

    fn take(&mut self, e: Event) {
        match e {
            Event::Wake(after) => {
                let at = Instant::now().checked_add(after);
                self.due = match (self.due, at) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
            Event::Came(visitor) => {
                let name = visitor.link.peer.name.clone();
                self.stage.ctx.set_os(visitor.facts.system());
                let facts = visitor.facts.clone();
                if let Some(old) = self.far().visitor.replace(*visitor) {
                    old.say(&Say::Taken(name));
                }
                (self.new, self.waits, self.dirty) = (true, false, false);
                self.input = self.let_go();
                self.stage.app.state.somebody_looks(&facts);
            }
            Event::Left(id) if self.is_visitor(id) => {
                self.far().visitor = None;
                (self.new, self.waits, self.dirty) = (false, false, false);
                self.input = RawInput::default();
                self.stage.app.state.nobody_looks();
            }
            Event::Said(id, ask) if self.is_visitor(id) => match *ask {
                Ask::Input(input) => {
                    // Each one has all of them.
                    self.input.hovered_files.clear();
                    self.input.append(*input);
                    self.dirty = true;
                }
                Ask::Seen => self.waits = false,
                Ask::Answered(answer) => self.stage.app.state.answered(answer),
                Ask::Facts(facts) => {
                    if let Some(v) = &mut self.far().visitor {
                        v.facts = facts.clone();
                    }
                    self.stage.app.state.somebody_looks(&facts);
                }
            },
            Event::Left(_) | Event::Said(..) => {}
            Event::Do(what) => {
                what(&mut self.stage.app);
                self.due = Some(Instant::now());
            }
            Event::Stop => {}
        }
    }

    /// The last window may have gone while a button or key was held down. Nobody will tell that
    /// it is up again, and what was being dragged would be dropped with the next click.
    fn let_go(&self) -> RawInput {
        let ctx = &self.stage.ctx;
        DragAndDrop::clear_payload(ctx);
        ctx.stop_dragging();
        let mut events = vec![Did::WindowFocused(false)];
        let pos = Pos2::ZERO;
        let all = [
            PointerButton::Primary,
            PointerButton::Secondary,
            PointerButton::Middle,
        ];
        let held = |b: &PointerButton| ctx.input(|i| i.pointer.button_down(*b));
        events.extend(
            all.into_iter()
                .filter(held)
                .map(|button| Did::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }),
        );
        events.push(Did::PointerGone);
        RawInput {
            events,
            ..RawInput::default()
        }
    }

    fn go_on(&mut self) {
        let now = Instant::now();
        let due = self.due.is_some_and(|d| d <= now);
        // Without its size nothing can be drawn for a window.
        let looks = self.visitor().is_some() && self.input.screen_rect.is_some();
        if !looks {
            if due || now >= self.drawn + OFTEN {
                (self.due, self.drawn) = (None, now);
                self.stage.idle(false);
            }
            return;
        }
        if self.waits {
            // Whoever minimized the window still wants everything to go on.
            if now >= self.drawn + OFTEN {
                self.drawn = now;
                self.stage.idle(true);
            }
            return;
        }
        if !(self.dirty || due || self.new) {
            return;
        }
        let mut input = self.input.clone();
        self.input.events.clear();
        input.time = Some(self.begun.elapsed().as_secs_f64());
        (self.due, self.drawn, self.dirty) = (None, now, false);
        let whole = std::mem::take(&mut self.new);
        let shown = self.stage.draw(input, whole);
        if let Some(at) = now.checked_add(shown.next) {
            self.due = Some(self.due.map_or(at, |d| d.min(at)));
        }
        for c in &shown.links {
            self.far().told.note(c);
        }
        let mut message = shown.message;
        message.insert(0, PICTURE);
        if let Some(v) = self.visitor() {
            let _ = v.out.send(message);
            self.waits = true;
        }
    }

    /// Lets go of drives and rclone, as when the app is quit.
    fn end(mut self) {
        self.far().visitor = None;
        self.handle.host.close();
        self.stage.app.state.leave();
        let end = Instant::now() + PATIENCE;
        while !self.stage.app.state.quitting && Instant::now() < end {
            let _ = self.rx.recv_timeout(Duration::from_millis(100));
            self.stage.idle(false);
        }
    }
}

/// Where dropped files go.
enum Aim {
    Folder(Location),
    Torrent,
}

/// Files that a visitor sent, until they are where they belong.
pub const INCOMING: &str = "incoming";

/// The window as it is while nobody has one.
pub fn no_window() -> RawInput {
    let info = ViewportInfo {
        focused: Some(false),
        ..Default::default()
    };
    RawInput {
        viewports: [(ViewportId::ROOT, info)].into_iter().collect(),
        focused: false,
        ..Default::default()
    }
}

async fn welcome(mut guests: mpsc::Receiver<Guest>, tx: Sender<Event>, told: Told, data: PathBuf) {
    let doors = Doors::default();
    while let Some(guest) = guests.recv().await {
        let doors = doors.clone();
        tokio::spawn(attend(guest, tx.clone(), told.clone(), data.clone(), doors));
    }
}

/// Everything that one device asks for, until it goes.
async fn attend(link: Link, tx: Sender<Event>, told: Told, data: PathBuf, doors: Doors) {
    loop {
        let (what, send, recv) = match link.accept::<There>().await {
            Ok(all) => all,
            Err(_) if link.connection.close_reason().is_some() => break,
            // Only this conversation went wrong.
            Err(_) => continue,
        };
        match what {
            There::Screen(facts) => {
                tokio::spawn(screen(link.clone(), facts, send, recv, tx.clone()));
            }
            There::Port(port) => {
                let told = told.clone();
                tokio::spawn(async move { told.serve(port, send, recv).await });
            }
            There::Drop => {
                tokio::spawn(dropped(recv, tx.clone(), data.clone()));
            }
            There::Remotes => {
                tokio::spawn(remotes(send, recv, tx.clone()));
            }
            There::Drives { password } => {
                let (link, tx, doors) = (link.clone(), tx.clone(), doors.clone());
                tokio::spawn(drives::host(link, password, send, recv, tx, doors));
            }
        }
    }
}

/// Asks the app something, from a conversation. `None` once it ends.
pub(super) async fn ask<T: Send + 'static>(
    tx: &Sender<Event>,
    what: impl FnOnce(&mut State) -> T + Send + 'static,
) -> Option<T> {
    let (tell, told) = tokio::sync::oneshot::channel();
    let _ = tx.send(Event::Do(Box::new(move |app: &mut App| {
        let _ = tell.send(what(&mut app.state));
    })));
    told.await.ok()
}

async fn screen(
    link: Link,
    facts: Facts,
    mut send: SendStream,
    mut recv: RecvStream,
    tx: Sender<Event>,
) {
    let _ = send.set_priority(10);
    let (out, mut messages) = mpsc::unbounded_channel::<Vec<u8>>();
    let id = control::next();
    let visitor = Visitor {
        id,
        link,
        facts,
        out,
    };
    let _ = tx.send(Event::Came(Box::new(visitor)));
    let write = async {
        while let Some(m) = messages.recv().await {
            if say(&mut send, &m).await.is_err() {
                break;
            }
        }
        // Somebody else looks now. This one still hears that.
        let _ = send.finish();
        let _ = send.stopped().await;
    };
    let read = async {
        while let Ok(m) = hear(&mut recv, LONGEST).await {
            match Ask::receive(&m) {
                Ok(ask) => drop(tx.send(Event::Said(id, Box::new(ask)))),
                Err(_) => break,
            }
        }
    };
    tokio::select! {
        () = write => {}
        () = read => {}
    }
    let _ = tx.send(Event::Left(id));
}

/// Remotes of the other computer, which are added to those here.
async fn remotes(
    mut send: SendStream,
    mut recv: RecvStream,
    tx: Sender<Event>,
) -> Result<(), LinkError> {
    let new: handover::Remotes = hear_as(&mut recv).await?;
    let (tell, told) = tokio::sync::oneshot::channel();
    let _ = tx.send(Event::Do(Box::new(move |app: &mut App| {
        let _ = tell.send(app.state.core().cloned());
    })));
    let r = match told.await {
        Ok(Some(core)) if core.client.version().await.is_ok() => {
            let r = core.remotes.take(new).await;
            core.streams.renew().await;
            r.map_err(|e| e.to_string())
        }
        _ => Err("rclone is not ready there. Open that Remotarium and set it up first".into()),
    };
    let _ = tx.send(Event::Do(Box::new(|app: &mut App| app.state.load_places())));
    say_as(&mut send, &r).await?;
    let _ = send.finish();
    let _ = send.stopped().await;
    Ok(())
}

/// Files that somebody dropped on the window.
async fn dropped(mut recv: RecvStream, tx: Sender<Event>, data: PathBuf) {
    // Asked at once, because the person may have gone somewhere else once they are all here.
    let (tell, told) = tokio::sync::oneshot::channel();
    let _ = tx.send(Event::Do(Box::new(move |app: &mut App| {
        let _ = tell.send(app.state.aim());
    })));
    let Ok(Some(aim)) = told.await else {
        let _ = recv.stop(0_u32.into());
        return;
    };
    let folder = Incoming::new(&data);
    let all = parcel::receive(&mut recv, &folder.0).await;
    let _ = tx.send(Event::Do(Box::new(move |app: &mut App| match all {
        Ok(paths) => app.state.land(aim, paths),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&folder.0);
            app.state.lost_files(&e);
        }
    })));
}

/// Which folders are in use, and until when others were.
static LANDING: Mutex<BTreeMap<PathBuf, Option<Instant>>> = Mutex::new(BTreeMap::new());
/// From the arrival of files until something is done with them.
const LANDED: Duration = Duration::from_secs(60);

fn landing() -> MutexGuard<'static, BTreeMap<PathBuf, Option<Instant>>> {
    LANDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A folder of its own for what comes now. It is kept at least as long as this.
pub struct Incoming(pub PathBuf);

impl Incoming {
    pub fn new(data: &Path) -> Self {
        // Also different from those before a restart, which may still be needed.
        let now = jiff::Timestamp::now().as_millisecond();
        let name = format!("{now}-{}", control::next());
        let folder = data.join(INCOMING).join(name);
        landing().insert(folder.clone(), None);
        Self(folder)
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        landing().insert(self.0.clone(), Some(Instant::now()));
    }
}

impl State {
    /// Whether this app has no window of its own.
    pub fn is_headless(&self) -> bool {
        self.headless
    }

    /// The computer with the window, if somebody looks.
    pub fn visitor(&self) -> Option<&Visitor> {
        self.far.as_ref()?.visitor.as_ref()
    }

    fn somebody_looks(&mut self, facts: &Facts) {
        self.hidden = false;
        self.use_mpv_there(&facts.mpv);
    }

    fn nobody_looks(&mut self) {
        self.hidden = true;
        // Its player went with the window.
        self.peek = None;
        self.palette = None;
        self.sweep();
    }

    /// Removes files that somebody sent and that are of no use any more. What failed or was
    /// stopped can be tried again, so its files stay as long as it is in the list.
    fn sweep(&self) {
        let Some(core) = self.core().filter(|_| self.dialog.is_none()) else {
            return;
        };
        let whole = self.data.join(INCOMING);
        let folders = std::fs::read_dir(&whole).into_iter().flatten().flatten();
        let (jobs, mut old) = (core.jobs.jobs(), vec![]);
        for folder in folders.map(|f| f.path()) {
            let uses = |s: &JobSpec| {
                s.from.is_local() && Path::new(&s.from.display()).starts_with(&folder)
            };
            let mine: Vec<_> = jobs.iter().filter(|j| uses(&j.spec)).collect();
            let landed = landing().get(&folder).copied();
            let is_new = landed.is_some_and(|t| t.is_none_or(|t| t.elapsed() < LANDED));
            let needed = match mine.is_empty() {
                true => is_new,
                false => mine.iter().any(|j| j.state != JobState::Succeeded),
            };
            if !needed && !self.waiting.iter().any(uses) {
                landing().remove(&folder);
                old.push(folder);
            }
        }
        self.tasks.run(async move {
            for folder in old {
                let _ = tokio::fs::remove_dir_all(folder).await;
            }
            // Only if nothing is left in it.
            let _ = tokio::fs::remove_dir(whole).await;
            |_: &mut State| {}
        });
    }

    /// Where files go that are dropped now. `None` if nothing takes them.
    fn aim(&mut self) -> Option<Aim> {
        if self.is_covered() {
            return None;
        }
        match self.screen {
            Screen::Downloads => Some(Aim::Torrent),
            Screen::Files => {
                let side = self.aimed.unwrap_or(self.active);
                match self.pane(side).tab().at.clone() {
                    Some(to) => Some(Aim::Folder(to)),
                    None => {
                        self.notify("Open a folder first, then drop the files on it.");
                        None
                    }
                }
            }
            _ => None,
        }
    }

    /// All files are here.
    fn land(&mut self, aim: Aim, paths: Vec<PathBuf>) {
        match aim {
            Aim::Folder(to) => self.bring(to, paths),
            Aim::Torrent => self.drop_torrent(paths),
        }
    }

    /// Opens a film or song in the player of the computer with the window.
    pub(crate) fn play_there(&mut self, at: Location, name: String, streams: Streams) {
        let far = self.far.as_ref();
        let visitor = far.and_then(|f| Some((f.visitor.as_ref()?.link.clone(), f.told.clone())));
        let Some((link, told)) = visitor else { return };
        self.notify(format!("Opening {name}…"));
        self.tasks.run(async move {
            let r = async {
                let address = streams.url(&at, &name).await.map_err(|e| e.to_string())?;
                told.note(&address);
                let ask = Here::Play { name, address };
                link.open(&ask, 0).await.map_err(|e| e.to_string())
            };
            let r = r.await;
            move |s: &mut State| {
                if let Err(e) = r {
                    s.show(Dialog::message("This can't be played", &e));
                }
            }
        });
    }

    fn lost_files(&mut self, e: &LinkError) {
        self.complain(format!("The files did not arrive: {e}"));
    }
}
