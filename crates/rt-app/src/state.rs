//! What the app knows, and what each action does to it. No drawing here.
use crate::{
    asking::Syncs,
    backend::{Core, Tasks},
    dashboard::Dashboard,
    desktop::{
        Desktop,
        notify::{Answer, Kind, Message, News},
        pick::{Place, Want},
    },
    dialogs::{Dialog, Handover, chooser::Chooser},
    folders::Folders,
    format,
    palette::Palette,
    pane::{Load, Pane, Side},
    peek::{Found, Peek},
    reconnect::Connection,
    remote::{
        client::Links,
        server::{Far, INCOMING},
        talk::Say,
    },
    screens::{messages::Note, remotes::Editor, tools::Tools},
    traffic::Traffic,
    transfers::Start,
    widget::Widget,
};
pub use rt_core::advice::{advice, sentence};
use rt_core::{
    cli::Rclone,
    commands::{RunId, RunState},
    daemon::DaemonState,
    downloads::{Download, DownloadId, Stage},
    export::{self, Format},
    handover::{self, HandoverError},
    installer::{self, Located},
    jobs::{Job, JobId, JobKind, JobSpec, JobState},
    location::Location,
    mounts::{MountFolder, MountId, MountState},
    options::{self, OptionError, Options},
    proxy::Proxy,
    rc::types::Provider,
    remotes::RemoteInfo,
    safety::{Action, Approved, Item},
    secrets::{Secrets, Session},
    shares::{ShareId, ShareState},
    store::Store,
    streams,
    tasks::Task,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
use tokio::{sync::watch, task::AbortHandle};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Screen {
    Dashboard,
    Files,
    Remotes,
    Transfers,
    Downloads,
    Mounts,
    Shares,
    Tasks,
    Tools,
    Settings,
}

/// How far startup has come.
pub enum Phase {
    Locating,
    /// rclone is missing or unusable; the text says why.
    NeedRclone(String),
    Installing {
        done: u64,
        total: Option<u64>,
        task: AbortHandle,
    },
    Running(Box<Core>),
}

#[derive(Default)]
pub struct Places {
    pub loaded: bool,
    pub remotes: Vec<RemoteInfo>,
    pub local: Vec<Location>,
    pub error: Option<String>,
}

pub struct State {
    pub tasks: Tasks,
    pub store: Arc<Store>,
    pub data: PathBuf,
    pub phase: Phase,
    pub screen: Screen,
    /// The sidebar shows names next to its pictures.
    pub wide: bool,
    pub panes: [Pane; 2],
    pub active: Side,
    /// The left pane's part of the room for both.
    pub split: f32,
    pub places: Places,
    pub folders: Folders,
    pub connection: Connection,
    pub dialog: Option<Dialog>,
    /// Goes up with every dialog, so late results never reach the wrong one.
    pub dialog_id: u64,
    pub editor: Option<Editor>,
    pub providers: Option<Arc<Vec<Provider>>>,
    pub notice: Option<(Note, Instant)>,
    /// Typed config password, on the unlock screen.
    pub password: String,
    /// Set while a password is being tried; changes once the answer is known.
    unlocking: Option<watch::Receiver<DaemonState>>,
    /// Everything is tidied up, so the window may really close.
    /// The same as `leaving`, for the thread that other starts of the app talk to.
    pub gone: Arc<AtomicBool>,
    pub quitting: bool,
    pub leaving: bool,
    /// Quit as soon as no transfer or upload is left.
    pub quit_when_done: bool,
    /// Asking rclone whether uploads are left.
    pub looking: bool,
    pub hidden: bool,
    /// Started with the computer, so nobody has seen the window yet.
    pub started_hidden: bool,
    /// The person is looking at this window.
    pub in_front: bool,
    pub traffic: Traffic,
    pub widget: Widget,
    pub dashboard: Dashboard,
    /// Short messages of this session, newest first, and when they came.
    pub recent: VecDeque<Note>,
    /// Some of them came since the list was last open.
    pub unread: bool,
    pub desktop: Desktop,
    pub(crate) syncs: Syncs,
    /// The time that pictures of the app show.
    pub pretend_now: Option<jiff::ZonedDateTime>,
    pub secrets: Arc<dyn Secrets>,
    pub portable: bool,
    /// Without a window of its own.
    pub headless: bool,
    /// Set for a service, whose mounts are for others.
    pub mounts_for_all: Option<PathBuf>,
    /// Set with `headless`, once others can connect.
    pub far: Option<Far>,
    /// Other computers whose interface is shown here.
    pub links: Links,
    /// Asks for a file or folder of this computer, above everything else.
    pub chooser: Option<Chooser>,
    /// The pane under the pointer.
    pub aimed: Option<Side>,
    /// Off in tests, which must not use the internet.
    pub check_for_updates: bool,
    /// Where new versions of this app appear: a service, and `owner/name` on it.
    pub releases: Option<String>,
    /// A newer version of this app, and its page.
    pub newer_app: Option<(String, String)>,
    /// A released rclone that is newer than ours.
    pub newer_rclone: Option<String>,
    /// Tick on the unlock screen.
    pub remember_password: bool,
    /// The rclone settings are protected with a password.
    pub encrypted: bool,
    /// What is wrong with the options that were just typed in Settings.
    pub options_error: Option<String>,
    /// For the next start of rclone, after the password was changed.
    pub next_password: Option<String>,
    /// aria2 is being installed: bytes so far, and of how many.
    pub aria2_progress: Option<(u64, Option<u64>)>,
    /// The file that is looked at, above the list.
    pub peek: Option<Peek>,
    /// This program, which also reads pictures and PDFs for the preview.
    pub decoder: PathBuf,
    /// The room for its picture, in pixels.
    pub peek_room: [usize; 2],
    pub mpv: Found,
    /// mpv is being fetched: bytes so far, and of how many.
    pub mpv_progress: Option<(u64, Option<u64>)>,
    /// Films in tests make no sound.
    pub silent: bool,
    /// For pictures of the app.
    pub pretend_downloads: Option<Vec<Download>>,
    pub tools: Tools,
    /// The search over everything, while it is open.
    pub palette: Option<Palette>,
    /// Commands that ended and were taken note of.
    seen_runs: HashSet<RunId>,
    /// Being edited in Settings.
    pub proxy: Proxy,
    /// Deletes, renames and remote setups under way. Quitting would leave them half done.
    pub changing: usize,
    /// Dropped files from further folders, asked about one after another.
    pub(crate) waiting: VecDeque<JobSpec>,
    /// A retry whose remaining files are still being looked up.
    pub retrying: Option<JobId>,
    /// Tasks saved to run again.
    pub saved: Vec<Task>,
    /// Job whose failures are shown in full.
    pub expanded_job: Option<JobId>,
    seen_jobs: HashMap<JobId, JobState>,
    seen_mounts: HashMap<MountId, MountState>,
    seen_shares: HashMap<ShareId, ShareState>,
    seen_downloads: HashMap<DownloadId, Stage>,
    next_tab: u64,
    was_ready: bool,
    /// Goes up whenever rclone is looked for anew, perhaps with other settings.
    pub(crate) engine: u64,
}

const RCLONE_KEY: &str = "rclone_path";
const CONFIG_KEY: &str = "config_path";
const PROXY_KEY: &str = "proxy";
const REMEMBER_KEY: &str = "remember_password";
pub const OPTIONS_KEY: &str = "rclone_options";
const CHECKED_KEY: &str = "updates_checked";
pub const UPDATES_KEY: &str = "check_updates";
/// Whether to tell about scheduled tasks that failed.
pub const SCHEDULE_KEY: &str = "tell_schedules";
pub const NOTIFY_KEY: &str = "notifications";
pub const HIDDEN_KEY: &str = "show_hidden";
const PLAYER_KEY: &str = "player";

/// A name in the password store. Each config file has its own password.
fn config_secret(config: Option<&Path>) -> String {
    let config = config.map_or("rclone.conf".into(), Path::to_string_lossy);
    format!("Password of {config}")
}
const PROXY_SECRET: &str = "Proxy login";
const SIDEBAR_KEY: &str = "sidebar";

impl State {
    pub fn new(tasks: Tasks, store: Arc<Store>, data: PathBuf) -> Self {
        let wide = matches!(store.setting(SIDEBAR_KEY), Ok(Some(_)));
        let dashboard = Dashboard::saved(&store);
        let widget = Widget::new(&store);
        Self {
            tasks,
            store,
            data,
            phase: Phase::Locating,
            screen: Screen::Files,
            wide,
            panes: [Pane::new(0), Pane::new(1)],
            active: Side::Left,
            split: 0.5,
            places: Places::default(),
            folders: Folders::default(),
            connection: Connection::default(),
            dialog: None,
            dialog_id: 0,
            editor: None,
            providers: None,
            notice: None,
            password: String::new(),
            unlocking: None,
            gone: Arc::default(),
            quitting: false,
            leaving: false,
            quit_when_done: false,
            looking: false,
            hidden: false,
            started_hidden: false,
            in_front: true,
            traffic: Traffic::default(),
            widget,
            dashboard,
            recent: VecDeque::new(),
            unread: false,
            desktop: Desktop::default(),
            syncs: Syncs::default(),
            pretend_now: None,
            secrets: Arc::new(Session::default()),
            portable: false,
            headless: false,
            mounts_for_all: None,
            far: None,
            links: Links::default(),
            chooser: None,
            aimed: None,
            check_for_updates: false,
            releases: None,
            newer_app: None,
            encrypted: false,
            next_password: None,
            aria2_progress: None,
            peek: None,
            decoder: std::env::current_exe().unwrap_or_default(),
            peek_room: [1280, 720],
            mpv: Found::default(),
            mpv_progress: None,
            silent: false,
            pretend_downloads: None,
            options_error: None,
            tools: Tools::default(),
            palette: None,
            seen_runs: HashSet::new(),
            newer_rclone: None,
            remember_password: false,
            proxy: Proxy::default(),
            changing: 0,
            waiting: VecDeque::new(),
            retrying: None,
            saved: vec![],
            expanded_job: None,
            seen_jobs: HashMap::new(),
            seen_mounts: HashMap::new(),
            seen_shares: HashMap::new(),
            seen_downloads: HashMap::new(),
            next_tab: 2,
            was_ready: false,
            engine: 0,
        }
    }

    pub fn widen(&mut self, wide: bool) {
        self.wide = wide;
        if let Err(e) = self.store.set_setting(SIDEBAR_KEY, wide.then_some("wide")) {
            self.complain(e.to_string());
        }
    }

    pub fn core(&self) -> Option<&Core> {
        match &self.phase {
            Phase::Running(core) => Some(core),
            _ => None,
        }
    }
    pub fn daemon_state(&self) -> Option<DaemonState> {
        self.core().map(|c| c.daemon_state.borrow().clone())
    }
    pub fn pane(&self, side: Side) -> &Pane {
        &self.panes[side as usize]
    }
    pub fn pane_mut(&mut self, side: Side) -> &mut Pane {
        &mut self.panes[side as usize]
    }

    /// A number not used before in this session.
    pub fn next_id(&mut self) -> u64 {
        self.next_tab += 1;
        self.next_tab
    }

    // Startup

    pub fn rclone_setting(&self) -> Option<PathBuf> {
        self.saved_path(RCLONE_KEY)
    }
    fn saved_path(&self, key: &str) -> Option<PathBuf> {
        let saved = self.store.setting(key).ok().flatten()?;
        // Joining a full path gives just that path.
        Some(self.data.join(saved))
    }
    /// Inside our own folder only the way from there counts, because a portable copy may
    /// find itself on another drive.
    fn save_path(&mut self, key: &str, path: Option<&Path>) {
        let path = path.map(|p| p.strip_prefix(&self.data).unwrap_or(p));
        let text = path.map(Path::to_string_lossy);
        if let Err(e) = self.store.set_setting(key, text.as_deref()) {
            self.complain(e.to_string());
        }
    }

    pub fn use_rclone(&mut self, path: Option<PathBuf>) {
        self.save_path(RCLONE_KEY, path.as_deref());
        self.locate();
    }

    pub fn locate(&mut self) {
        let downloads = self.core().map(|c| c.downloads.clone());
        // Its file came through the rclone that ends now.
        self.peek = None;
        self.phase = Phase::Locating;
        self.was_ready = false;
        self.engine += 1;
        let (setting, mut managed) = (self.rclone_setting(), vec![self.data.join("rclone")]);
        // The app with a window may have fetched one for the same person.
        if self.headless && self.data != rt_core::paths::service() {
            managed.extend(rt_core::paths::app().map(|d| d.join("rclone")));
        }
        self.tasks.run(async move {
            // Two of them would write to the same files.
            if let Some(d) = downloads {
                d.close().await;
            }
            let found = installer::locate(setting, &managed).await;
            move |s: &mut Self| s.located(found)
        });
    }

    fn located(&mut self, found: Located) {
        let (major, minor) = installer::MINIMUM;
        self.phase = Phase::NeedRclone(match found {
            Located::Found(b) => return self.start(b.path),
            Located::TooOld(b) => format!(
                "Remotarium found rclone {}, but needs {major}.{minor} or newer.",
                b.version.trim_start_matches('v')
            ),
            Located::Broken(p) => format!("{} did not run as rclone.", p.display()),
            Located::Missing => format!(
                "Remotarium uses rclone to reach your storage, and could not find it on {}.",
                self.computer().as_deref().unwrap_or("this computer")
            ),
        });
    }

    pub fn install(&mut self) {
        let (managed, tasks) = (self.data.join("rclone"), self.tasks.clone());
        let proxy = self.proxy.clone();
        let task = self.tasks.run(async move {
            let last = std::sync::Mutex::new(Instant::now());
            let progress = |done, total| {
                let mut last = last.lock().expect("no panic while held");
                if last.elapsed() > Duration::from_millis(50) {
                    *last = Instant::now();
                    tasks.send(move |s| {
                        if let Phase::Installing {
                            done: d, total: t, ..
                        } = &mut s.phase
                        {
                            (*d, *t) = (done, total);
                        }
                    });
                }
            };
            let r = installer::install(installer::DOWNLOADS, &managed, &proxy, progress).await;
            move |s: &mut Self| match r {
                Ok(b) => s.use_rclone(Some(b.path)),
                Err(e) => s.phase = Phase::NeedRclone(sentence(&e.to_string())),
            }
        });
        self.phase = Phase::Installing {
            done: 0,
            total: None,
            task,
        };
    }

    /// The name of this computer, if it is shown on another one.
    pub fn computer(&self) -> Option<String> {
        Some(self.far.as_ref()?.host.name().to_owned())
    }

    /// Everything is in our own folder: on a stick, or on a server where the service has no
    /// folder of its own.
    fn keeps_together(&self) -> bool {
        self.portable || self.headless
    }

    /// The chosen config file. `None` leaves it to rclone.
    pub fn config_file(&self) -> Option<PathBuf> {
        let chosen = self.saved_path(CONFIG_KEY);
        let given = || std::env::var_os("RCLONE_CONFIG").map(PathBuf::from);
        let own = || self.keeps_together().then(|| self.data.join("rclone.conf"));
        chosen.or_else(given).or_else(own)
    }
    pub fn has_own_config(&self) -> bool {
        self.store.setting(CONFIG_KEY).ok().flatten().is_some()
    }
    pub fn use_config(&mut self, path: Option<PathBuf>) {
        self.save_path(CONFIG_KEY, path.as_deref());
        // Another config has other remotes.
        self.places = Places::default();
        self.dashboard.spaces.clear();
        self.dashboard.silent.clear();
        self.panes = [Pane::new(self.next_id()), Pane::new(self.next_id())];
        self.locate();
    }

    /// Reads what is kept in the password store, then starts rclone.
    pub fn start(&mut self, binary: PathBuf) {
        let config = self.config_file();
        let saved = self.store.setting(PROXY_KEY).ok().flatten();
        let mut proxy: Proxy = saved
            .and_then(|p| serde_json::from_str(&p).ok())
            .unwrap_or_default();
        let remember = self.flag(REMEMBER_KEY, false);
        let mut env = vec![];
        if self.keeps_together() {
            let cache = self.data.join("cache").to_string_lossy().into_owned();
            env.push(("RCLONE_CACHE_DIR".to_owned(), cache));
        }
        let given = self.options().and_then(|o| options::everywhere(&o));
        match given {
            Ok(given) => env.extend(given),
            Err(e) => self.complain(sentence(&e.to_string())),
        }
        let next = self.next_password.take();
        let secrets = self.secrets.clone();
        let memory = self.data.join("two-way");
        self.tasks.run(async move {
            // The store may ask the person first.
            let read = tokio::task::spawn_blocking(move || {
                let password = remember.then(|| secrets.get(&config_secret(config.as_deref())));
                let login = (!proxy.address.is_empty()).then(|| secrets.get(PROXY_SECRET));
                let known = |r: Option<Result<_, _>>| r.and_then(Result::ok).flatten();
                proxy.set_login(known(login).as_deref());
                (proxy, known(password), config)
            });
            let (proxy, password, config) = read.await.unwrap_or_default();
            move |s: &mut Self| {
                env.extend(proxy.env());
                s.proxy = proxy;
                let rclone = Rclone {
                    binary,
                    memory,
                    config,
                    config_password: Default::default(),
                    env,
                };
                rclone.config_password.set(next.or(password));
                match Core::start(
                    &s.tasks,
                    rclone,
                    s.store.clone(),
                    s.secrets.clone(),
                    &s.data,
                    s.mount_folder(),
                ) {
                    Ok(core) => s.run(core),
                    Err(e) => s.phase = Phase::NeedRclone(sentence(&e.to_string())),
                }
            }
        });
    }

    fn mount_folder(&self) -> MountFolder {
        match self.mounts_for_all.clone() {
            Some(path) => MountFolder {
                path,
                for_all: true,
            },
            None => MountFolder::own(self.data.join("mounts")),
        }
    }

    /// Options for everything that rclone does.
    pub fn options(&self) -> Result<Options, OptionError> {
        let text = self.store.setting(OPTIONS_KEY).ok().flatten();
        Options::parse(&text.unwrap_or_default())
    }

    /// Saves them if rclone understands them, and starts it again. The answer goes to the
    /// settings screen.
    pub fn use_options(&mut self, text: String) {
        let Some(rclone) = self.core().map(|c| c.rclone.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let check = async {
                let all = Options::parse(&text)?;
                options::everywhere(&all)?;
                options::accepted(&rclone, &all).await
            };
            let r = check.await;
            move |s: &mut Self| {
                s.options_error = r.err().map(|e| sentence(&e.to_string()));
                if s.options_error.is_some() {
                    return;
                }
                let text = Some(text.trim()).filter(|t| !t.is_empty());
                match s.store.set_setting(OPTIONS_KEY, text) {
                    Err(e) => s.complain(e.to_string()),
                    // Something may have started in the meantime.
                    Ok(()) if s.engine_in_use() => {
                        s.notify("Saved. It counts from the next time rclone starts.");
                    }
                    Ok(()) => s.locate(),
                }
            }
        });
    }

    /// Protects the rclone settings with a new password, or removes the protection.
    pub fn encrypt(&mut self) {
        let id = self.dialog_id;
        let Some(core) = self.core().cloned() else {
            return;
        };
        let Some(Dialog::Encrypt(d)) = &mut self.dialog else {
            return;
        };
        if d.busy {
            return;
        }
        (d.busy, d.error) = (true, None);
        let new = (!d.remove).then(|| d.new.clone());
        self.tasks.clone().run_change(self, async move {
            let r = core.remotes.encrypt(new.as_deref()).await;
            move |s: &mut Self| {
                if let Err(e) = r {
                    let e = sentence(&e.to_string());
                    match s.dialog_for(id) {
                        Some(Dialog::Encrypt(d)) => (d.busy, d.error) = (false, Some(e)),
                        _ => s.complain(e),
                    }
                    return;
                }
                core.rclone.config_password.set(new.clone());
                if s.remembers_password() {
                    s.keep_password(new.is_some());
                }
                if s.dialog_for(id).is_some() {
                    s.close_dialog();
                }
                s.notify(match new {
                    Some(_) => "Your rclone settings are protected with the new password.",
                    None => "Your rclone settings no longer have a password.",
                });
                // The running rclone would still save with the old password.
                s.next_password = new;
                s.locate();
            }
        });
    }

    /// Saves the proxy and starts rclone again with it.
    pub fn use_proxy(&mut self, proxy: Proxy) {
        let secrets = self.secrets.clone();
        self.tasks.run(async move {
            let login = proxy.login().filter(|_| !proxy.address.is_empty());
            let keep = move || secrets.set(PROXY_SECRET, login.as_deref());
            let kept = tokio::task::spawn_blocking(keep).await;
            let kept = kept.unwrap_or_else(|e| Err(e.to_string()));
            move |s: &mut Self| {
                let text = serde_json::to_string(&proxy).unwrap_or_default();
                let saved = s.store.set_setting(PROXY_KEY, Some(&text));
                match (kept, saved) {
                    (Err(e), _) => {
                        s.show(Dialog::message("The proxy login could not be saved", &e));
                    }
                    (_, Err(e)) => s.complain(e.to_string()),
                    _ => s.locate(),
                }
            }
        });
    }

    pub fn remembers_password(&self) -> bool {
        self.flag(REMEMBER_KEY, false)
    }
    /// Keeps the password that just worked, or forgets it.
    pub fn keep_password(&mut self, keep: bool) {
        let Some(rclone) = self.core().map(|c| c.rclone.clone()) else {
            return;
        };
        let secrets = self.secrets.clone();
        self.tasks.run(async move {
            let set = move || {
                let password = rclone.config_password.get().filter(|_| keep);
                secrets.set(
                    &config_secret(rclone.config.as_deref()),
                    password.as_deref(),
                )
            };
            let r = tokio::task::spawn_blocking(set).await;
            let r = r.unwrap_or_else(|e| Err(e.to_string()));
            move |s: &mut Self| match r {
                Ok(()) => s.set_flag(REMEMBER_KEY, keep),
                Err(e) => {
                    s.show(Dialog::message("The password could not be saved", &e));
                }
            }
        });
    }

    /// Whether another rclone can take over now without cutting something off.
    pub fn engine_in_use(&self) -> bool {
        let mounts = self.core().map(|c| c.mounts.list()).unwrap_or_default();
        let mounted = mounts.iter().any(|m| m.state.is_on());
        self.is_busy() || mounted || self.shared() > 0
    }

    /// How many shares others can use now.
    pub fn shared(&self) -> usize {
        let all = self.core().map(|c| c.shares.list()).unwrap_or_default();
        all.iter().filter(|s| s.state.is_on()).count()
    }

    /// Asks once a day for a newer rclone.
    fn look_for_updates(&mut self, running: String) {
        let now = jiff::Timestamp::now().as_second();
        let last = self.store.setting(CHECKED_KEY).ok().flatten();
        let last = last.and_then(|t| t.parse().ok()).unwrap_or(0_i64);
        let recent = (0..86_400).contains(&(now - last));
        if !self.check_for_updates || !self.flag(UPDATES_KEY, true) || recent {
            return;
        }
        let proxy = self.proxy.clone();
        let releases = self.releases.clone();
        self.tasks.run(async move {
            let app = async {
                let new = installer::app_release(&releases?, &proxy).await;
                let own = concat!("v", env!("CARGO_PKG_VERSION"));
                new.ok().filter(|(v, _)| installer::is_newer(v, own))
            };
            let rclone = installer::latest(installer::DOWNLOADS, &proxy);
            let (r, app) = tokio::join!(rclone, app);
            move |s: &mut Self| {
                s.newer_app = app.or(s.newer_app.take());
                // Without a connection it asks again at the next start.
                let Ok(new) = r else { return };
                let _ = s.store.set_setting(CHECKED_KEY, Some(&now.to_string()));
                s.newer_rclone = installer::is_newer(&new, &running).then_some(new);
            }
        });
    }

    pub fn run(&mut self, core: Core) {
        let jobs = core.jobs.jobs();
        // What was cut off is news.
        let known = jobs.iter().filter(|j| !core.jobs.cut_off().contains(&j.id));
        self.seen_jobs = known.map(|j| (j.id, j.state)).collect();
        self.was_ready = false;
        self.connection = Connection::default();
        core.downloads.set_proxy(self.proxy.clone());
        self.seen_downloads.clear();
        self.phase = Phase::Running(Box::new(core));
        self.seen_runs.clear();
        self.tools.renew();
        self.load_tasks();
        self.show_hidden(self.flag(HIDDEN_KEY, false));
    }

    /// Shows or hides names that start with a dot, everywhere.
    pub fn show_hidden(&mut self, on: bool) {
        for t in self.panes.iter_mut().flat_map(|p| &mut p.tabs) {
            t.show_hidden = on;
            t.arrange();
        }
    }

    pub fn unlock(&mut self) {
        let password = std::mem::take(&mut self.password);
        if let Some(daemon) = self.core().and_then(|c| c.daemon.clone()) {
            let mut answer = daemon.state();
            answer.mark_unchanged();
            self.unlocking = Some(answer);
            daemon.unlock(password);
        }
    }

    pub fn is_unlocking(&self) -> bool {
        let waiting = |a: &watch::Receiver<_>| !a.has_changed().unwrap_or(true);
        self.unlocking.as_ref().is_some_and(waiting)
    }

    /// Not known to have ended when this frame began.
    pub(crate) fn is_open(&self, id: JobId) -> bool {
        self.seen_jobs.get(&id).is_some_and(|s| !s.is_finished())
    }

    /// Reacts to changes in the engine. Called once per frame, before drawing.
    pub fn tick(&mut self) {
        if self.dialog.is_none()
            && let Some(spec) = self.waiting.pop_front()
        {
            let ask = Start {
                ask: true,
                ..Default::default()
            };
            self.check(spec, ask);
        }
        self.quit_if_done();
        self.tick_links();
        self.traffic.note(self.speeds(), Instant::now());
        self.follow_network();
        self.update_folders();
        let stuck = match &self.phase {
            Phase::NeedRclone(_) => true,
            Phase::Running(c) => matches!(
                *c.daemon_state.borrow(),
                DaemonState::NeedsConfigPassword { .. }
            ),
            _ => false,
        };
        if stuck && std::mem::take(&mut self.started_hidden) {
            self.show_window();
        }
        self.look_at_commands();
        let Some(core) = self.core() else { return };
        let (mounts, shares) = (core.mounts.list(), core.shares.list());
        let state = core.daemon_state.borrow().clone();
        let ready = matches!(state, DaemonState::Ready { .. });
        let (jobs, downloads) = (core.jobs.jobs(), core.downloads.clone());
        let (mut refresh, mut ended) = (vec![], vec![]);
        for job in &jobs {
            let before = self.seen_jobs.insert(job.id, job.state);
            if before != Some(job.state) && job.state.is_finished() {
                refresh.extend([job.spec.to.clone(), job.spec.from.clone()]);
                // Of a schedule, only what went wrong for good is news.
                let known = job.again || job.state == JobState::Succeeded;
                // A download tells by itself how it went.
                let own = downloads.owns(&job.spec.from);
                if !own && !(job.spec.scheduled && known) {
                    ended.push(job);
                }
            }
        }
        self.look_at_syncs(&jobs);
        self.tell_about(&ended);
        self.look_at_downloads();
        let missed = ended
            .iter()
            .find(|j| j.spec.scheduled && j.state != JobState::Succeeded);
        let missed = missed.filter(|j| j.state != JobState::Cancelled);
        let missed = missed.map(|j| format!("Not finished: {}", job_title(&j.spec)));
        if !refresh.is_empty() {
            self.dashboard.days = None;
            self.load_tasks();
        }
        // Whoever has the window open sees it there.
        if let Some(text) = missed {
            self.complain(text);
        }
        for m in mounts {
            let before = self.seen_mounts.insert(m.spec.id, m.state.clone());
            if let MountState::Failed(why) = &m.state
                && before.as_ref() != Some(&m.state)
            {
                let title = format!("{} is not mounted", m.spec.from.name());
                self.tell(Kind::Problem, &title, &sentence(why), Screen::Mounts);
            }
        }
        for m in shares {
            let before = self.seen_shares.insert(m.spec.id, m.state.clone());
            if let ShareState::Failed(why) = &m.state
                && before.as_ref() != Some(&m.state)
            {
                let title = format!("{} is not shared", m.spec.from.name());
                self.tell(Kind::Problem, &title, &sentence(why), Screen::Shares);
            }
        }
        for place in refresh {
            self.refresh_place(&place);
        }
        if ready && !self.was_ready {
            self.was_ready = true;
            self.password.clear();
            if self.unlocking.take().is_some() && self.remember_password {
                self.keep_password(true);
            }
            if let DaemonState::Ready { version } = state {
                self.look_for_updates(version);
            }
            self.look_at_encryption();
            if self.places.loaded {
                for side in [Side::Left, Side::Right] {
                    self.refresh(side);
                }
            }
            self.load_places();
        }
        self.was_ready = ready;
    }

    /// Tells about downloads that ended or need something.
    fn look_at_downloads(&mut self) {
        let all = self.core().map(|c| c.downloads.list()).unwrap_or_default();
        for d in all {
            let before = self.seen_downloads.insert(d.id, d.stage);
            if before.is_none_or(|b| b == d.stage) {
                continue;
            }
            let why = sentence(d.error.as_deref().unwrap_or_default());
            match d.stage {
                Stage::Done => {
                    self.tell(Kind::Done, "Downloaded", &d.name, Screen::Downloads);
                    self.refresh_place(&d.to);
                    self.dashboard.days = None;
                }
                Stage::Failed => {
                    let text = format!("{}\n{why}", d.name);
                    self.tell(Kind::Problem, "Not downloaded", &text, Screen::Downloads);
                }
                Stage::Needs(_) => {
                    let text = format!("{}\n{why}", d.name);
                    let title = "A download needs you";
                    self.tell(Kind::Asks, title, &text, Screen::Downloads);
                }
                _ => {}
            }
        }
    }

    /// Shows what a command changed.
    fn look_at_commands(&mut self) {
        let all = self.core().map(|c| c.commands.list()).unwrap_or_default();
        let mut ended = all.iter().filter(|r| r.state != RunState::Running);
        let ended: Vec<_> = ended
            .by_ref()
            .filter(|r| !self.seen_runs.contains(&r.id))
            .collect();
        for run in ended {
            self.seen_runs.insert(run.id);
            let title = format!("rclone {}", run.call.path);
            match &run.state {
                RunState::Failed(why) => {
                    let title = format!("{title} did not finish");
                    self.tell(Kind::Problem, &title, &sentence(why), Screen::Tools);
                }
                RunState::Done => {
                    let title = format!("{title} finished");
                    self.tell(Kind::Done, &title, "", Screen::Tools);
                }
                _ => {}
            }
            if run.call.only_reads() {
                continue;
            }
            // It may have changed anything, also when it stopped half way.
            for side in [Side::Left, Side::Right] {
                self.refresh(side);
            }
            if run.call.path.starts_with("config ") {
                self.load_places();
            }
        }
    }

    /// Reports finished transfers to someone who is not looking.
    fn tell_about(&self, ended: &[&Job]) {
        let failed = ended.iter().filter(|j| j.state != JobState::Succeeded);
        let (title, body) = match ended {
            [] => return,
            [j] if j.state == JobState::Cancelled => return,
            [j] => {
                let done = j.state == JobState::Succeeded;
                let title = if done { "Finished" } else { "Not finished" };
                let why = j.error.as_deref().filter(|_| !done).unwrap_or_default();
                let body = format!("{}\n{}", job_title(&j.spec), sentence(why));
                (title.to_owned(), body)
            }
            all => {
                let title = format!("{} finished", format::count(all.len(), "transfer"));
                let body = match failed.clone().count() {
                    0 => String::new(),
                    n => format!("{n} of them with problems"),
                };
                (title, body)
            }
        };
        let mut key = NOTIFY_KEY;
        // Nobody would look for a backup that stopped working.
        if ended.iter().any(|j| j.spec.scheduled) && !self.flag(key, true) {
            key = SCHEDULE_KEY;
        }
        let kind = match failed.count() {
            0 => Kind::Done,
            _ => Kind::Problem,
        };
        self.tell_if(key, kind, &title, body.trim(), Screen::Transfers);
    }

    fn tell(&self, kind: Kind, title: &str, body: &str, screen: Screen) {
        self.tell_if(NOTIFY_KEY, kind, title, body, screen);
    }

    /// A click on it leads to `screen`.
    fn tell_if(&self, key: &str, kind: Kind, title: &str, body: &str, screen: Screen) {
        let wanted = || self.flag(key, true);
        if (self.hidden || !self.in_front) && wanted() {
            self.announce(News::Show(Message {
                kind,
                title: title.into(),
                body: body.into(),
                buttons: vec![],
                open: Answer::Show(screen),
                about: None,
            }));
        }
    }

    /// Hands it to the system of the computer that the person sits at. Without anybody there it
    /// only waits behind the bell.
    pub fn announce(&self, news: News) {
        if let Some(notify) = &self.desktop.notify {
            notify(news);
        } else if let Some(v) = self.visitor() {
            v.say(&Say::News(news));
        }
    }

    /// A saved yes or no.
    pub fn flag(&self, key: &str, default: bool) -> bool {
        let saved = self.store.setting(key).ok().flatten();
        saved.map_or(default, |v| v == "yes")
    }
    pub fn set_flag(&mut self, key: &str, on: bool) {
        let value = if on { "yes" } else { "no" };
        if let Err(e) = self.store.set_setting(key, Some(value)) {
            self.complain(e.to_string());
        }
    }

    /// What goes on, in one line.
    pub fn summary(&self) -> String {
        let mut parts = vec![];
        match self.active_jobs() {
            0 => {}
            n => parts.push(format::count(n, "transfer")),
        }
        match self.active_downloads() {
            0 => {}
            n => parts.push(format::count(n, "download")),
        }
        match self.commands() {
            0 => {}
            n => parts.push(format::count(n, "command")),
        }
        let mounts = self.core().map(|c| c.mounts.list()).unwrap_or_default();
        match mounts.iter().filter(|m| m.state.is_on()).count() {
            0 => {}
            n => parts.push(format!("{} mounted", format::count(n, "drive"))),
        }
        match self.shared() {
            0 => {}
            n => parts.push(format!("{} shared", format::count(n, "folder"))),
        }
        if parts.is_empty() {
            return "Remotarium".into();
        }
        format!("Remotarium: {}", parts.join(", "))
    }

    pub fn toggle_queue(&mut self) {
        if let Some(jobs) = self.core().map(|c| c.jobs.clone()) {
            jobs.set_paused(!jobs.is_paused());
        }
    }

    // Browsing

    pub fn load_places(&mut self) {
        let Some(core) = self.core().cloned() else {
            return;
        };
        let engine = self.engine;
        self.tasks.run(async move {
            let (remotes, disks) = tokio::join!(core.remotes.list(), core.client.disks());
            // Older rclone versions cannot list drives.
            let mut local: Vec<_> = disks.unwrap_or_default().iter().map(|d| local(d)).collect();
            if local.is_empty() {
                let home = std::env::home_dir().unwrap_or_default();
                let root = home.ancestors().last().unwrap_or(&home).to_path_buf();
                local = vec![Location::local(&home), Location::local(&root)];
            }
            move |s: &mut Self| {
                if s.engine != engine {
                    return;
                }
                let first = !s.places.loaded;
                s.places.loaded = true;
                s.places.local = local;
                s.places.error = None;
                match remotes {
                    Ok(r) => {
                        s.places.remotes = r;
                        s.forget_space();
                    }
                    Err(e) => s.places.error = Some(e.to_string()),
                }
                if first {
                    s.restore_panes();
                }
            }
        });
    }

    /// Opens what was open last time, or the first remote beside this computer.
    fn restore_panes(&mut self) {
        let remote = self.places.remotes.first();
        let first = [
            remote.map(|r| Location::remote(&r.name)),
            self.places.local.first().cloned(),
        ];
        for (side, first) in [Side::Left, Side::Right].into_iter().zip(first) {
            if self.pane(side).tab().at.is_some() {
                continue;
            }
            let saved = self.store.setting(pane_key(side)).ok().flatten();
            let saved = saved.and_then(|s| serde_json::from_str::<Location>(&s).ok());
            let known = |l: &Location| {
                l.is_local() || self.places.remotes.iter().any(|r| r.name == l.root_name())
            };
            let at = saved.filter(known).or(first);
            self.open(side, at);
            self.pane_mut(side).tab_mut().forget_history();
        }
    }

    pub fn open(&mut self, side: Side, at: Option<Location>) {
        let load = self.pane_mut(side).tab_mut().open(at);
        self.load(load);
        self.remember(side);
    }
    pub fn go_up(&mut self, side: Side) {
        let load = self.pane_mut(side).tab_mut().go_up();
        self.load(load);
        self.remember(side);
    }
    pub fn go_back(&mut self, side: Side) {
        let load = self.pane_mut(side).tab_mut().go_back();
        self.load(load);
        self.remember(side);
    }
    pub fn refresh(&mut self, side: Side) {
        let load = self.pane_mut(side).tab_mut().refresh();
        self.load(load);
    }
    pub fn new_tab(&mut self, side: Side) {
        let mut tab = crate::pane::Tab::new(self.next_id());
        tab.show_hidden = self.pane(side).tab().show_hidden;
        let load = tab.open(self.pane(side).tab().at.clone());
        let pane = self.pane_mut(side);
        pane.tabs.push(tab);
        pane.active = pane.tabs.len() - 1;
        self.load(load);
    }

    fn remember(&self, side: Side) {
        let Some(at) = self.pane(side).tab().at.clone() else {
            return;
        };
        let store = self.store.clone();
        self.tasks.run(async move {
            let text = serde_json::to_string(&at).unwrap_or_default();
            let _ = store.set_setting(pane_key(side), Some(&text));
            |_: &mut Self| {}
        });
    }

    pub(crate) fn load(&self, load: Option<Load>) {
        let (Some(load), Some(core)) = (load, self.core().cloned()) else {
            return;
        };
        if let Some(away) = self.guest_is_away(&load.at) {
            // rclone would try for half a minute.
            self.tasks.run(async move {
                move |s: &mut Self| {
                    if let Some(tab) = s.tab(load.tab) {
                        tab.loaded(load.request, Err(away));
                    }
                }
            });
            return;
        }
        if load.new_fs {
            let (files, load) = (core.files.clone(), load.clone());
            self.tasks.run(async move {
                let (about, features) =
                    tokio::join!(files.about(&load.at), files.features(&load.at));
                move |s: &mut Self| {
                    if let Some(tab) = s.tab(load.tab)
                        && tab.at.as_ref().is_some_and(|a| a.fs == load.at.fs)
                    {
                        tab.about = about.ok();
                        tab.features = features.unwrap_or_default();
                    }
                }
            });
        }
        self.tasks.run(async move {
            let r = core.network.list(&load.at).await;
            move |s: &mut Self| s.listed(&load, r)
        });
    }

    pub(crate) fn tab(&mut self, id: u64) -> Option<&mut crate::pane::Tab> {
        let mut tabs = self.panes.iter_mut().flat_map(|p| &mut p.tabs);
        tabs.find(|t| t.id == id)
    }

    /// Reads again every tab that shows `place`.
    pub fn refresh_place(&mut self, place: &Location) {
        let tabs = self.panes.iter_mut().flat_map(|p| &mut p.tabs);
        let loads: Vec<_> = tabs
            .filter(|t| {
                t.at.as_ref()
                    .is_some_and(|a| place.contains(a) && a.contains(place))
            })
            .map(|t| t.refresh())
            .collect();
        for load in loads {
            self.load(load);
        }
    }

    // Actions

    pub fn show(&mut self, dialog: Dialog) -> u64 {
        self.close_dialog();
        self.dialog = Some(dialog);
        self.dialog_id += 1;
        self.dialog_id
    }
    pub fn close_dialog(&mut self) {
        if let Some(d) = self.dialog.take() {
            d.abandon();
        }
    }
    /// The dialog a background result belongs to, if it is still open.
    pub fn dialog_for(&mut self, id: u64) -> Option<&mut Dialog> {
        self.dialog.as_mut().filter(|_| self.dialog_id == id)
    }

    pub fn selected(&self, side: Side) -> Option<(Location, Vec<Item>)> {
        let tab = self.pane(side).tab();
        let items = tab.selection();
        (!items.is_empty()).then(|| Some((tab.at.clone()?, items)))?
    }

    pub fn ask_delete(&mut self, side: Side) {
        let Some((from, items)) = self.selected(side) else {
            return;
        };
        let Some(files) = self.core().map(|c| c.files.clone()) else {
            return;
        };
        let everything = items.len() == self.pane(side).tab().rows.len();
        let id = self.dialog_id + 1;
        let folders: Vec<_> = items
            .iter()
            .filter(|i| i.is_dir)
            .map(|i| from.join(&i.name))
            .collect();
        let known: i64 = items
            .iter()
            .filter(|i| !i.is_dir)
            .map(|i| i.size.max(0))
            .sum();
        let loose = items.iter().filter(|i| !i.is_dir).count() as i64;
        let task = self.tasks.run(async move {
            let mut total = Some((loose, known));
            for f in &folders {
                total = match (total, files.size(f).await) {
                    (Some((n, b)), Ok(s)) => Some((n + s.count, b + s.bytes)),
                    _ => None,
                };
            }
            move |s: &mut Self| {
                if let Some(Dialog::Delete { size, .. }) = s.dialog_for(id) {
                    *size = Some(total);
                }
            }
        });
        self.show(Dialog::Delete {
            action: Action::Delete {
                from,
                items,
                everything,
            },
            size: None,
            typed: String::new(),
            task,
        });
    }

    pub fn delete(&mut self, approved: Approved) {
        let Some(files) = self.core().map(|c| c.files.clone()) else {
            return;
        };
        let Action::Delete { from, items, .. } = approved.action().clone() else {
            return;
        };
        let n = items.len();
        self.notify(format!("Deleting {}…", format::count(n, "item")));
        self.tasks.clone().run_change(self, async move {
            let r = files.delete(approved).await;
            move |s: &mut Self| {
                s.notice = None;
                match r {
                    Ok(failed) if failed.is_empty() => {
                        s.notify(format!("Deleted {}.", format::count(n, "item")));
                    }
                    Ok(failed) => {
                        let lines = failed.iter().map(|f| format!("{}: {}", f.name, f.error));
                        s.show(Dialog::Message {
                            title: format!("{} of {n} could not be deleted", failed.len()),
                            text: "The rest were deleted.".into(),
                            details: lines.collect::<Vec<_>>().join("\n"),
                        });
                    }
                    Err(e) => {
                        s.show(Dialog::message("Deleting stopped", &e.to_string()));
                    }
                }
                s.refresh_place(&from);
            }
        });
    }

    /// Creates a folder, or renames `item` if there is one.
    pub fn save_name(&mut self) {
        let id = self.dialog_id;
        let Some(files) = self.core().map(|c| c.files.clone()) else {
            return;
        };
        let Some(Dialog::Name {
            at,
            item,
            name,
            busy,
            error,
        }) = &mut self.dialog
        else {
            return;
        };
        if *busy {
            return;
        }
        (*busy, *error) = (true, None);
        let (at, item, name) = (at.clone(), item.clone(), name.clone());
        self.tasks.clone().run_change(self, async move {
            let r = match &item {
                Some(item) => files.rename(&at, item, &name).await,
                None => files.mkdir(&at, &name).await,
            };
            move |s: &mut Self| {
                let failed = r.err().map(|e| sentence(&e.to_string()));
                let ok = failed.is_none();
                match (s.dialog_for(id), failed) {
                    (Some(Dialog::Name { busy, error, .. }), Some(e)) => {
                        (*busy, *error) = (false, Some(e));
                    }
                    (Some(_), None) => s.close_dialog(),
                    (_, Some(e)) => s.complain(e),
                    (None, None) => {}
                }
                if ok {
                    for t in s.panes.iter_mut().flat_map(|p| &mut p.tabs) {
                        if t.at.as_ref() == Some(&at) {
                            t.selected = [name.clone()].into();
                            t.cursor = None;
                        }
                    }
                    s.refresh_place(&at);
                }
            }
        });
    }

    pub fn ask_name(&mut self, side: Side, rename: bool) {
        let tab = self.pane(side).tab();
        let Some(at) = tab.at.clone() else { return };
        let mut item = None;
        if rename {
            let mut items = tab.selection();
            if items.len() != 1 {
                return;
            }
            item = items.pop();
        }
        self.show(Dialog::Name {
            at,
            name: item.as_ref().map_or(String::new(), |i| i.name.clone()),
            item,
            error: None,
            busy: false,
        });
    }

    pub fn public_link(&mut self, side: Side) {
        let Some((at, items)) = self.selected(side) else {
            return;
        };
        let ([item], Some(files)) = (&items[..], self.core().map(|c| c.files.clone())) else {
            return;
        };
        let at = at.join(&item.name);
        self.notify("Creating a link…");
        self.tasks.run(async move {
            let r = files.public_link(&at).await;
            move |s: &mut Self| {
                s.notice = None;
                s.show(match r {
                    Ok(url) => Dialog::Link {
                        name: at.name().to_owned(),
                        url,
                    },
                    Err(e) => Dialog::message("No link was created", &e.to_string()),
                });
            }
        });
    }

    pub fn details(&mut self, side: Side) {
        let tab = self.pane(side).tab();
        let (Some(at), Some(row)) = (tab.at.clone(), tab.cursor_row()) else {
            return;
        };
        let at = at.join(&row.entry.name);
        let (time, is_dir) = (row.time, row.entry.is_dir);
        let size = (!is_dir).then_some(Some((1, row.entry.size)));
        let Some(files) = self.core().map(|c| c.files.clone()) else {
            return;
        };
        let id = self.show(Dialog::Details {
            at: at.clone(),
            time,
            is_dir,
            size,
        });
        if is_dir {
            self.tasks.run(async move {
                let total = files.size(&at).await.ok().map(|s| (s.count, s.bytes));
                move |s: &mut Self| {
                    if let Some(Dialog::Details { size, .. }) = s.dialog_for(id) {
                        *size = Some(total);
                    }
                }
            });
        }
    }

    /// The program that plays videos and music.
    pub fn player(&self) -> Option<PathBuf> {
        let chosen = self.store.setting(PLAYER_KEY).ok().flatten();
        chosen.map(PathBuf::from).or_else(streams::find_player)
    }
    pub fn use_player(&mut self, path: &Path) {
        let path = path.to_string_lossy();
        if let Err(e) = self.store.set_setting(PLAYER_KEY, Some(&path)) {
            self.complain(e.to_string());
        }
    }

    /// Plays a file without downloading it first.
    pub fn play(&mut self, side: Side) {
        let Some((at, items)) = self.selected(side) else {
            return;
        };
        let ([item], Some(core)) = (&items[..], self.core()) else {
            return;
        };
        let (name, streams) = (item.name.clone(), core.streams.clone());
        if self.is_headless() {
            return self.play_there(at, name, streams);
        }
        let Some(player) = self.player() else {
            self.show(Dialog::Message {
                title: "No player was found".into(),
                text: "Install VLC from videolan.org, or choose another player in Settings.".into(),
                details: String::new(),
            });
            return;
        };
        self.notify(format!("Opening {name}…"));
        self.tasks.run(async move {
            let r = match streams.playable(&at, &name).await {
                Ok(target) => streams::play(&player, &target),
                Err(e) => Err(e),
            };
            move |s: &mut Self| {
                if let Err(e) = r {
                    s.show(Dialog::message("This can't be played", &e.to_string()));
                }
            }
        });
    }

    /// Asks where to save the list of files, then writes it.
    pub fn export(&mut self, at: Location, subfolders: bool, format: Format) {
        let end = format.extension();
        let name = format!("{}.{end}", at.name().trim_end_matches(':'));
        let want = Want::new("Save the list of files").named(name);
        self.ask_place(want.only(end, end), move |s, to| {
            s.write_list(at, subfolders, format, to);
        });
    }
    pub fn write_list(&mut self, at: Location, subfolders: bool, format: Format, to: Place) {
        let Some(client) = self.core().map(|c| c.client.clone()) else {
            return;
        };
        self.notify("Reading the list of files…");
        self.tasks.run(async move {
            let r = match export::list(&client, &at, subfolders, format).await {
                Ok((text, n)) => to.write(text.as_bytes()).await.map(|to| (to, n)),
                Err(e) => Err(e.to_string()),
            };
            move |s: &mut Self| match r {
                Ok((to, n)) => {
                    let n = format::count(n, "item");
                    s.notify(format!("Saved a list of {n} to {to}."));
                }
                Err(e) => {
                    s.show(Dialog::message("The list was not saved", &e));
                }
            }
        });
    }

    /// Whether this is a Google Drive, which also has files that others shared.
    pub fn is_drive(&self, at: &Location) -> bool {
        let mut all = self.places.remotes.iter();
        !at.is_local() && all.any(|r| r.name == at.root_name() && r.kind == "drive")
    }

    /// Opens a folder, plays a film or song, or shows details of any other file.
    pub fn activate(&mut self, side: Side) {
        let tab = self.pane(side).tab();
        let (Some(at), Some(row)) = (&tab.at, tab.cursor_row()) else {
            return;
        };
        if row.entry.is_dir {
            let to = at.join(&row.entry.name);
            self.open(side, Some(to));
        } else if streams::is_media(&row.entry.name) {
            self.play(side);
        } else {
            self.details(side);
        }
    }

    /// Asks for files of this computer, and copies them to this pane.
    pub fn upload(&mut self, side: Side) {
        let Some(to) = self.pane(side).tab().at.clone() else {
            return;
        };
        self.ask_files(Want::new("Choose files to copy"), true, move |s, files| {
            s.bring(to, files);
        });
    }

    /// Files dropped from the desktop onto a pane. They may come from several folders.
    pub fn dropped(&mut self, side: Side, paths: Vec<PathBuf>) {
        let Some(to) = self.pane(side).tab().at.clone() else {
            return self.notify("Open a folder first, then drop the files on it.");
        };
        self.bring(to, paths);
    }

    /// Copies files of the person to a folder.
    pub fn bring(&mut self, to: Location, paths: Vec<PathBuf>) {
        // Those that came over the network are only here for this.
        let incoming = self.data.join(INCOMING);
        let kind = match paths.iter().all(|p| p.starts_with(&incoming)) {
            true => JobKind::Move,
            false => JobKind::Copy,
        };
        self.tasks.run(async move {
            // Off the interface, because a network drive may take long to answer.
            let r = tokio::task::spawn_blocking(move || by_folder(&paths)).await;
            move |s: &mut Self| {
                let (groups, unreadable) = r.unwrap_or_default();
                for (from, items) in groups {
                    s.waiting
                        .push_back(JobSpec::new(kind, from, items, to.clone()));
                }
                if !unreadable.is_empty() {
                    s.show(Dialog::Message {
                        title: format!(
                            "{} can't be read",
                            format::count(unreadable.len(), "dropped item")
                        ),
                        text: "The others can still be copied.".into(),
                        details: unreadable.join("\n"),
                    });
                }
            }
        });
    }

    /// Whether quitting now would leave something unfinished.
    pub fn is_busy(&self) -> bool {
        let moving = self.active_jobs() > 0 || self.active_downloads() > 0;
        self.changing > 0 || moving || self.commands() > 0
    }

    /// How many commands from the Tools screen run now.
    pub fn commands(&self) -> usize {
        self.core().map_or(0, |c| c.commands.running())
    }

    fn look_at_encryption(&self) {
        let Some(remotes) = self.core().map(|c| c.remotes.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let r = remotes.is_encrypted().await;
            move |s: &mut Self| s.encrypted = r.unwrap_or(false)
        });
    }

    /// Without syncs that wait for an answer, which nothing else has to wait for.
    pub fn active_jobs(&self) -> usize {
        let jobs = self.core().map(|c| c.jobs.jobs()).unwrap_or_default();
        jobs.iter().filter(|j| j.state.is_active()).count()
    }

    pub fn set_limit(&mut self, rate: Option<String>) {
        let Some(jobs) = self.core().map(|c| c.jobs.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let r = jobs.set_total_limit(rate.as_deref()).await;
            move |s: &mut Self| {
                if let Err(e) = r {
                    s.complain(sentence(&e.to_string()));
                }
            }
        });
    }

    pub fn ask_handover(&mut self) {
        let Some(client) = self.core().map(|c| c.client.clone()) else {
            return;
        };
        let servers = self.servers_to_send_to();
        let servers: Vec<_> = servers.into_iter().map(|p| (p.key, p.name)).collect();
        self.tasks.run(async move {
            let all = client.dump_config().await;
            move |s: &mut Self| {
                s.show(match all {
                    Ok(all) => Dialog::Handover(Box::new(Handover {
                        servers,
                        ..Handover::new(&all)
                    })),
                    Err(e) => Dialog::message("The remotes can't be read", &e.to_string()),
                });
            }
        });
    }

    pub fn hand_over(&mut self) {
        let id = self.dialog_id;
        let Some(client) = self.core().map(|c| c.client.clone()) else {
            return;
        };
        let to = match &self.dialog {
            Some(Dialog::Handover(d)) if !d.busy => d.to.clone(),
            _ => return,
        };
        let way = to.map(|key| self.way_to(&key)).transpose();
        let Some(Dialog::Handover(d)) = &mut self.dialog else {
            return;
        };
        let way = match way {
            Ok(w) => w,
            Err(e) => return d.error = Some(sentence(&e)),
        };
        (d.busy, d.error) = (true, None);
        let (names, address, code) = (d.chosen(), d.address.clone(), d.code.clone());
        self.tasks.run(async move {
            let mut kept = 0;
            let send = async {
                let remotes = handover::pack(&client.dump_config().await?, &names)?;
                let n = remotes.len();
                match way {
                    Some(way) => {
                        let r = way.give(&remotes).await;
                        let new = r.map_err(|e| HandoverError::There(e.to_string()))?;
                        kept = n.saturating_sub(new);
                    }
                    None => handover::send(&address, &code, remotes).await?,
                }
                Ok::<_, HandoverError>(n)
            };
            let r = send.await;
            move |s: &mut Self| match r {
                Ok(n) => {
                    if s.dialog_for(id).is_some() {
                        s.close_dialog();
                    }
                    let sent = format::count(n - kept, "remote");
                    s.notify(match kept {
                        0 => format!("Sent {sent}."),
                        // Perhaps with another account.
                        1 => format!("Sent {sent}. One was there already and keeps its sign-in."),
                        _ => format!(
                            "Sent {sent}. The others were there already and keep their sign-ins."
                        ),
                    });
                }
                Err(e) => {
                    let e = sentence(&e.to_string());
                    match s.dialog_for(id) {
                        Some(Dialog::Handover(d)) => (d.busy, d.error) = (false, Some(e)),
                        _ => s.complain(e),
                    }
                }
            }
        });
    }

    pub fn remove_remote(&mut self, name: String) {
        let Some(core) = self.core() else {
            return;
        };
        let (remotes, streams) = (core.remotes.clone(), core.streams.clone());
        self.tasks.run(async move {
            let r = remotes.delete(&name).await;
            streams.renew().await;
            move |s: &mut Self| {
                match r {
                    Ok(()) => {
                        let gone = |l: &Location| !l.is_local() && l.root_name() == name;
                        for t in s.panes.iter_mut().flat_map(|p| &mut p.tabs) {
                            if t.at.as_ref().is_some_and(gone) {
                                let _ = t.open(None);
                            }
                        }
                        s.notify(format!("Removed {name}."));
                    }
                    Err(e) => {
                        s.show(Dialog::message(
                            "The remote was not removed",
                            &e.to_string(),
                        ));
                    }
                }
                s.load_places();
            }
        });
    }
}

