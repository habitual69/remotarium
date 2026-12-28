//! Files from the internet, saved to a remote. aria2 downloads them to this computer and a
//! usual move takes them on, or they go straight to the remote.
use crate::{
    cli::Rclone,
    daemon::DaemonState,
    jobs::{Consent, Job, JobKind, JobManager, JobSpec, JobState},
    location::Location,
    proxy::Proxy,
    safety::Item,
    store::{Store, StoreError},
    tally::Day,
};
use ::base64::{Engine as _, engine::general_purpose::STANDARD};
use aria2::{Engine, Program, What};
use browser::Browser;
use direct::{Direct, End, News, discard};
use look::{Found, LookError};
use relay::Relay;
use rt_rc::{Client, RcError};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Notify, watch},
    task::AbortHandle,
    time::sleep,
};
use torrent::Torrent;

pub mod aria2;
pub mod browser;
mod direct;
pub mod look;
mod relay;
pub mod torrent;

pub type DownloadId = i64;

const POLL: Duration = Duration::from_millis(500);
const HISTORY: usize = 200;
const SETTINGS_KEY: &str = "downloads";
/// Magnet links that wait for others to tell what is in them.
const MOST_MAGNETS: usize = 10;
/// A download that ran for so long did not crash aria2, so others may join it.
const CALM: Duration = Duration::from_secs(120);
/// Space that is left free for everything else.
const SPARE: i64 = 200 << 20;

/// 16 characters that nobody can guess.
fn random() -> std::io::Result<String> {
    let mut all = [0; 8];
    getrandom::fill(&mut all).map_err(std::io::Error::other)?;
    Ok(all.iter().map(|b| format!("{b:02x}")).collect())
}

fn base64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Source {
    /// Without a login in it.
    Link(String),
    Magnet(String),
    /// A .torrent file, in base64.
    Torrent(String),
}

impl Source {
    pub fn torrent(bytes: &[u8]) -> Result<(Self, Torrent), String> {
        let t = torrent::read(bytes)?;
        Ok((Self::Torrent(base64(bytes)), t))
    }

    /// Reads one line that a person pasted. A login in it goes to `browser`.
    pub fn read(text: &str, browser: &mut Browser) -> Result<Self, String> {
        let text = text.trim();
        let lower = text.to_ascii_lowercase();
        if lower.starts_with("magnet:?") {
            if !lower.contains("urn:btih:") {
                let why = "This magnet link uses only the newer version 2, which aria2 can't read.";
                return Err(why.into());
            }
            return Ok(Self::Magnet(text.into()));
        }
        let mut url = look::address(text).map_err(|e| e.to_string())?;
        look::split_login(&mut url, browser);
        Ok(Self::Link(url.into()))
    }

    /// Before anything else is known.
    pub fn name(&self) -> String {
        let name = match self {
            Self::Link(url) => look::address(url).ok().and_then(|u| look::last_part(&u)),
            Self::Magnet(m) => {
                let all = m.split(['?', '&']);
                let name = all.filter_map(|p| p.strip_prefix("dn=")).next();
                name.map(|n| {
                    let n = n.replace('+', " ");
                    let n = percent_encoding::percent_decode_str(&n);
                    n.decode_utf8_lossy().into_owned()
                })
            }
            Self::Torrent(_) => None,
        };
        name.map_or("Torrent".into(), |n| look::safe_name(&n))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub path: String,
    pub size: i64,
    pub take: bool,
}

impl Part {
    pub fn all(t: &Torrent) -> Vec<Self> {
        let part = |(path, size): &(String, i64)| Self {
            path: path.clone(),
            size: *size,
            take: true,
        };
        t.files.iter().map(part).collect()
    }
}

/// What only the person can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Need {
    /// The server wants a browser that it knows, or a login.
    SignIn,
    /// The link opens a web page.
    Page,
    /// Choose files of a torrent.
    Files,
    /// The disk is too small.
    Space,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Waiting,
    /// Asks the server, or others for what is behind a magnet link.
    Looking,
    Downloading,
    /// Complete, and given to others.
    Sharing,
    Paused,
    Uploading,
    Needs(Need),
    Done,
    Failed,
    Cancelled,
}

