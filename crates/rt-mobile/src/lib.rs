//! What the Android app needs of the engine, in a form that Kotlin can call.
//!
//! Places are texts such as `gdrive:Films/2026`. Everything runs on threads of our own, so
//! nothing here blocks the interface, except for the few calls that say so.
mod incoming;
mod names;

pub use incoming::{Mailbox, Parcel};
pub use names::Kind;

use rt_core::{
    advice::{advice, sentence},
    cli::{Password, Rclone},
    daemon::{Daemon, DaemonState},
    files::{FileError, FileOps},
    jobs::{Consent, Existing, Job, JobKind, JobManager, JobSpec, JobState},
    location::Location,
    rc::{Client, RcError, types::Entry as Found},
    safety::{Action, Item},
    store::Store,
    streams::Streams,
};
use std::{
    fmt::Display,
    future::Future,
    path::PathBuf,
    sync::{Arc, OnceLock},
};
use tokio::{runtime::Runtime, task::AbortHandle};

uniffi::setup_scaffolding!();

#[derive(Debug, Clone, PartialEq, thiserror::Error, uniffi::Error)]
pub enum Fault {
    /// Such as "The service can't be reached." For people.
    #[error("{text}")]
    Failed { text: String },
    /// A config file has a password.
    #[error("the file has a password")]
    Locked { wrong: bool },
}

impl Fault {
    pub(crate) fn new(raw: impl Display) -> Self {
        let raw = raw.to_string();
        let text = match advice(&raw) {
            // There is no sign-in on this device.
            Some(a) if a.contains("sign in again") => {
                "The sign-in is no longer valid. Sign in on your computer, then send this remote \
                 here again."
                    .into()
            }
            Some(a) => a.into(),
            None => sentence(&raw),
        };
        Self::Failed { text }
    }
}
impl From<RcError> for Fault {
    fn from(e: RcError) -> Self {
        Self::new(e)
    }
}
impl From<FileError> for Fault {
    fn from(e: FileError) -> Self {
        Self::new(e)
    }
}

type Result<T> = std::result::Result<T, Fault>;