type Groups = Vec<(Location, Vec<Item>)>;

/// Sorts dropped files by the folder they are in. Also returns those that can't be read.
fn by_folder(paths: &[PathBuf]) -> (Groups, Vec<String>) {
    let (mut groups, mut unreadable) = (Groups::new(), vec![]);
    for p in paths {
        let (Some(parent), Some(name), Ok(meta)) = (p.parent(), p.file_name(), p.metadata()) else {
            unreadable.push(p.display().to_string());
            continue;
        };
        let item = Item {
            name: name.to_string_lossy().into_owned(),
            is_dir: meta.is_dir(),
            size: meta.len() as i64,
        };
        let from = Location::local(parent);
        match groups.iter_mut().find(|(at, _)| *at == from) {
            Some((_, items)) => items.push(item),
            None => groups.push((from, vec![item])),
        }
    }
    (groups, unreadable)
}

fn pane_key(side: Side) -> &'static str {
    match side {
        Side::Left => "left_pane",
        Side::Right => "right_pane",
    }
}

fn local(path: &str) -> Location {
    Location::local(std::path::Path::new(path))
}

/// `Copy Trip`, `Move 3 items`.
pub fn job_title(spec: &JobSpec) -> String {
    let verb = match spec.kind {
        JobKind::Copy => "Copy",
        JobKind::Move => "Move",
        JobKind::Sync => return format!("Sync {}", spec.from.name()),
        JobKind::TwoWay => {
            return format!("Sync {} both ways", spec.from.name());
        }
    };
    match &spec.items[..] {
        [one] => format!("{verb} {}", one.name),
        [first, second] => format!("{verb} {} and {}", first.name, second.name),
        [first, rest @ ..] => format!("{verb} {} and {} more", first.name, rest.len()),
        [] => format!("{verb} everything in {}", spec.from.name()),
    }
}