impl Stage {
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
    /// aria2 may work on it. A choice of the person ends that, and comes before whatever
    /// aria2 still says.
    fn with_aria2(self) -> bool {
        matches!(self, Self::Looking | Self::Downloading | Self::Sharing)
    }
    /// Uses the network now.
    pub fn is_running(self) -> bool {
        matches!(
            self,
            Self::Looking | Self::Downloading | Self::Sharing | Self::Uploading
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Download {
    pub id: DownloadId,
    pub source: Source,
    pub to: Location,
    pub browser: Browser,
    /// Had cookies or a login, which are gone after a restart.
    pub private: bool,
    /// Straight to the remote.
    pub direct: bool,
    /// Wait until the files behind a magnet link are chosen.
    pub choose: bool,
    pub name: String,
    pub size: Option<i64>,
    /// Of a torrent.
    pub files: Vec<Part>,
    pub stage: Stage,
    pub done: i64,
    #[serde(skip)]
    pub speed: f64,
    pub error: Option<String>,
    /// Seconds since 1970.
    pub finished_at: Option<u64>,
    /// Its own folder for what is not complete.
    #[serde(default)]
    folder: PathBuf,
    /// All of it is in the folder.
    pub fetched: bool,
    /// Tells whether the file changed since it was begun.
    #[serde(default)]
    tag: String,
    /// What it is called at the destination, while only a part of it may be there. Of the
    /// others, the file or folder that a transfer brings.
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    crashes: u8,
    /// A transfer has it, and tells how it ends.
    #[serde(default)]
    moving: bool,
    /// The folder is no longer needed.
    #[serde(default)]
    clean: bool,
    /// Taken off the list as soon as the folder is gone.
    #[serde(default)]
    hidden: bool,
}

/// A download that a person asks for.
#[derive(Debug, Clone)]
pub struct New {
    pub source: Source,
    pub to: Location,
    pub browser: Browser,
    pub direct: bool,
    pub choose: bool,
    pub name: Option<String>,
    pub size: Option<i64>,
    pub files: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The chosen program. `None` looks for it.
    pub aria2: Option<PathBuf>,
    /// For files that are not complete. `None` is a folder of ours.
    pub folder: Option<PathBuf>,
    pub at_once: u8,
    pub connections: u8,
    /// For all together, as rclone writes it, such as `5M`.
    pub limit: Option<String>,
    /// How browsers introduce themselves. Empty for our own name.
    pub agent: String,
    /// Share torrents until as much was given as was taken, times this.
    pub ratio: Option<f32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            aria2: None,
            folder: None,
            at_once: 3,
            connections: 8,
            limit: None,
            agent: String::new(),
            ratio: None,
        }
    }
}

/// `5M` in bytes. rclone counts in steps of 1024.
fn bytes(rate: &str) -> u64 {
    let rate = rate.trim();
    let end = rate.find(|c: char| !(c.is_ascii_digit() || c == '.'));
    let (n, unit) = rate.split_at(end.unwrap_or(rate.len()));
    let times = match unit.chars().next().map(|c| c.to_ascii_uppercase()) {
        Some('B') => 1.0,
        Some('M') => 1024.0 * 1024.0,
        Some('G') => 1024.0 * 1024.0 * 1024.0,
        _ => 1024.0,
    };
    (n.parse::<f64>().unwrap_or(0.0) * times) as u64
}

enum Running {
    /// Asks the server.
    Look(AbortHandle),
    Found(Box<Result<Found, LookError>>),
    Aria2 {
        gid: String,
        since: Instant,
        /// Between aria2 and a server that gets secrets.
        _relay: Option<Relay>,
    },
    Direct {
        stop: watch::Sender<bool>,
    },
    /// Looks for a free name and starts the move.
    Upload,
    /// Removes what is left at the destination.
    Discard,
}

struct State {
    /// Newest first.
    list: Vec<Download>,
    running: HashMap<DownloadId, Running>,
    settings: Settings,
    program: Option<(PathBuf, String)>,
    /// The search for it has ended.
    looked: bool,
    /// Goes up with every search, so that an older one can't have the last word.
    search: u32,
    proxy: Proxy,
    paused: bool,
    closing: bool,
}

struct Inner {
    runtime: tokio::runtime::Handle,
    client: Client,
    rclone: Rclone,
    daemon: watch::Receiver<DaemonState>,
    store: Arc<Store>,
    jobs: JobManager,
    data: PathBuf,
    state: Mutex<State>,
    /// Held from looking for a free name until it is taken.
    naming: tokio::sync::Mutex<()>,
    changed: watch::Sender<u64>,
    wake: Arc<Notify>,
    /// Told once aria2 has ended.
    closed: watch::Sender<bool>,
}

#[derive(Clone)]
pub struct Downloads(Arc<Inner>);

impl Downloads {
    /// Must be called inside a tokio runtime. `data` is the folder of this app.
    pub fn new(
        client: Client,
        rclone: Rclone,
        daemon: watch::Receiver<DaemonState>,
        store: Arc<Store>,
        jobs: JobManager,
        data: &Path,
    ) -> Result<Self, StoreError> {
        let mut list = store.downloads()?;
        list.reverse();
        for d in &mut list {
            let before = d.stage;
            d.after_restart();
            if d.stage != before {
                store.save_download(d)?;
            }
        }
        let settings = store.setting(SETTINGS_KEY)?;
        let settings = settings.and_then(|s| serde_json::from_str(&s).ok());
        let inner = Inner {
            runtime: tokio::runtime::Handle::current(),
            client,
            rclone,
            daemon,
            store,
            jobs,
            data: data.to_owned(),
            state: Mutex::new(State {
                list,
                running: HashMap::new(),
                settings: settings.unwrap_or_default(),
                program: None,
                looked: false,
                search: 0,
                proxy: Proxy::default(),
                paused: false,
                closing: false,
            }),
            naming: tokio::sync::Mutex::default(),
            changed: watch::Sender::new(0),
            wake: Arc::default(),
            closed: watch::Sender::new(false),
        };
        let this = Self(Arc::new(inner));
        tokio::spawn(work(Arc::downgrade(&this.0)));
        this.find_program();
        Ok(this)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn list(&self) -> Vec<Download> {
        let s = self.state();
        s.list.iter().filter(|d| !d.hidden).cloned().collect()
    }
    pub fn get(&self, id: DownloadId) -> Option<Download> {
        self.state().list.iter().find(|d| d.id == id).cloned()
    }
    /// Changes whenever any download does.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }
    /// How many work now, or will without anyone's help.
    pub fn active(&self) -> usize {
        let s = self.state();
        let goes = |d: &&Download| match d.stage {
            Stage::Waiting => !s.paused && (d.direct || s.program.is_some()),
            stage => stage.is_running(),
        };
        s.list.iter().filter(|d| !d.hidden).filter(goes).count()
    }
    /// Bytes a second, sent and received. Uploads after a download are counted as transfers.
    pub fn speeds(&self) -> [f64; 2] {
        let s = self.state();
        let now = s.list.iter().filter(|d| d.stage == Stage::Downloading);
        now.fold([0.0; 2], |sum, d| {
            let up = d.direct && !d.to.is_local();
            [sum[0] + if up { d.speed } else { 0.0 }, sum[1] + d.speed]
        })
    }
    /// Whether this folder of a transfer belongs to a download.
    pub fn owns(&self, from: &Location) -> bool {
        let s = self.state();
        s.list.iter().any(|d| Location::local(&d.folder) == *from)
    }

    pub fn settings(&self) -> Settings {
        self.state().settings.clone()
    }
    pub fn set_settings(&self, new: Settings) -> Result<(), StoreError> {
        let text = serde_json::to_string(&new)?;
        self.0.store.set_setting(SETTINGS_KEY, Some(&text))?;
        let old = std::mem::replace(&mut self.state().settings, new.clone());
        if old.aria2 != new.aria2 {
            self.find_program();
        }
        self.touch();
        Ok(())
    }
    pub fn set_proxy(&self, proxy: Proxy) {
        self.state().proxy = proxy;
        self.touch();
    }
    /// The path and version of aria2, once it was found.
    pub fn program(&self) -> Option<(PathBuf, String)> {
        self.state().program.clone()
    }
    /// For pictures of the app, which must not depend on what this computer has.
    pub fn pretend_program(&self) {
        let mut s = self.state();
        s.search += 1;
        (s.program, s.looked) = (Some(("aria2c".into(), "1.37.0".into())), true);
    }
    /// It was looked for, and is not there.
    pub fn lacks_program(&self) -> bool {
        let s = self.state();
        s.looked && s.program.is_none()
    }
    /// Where our own copy of aria2 is.
    pub fn managed(&self) -> PathBuf {
        self.0.data.join("aria2")
    }
    pub fn find_program(&self) {
        let this = self.clone();
        let search = {
            let mut s = self.state();
            s.search += 1;
            s.search
        };
        self.0.runtime.spawn(async move {
            let chosen = this.settings().aria2;
            let found = aria2::locate(chosen, &this.managed()).await;
            {
                let mut s = this.state();
                if s.search != search {
                    return;
                }
                (s.program, s.looked) = (found, true);
            }
            this.touch();
        });
    }

    fn touch(&self) {
        self.0.changed.send_modify(|n| *n += 1);
        self.0.wake.notify_one();
    }

    fn update<T>(&self, id: DownloadId, f: impl FnOnce(&mut Download) -> T) -> Option<T> {
        let mut s = self.state();
        let d = s.list.iter_mut().find(|d| d.id == id)?;
        let before = (d.stage, d.fetched, d.clean, d.target.clone());
        let r = f(d);
        if !matches!(d.stage, Stage::Downloading | Stage::Sharing) {
            d.speed = 0.0;
        }
        if d.stage.is_finished() && !before.0.is_finished() {
            d.finished_at = Some(now());
        }
        let after = (d.stage, d.fetched, d.clean, d.target.clone());
        if after != before {
            // The download itself is unaffected if this can't be written.
            let _ = self.0.store.save_download(d);
            self.0.wake.notify_one();
        }
        drop(s);
        // Progress alone is only something to show.
        self.0.changed.send_modify(|n| *n += 1);
        Some(r)
    }

    pub fn add(&self, new: New) -> Result<DownloadId, String> {
        if let Some(p) = new.browser.problem() {
            return Err(p.into());
        }
        if new.direct && !matches!(&new.source, Source::Link(u) if u.starts_with("http")) {
            return Err("Only web links can go straight to a remote.".into());
        }
        let mut s = self.state();
        let base = s.settings.folder.clone();
        let base = base.unwrap_or_else(|| self.0.data.join("unfinished"));
        if Location::local(&base).contains(&new.to) {
            return Err("Choose another destination. This folder is for unfinished files.".into());
        }
        let mut d = Download {
            id: 0,
            name: new.name.unwrap_or_else(|| new.source.name()),
            private: new.browser.has_secrets(),
            source: new.source,
            to: new.to,
            browser: new.browser,
            direct: new.direct,
            choose: new.choose,
            size: new.size,
            files: new.files,
            stage: Stage::Waiting,
            done: 0,
            speed: 0.0,
            error: None,
            finished_at: None,
            folder: PathBuf::new(),
            fetched: false,
            tag: String::new(),
            target: None,
            crashes: 0,
            moving: false,
            clean: false,
            hidden: false,
        };
        let store = &self.0.store;
        d.id = store.save_download(&d).map_err(|e| e.to_string())?;
        // Never a folder that something else made.
        let name = |n: u32| match n {
            1 => folder_name(d.id),
            n => format!("{}-{n}", folder_name(d.id)),
        };
        let free = (1..).map(|n| base.join(name(n))).find(|p| !p.exists());
        d.folder = free.unwrap_or_default();
        store.save_download(&d).map_err(|e| e.to_string())?;
        let id = d.id;
        s.list.insert(0, d);
        let ended = s.list.iter().filter(|d| d.is_over() && !d.clean);
        let old: Vec<_> = ended.skip(HISTORY).map(|d| d.id).collect();
        s.list
            .retain(|d| !old.contains(&d.id) || store.delete_download(d.id).is_err());
        drop(s);
        self.touch();
        Ok(id)
    }

    /// Goes on later from where it is. Direct downloads can't.
    pub fn pause(&self, id: DownloadId) {
        self.update(id, |d| {
            let can = matches!(
                d.stage,
                Stage::Waiting | Stage::Looking | Stage::Downloading
            );
            if can && !d.direct {
                d.stage = Stage::Paused;
            }
        });
    }
    /// Starts it again, whatever stopped it.
    pub fn resume(&self, id: DownloadId) {
        self.update(id, |d| {
            if d.stage == Stage::Done || d.stage.is_running() || d.clean {
                return;
            }
            d.error = None;
            d.crashes = 0;
            d.moving = false;
            d.finished_at = None;
            d.stage = match d.lacks_secrets() && !d.fetched {
                true => Stage::Needs(Need::SignIn),
                false if d.fetched => Stage::Uploading,
                false => Stage::Waiting,
            };
        });
    }
    /// Ends the sharing of a torrent, which is then uploaded.
    pub fn stop_sharing(&self, id: DownloadId) {
        self.update(id, |d| {
            if d.stage == Stage::Sharing {
                d.fetched = true;
                d.stage = Stage::Uploading;
            }
        });
    }
    /// Another browser, cookies or login for the same link.
    pub fn sign_in(&self, id: DownloadId, link: Option<String>, browser: Browser) {
        self.update(id, |d| {
            if let Some(link) = link {
                d.source = Source::Link(link);
            }
            d.private = browser.has_secrets();
            d.browser = browser;
        });
        self.resume(id);
    }
    /// Which files of a torrent to take, in their order.
    pub fn choose(&self, id: DownloadId, take: &[bool]) {
        self.update(id, |d| {
            for (part, take) in d.files.iter_mut().zip(take) {
                part.take = *take;
            }
            d.size = Some(d.chosen());
        });
        self.resume(id);
    }
    /// Without a copy on this computer after all.
    pub fn go_direct(&self, id: DownloadId) {
        self.update(id, |d| {
            if matches!(d.source, Source::Link(_)) && !d.fetched {
                d.direct = true;
            }
        });
        self.resume(id);
    }
    /// Stops it and deletes what is on this computer of it.
    pub fn cancel(&self, id: DownloadId) {
        let job = self.get(id).and_then(|d| self.job(&d));
        self.update(id, |d| {
            if d.stage != Stage::Done {
                d.stage = Stage::Cancelled;
                d.clean = true;
            }
        });
        if let Some(job) = job.filter(|j| !j.state.is_finished()) {
            self.0.jobs.stop(job.id);
        }
    }
    /// Takes one off the list, with what is on this computer of it.
    pub fn remove(&self, id: DownloadId) {
        self.cancel(id);
        self.hide(|d| d.id == id);
    }
    /// Takes complete and stopped ones off the list. Failed ones may still have files here
    /// that never reached their remote.
    pub fn clear_finished(&self) {
        self.hide(|d| d.is_over());
    }
    fn hide(&self, which: impl Fn(&Download) -> bool) {
        let mut s = self.state();
        for d in s.list.iter_mut().filter(|d| which(d)) {
            (d.hidden, d.clean) = (true, true);
            // One that can't be written comes back at the next start.
            let _ = self.0.store.save_download(d);
        }
        drop(s);
        self.touch();
    }

    /// Nothing new starts, and what aria2 does is held.
    pub fn set_paused(&self, paused: bool) {
        self.state().paused = paused;
        self.touch();
    }
    pub fn is_paused(&self) -> bool {
        self.state().paused
    }

    /// Before the app closes: saves how far everything got, and removes what a direct
    /// download left behind.
    pub async fn close(&self) {
        self.state().closing = true;
        self.touch();
        let mut closed = self.0.closed.subscribe();
        let wait = closed.wait_for(|c| *c);
        let _ = tokio::time::timeout(Duration::from_secs(10), wait).await;
    }

    /// The transfer that takes this download to its remote. Found by its folder, because
    /// trying again gives it another number.
    pub fn job(&self, d: &Download) -> Option<Job> {
        let from = Location::local(&d.folder);
        let jobs = self.0.jobs.jobs();
        jobs.into_iter().find(|j| j.spec.from == from)
    }

    /// A name for something that is not at the destination yet. It belongs to the download
    /// from then on.
    async fn reserve(
        &self,
        id: DownloadId,
        to: &Location,
        name: &str,
        is_dir: bool,
    ) -> Result<String, RcError> {
        let _turn = self.0.naming.lock().await;
        let name = self.free_name(id, to, name, is_dir).await?;
        self.update(id, |d| d.target = Some(name.clone()));
        Ok(name)
    }

    /// Only while `naming` is held.
    async fn free_name(
        &self,
        id: DownloadId,
        to: &Location,
        name: &str,
        is_dir: bool,
    ) -> Result<String, RcError> {
        let taken = |name: &str| {
            let name = name.to_lowercase();
            let s = self.state();
            let mut others = s.list.iter().filter(|d| d.id != id && d.to == *to);
            others.any(|d| {
                let target = d.target.as_ref().filter(|_| !d.stage.is_finished());
                target.is_some_and(|t| t.to_lowercase() == name)
            })
        };
        direct::free_name(&self.0.client, to, name, is_dir, taken).await
    }

    async fn free_space(&self, at: &Path) -> Option<i64> {
        let ready = matches!(*self.0.daemon.borrow(), DaemonState::Ready { .. });
        if !ready {
            return None;
        }
        let about = self.0.client.about(&Location::local(at).full()).await;
        about.ok()?.free
    }

    /// Everything that is due. Only this talks to aria2.
    async fn tick(&self, engine: &mut Option<Engine>, limit: &mut u64) {
        self.follow_uploads();
        self.look_at_engine(engine).await;
        self.start_more();
        self.begin(engine).await;
        self.tidy().await;
        let used = {
            let s = self.state();
            let uses = |r: &Running| matches!(r, Running::Aria2 { .. } | Running::Look(_));
            s.running.values().any(uses)
        };
        if !used && let Some(e) = engine.take() {
            e.stop().await;
        }
        let want = self.settings().limit.as_deref().map_or(0, bytes);
        if let Some(e) = engine
            && *limit != want
        {
            e.limit(want).await;
            *limit = want;
        } else if engine.is_none() {
            *limit = 0;
        }
    }

    /// What became of the transfers of downloads.
    fn follow_uploads(&self) {
        let mine = self.list().into_iter().filter(|d| d.fetched && !d.clean);
        for d in mine.filter(|d| !matches!(d.stage, Stage::Done | Stage::Cancelled)) {
            if self.state().running.contains_key(&d.id) {
                continue;
            }
            let Some(job) = self.job(&d) else {
                // Someone cleared the list of transfers. The folder tells what is left.
                if d.moving {
                    self.update(d.id, |d| d.moving = false);
                }
                continue;
            };
            // The folder has the last word, because rclone may not have been able to look.
            let mut items = job.spec.items.iter();
            let left = !job.left.is_empty() || items.any(|i| d.folder.join(&i.name).exists());
            let (stage, error) = match job.state {
                s if !s.is_finished() => (Stage::Uploading, None),
                JobState::Succeeded if !left => (Stage::Done, None),
                // It is started again below, or by the person.
                _ if !d.moving => continue,
                JobState::Succeeded => {
                    let why = "something with the same name appeared at the destination";
                    (Stage::Failed, Some(why.to_owned()))
                }
                JobState::Cancelled => (Stage::Failed, Some("the upload was stopped".into())),
                _ => (Stage::Failed, job.error.clone()),
            };
            if stage != d.stage {
                self.update(d.id, |d| {
                    if d.clean {
                        return;
                    }
                    (d.stage, d.error) = (stage, error);
                    // Also when it was tried again from the list of transfers.
                    d.moving = stage == Stage::Uploading;
                    d.clean = stage == Stage::Done;
                    if left && stage == Stage::Failed && job.state == JobState::Succeeded {
                        // Another folder is needed the next time.
                        d.target = None;
                    }
                });
            }
        }
    }

    async fn look_at_engine(&self, engine: &mut Option<Engine>) {
        let with_aria2: Vec<_> = {
            let s = self.state();
            let gid = |(id, r): (&DownloadId, &Running)| match r {
                Running::Aria2 { gid, .. } => Some((*id, gid.clone())),
                _ => None,
            };
            s.running.iter().filter_map(gid).collect()
        };
        let Some(e) = engine else {
            // It never started, or was lost.
            for (id, _) in with_aria2 {
                self.state().running.remove(&id);
            }
            return;
        };
        if !e.is_alive() {
            *engine = None;
            let alone = with_aria2.len() == 1;
            for (id, _) in with_aria2 {
                self.state().running.remove(&id);
                self.update(id, |d| d.crashed(alone));
            }
            return;
        }
        for (id, gid) in with_aria2 {
            let Some(d) = self.get(id) else {
                e.remove(&gid).await;
                self.state().running.remove(&id);
                continue;
            };
            let held = {
                let s = self.state();
                s.paused || s.closing
            };
            let wanted = d.stage.with_aria2();
            if held || !wanted {
                e.remove(&gid).await;
                self.state().running.remove(&id);
                if wanted {
                    self.update(id, |d| match d.stage {
                        Stage::Sharing => (d.fetched, d.stage) = (true, Stage::Uploading),
                        _ => d.stage = Stage::Waiting,
                    });
                }
                continue;
            }
            // Without an answer the next look tells whether it still runs.
            let Ok(status) = e.status(&gid).await else {
                continue;
            };
            match status.status.as_str() {
                "complete" => {
                    e.remove(&gid).await;
                    self.state().running.remove(&id);
                    self.fetched(&d, &status);
                }
                "error" | "removed" => {
                    e.remove(&gid).await;
                    self.state().running.remove(&id);
                    let why = status.error();
                    let need = (status.error_code == "24").then_some(Need::SignIn);
                    self.update(id, |d| {
                        if d.stage.with_aria2() {
                            d.stage = need.map_or(Stage::Failed, Stage::Needs);
                            d.error = Some(why);
                        }
                    });
                }
                _ if d.is_magnet() => {}
                _ => {
                    self.update(id, |d| {
                        d.done = status.completed_length;
                        d.speed = status.download_speed as f64;
                        let all = status.seeder == "true" && d.size.is_none_or(|n| n <= d.done);
                        if all && d.stage == Stage::Downloading {
                            d.stage = Stage::Sharing;
                            d.speed = 0.0;
                        }
                    });
                }
            }
        }
    }

    /// aria2 is done with it.
    fn fetched(&self, d: &Download, status: &aria2::Status) {
        if d.is_magnet() {
            let file = d.folder.join(format!("{}.torrent", status.info_hash));
            let read = std::fs::read(&file).map_err(|e| e.to_string());
            let _ = std::fs::remove_file(&file);
            let read = read.and_then(|b| Source::torrent(&b));
            self.update(d.id, |d| match read {
                _ if !d.stage.with_aria2() => {}
                Ok((source, t)) => {
                    d.source = source;
                    d.files = Part::all(&t);
                    d.name = look::safe_name(&t.name);
                    d.size = Some(d.chosen());
                    d.stage = match d.choose && d.files.len() > 1 {
                        true => Stage::Needs(Need::Files),
                        false => Stage::Waiting,
                    };
                }
                Err(e) => (d.stage, d.error) = (Stage::Failed, Some(e)),
            });
            return;
        }
        let done = status.completed_length;
        self.update(d.id, |d| {
            d.done = done;
            d.size = Some(done);
            d.fetched = true;
            d.crashes = 0;
            if d.stage.with_aria2() {
                d.stage = Stage::Uploading;
            }
        });
        self.count(done, [0, done], 0);
    }

    fn count(&self, bytes: i64, [sent, received]: [i64; 2], files: i64) {
        let day = Day {
            date: jiff::ZonedDateTime::now().date(),
            bytes,
            sent,
            received,
            files,
            done: files,
            ..Day::default()
        };
        // Only the numbers on the dashboard would miss it.
        let _ = self.0.store.add_day(&day);
    }

    /// Gives free places to the ones that wait longest.
    fn start_more(&self) {
        let ready = matches!(*self.0.daemon.borrow(), DaemonState::Ready { .. });
        loop {
            let mut s = self.state();
            if s.closing {
                return;
            }
            let on = |id: &DownloadId| s.running.contains_key(id);
            // An upload does not take a place, and waits its turn among the transfers.
            let upload = s
                .list
                .iter()
                .find(|d| d.stage == Stage::Uploading && !on(&d.id) && !self.is_moving(d));
            if let Some(d) = upload.filter(|_| ready).cloned() {
                s.running.insert(d.id, Running::Upload);
                drop(s);
                let this = self.clone();
                self.0.runtime.spawn(async move {
                    let r = this.upload(&d).await;
                    this.state().running.remove(&d.id);
                    if let Err(e) = r {
                        this.update(d.id, |d| {
                            if d.stage == Stage::Uploading {
                                (d.stage, d.error) = (Stage::Failed, Some(e));
                            }
                        });
                    }
                    this.touch();
                });
                continue;
            }
            if s.paused {
                return;
            }
            // Sharing goes on beside them, as it may take a day.
            let working =
                |d: &&Download| on(&d.id) && matches!(d.stage, Stage::Looking | Stage::Downloading);
            let busy: Vec<_> = s.list.iter().filter(working).collect();
            let magnets = busy.iter().filter(|d| d.is_magnet()).count();
            let places = busy.len() - magnets < usize::from(s.settings.at_once.max(1));
            // After a crash of aria2, one at a time shows which download causes it.
            let calm = |d: &Download| match s.running.get(&d.id) {
                Some(Running::Aria2 { since, .. }) => since.elapsed() > CALM,
                _ => d.direct,
            };
            let suspect = busy.iter().any(|d| d.crashes > 0 && !calm(d));
            let alone = busy.iter().all(|d| calm(d));
            let has_aria2 = s.program.is_some();
            let may = |d: &&Download| {
                let place = if d.is_magnet() {
                    magnets < MOST_MAGNETS
                } else {
                    places
                };
                let aria2 = d.direct || has_aria2 && !suspect && (d.crashes == 0 || alone);
                d.stage == Stage::Waiting && !on(&d.id) && place && aria2 && (!d.direct || ready)
            };
            let Some(d) = s.list.iter().rev().find(may).cloned() else {
                return;
            };
            let proxy = s.proxy.clone();
            drop(s);
            if !d.direct
                && let Some(why) = Program::proxy_problem(&proxy)
            {
                let why = format!("{why} Send this one straight to the remote instead.");
                self.update(d.id, |d| (d.stage, d.error) = (Stage::Failed, Some(why)));
                continue;
            }
            // While this is locked, nothing that starts here can report yet.
            let mut s = self.state();
            let running = match &d.source {
                Source::Link(_) if d.direct => self.send(&d, proxy),
                Source::Link(url) if url.starts_with("http") => {
                    let (this, url, browser) = (self.clone(), url.clone(), d.browser.clone());
                    let id = d.id;
                    let look = self.0.runtime.spawn(async move {
                        let found = look::look(&url, &browser, &proxy).await;
                        let found = Running::Found(Box::new(found));
                        if let Some(r) = this.state().running.get_mut(&id) {
                            *r = found;
                        }
                        this.touch();
                    });
                    Running::Look(look.abort_handle())
                }
                // Nothing can be asked first.
                source => Running::Found(Box::new(Ok(Found {
                    url: match source {
                        Source::Link(u) | Source::Magnet(u) => u.clone(),
                        Source::Torrent(_) => String::new(),
                    },
                    browser: d.browser.clone(),
                    name: d.name.clone(),
                    size: d.size,
                    resumable: true,
                    tag: String::new(),
                }))),
            };
            s.running.insert(d.id, running);
            drop(s);
            self.update(d.id, |d| {
                if d.stage == Stage::Waiting {
                    (d.stage, d.error) = (Stage::Looking, None);
                }
            });
        }
    }

    fn is_moving(&self, d: &Download) -> bool {
        let ended_well = |j: &Job| j.state == JobState::Succeeded && j.left.is_empty();
        let job = self.job(d);
        d.moving || job.is_some_and(|j| !j.state.is_finished() || ended_well(&j))
    }

    /// Hands to aria2 what is known well enough.
    async fn begin(&self, engine: &mut Option<Engine>) {
        let found: Vec<_> = {
            let mut s = self.state();
            let is = |r: &Running| matches!(r, Running::Found(_));
            let ids: Vec<_> = s
                .running
                .iter()
                .filter(|(_, r)| is(r))
                .map(|(id, _)| *id)
                .collect();
            let take = |id| match s.running.remove(&id) {
                Some(Running::Found(f)) => Some((id, *f)),
                _ => None,
            };
            ids.into_iter().filter_map(take).collect()
        };
        for (id, found) in found {
            // It may have been paused or cancelled meanwhile.
            let Some(d) = self.get(id).filter(|d| d.stage == Stage::Looking) else {
                continue;
            };
            let found = match found {
                Ok(f) => f,
                Err(e) => {
                    self.update(id, |d| {
                        if d.stage == Stage::Looking {
                            d.not_found(&e);
                        }
                    });
                    continue;
                }
            };
            if let Err((stage, why)) = self.hand_over(&d, found, engine).await {
                self.update(id, |d| {
                    if d.stage == Stage::Looking {
                        (d.stage, d.error) = (stage, Some(why));
                    }
                });
            }
        }
    }

    async fn hand_over(
        &self,
        d: &Download,
        found: Found,
        engine: &mut Option<Engine>,
    ) -> Result<(), (Stage, String)> {
        let failed = |e: String| (Stage::Failed, e);
        let io = |e: std::io::Error| (Stage::Failed, format!("could not use the folder: {e}"));
        std::fs::create_dir_all(&d.folder).map_err(io)?;
        let (settings, program, proxy) = {
            let s = self.state();
            (s.settings.clone(), s.program.clone(), s.proxy.clone())
        };
        let mut name = d.name.clone();
        if matches!(d.source, Source::Link(_)) {
            // aria2 writes in many places at once, and only its own notes tell where. Without
            // them, or if the file on the server is another one now, start over.
            let notes = d.folder.join(format!("{name}.aria2"));
            let same = d.size == found.size && d.tag == found.tag && found.resumable;
            if !(notes.exists() && same) {
                name = found.name.clone();
                empty(&d.folder).map_err(io)?;
            }
        }
        let size = found.size.or(d.size);
        let there = if d.is_magnet() { 0 } else { d.done };
        if let Some(size) = size
            && let Some(free) = self.free_space(&d.folder).await
            && size - there > free - SPARE
        {
            self.update(d.id, |d| d.size = Some(size));
            let why = "There is not enough space on this computer.".to_owned();
            return Err((Stage::Needs(Need::Space), why));
        }
        if engine.is_none() {
            let Some((binary, _)) = program else {
                return Err((Stage::Waiting, "aria2 is missing".into()));
            };
            let private = self.0.data.join("aria2");
            let program = Program {
                binary,
                proxy: proxy.clone(),
                private,
            };
            *engine = Some(Engine::start(&program).await.map_err(failed)?);
        }
        let Some(e) = engine else { return Ok(()) };
        let gid = random().map_err(|e| failed(e.to_string()))?;
        let mut relay = None;
        let file;
        let (what, options) = match &d.source {
            Source::Link(_) => {
                let n = if found.resumable {
                    settings.connections
                } else {
                    1
                };
                let web = found.url.starts_with("http");
                if web && found.browser.has_secrets() {
                    let r = Relay::start(found.clone(), proxy).await.map_err(io)?;
                    let plain = Browser::default();
                    let mut o = aria2::web_options(&r.url, &plain, &d.folder, &name, n);
                    // This address is on this computer.
                    o.insert("no-proxy".into(), "127.0.0.1".into());
                    (What::Address(&relay.insert(r).url), o)
                } else {
                    let (url, b) = (&found.url, &found.browser);
                    let o = aria2::web_options(url, b, &d.folder, &name, n);
                    (What::Address(url), o)
                }
            }
            Source::Magnet(m) => (What::Address(m), aria2::magnet_options(&d.folder)),
            Source::Torrent(text) => {
                let bytes = STANDARD.decode(text);
                file = bytes.map_err(|e| failed(e.to_string()))?;
                let taken = d.files.iter().enumerate().filter(|(_, p)| p.take);
                let taken: Vec<_> = taken.map(|(i, _)| i + 1).collect();
                let all = taken.len() == d.files.len();
                let taken = if all { vec![] } else { taken };
                let options = aria2::torrent_options(&d.folder, &taken, settings.ratio);
                (What::Torrent(&file), options)
            }
        };
        e.add(&gid, what, options).await.map_err(failed)?;
        let running = Running::Aria2 {
            gid,
            since: Instant::now(),
            _relay: relay,
        };
        self.state().running.insert(d.id, running);
        self.update(d.id, |d| {
            // One that was paused just now is taken from aria2 at the next look.
            if d.stage == Stage::Looking && !d.is_magnet() {
                d.stage = Stage::Downloading;
            }
            (d.name, d.size, d.tag) = (name, size, found.tag);
        });
        Ok(())
    }

    /// Starts a download that goes straight to its remote.
    fn send(&self, d: &Download, proxy: Proxy) -> Running {
        let (stop, stopped) = watch::channel(false);
        let (this, d) = (self.clone(), d.clone());
        self.0.runtime.spawn(async move {
            let Source::Link(url) = &d.source else { return };
            // Something of an earlier try, if the app was closed in the middle.
            if !this.discard_target(&d).await {
                this.state().running.remove(&d.id);
                let why = "could not remove what an earlier try left at the destination";
                this.update(d.id, |d| {
                    if d.stage == Stage::Looking {
                        (d.stage, d.error) = (Stage::Failed, Some(why.into()));
                    }
                });
                return;
            }
            this.update(d.id, |d| d.target = None);
            let direct = Direct {
                all: &this,
                id: d.id,
                proxy: &proxy,
                url,
                browser: &d.browser,
                to: &d.to,
                limit: slower(this.0.jobs.total_limit(), this.settings().limit),
            };
            let news = |n: News| {
                this.update(d.id, |d| match n {
                    News::Begins { target, name, size } => {
                        (d.target, d.name, d.size) = (Some(target), name, size);
                        if d.stage == Stage::Looking {
                            d.stage = Stage::Downloading;
                        }
                    }
                    News::Sent(done, speed) => (d.done, d.speed) = (done, speed),
                });
            };
            let end = direct.run(stopped, news).await;
            let gone = match (&end, this.get(d.id)) {
                (Err(_), Some(now)) => this.discard_target(&now).await,
                _ => true,
            };
            this.state().running.remove(&d.id);
            if let Ok((_, n)) = end {
                this.count(n, [if d.to.is_local() { 0 } else { n }, n], 1);
            }
            this.update(d.id, |d| {
                if gone {
                    d.target = None;
                }
                match end {
                    Ok((name, n)) => {
                        (d.stage, d.done, d.size) = (Stage::Done, n, Some(n));
                        (d.name, d.clean) = (name, true);
                    }
                    Err(_) if d.stage == Stage::Cancelled => {}
                    Err(End::Stopped) => (d.stage, d.done) = (Stage::Waiting, 0),
                    Err(End::Look(e)) => d.not_found(&e),
                    Err(End::Failed(e)) => {
                        (d.stage, d.error, d.done) = (Stage::Failed, Some(e), 0);
                    }
                }
            });
        });
        Running::Direct { stop }
    }

    /// Removes the beginning of a file at the destination. Whether nothing is left there.
    async fn discard_target(&self, d: &Download) -> bool {
        let Some(name) = &d.target else { return true };
        let most = d.size.unwrap_or(d.done);
        discard(&self.0.client, &d.to.join(name), most)
            .await
            .is_ok()
    }

    /// Removes what a direct download left at the destination, once that can be reached.
    fn discard_later(&self, d: &Download) {
        self.state().running.insert(d.id, Running::Discard);
        let (this, d) = (self.clone(), d.clone());
        self.0.runtime.spawn(async move {
            if this.discard_target(&d).await {
                this.update(d.id, |d| d.target = None);
            } else {
                for _ in 0..60 {
                    if this.state().closing {
                        break;
                    }
                    sleep(Duration::from_secs(1)).await;
                }
            }
            this.state().running.remove(&d.id);
            this.touch();
        });
    }

    /// Starts the move from the own folder to the remote.
    async fn upload(&self, d: &Download) -> Result<(), String> {
        let mut items = vec![];
        for entry in std::fs::read_dir(&d.folder)
            .map_err(|e| e.to_string())?
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Notes of aria2 about the file or folder beside them.
            let about = name.strip_suffix(".aria2").map(|n| d.folder.join(n));
            if about.is_some_and(|a| a.exists()) {
                std::fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
                continue;
            }
            let meta = entry.metadata().map_err(|e| e.to_string())?;
            // The rest of a folder follows the part that is there already.
            let begun = meta.is_dir() && d.target.as_ref() == Some(&name);
            let new = loop {
                if begun {
                    break name.clone();
                }
                match self.reserve(d.id, &d.to, &name, meta.is_dir()).await {
                    Ok(n) => break n,
                    // rclone starts again by itself.
                    Err(RcError::Connection(_)) => sleep(Duration::from_secs(2)).await,
                    Err(e) => return Err(e.to_string()),
                }
                if self.get(d.id).is_none_or(|d| d.stage != Stage::Uploading) {
                    return Ok(());
                }
            };
            if new != name {
                let to = d.folder.join(&new);
                std::fs::rename(entry.path(), to).map_err(|e| e.to_string())?;
            }
            items.push(Item {
                name: new,
                is_dir: meta.is_dir(),
                size: if meta.is_dir() { -1 } else { meta.len() as i64 },
            });
        }
        if items.is_empty() {
            // It was moved, and the transfer taken off the list before anyone looked.
            self.update(d.id, |d| (d.stage, d.clean) = (Stage::Done, true));
            return Ok(());
        }
        if let [one] = &items[..] {
            let name = one.name.clone();
            self.update(d.id, |d| d.name = name);
        }
        let from = Location::local(&d.folder);
        let spec = JobSpec::new(JobKind::Move, from, items, d.to.clone());
        // Fails rather than replaces something that appeared just now.
        let consent = Consent::NOTHING_REPLACED;
        let wanted = |d: &mut Download| d.stage == Stage::Uploading;
        if self.update(d.id, wanted) != Some(true) {
            return Ok(());
        }
        let r = match self.job(d) {
            Some(old) => self.0.jobs.submit_again(old.id, spec, consent),
            None => self.0.jobs.submit(spec, consent),
        };
        let job = r.map_err(|e| e.to_string())?;
        // It may have been stopped just now, when there was no transfer to stop yet.
        let moving = |d: &mut Download| {
            d.moving = d.stage == Stage::Uploading;
            d.moving
        };
        if self.update(d.id, moving) != Some(true) {
            self.0.jobs.stop(job);
        }
        Ok(())
    }