/// Where Android keeps the parts of this app.
#[derive(uniffi::Record)]
pub struct Folders {
    /// The program, among the native libraries. Android runs nothing from elsewhere.
    pub rclone: String,
    pub private: String,
    pub cache: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Remote {
    pub name: String,
    /// rclone's name for the service, such as `drive`.
    pub service: String,
    pub place: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Entry {
    pub name: String,
    pub place: String,
    pub kind: Kind,
    /// -1 if unknown.
    pub size: i64,
    /// Milliseconds since 1970.
    pub modified: Option<i64>,
    /// How far a film was played, and how long it is, in milliseconds.
    pub seen: i64,
    pub length: i64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Playlist {
    /// Where to begin in `tracks`.
    pub start: i32,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Track {
    pub file: Entry,
    pub url: String,
    pub subtitles: Vec<Subtitles>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Subtitles {
    pub name: String,
    pub url: String,
}

const BEFORE: usize = 50;
const AFTER: usize = 150;

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct Amount {
    pub count: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum Progress {
    Waiting,
    Running,
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Download {
    pub id: i64,
    pub name: String,
    pub state: Progress,
    pub bytes: i64,
    pub total: i64,
    pub error: Option<String>,
}

/// Lives as long as the app, so that no thread that started rclone ends before.
fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| Runtime::new().expect("threads can be started"))
}

/// Runs on our own threads. Stops when Kotlin no longer waits for it.
pub(crate) async fn away<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    struct Stop(AbortHandle);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let task = runtime().spawn(work);
    let _stop = Stop(task.abort_handle());
    task.await.map_err(Fault::new)?
}

#[derive(uniffi::Object)]
pub struct Engine {
    daemon: Daemon,
    files: FileOps,
    streams: Streams,
    jobs: JobManager,
    store: Arc<Store>,
    pub(crate) rclone: Rclone,
    downloads: PathBuf,
}

#[uniffi::export]
impl Engine {
    /// Starts rclone. Reads a small database, so call it away from the interface.
    #[uniffi::constructor]
    pub fn start(folders: Folders) -> Result<Arc<Self>> {
        let _guard = runtime().enter();
        let (private, cache) = (PathBuf::from(folders.private), folders.cache);
        let downloads = private.join("downloads");
        for dir in [&downloads, &PathBuf::from(&cache)] {
            std::fs::create_dir_all(dir).map_err(Fault::new)?;
        }
        let set = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let rclone = Rclone {
            binary: folders.rclone.into(),
            config: Some(private.join("rclone.conf")),
            config_password: Password::default(),
            env: vec![
                set("RCLONE_CACHE_DIR", &cache),
                set("HOME", &private.to_string_lossy()),
                set("TMPDIR", &cache),
                // A TV that lost its network says so within seconds, not minutes.
                set("RCLONE_CONTIMEOUT", "15s"),
                set("RCLONE_TIMEOUT", "30s"),
                set("RCLONE_LOW_LEVEL_RETRIES", "2"),
                set("RCLONE_RETRIES", "2"),
            ],
            memory: private.join("two-way"),
        };
        let store = Arc::new(Store::open(&private.join("remotarium.db")).map_err(Fault::new)?);
        let daemon = Daemon::start(rclone.clone());
        let client = daemon.client();
        let jobs = JobManager::new(
            client.clone(),
            rclone.clone(),
            daemon.state(),
            store.clone(),
        );
        Ok(Arc::new(Self {
            files: FileOps(client.clone()),
            streams: Streams::new(client),
            jobs: jobs.map_err(Fault::new)?,
            daemon,
            store,
            rclone,
            downloads,
        }))
    }

    /// Returns once rclone answers.
    pub async fn ready(&self) -> Result<()> {
        let mut state = self.daemon.state();
        away(async move {
            let settled = |s: &DaemonState| {
                !matches!(s, DaemonState::Starting | DaemonState::Restarting { .. })
            };
            let now = state.wait_for(settled).await.map_err(Fault::new)?.clone();
            match now {
                DaemonState::Ready { .. } => Ok(()),
                DaemonState::Failed(why) => Err(Fault::new(why)),
                DaemonState::NeedsConfigPassword { wrong } => Err(Fault::Locked { wrong }),
                _ => Err(Fault::new("rclone was stopped")),
            }
        })
        .await
    }

    pub async fn remotes(&self) -> Result<Vec<Remote>> {
        let client = self.daemon.client();
        away(async move {
            let all = client.dump_config().await?;
            let remote = |(name, mut settings): (String, names::Settings)| Remote {
                place: Location::remote(&name).full(),
                service: settings.remove("type").unwrap_or_default(),
                name,
            };
            Ok(all.into_iter().map(remote).collect())
        })
        .await
    }

    /// Folders first. Numbers in names count as numbers.
    pub async fn list(&self, place: String) -> Result<Vec<Entry>> {
        let at = parse(&place)?;
        let (files, store) = (self.files.clone(), self.store.clone());
        away(async move {
            let entry = |f: Found| {
                let kind = Kind::of(&f.name, f.is_dir);
                let place = at.join(&f.name).full();
                let (seen, length) = match kind {
                    Kind::Video | Kind::Audio => names::position(&store, &place),
                    _ => (0, 0),
                };
                let time = f.mod_time.parse::<jiff::Timestamp>();
                Entry {
                    kind,
                    size: if f.is_dir { -1 } else { f.size },
                    modified: time.ok().map(|t| t.as_millisecond()),
                    name: f.name,
                    place,
                    seen,
                    length,
                }
            };
            let mut all: Vec<_> = files.list(&at).await?.into_iter().map(entry).collect();
            all.sort_by_cached_key(|e| (e.kind != Kind::Folder, names::order(&e.name)));
            Ok(all)
        })
        .await
    }

    /// An address on this device that plays the file. Nobody can guess it.
    pub async fn stream(&self, place: String) -> Result<String> {
        let (folder, name) = split(&place)?;
        let streams = self.streams.clone();
        away(async move { streams.url(&folder, &name).await.map_err(Fault::new) }).await
    }

    /// What to play when one opens this file: it, and the films or songs after and before it.
    pub async fn playlist(&self, place: String) -> Result<Playlist> {
        let (folder, _) = split(&place)?;
        let mut all = self.list(folder.full()).await?;
        let kind = Kind::of(parse(&place)?.name(), false);
        let (subtitles, rest): (Vec<_>, _) = all.drain(..).partition(|e| e.kind == Kind::Subtitles);
        all = rest;
        all.retain(|e| e.kind == kind);
        let gone = || Fault::new("file not found");
        let mut start = all.iter().position(|e| e.place == place).ok_or_else(gone)?;
        // Enough for an evening. Each address takes a moment.
        let first = start.saturating_sub(BEFORE);
        all.drain(..first);
        start -= first;
        all.truncate(start + AFTER);
        let streams = self.streams.clone();
        away(async move {
            let mut tracks = vec![];
            for file in all {
                let url = |name: String| {
                    let (streams, folder) = (streams.clone(), folder.clone());
                    async move { streams.url(&folder, &name).await.map_err(Fault::new) }
                };
                let mut texts = vec![];
                for t in &subtitles {
                    if kind == Kind::Video && names::belongs(&t.name, &file.name) {
                        texts.push(Subtitles {
                            name: t.name.clone(),
                            url: url(t.name.clone()).await?,
                        });
                    }
                }
                tracks.push(Track {
                    url: url(file.name.clone()).await?,
                    subtitles: texts,
                    file,
                });
            }
            Ok(Playlist {
                start: start as i32,
                tracks,
            })
        })
        .await
    }

    /// Where to go on with a film the next time. Quick enough to call from anywhere.
    pub fn remember(&self, place: String, seen: i64, length: i64) {
        names::remember(&self.store, &place, seen, length);
    }

    pub async fn rename(&self, place: String, is_folder: bool, name: String) -> Result<()> {
        let (from, item) = item(&place, is_folder)?;
        let (files, store) = (self.files.clone(), self.store.clone());
        away(async move {
            files.rename(&from, &item, name.trim()).await?;
            let (seen, length) = names::position(&store, &place);
            names::remember(&store, &place, 0, 0);
            names::remember(&store, &from.join(name.trim()).full(), seen, length);
            Ok(())
        })
        .await
    }

    /// How much is in a folder, for the question before deleting it.
    pub async fn measure(&self, place: String) -> Result<Amount> {
        let at = parse(&place)?;
        let files = self.files.clone();
        away(async move {
            let s = files.size(&at).await?;
            Ok(Amount {
                count: s.count,
                bytes: s.bytes,
            })
        })
        .await
    }

    /// Only after the person agreed.
    pub async fn delete(&self, place: String, is_folder: bool) -> Result<()> {
        let (from, item) = item(&place, is_folder)?;
        let (files, store) = (self.files.clone(), self.store.clone());
        away(async move {
            let action = Action::Delete {
                from,
                items: vec![item],
                everything: false,
            };
            let approved = action.approve("").map_err(Fault::new)?;
            if let Some(f) = files.delete(approved).await?.first() {
                return Err(Fault::new(&f.error));
            }
            names::remember(&store, &place, 0, 0);
            Ok(())
        })
        .await
    }

    /// The folder with everything that was downloaded.
    pub fn downloads_place(&self) -> String {
        Location::local(&self.downloads).full()
    }

    /// Copies to this device, into folders named as on the remote. So two files with the same
    /// name don't meet, and getting one again brings the newer version.
    pub fn download(&self, place: String, is_folder: bool) -> Result<()> {
        let (from, item) = item(&place, is_folder)?;
        if from.is_local() {
            return Err(Fault::new("this is on the device already"));
        }
        let mut to = Location::local(&self.downloads).join(from.root_name());
        if !from.is_root() {
            to = to.join(&from.path);
        }
        let mut spec = JobSpec::new(JobKind::Copy, from, vec![item], to);
        spec.existing = Existing::Overwrite;
        let started = self.jobs.submit(spec, Consent::Unchecked);
        started.map(|_| ()).map_err(Fault::new)
    }

    /// Newest first.
    pub fn downloads(&self) -> Vec<Download> {
        self.jobs.jobs().iter().map(download).collect()
    }
    pub fn stop_download(&self, id: i64) {
        self.jobs.stop(id);
    }
    /// Gets what is missing.
    pub async fn retry_download(&self, id: i64) -> Result<()> {
        let jobs = self.jobs.clone();
        away(async move {
            let spec = jobs.remaining(id).await.map_err(Fault::new)?;
            let again = jobs.submit_again(id, spec, Consent::Unchecked);
            again.map(|_| ()).map_err(Fault::new)
        })
        .await
    }
    /// Empties the list. The files stay.
    pub fn clear_downloads(&self) -> Result<()> {
        self.jobs.clear_finished().map_err(Fault::new)
    }

    /// Takes a remote from the list. Its files are not touched.
    pub async fn forget_remote(&self, name: String) -> Result<()> {
        let (client, streams) = (self.daemon.client(), self.streams());
        away(async move {
            client.delete_remote(&name).await?;
            let _ = client.raw("fscache/clear", Default::default()).await;
            streams.renew().await;
            Ok(())
        })
        .await
    }

    /// Ends rclone. The engine can't be used afterwards.
    pub async fn stop(&self) {
        let (streams, state) = (self.streams.clone(), self.daemon.state());
        let _ = away(async move {
            if matches!(*state.borrow(), DaemonState::Ready { .. }) {
                streams.stop_all().await;
            }
            Ok(())
        })
        .await;
        self.daemon.shutdown().await;
    }
}

impl Engine {
    pub(crate) fn client(&self) -> Client {
        self.daemon.client()
    }
    pub(crate) fn streams(&self) -> Streams {
        self.streams.clone()
    }
}

fn parse(place: &str) -> Result<Location> {
    Location::parse(place).ok_or_else(|| Fault::new("this is not a place"))
}
fn split(place: &str) -> Result<(Location, String)> {
    let at = parse(place)?;
    let folder = at.parent();
    let folder = folder.ok_or_else(|| Fault::new("this is not inside a folder"))?;
    Ok((folder, at.name().to_owned()))
}
fn item(place: &str, is_dir: bool) -> Result<(Location, Item)> {
    let (from, name) = split(place)?;
    let item = Item {
        name,
        is_dir,
        size: -1,
    };
    Ok((from, item))
}

fn download(job: &Job) -> Download {
    let items = &job.spec.items;
    let state = match job.state {
        // Only syncs ask, and there are none on a phone.
        JobState::Queued | JobState::Asking => Progress::Waiting,
        JobState::Starting | JobState::Running => Progress::Running,
        JobState::Succeeded => Progress::Done,
        JobState::Failed => Progress::Failed,
        JobState::Cancelled | JobState::Interrupted => Progress::Stopped,
    };
    let error = job.error.as_ref();
    let error = error.or_else(|| job.failures.first().map(|f| &f.error));
    Download {
        id: job.id,
        name: items.first().map(|i| i.name.clone()).unwrap_or_default(),
        state,
        bytes: job.stats.bytes,
        total: job.stats.total_bytes,
        error: error.map(|e| Fault::new(e).to_string()),
    }
}
