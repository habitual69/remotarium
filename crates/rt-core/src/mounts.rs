//! Remotes shown as drives or folders of this computer.
//!
//! rclone unmounts at once, even if files that were written to the drive still wait to be
//! uploaded. They stay in its cache until the same place is mounted again. So everything here
//! that unmounts first looks for waiting uploads, and says so if it can't tell.
use crate::{
    daemon::DaemonState,
    jobs::{NO_ANSWER, is_offline},
    location::Location,
    store::{Store, StoreError},
};
use rt_rc::{Client, RcError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{
    sync::watch,
    time::{Instant, sleep, timeout},
};

pub type MountId = i64;

const POLL: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(500);
/// How long a storage may take to answer before a mount counts as failed.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MountSpec {
    /// 0 until it is saved.
    #[serde(skip)]
    pub id: MountId,
    pub from: Location,
    pub target: Target,
    pub preset: Preset,
    pub read_only: bool,
    /// Mount when the app starts.
    pub at_start: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    /// A free drive letter, or a folder of our own where there are no letters.
    Auto,
    /// A drive like `X:` or a folder.
    Path(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    Browse,
    Stream,
    Edit,
}

impl Preset {
    fn options(self) -> Value {
        match self {
            Self::Browse => json!({ "CacheMode": "writes" }),
            // Players jump around in files and rarely expect new ones.
            Self::Stream => {
                json!({ "CacheMode": "full", "ReadAhead": "128M", "DirCacheTime": "1h" })
            }
            // Programs save in several steps. Waiting a little uploads only the result.
            Self::Edit => json!({ "CacheMode": "full", "WriteBack": "5s" }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MountState {
    Off,
    Mounting,
    /// `pending` counts files that wait to be uploaded. `None` means that rclone can't tell.
    On {
        at: String,
        pending: Option<u64>,
    },
    /// Waits for uploads first, unless told not to.
    Unmounting {
        at: String,
        pending: Option<u64>,
    },
    Failed(String),
}

impl MountState {
    /// Where the files are, while they are there.
    pub fn at(&self) -> Option<&str> {
        match self {
            Self::On { at, .. } | Self::Unmounting { at, .. } => Some(at),
            _ => None,
        }
    }
    pub fn is_on(&self) -> bool {
        self.at().is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mount {
    pub spec: MountSpec,
    pub state: MountState,
}

/// Where a mount goes that has no place of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct MountFolder {
    pub path: PathBuf,
    /// For programs of other users as well. A service needs this, because it runs as a user of
    /// its own, and on Windows nobody else sees its drive letters. Who may open `path` is up to
    /// that folder.
    pub for_all: bool,
}

impl MountFolder {
    /// Only for the person who uses this app.
    pub fn own(path: PathBuf) -> Self {
        let for_all = false;
        Self { path, for_all }
    }
}

/// Takes away what is left of a mount whose rclone was killed. Nothing can be opened or made at
/// that place before.
#[cfg(target_os = "linux")]
async fn clear(at: &Path) {
    const NOT_CONNECTED: i32 = 107;
    let Err(e) = tokio::fs::metadata(at).await else {
        return;
    };
    if e.raw_os_error() != Some(NOT_CONNECTED) {
        return;
    }
    for tool in ["fusermount3", "fusermount"] {
        let done = tokio::process::Command::new(tool)
            .arg("-uz")
            .arg(at)
            .status();
        if done.await.is_ok_and(|s| s.success()) {
            return;
        }
    }
}

struct Inner {
    client: Client,
    store: Arc<Store>,
    folders: MountFolder,
    mounts: Mutex<Vec<Mount>>,
    /// Places where something is being mounted or unmounted right now. Two mounts starting
    /// together would choose the same free letter, and one that starts while another ends
    /// could be struck off with it.
    busy: Mutex<HashSet<String>>,
    changed: watch::Sender<u64>,
}

/// Keeps others away from a place until it is dropped.
struct Turn {
    inner: Arc<Inner>,
    at: String,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut busy = self.inner.busy.lock().unwrap_or_else(|e| e.into_inner());
        busy.remove(&self.at);
    }
}

#[derive(Clone)]
pub struct Mounts(Arc<Inner>);

impl Mounts {
    /// Must run inside tokio. Mounts what is meant to be there at the start, and mounts
    /// everything again after rclone had to be restarted.
    pub fn new(
        client: Client,
        daemon: watch::Receiver<DaemonState>,
        store: Arc<Store>,
        folders: MountFolder,
    ) -> Result<Self, StoreError> {
        let saved = store.mounts()?.into_iter().map(|spec| Mount {
            spec,
            state: MountState::Off,
        });
        let this = Self(Arc::new(Inner {
            mounts: Mutex::new(saved.collect()),
            client,
            store,
            folders,
            busy: Mutex::default(),
            changed: watch::Sender::new(0),
        }));
        tokio::spawn(Self::follow(Arc::downgrade(&this.0), daemon));
        tokio::spawn(Self::watch(Arc::downgrade(&this.0)));
        Ok(this)
    }

    pub fn list(&self) -> Vec<Mount> {
        self.lock().clone()
    }
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    /// Adds or changes a mount. A change applies the next time it is mounted.
    pub fn save(&self, mut spec: MountSpec) -> Result<MountId, StoreError> {
        spec.id = self.0.store.save_mount(&spec)?;
        let id = spec.id;
        let mut all = self.lock();
        match all.iter_mut().find(|m| m.spec.id == id) {
            Some(m) => m.spec = spec,
            None => all.push(Mount {
                spec,
                state: MountState::Off,
            }),
        }
        drop(all);
        self.touch();
        Ok(id)
    }

    /// Forgets a mount that is off.
    pub fn remove(&self, id: MountId) -> Result<(), StoreError> {
        let off = |m: &Mount| matches!(m.state, MountState::Off | MountState::Failed(_));
        if self.lock().iter().any(|m| m.spec.id == id && off(m)) {
            self.0.store.delete_mount(id)?;
            self.lock().retain(|m| m.spec.id != id);
            self.touch();
        }
        Ok(())
    }

    pub async fn mount(&self, id: MountId) {
        self.mount_at(id, None).await;
    }

    /// Mounts what failed because there was no network. Must run inside tokio.
    pub fn again(&self) {
        let lost = |m: &Mount| matches!(&m.state, MountState::Failed(why) if is_offline(why));
        for m in self.list().into_iter().filter(lost) {
            let me = self.clone();
            tokio::spawn(async move { me.mount(m.spec.id).await });
        }
    }

    /// Whether the storage behind a mounted drive still answers it. The drive has its own
    /// connections, so others can work while these are dead.
    pub async fn answers(&self, id: MountId, patience: Duration) -> bool {
        let Some(at) = self.get(id).and_then(|m| m.state.at().map(str::to_owned)) else {
            return true;
        };
        let Ok(Some(fs)) = self.source(&at).await else {
            return true;
        };
        // Any answer counts, also that it can't be told apart from a stream of this folder.
        let read = self.0.client.raw("vfs/refresh", json!({ "fs": fs }));
        timeout(patience, read).await.is_ok()
    }

    /// `back_at` is where it was before rclone was restarted.
    async fn mount_at(&self, id: MountId, back_at: Option<String>) {
        let spec = {
            let mut all = self.lock();
            // rclone can't tell apart two mounts of one place, so it could not say whether
            // uploads are waiting.
            let Some(from) = all.iter().find(|m| m.spec.id == id).map(|m| &m.spec.from) else {
                return;
            };
            let twin = all.iter().find(|m| {
                m.spec.id != id
                    && m.spec.from == *from
                    && (m.state.is_on() || m.state == MountState::Mounting)
            });
            let twin = twin.map(|m| m.state.at().unwrap_or("another place").to_owned());
            let Some(m) = all.iter_mut().find(|m| m.spec.id == id) else {
                return;
            };
            let returning = back_at.is_some() && m.state == MountState::Mounting;
            if !returning && !matches!(m.state, MountState::Off | MountState::Failed(_)) {
                return;
            }
            m.state = match twin {
                Some(at) => MountState::Failed(format!("This folder is already mounted at {at}.")),
                None => MountState::Mounting,
            };
            (m.state == MountState::Mounting).then(|| m.spec.clone())
        };
        self.touch();
        let Some(spec) = spec else { return };
        // A drive needs a moment to go away after its rclone was killed.
        let mut tries = if back_at.is_some() { 10 } else { 1 };
        let state = loop {
            tries -= 1;
            match self.start(&spec, back_at.as_deref()).await {
                Ok(at) => {
                    break MountState::On {
                        at,
                        pending: Some(0),
                    };
                }
                Err(e) if tries == 0 || !e.contains("exists") => break MountState::Failed(e),
                Err(_) => sleep(Duration::from_secs(1)).await,
            }
        };
        self.set(id, state);
    }

    async fn start(&self, spec: &MountSpec, back_at: Option<&str>) -> Result<String, String> {
        // rclone neither mounts nor unmounts anything else during `mount/mount`.
        reach(&self.0.client, &spec.from).await?;
        let turn = match (back_at, &spec.target) {
            (Some(at), _) => self.turn(at).await,
            (None, Target::Path(p)) => self.turn(p).await,
            (None, Target::Auto) if cfg!(windows) && !self.0.folders.for_all => {
                self.free_letter().await?
            }
            (None, Target::Auto) => {
                let name = folder_name(spec.from.root_name(), spec.id);
                let at = self.0.folders.path.join(name);
                self.turn(&at.to_string_lossy()).await
            }
        };
        let at = turn.at.clone();
        // On Windows the last folder must not be there yet.
        let path = folder(&at);
        let make = match cfg!(windows) {
            true => path.parent().filter(|_| !at.ends_with(':')),
            false => Some(path.as_path()),
        };
        #[cfg(target_os = "linux")]
        clear(&path).await;
        if let Some(make) = make {
            let made = tokio::fs::create_dir_all(make).await;
            made.map_err(|e| format!("Could not create {at}: {e}"))?;
        }
        let mut vfs = spec.preset.options();
        vfs["ReadOnly"] = spec.read_only.into();
        let mut mount = json!({ "VolumeName": label(&spec.from) });
        if self.0.folders.for_all {
            mount["AllowOther"] = true.into();
            if cfg!(windows) {
                // Usually everybody there may change everything. This lets them only read.
                vfs["FilePerms"] = 0o644.into();
                vfs["DirPerms"] = 0o755.into();
            }
        }
        let body = json!({
            "fs": spec.from.full(),
            "mountPoint": at,
            "mountOpt": mount,
            "vfsOpt": vfs,
        });
        let reply = self.0.client.raw("mount/mount", body).await;
        let reply = reply.map_err(plain)?;
        let at = reply["mountPoint"].as_str().unwrap_or(&at).to_owned();
        // rclone answers a little before the drive is there.
        let root = folder(&at);
        let there = async {
            while tokio::fs::metadata(&root).await.is_err() {
                sleep(Duration::from_millis(100)).await;
            }
        };
        let _ = timeout(Duration::from_secs(15), there).await;
        Ok(at)
    }

    /// Waits until nothing else happens at this place.
    async fn turn(&self, at: &str) -> Turn {
        loop {
            if let Some(turn) = self.try_turn(at) {
                return turn;
            }
            sleep(Duration::from_millis(50)).await;
        }
    }
    fn try_turn(&self, at: &str) -> Option<Turn> {
        let mut busy = self.0.busy.lock().unwrap_or_else(|e| e.into_inner());
        busy.insert(at.to_owned()).then(|| Turn {
            inner: self.0.clone(),
            at: at.to_owned(),
        })
    }

    /// rclone can choose one itself, but before 1.74 it does not tell which.
    async fn free_letter(&self) -> Result<Turn, String> {
        for letter in ('D'..='Z').rev() {
            let at = format!("{letter}:");
            let Some(turn) = self.try_turn(&at) else {
                continue;
            };
            let root = tokio::fs::metadata(folder(&at)).await;
            // Any other error is a drive that is there, such as one without a disc.
            if root.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                return Ok(turn);
            }
        }
        Err("Every drive letter is in use.".into())
    }

    /// How many files wait to be uploaded, asked anew. `None` if rclone can't tell.
    pub async fn pending(&self, id: MountId) -> Option<u64> {
        let at = self.get(id)?.state.at()?.to_owned();
        let mut found = self.ask(&at).await;
        if let Ok(Some(Some(0))) = found {
            // rclone notices a closed file a few hundredths of a second later.
            sleep(Duration::from_millis(300)).await;
            found = self.ask(&at).await;
        }
        match found {
            Ok(Some(n)) => n,
            // No longer mounted.
            Ok(None) => Some(0),
            Err(_) => None,
        }
    }

    /// rclone's own name for what is mounted there, if anything.
    async fn source(&self, at: &str) -> Result<Option<String>, RcError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Point {
            fs: String,
            mount_point: String,
        }
        let mut reply = self.0.client.raw("mount/listmounts", json!({})).await?;
        let points: Option<Vec<Point>> = serde_json::from_value(reply["mountPoints"].take())
            .map_err(|e| RcError::Decode(e.to_string()))?;
        let mut points = points.unwrap_or_default().into_iter();
        Ok(points.find(|p| p.mount_point == at).map(|p| p.fs))
    }

    /// The outer `None` means that nothing is mounted there any more.
    async fn ask(&self, at: &str) -> Result<Option<Option<u64>>, RcError> {
        let Some(fs) = self.source(at).await? else {
            return Ok(None);
        };
        // Fails if a stream has the same folder open.
        let stats = self.0.client.raw("vfs/stats", json!({ "fs": fs }));
        let Ok(stats) = stats.await else {
            return Ok(Some(None));
        };
        let cache = &stats["diskCache"];
        if cache.is_null() {
            return Ok(Some(Some(0)));
        }
        let count = |key: &str| cache[key].as_u64();
        let sum = count("uploadsInProgress").zip(count("uploadsQueued"));
        Ok(Some(sum.map(|(a, b)| a + b)))
    }

    /// Unmounts at once. Uploads that still wait go on when this is mounted again.
    pub async fn unmount(&self, id: MountId) -> Result<(), String> {
        let Some(at) = self.get(id).and_then(|m| m.state.at().map(str::to_owned)) else {
            return Ok(());
        };
        let _turn = self.turn(&at).await;
        let fs = self.source(&at).await.ok().flatten();
        let body = json!({ "mountPoint": at });
        let stop = self.0.client.raw("mount/unmount", body);
        let result = match timeout(Duration::from_secs(15), stop).await {
            Err(_) => Err("rclone did not answer in time.".into()),
            Ok(Err(e)) => match self.ask(&at).await {
                // It went away on its own.
                Ok(None) => Ok(()),
                _ => Err(e.to_string()),
            },
            Ok(Ok(_)) => Ok(()),
        };
        if result.is_ok() {
            let _ = timeout(Duration::from_secs(5), self.gone(&at, fs)).await;
            // Last, rclone strikes this letter off its list, even if it belongs to a new
            // mount by then. It does not tell when, but it takes only a few milliseconds.
            sleep(SETTLE).await;
            let ours = Path::new(&at).starts_with(&self.0.folders.path);
            if ours && !cfg!(windows) {
                let _ = tokio::fs::remove_dir(&at).await;
            }
            self.set(id, MountState::Off);
        } else {
            let pending = None;
            self.set(id, MountState::On { at, pending });
        }
        result
    }

    /// Waits until rclone has let go.
    async fn gone(&self, at: &str, fs: Option<String>) {
        let pause = || sleep(Duration::from_millis(50));
        if cfg!(windows) {
            while tokio::fs::metadata(folder(at)).await.is_ok() {
                pause().await;
            }
        }
        let fs = fs.map(Value::from);
        while let Ok(list) = self.0.client.raw("vfs/list", json!({})).await {
            let open = list["vfses"].as_array();
            if !open.is_some_and(|all| all.iter().any(|v| Some(v) == fs.as_ref())) {
                return;
            }
            pause().await;
        }
    }

    /// Unmounts as soon as nothing waits to be uploaded.
    pub async fn unmount_when_done(&self, id: MountId) -> Result<(), String> {
        loop {
            let pending = self.pending(id).await;
            {
                let mut all = self.lock();
                let m = all.iter_mut().find(|m| m.spec.id == id);
                let Some((m, at)) = m.and_then(|m| {
                    let at = m.state.at()?.to_owned();
                    Some((m, at))
                }) else {
                    return Ok(());
                };
                m.state = MountState::Unmounting { at, pending };
            }
            self.touch();
            if pending == Some(0) {
                return self.unmount(id).await;
            }
            sleep(Duration::from_millis(500)).await;
        }
    }

    /// Unmounts everything at once, for quitting. Reports each by its name.
    pub async fn unmount_all(&self) -> Vec<(String, Result<(), String>)> {
        let on = self.list().into_iter().filter(|m| m.state.is_on());
        let each = on.map(|m| {
            let this = self.clone();
            let work = tokio::spawn(async move { this.unmount(m.spec.id).await });
            (m.spec.from.display(), work)
        });
        let mut done = vec![];
        for (name, work) in each.collect::<Vec<_>>() {
            let r = work.await.unwrap_or_else(|e| Err(e.to_string()));
            done.push((name, r));
        }
        done
    }

    /// Mounts at the start, and again whenever rclone comes back.
    async fn follow(this: std::sync::Weak<Inner>, mut daemon: watch::Receiver<DaemonState>) {
        let is_ready = |s: &DaemonState| matches!(s, DaemonState::Ready { .. });
        let mut wanted: Vec<(MountId, Option<String>)> = {
            let Some(inner) = this.upgrade() else { return };
            let all = Self(inner).list().into_iter();
            all.filter(|m| m.spec.at_start)
                .map(|m| (m.spec.id, None))
                .collect()
        };
        loop {
            let over = |s: &DaemonState| matches!(s, DaemonState::Failed(_) | DaemonState::Stopped);
            let next = daemon.wait_for(|s| is_ready(s) || over(s)).await;
            let Ok(ready) = next.map(|s| is_ready(&s)) else {
                return;
            };
            let Some(inner) = this.upgrade() else { return };
            if !ready {
                let me = Self(inner);
                wanted.retain(|(id, at)| {
                    if at.is_some() {
                        let why = "rclone stopped, so this is no longer mounted.";
                        me.set(*id, MountState::Failed(why.into()));
                    }
                    // What should be there at the start still may.
                    at.is_none()
                });
                drop(me);
                if daemon.wait_for(is_ready).await.is_err() {
                    return;
                }
                continue;
            }
            for (id, at) in wanted.drain(..) {
                let me = Self(inner.clone());
                tokio::spawn(async move { me.mount_at(id, at).await });
            }
            drop(inner);
            let lost = daemon.wait_for(|s| !is_ready(s)).await.map(|s| s.clone());
            let (Ok(lost), Some(inner)) = (lost, this.upgrade()) else {
                return;
            };
            let me = Self(inner);
            for m in me.lock().iter_mut() {
                if let Some(at) = m.state.at() {
                    wanted.push((m.spec.id, Some(at.to_owned())));
                    m.state = match lost {
                        DaemonState::Stopped => MountState::Off,
                        _ => MountState::Mounting,
                    };
                }
            }
            me.touch();
        }
    }

    /// Keeps the number of waiting uploads up to date while something is mounted.
    async fn watch(this: std::sync::Weak<Inner>) {
        loop {
            sleep(POLL).await;
            let Some(inner) = this.upgrade() else { return };
            let me = Self(inner);
            let begun = Instant::now();
            for m in me.list() {
                let MountState::On { at, .. } = m.state else {
                    continue;
                };
                let Ok(found) = me.ask(&at).await else {
                    // Not answering, or just gone. `follow` handles that.
                    continue;
                };
                let state = match found {
                    Some(pending) => MountState::On {
                        at: at.clone(),
                        pending,
                    },
                    // Unmounted by the system or another program.
                    None => MountState::Off,
                };
                let mut all = me.lock();
                let same = |x: &&mut Mount| {
                    x.spec.id == m.spec.id
                        && matches!(&x.state, MountState::On { at: a, .. } if *a == at)
                };
                if let Some(x) = all.iter_mut().find(same).filter(|x| x.state != state) {
                    x.state = state;
                    drop(all);
                    me.touch();
                }
            }
            drop(me);
            // Slow answers must not keep rclone busy all the time.
            sleep(begun.elapsed()).await;
        }
    }

    fn get(&self, id: MountId) -> Option<Mount> {
        self.lock().iter().find(|m| m.spec.id == id).cloned()
    }
    fn set(&self, id: MountId, state: MountState) {
        if let Some(m) = self.lock().iter_mut().find(|m| m.spec.id == id) {
            m.state = state;
        }
        self.touch();
    }
    fn lock(&self) -> MutexGuard<'_, Vec<Mount>> {
        self.0.mounts.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn touch(&self) {
        self.0.changed.send_modify(|n| *n += 1);
    }
}

/// The driver that mounting needs, and where to get it, if it does not seem to be installed.
pub fn missing_driver() -> Option<(&'static str, &'static str)> {
    let there = |p: &str| Path::new(p).exists();
    if cfg!(windows) {
        let base = std::env::var_os("ProgramFiles(x86)").unwrap_or_default();
        let found = Path::new(&base).join("WinFsp/bin").exists();
        (!found).then_some(("WinFsp", "https://winfsp.dev/rel/"))
    } else if cfg!(target_os = "macos") {
        let found =
            there("/Library/Filesystems/macfuse.fs") || there("/usr/local/lib/libfuse-t.dylib");
        (!found).then_some(("macFUSE", "https://macfuse.github.io/"))
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let found = std::env::split_paths(&path)
            .any(|d| d.join("fusermount3").exists() || d.join("fusermount").exists());
        (!found).then_some(("FUSE", "https://rclone.org/commands/rclone_mount/"))
    }
}

/// `X:` alone means the current folder of that drive, not its top.
pub fn folder(at: &str) -> PathBuf {
    if cfg!(windows) && at.ends_with(':') {
        return format!("{at}\\").into();
    }
    at.into()
}

/// Where a mount goes that has no letter. The disk of this computer is called `/`, which must
/// not become a part of the path.
fn folder_name(root: &str, id: MountId) -> String {
    let kept: String = root.chars().filter(|c| !r"/\:".contains(*c)).collect();
    match kept.trim_matches(['.', ' ']) {
        "" => format!("disk-{id}"),
        name => format!("{name}-{id}"),
    }
}

/// The name of the drive in the file manager. Windows allows 32 characters and few signs.
fn label(from: &Location) -> String {
    let name = if from.is_root() {
        from.root_name().to_owned()
    } else {
        format!("{} {}", from.root_name(), from.name())
    };
    let ok = |c: char| c.is_alphanumeric() || " -_.()".contains(c);
    let kept = name.chars().map(|c| if ok(c) { c } else { ' ' });
    kept.take(32).collect::<String>().trim().to_owned()
}

/// Connects to a storage, which rclone then remembers. Mounts and shares do this first,
/// because one that does not answer would hold up all others.
pub(crate) async fn reach(client: &Client, from: &Location) -> Result<(), String> {
    let reached = client.raw("operations/fsinfo", json!({ "fs": from.full() }));
    match timeout(PATIENCE, reached).await {
        Ok(reached) => reached.map(drop).map_err(plain),
        Err(_) => Err(NO_ANSWER.into()),
    }
}

/// What rclone says, without how we asked.
fn plain(e: RcError) -> String {
    match e {
        RcError::Api { message, .. } => message,
        e => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mount_stays_in_its_folder() {
        assert_eq!(folder_name("gdrive", 3), "gdrive-3");
        assert_eq!(folder_name("My drive", 3), "My drive-3");
        for root in ["/", "..", "", r"\\"] {
            assert_eq!(folder_name(root, 1), "disk-1");
        }
        assert_eq!(folder_name("C:", 1), "C-1");
    }
}