    /// Stops what is no longer wanted, and deletes folders that are not needed any more.
    async fn tidy(&self) {
        {
            let s = self.state();
            for (id, r) in &s.running {
                let d = s.list.iter().find(|d| d.id == *id);
                let wanted = d.is_some_and(|d| d.stage.is_running()) && !s.closing;
                match r {
                    Running::Direct { stop } if !wanted => drop(stop.send_replace(true)),
                    Running::Look(look) if !wanted || s.paused => look.abort(),
                    _ => {}
                }
            }
        }
        let mut stopped = vec![];
        self.state().running.retain(|id, r| {
            let ended = matches!(r, Running::Look(l) if l.is_finished());
            if ended {
                stopped.push(*id);
            }
            !ended
        });
        for id in stopped {
            self.update(id, |d| {
                if d.stage == Stage::Looking {
                    d.stage = Stage::Waiting;
                }
            });
        }
        let done: Vec<_> = {
            let s = self.state();
            s.list.iter().filter(|d| d.clean).cloned().collect()
        };
        for d in done {
            let busy = self.state().running.contains_key(&d.id);
            if busy || self.job(&d).is_some_and(|j| !j.state.is_finished()) {
                continue;
            }
            if d.direct && d.target.is_some() {
                let ready = matches!(*self.0.daemon.borrow(), DaemonState::Ready { .. });
                if ready && !self.state().closing {
                    self.discard_later(&d);
                }
                continue;
            }
            // Only ever a folder that was made for this one download.
            let ours = d.folder.file_name().and_then(|n| n.to_str());
            let ours = ours.is_some_and(|n| n.starts_with(&folder_name(d.id)));
            let gone = !ours || !d.folder.exists() || std::fs::remove_dir_all(&d.folder).is_ok();
            if gone {
                self.update(d.id, |d| d.clean = false);
            }
            if gone && d.hidden && self.0.store.delete_download(d.id).is_ok() {
                self.state().list.retain(|x| x.id != d.id);
                self.0.changed.send_modify(|n| *n += 1);
            }
        }
    }
}

fn folder_name(id: DownloadId) -> String {
    format!("remotarium-download-{id}")
}

fn empty(folder: &Path) -> std::io::Result<()> {
    std::fs::remove_dir_all(folder)?;
    std::fs::create_dir_all(folder)
}

/// The lower of two limits.
fn slower(a: Option<String>, b: Option<String>) -> Option<String> {
    let known = [a, b].into_iter().flatten().filter(|r| bytes(r) > 0);
    known.min_by_key(|r| bytes(r))
}

fn now() -> u64 {
    jiff::Timestamp::now().as_second().max(0) as u64
}

async fn work(inner: Weak<Inner>) {
    let (mut engine, mut limit) = (None, 0);
    let Some(mut jobs) = inner.upgrade().map(|i| i.jobs.changes()) else {
        return;
    };
    let Some(mut daemon) = inner.upgrade().map(|i| i.daemon.clone()) else {
        return;
    };
    loop {
        let Some(this) = inner.upgrade().map(Downloads) else {
            return;
        };
        this.tick(&mut engine, &mut limit).await;
        let (closing, busy) = {
            let s = this.state();
            let open = |d: &Download| d.stage.is_running() || d.clean;
            (s.closing, !s.running.is_empty() || s.list.iter().any(open))
        };
        if closing && this.state().running.is_empty() {
            if let Some(e) = engine.take() {
                e.stop().await;
            }
            this.0.closed.send_replace(true);
            return;
        }
        // Without holding on to it, so that it can end.
        let wake = this.0.wake.clone();
        drop(this);
        let pause = if busy { POLL } else { Duration::from_secs(30) };
        let early = if busy {
            Duration::from_millis(100)
        } else {
            Duration::ZERO
        };
        tokio::select! {
            () = sleep(pause) => {}
            () = async { wake.notified().await; sleep(early).await } => {}
            Ok(()) = jobs.changed() => {}
            Ok(()) = daemon.changed() => {}
        }
    }
}

impl Download {
    /// Complete or stopped, with nothing left to keep.
    pub fn is_over(&self) -> bool {
        matches!(self.stage, Stage::Done | Stage::Cancelled)
    }
    pub fn is_torrent(&self) -> bool {
        !matches!(self.source, Source::Link(_))
    }
    /// Something of it is on this computer.
    pub fn has_files(&self) -> bool {
        !self.direct && (self.done > 0 || self.fetched) && !self.is_over()
    }
    fn is_magnet(&self) -> bool {
        matches!(self.source, Source::Magnet(_))
    }
    fn lacks_secrets(&self) -> bool {
        self.private && !self.browser.has_secrets()
    }
    /// The size of all files that are taken.
    fn chosen(&self) -> i64 {
        self.files.iter().filter(|p| p.take).map(|p| p.size).sum()
    }

    fn after_restart(&mut self) {
        // What a direct download left is removed when it starts again.
        if matches!(self.stage, Stage::Looking | Stage::Downloading) {
            self.stage = Stage::Waiting;
        }
        if self.stage == Stage::Sharing {
            (self.stage, self.fetched) = (Stage::Uploading, true);
        }
        // Whatever the transfer did not finish is started again.
        self.moving = false;
        if self.direct && !self.stage.is_finished() {
            self.done = 0;
        }
        let open = matches!(self.stage, Stage::Waiting | Stage::Paused);
        if open && self.lacks_secrets() {
            self.stage = Stage::Needs(Need::SignIn);
            self.error = Some("Cookies and passwords are not saved. Enter them again.".into());
        }
    }

    fn not_found(&mut self, e: &LookError) {
        self.stage = match e {
            LookError::Page => Stage::Needs(Need::Page),
            LookError::Refused(_) => Stage::Needs(Need::SignIn),
            _ => Stage::Failed,
        };
        self.error = Some(e.to_string());
    }

    /// aria2 ended by itself while it worked on this. `alone` leaves no doubt about the cause.
    fn crashed(&mut self, alone: bool) {
        self.crashes += if alone { 2 } else { 1 };
        if self.stage == Stage::Sharing {
            (self.stage, self.fetched) = (Stage::Uploading, true);
        } else if self.crashes >= 3 && matches!(self.stage, Stage::Looking | Stage::Downloading) {
            self.stage = Stage::Failed;
            self.error = Some("aria2 stopped twice while it worked on this.".into());
        } else if matches!(self.stage, Stage::Looking | Stage::Downloading) {
            self.stage = Stage::Waiting;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_read_like_rclone_does() {
        for (text, n) in [
            ("5M", 5 << 20),
            ("1.5M", 3 << 19),
            ("300", 300 << 10),
            ("7B", 7),
        ] {
            assert_eq!(bytes(text), n, "{text}");
        }
        let some = |t: &str| Some(t.to_owned());
        assert_eq!(slower(some("5M"), some("600k")), some("600k"));
        assert_eq!(slower(None, some("1M")), some("1M"));
        assert_eq!(slower(None, None), None);
    }

    #[test]
    fn sources_are_recognised() {
        let mut b = Browser::default();
        let mut read = |t: &str| Source::read(t, &mut b);
        let m = read("magnet:?xt=urn:btih:abc&dn=My+Set%21").unwrap();
        assert_eq!(
            (m.name(), matches!(m, Source::Magnet(_))),
            ("My Set!".into(), true)
        );
        assert!(read("magnet:?xt=urn:btmh:abc").is_err());
        assert!(read("hello").is_err());
        let l = read("https://me:pw@e.com/a%20b.zip?x=1").unwrap();
        assert_eq!(l, Source::Link("https://e.com/a%20b.zip?x=1".into()));
        assert_eq!((l.name().as_str(), b.password.as_str()), ("a b.zip", "pw"));
    }
}
