//! Runs saved tasks as soon as files change in the folders that they read.
//!
//! This computer tells when something happens in a folder. rclone can't ask that of cloud
//! storage, so those folders are listed again and again. Either way the list of files
//! decides, not the message, so what a task changed itself does not start it again.
use crate::{
    daemon::DaemonState,
    jobs::{JobKind, JobManager, JobSpec},
    location::Location,
    options::{Catalog, OptionError, Request},
    preview,
    reconnect::Return,
    schedule::{Look, came_back, start},
    store::Store,
    tasks::{Task, TaskId},
};
use jiff::ZonedDateTime;
use notify::{RecursiveMode, Watcher as _};
use rt_rc::{Client, RcError, types::Entry};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{Notify, watch},
    task::AbortHandle,
    time::{sleep, timeout},
};

/// How often to look which tasks there are.
const TURN: Duration = Duration::from_secs(3);
/// Files that are the same for this long are complete.
const QUIET: Duration = Duration::from_secs(2);
/// Then it runs anyway. Some files are never at rest, and others should not wait for them.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
/// A folder here is listed this often even if nothing was heard, as network drives may be mute.
const SAFETY: Duration = Duration::from_secs(10 * 60);
/// Enough new files to see whether some are still being written.
const SAMPLE: usize = 1000;

/// Why a folder can't be looked at, by task.
pub type Troubles = HashMap<TaskId, String>;

pub struct Watcher(Arc<Inner>);

struct Inner {
    store: Arc<Store>,
    jobs: JobManager,
    client: Client,
    daemon: watch::Receiver<DaemonState>,
    troubles: watch::Sender<Troubles>,
    returns: Option<watch::Receiver<Return>>,
    minute: Duration,
}

struct Going(AbortHandle);

impl Drop for Going {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Watcher {
    pub fn new(
        store: Arc<Store>,
        jobs: JobManager,
        client: Client,
        daemon: watch::Receiver<DaemonState>,
    ) -> Self {
        Self(Arc::new(Inner {
            store,
            jobs,
            client,
            daemon,
            troubles: watch::Sender::default(),
            returns: None,
            minute: Duration::from_secs(60),
        }))
    }

    /// Lets tests wait less. For a new one.
    pub fn with_minute(mut self, minute: Duration) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.0) {
            inner.minute = minute;
        }
        self
    }

    /// Looks again at once when the network is there again. For a new one.
    pub fn on_return(mut self, returns: watch::Receiver<Return>) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.0) {
            inner.returns = Some(returns);
        }
        self
    }

    pub fn troubles(&self) -> watch::Receiver<Troubles> {
        self.0.troubles.subscribe()
    }

    /// Follows all tasks that run on changes, until it is dropped.
    pub async fn run(self) {
        let mut going: HashMap<TaskId, (Task, Going)> = HashMap::new();
        loop {
            // Tried again soon if the data can't be read.
            if let Ok(tasks) = self.0.store.tasks() {
                let today = ZonedDateTime::now().date();
                let wanted = tasks.into_iter().filter(|t| {
                    let s = t.schedule.as_ref().filter(|s| s.covers(&t.spec));
                    s.is_some_and(|s| {
                        s.watches().is_some() && s.starts().is_none_or(|day| day <= today)
                    })
                });
                let wanted: HashMap<_, _> = wanted.map(|t| (t.id, t)).collect();
                going.retain(|id, (old, _)| wanted.get(id).is_some_and(|t| *old == lasting(t)));
                for (id, task) in wanted {
                    going.entry(id).or_insert_with(|| {
                        self.0.trouble(id, None);
                        let same = lasting(&task);
                        let follow = tokio::spawn(self.0.clone().follow(task));
                        (same, Going(follow.abort_handle()))
                    });
                }
                self.0.troubles.send_if_modified(|all| {
                    let before = all.len();
                    all.retain(|id, _| going.contains_key(id));
                    all.len() != before
                });
            }
            sleep(TURN).await;
        }
    }
}

/// A task without what changes by itself.
fn lasting(task: &Task) -> Task {
    let mut task = task.clone();
    task.last_run = None;
    task.name.clear();
    if let Some(s) = &mut task.schedule {
        (s.seen, s.known) = (0, None);
    }
    task
}

impl Inner {
    fn trouble(&self, id: TaskId, new: Option<String>) {
        self.troubles.send_if_modified(|all| {
            if all.get(&id) == new.as_ref() {
                return false;
            }
            match new {
                Some(text) => all.insert(id, text),
                None => all.remove(&id),
            };
            true
        });
    }

    /// Waits until no run of this task goes on.
    async fn idle(&self, id: TaskId) {
        let mut changes = self.jobs.changes();
        loop {
            changes.borrow_and_update();
            let jobs = self.jobs.jobs();
            if !(jobs.iter()).any(|j| j.spec.task == Some(id) && !j.state.is_finished()) {
                return;
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    async fn follow(self: Arc<Self>, task: Task) {
        let watched = task.schedule.clone();
        let Some((schedule, often)) = watched.and_then(|s| s.watches().map(|n| (s, n))) else {
            return;
        };
        let (id, spec) = (task.id, &task.spec);
        let sides = sides(spec);
        let mut billed = None;
        let mut request = None;
        let mut known: Option<Vec<Files>> = None;
        let mut saved = schedule.known.clone();
        let mut returns = self.returns.clone();
        loop {
            self.idle(id).await;
            let mut daemon = self.daemon.clone();
            let ready = daemon.wait_for(|s| matches!(s, DaemonState::Ready { .. }));
            if ready.await.is_err() {
                return;
            }
            // Before looking, so that nothing is missed in between.
            let bell = Bell::new(spec, &sides);
            let began = Instant::now();
            let seen = match self
                .look(spec, &sides, &mut request, known.as_deref())
                .await
            {
                Ok(seen) => seen,
                Err(e) => {
                    self.trouble(id, e.told(&sides));
                    tokio::select! {
                        () = bell.wait(self.minute / 2) => {}
                        _ = came_back(&mut returns, self.minute) => {}
                    }
                    continue;
                }
            };
            self.trouble(id, None);
            let took = began.elapsed();
            let run = match (&known, &saved) {
                (Some(old), _) => matters(spec.kind, old, &seen.files),
                // Nothing to do yet with an empty folder.
                _ if seen.files.iter().all(Files::is_empty) => false,
                (None, None) => true,
                (None, Some(old)) => schedule.catch_up && *old != digest(&seen.files),
            };
            if !run {
                let now = digest(&seen.files);
                if saved.as_ref() != Some(&now) && self.store.task_known(id, &now).is_ok() {
                    saved = Some(now);
                }
                known = Some(seen.files);
                let every = match sides.iter().all(Location::is_local) {
                    true => SAFETY,
                    false => {
                        if billed.is_none() && often == Look::Soon {
                            billed = self.is_billed(&sides).await;
                        }
                        pause(often, self.minute, took, billed.unwrap_or(false))
                    }
                };
                tokio::select! {
                    () = bell.wait(every) => {}
                    _ = came_back(&mut returns, every) => {}
                }
                // Folders where something always happens must not keep the computer busy.
                sleep((took * 5).max(Duration::from_millis(500))).await;
                continue;
            }
            let before = match sides.iter().any(Location::is_local) {
                true => {
                    let old = known.as_deref();
                    match self.at_rest(spec, &sides, &mut request, old, seen).await {
                        Ok(files) => files,
                        Err(_) => continue,
                    }
                }
                false => seen.files,
            };
            if !start(&self.jobs, &task, &schedule, None) {
                continue;
            }
            self.idle(id).await;
            // Also after a failure. It would only fail again until something changes, and
            // without a network the clock tries again.
            known = Some(match &before[..] {
                [_, _] => match self.look(spec, &sides, &mut request, None).await {
                    Ok(after) => explained(&before, after.files),
                    Err(_) => before,
                },
                _ => before,
            });
        }
    }

    /// Whether one of these places is a bucket, where each look costs money.
    async fn is_billed(&self, sides: &[Location]) -> Option<bool> {
        for side in sides.iter().filter(|s| !s.is_local()) {
            let info = self.client.info(&side.fs).await.ok()?;
            if info.features.get("BucketBased") == Some(&true) {
                return Some(true);
            }
        }
        Some(false)
    }

    /// Looks until files are no longer being written.
    async fn at_rest(
        &self,
        spec: &JobSpec,
        sides: &[Location],
        request: &mut Option<Request>,
        known: Option<&[Files]>,
        mut seen: Seen,
    ) -> Result<Vec<Files>, Trouble> {
        let began = Instant::now();
        let mut pause = QUIET;
        while began.elapsed() < PATIENCE {
            sleep(pause).await;
            let now = self.look(spec, sides, request, known).await?;
            let same = now.files == seen.files;
            seen = now;
            if same && !in_use(std::mem::take(&mut seen.fresh)).await {
                break;
            }
            pause = (pause * 3 / 2).min(Duration::from_secs(20));
        }
        Ok(seen.files)
    }

    /// Lists the files that the task would read.
    async fn look(
        &self,
        spec: &JobSpec,
        sides: &[Location],
        request: &mut Option<Request>,
        known: Option<&[Files]>,
    ) -> Result<Seen, Trouble> {
        if request.is_none() {
            let (mut config, filter) = match spec.options.is_empty() {
                true => Request::default(),
                false => {
                    let catalog = Catalog::load(&self.client).await?;
                    catalog.confirmed(&self.client, &spec.options).await?
                }
            };
            // S3 and similar would be asked about every single file otherwise.
            config.insert("UseServerModTime".into(), true.into());
            *request = Some((config, filter));
        }
        let request = request.clone().unwrap_or_default();
        let mut seen = Seen::default();
        for (i, side) in sides.iter().enumerate() {
            let mut files = Files::new();
            let known = known.and_then(|k| k.get(i));
            for (path, entry) in self.files(spec, side, &request).await? {
                let (key, state) = (hash(&path), State::of(&entry));
                let new = known.is_none_or(|k| k.get(&key) != Some(&state));
                if side.is_local() && new && seen.fresh.len() < SAMPLE {
                    seen.fresh.push(Path::new(&side.full()).join(&path));
                }
                files.insert(key, state);
            }
            seen.files.push(files);
        }
        Ok(seen)
    }

    async fn files(
        &self,
        spec: &JobSpec,
        side: &Location,
        request: &Request,
    ) -> Result<Vec<(String, Entry)>, RcError> {
        let mut found = vec![];
        if spec.is_whole() {
            found = preview::list_there(&self.client, side, true, request).await?;
        }
        for item in &spec.items {
            if !item.is_dir {
                let there = self.client.stat(&side.full(), &item.name).await?;
                found.extend(there.map(|e| (item.name.clone(), e)));
                continue;
            }
            let at = side.join(&item.name);
            match preview::list_there(&self.client, &at, true, request).await {
                Ok(inside) => {
                    let inside = inside.into_iter();
                    found.extend(inside.map(|(p, e)| (format!("{}/{p}", item.name), e)));
                }
                // Such as after it was moved.
                Err(RcError::NotFound(_)) => {}
                Err(e) => return Err(e),
            }
        }
        found.retain(|(_, e)| !e.is_dir);
        Ok(found)
    }
}

/// How long to wait before cloud storage is listed again. `took` is how long that takes.
fn pause(often: Look, minute: Duration, took: Duration, billed: bool) -> Duration {
    let most = minute * 5;
    match often {
        Look::Minutes(n) => minute * u32::from(n),
        Look::Soon if billed => most,
        Look::Soon => (took * 20).clamp(minute / 4, most),
    }
}

/// The folders whose changes count.
pub fn sides(spec: &JobSpec) -> Vec<Location> {
    match spec.kind {
        JobKind::TwoWay => vec![spec.from.clone(), spec.to.clone()],
        _ => vec![spec.from.clone()],
    }
}

#[derive(Debug, thiserror::Error)]
enum Trouble {
    #[error(transparent)]
    Rclone(#[from] RcError),
    #[error(transparent)]
    Option(#[from] OptionError),
}

impl Trouble {
    /// `None` if it is over in a moment.
    fn told(&self, sides: &[Location]) -> Option<String> {
        match self {
            Self::Rclone(RcError::Connection(_)) => None,
            Self::Rclone(RcError::NotFound(_)) => {
                let names: Vec<_> = sides.iter().map(Location::display).collect();
                Some(format!("{} is not there", names.join(" or ")))
            }
            e => Some(e.to_string()),
        }
    }
}

/// Files by their path. Only hashes are kept, as there can be a million of them.
type Files = HashMap<u128, State>;

#[derive(Debug, Clone, Copy, PartialEq)]
struct State {
    size: i64,
    time: u128,
}

impl State {
    fn of(e: &Entry) -> Self {
        Self {
            size: e.size,
            time: hash(&e.mod_time),
        }
    }
}

#[derive(Default)]
struct Seen {
    files: Vec<Files>,
    /// New ones on this computer, though not all if there are many.
    fresh: Vec<PathBuf>,
}

fn hash(text: &str) -> u128 {
    let mut first = [0; 16];
    first.copy_from_slice(&Sha256::digest(text)[..16]);
    u128::from_le_bytes(first)
}

/// Changes with any file, but not with their order.
fn digest(sides: &[Files]) -> String {
    let one = |i: usize, key: &u128, s: &State| hash(&format!("{i} {key} {} {}", s.size, s.time));
    let all = sides.iter().enumerate();
    let sum = all.flat_map(|(i, files)| files.iter().map(move |(k, s)| one(i, k, s)));
    format!("{:032x}", sum.fold(0, u128::wrapping_add))
}

/// Whether a run would have something to do that it had not before. Only a sync cares for
/// files that are gone.
fn matters(kind: JobKind, old: &[Files], new: &[Files]) -> bool {
    old.iter().zip(new).any(|(old, new)| {
        let added = new.iter().any(|(k, s)| old.get(k) != Some(s));
        added || (kind.is_sync() && old.keys().any(|k| !new.contains_key(k)))
    })
}

/// What a two-way sync has dealt with. `after` also has what the sync itself changed, which
/// the other side had `before`. The rest was changed by somebody meanwhile, so it is left as
/// it was, and counts as new.
fn explained(before: &[Files], after: Vec<Files>) -> Vec<Files> {
    let [a, b] = before else {
        return after;
    };
    let sides = after.into_iter().zip([(a, b), (b, a)]);
    let known = sides.map(|(now, (here, there))| {
        let mut known = now.clone();
        for (key, state) in &now {
            let old = here.get(key);
            let copied = there.get(key).is_some_and(|s| s.size == state.size);
            if old == Some(state) || copied {
                continue;
            }
            match old {
                Some(old) => known.insert(*key, *old),
                None => known.remove(key),
            };
        }
        for (key, old) in here {
            if !now.contains_key(key) && there.contains_key(key) {
                known.insert(*key, *old);
            }
        }
        known
    });
    known.collect()
}

/// Whether a program still holds one of these files, as while it is copied into the folder.
async fn in_use(files: Vec<PathBuf>) -> bool {
    let look = move || {
        let held = |p: &PathBuf| {
            let e = std::fs::File::open(p).err().and_then(|e| e.raw_os_error());
            // Sharing and lock violations. Other systems have no such thing.
            cfg!(windows) && matches!(e, Some(32 | 33))
        };
        files.iter().any(held)
    };
    tokio::task::spawn_blocking(look).await.unwrap_or(false)
}

/// Rings when something happens in the folders on this computer.
struct Bell {
    rung: Arc<Notify>,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Bell {
    fn new(spec: &JobSpec, sides: &[Location]) -> Self {
        let rung = Arc::new(Notify::new());
        let ring = rung.clone();
        let heard = move |e: notify::Result<notify::Event>| {
            // Errors mean that something may have been missed.
            if !e.is_ok_and(|e| e.kind.is_access()) {
                ring.notify_one();
            }
        };
        let local = sides.iter().filter(|s| s.is_local());
        let mut watcher = None;
        for side in local {
            let Some(w) = watcher
                .get_or_insert_with(|| notify::recommended_watcher(heard.clone()).ok())
                .as_mut()
            else {
                break;
            };
            let names = spec.items.iter().map(|i| side.join(&i.name));
            let all = match spec.is_whole() {
                true => vec![side.clone()],
                false => names.collect(),
            };
            for at in all {
                // Without it, the regular look finds the change.
                let _ = w.watch(Path::new(&at.full()), RecursiveMode::Recursive);
            }
        }
        Self {
            rung,
            _watcher: watcher.flatten(),
        }
    }

    async fn wait(&self, most: Duration) {
        let _ = timeout(most, self.rung.notified()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(all: &[(&str, i64, &str)]) -> Files {
        let one = |(path, size, time): &(&str, i64, &str)| {
            let (size, time) = (*size, hash(time));
            (hash(path), State { size, time })
        };
        all.iter().map(one).collect()
    }

    #[test]
    fn only_a_sync_cares_for_what_is_gone() {
        let two = [files(&[("a", 1, "1"), ("b", 1, "1")])];
        let one = [files(&[("a", 1, "1")])];
        let newer = [files(&[("a", 1, "2")])];
        for kind in [JobKind::Copy, JobKind::Move, JobKind::Sync, JobKind::TwoWay] {
            assert!(matters(kind, &one, &two), "added");
            assert!(matters(kind, &one, &newer), "updated");
            assert!(!matters(kind, &one, &one));
            assert_eq!(matters(kind, &two, &one), kind.is_sync(), "deleted");
        }
    }

    #[test]
    fn large_and_billed_folders_are_listed_less_often() {
        let minute = Duration::from_secs(60);
        let soon = |ms, billed| {
            let took = Duration::from_millis(ms);
            pause(Look::Soon, minute, took, billed).as_secs()
        };
        assert_eq!((soon(300, false), soon(2_000, false)), (15, 40));
        assert_eq!((soon(60_000, false), soon(300, true)), (300, 300));
        // What a person chose holds.
        assert_eq!(pause(Look::Minutes(1), minute, minute, true), minute);
    }

    #[test]
    fn a_digest_tells_any_difference() {
        let (a, b) = (files(&[("a", 1, "1")]), files(&[("a", 2, "1")]));
        let both = files(&[("a", 1, "1"), ("b", 1, "1")]);
        let all = [
            digest(std::slice::from_ref(&a)),
            digest(std::slice::from_ref(&b)),
            digest(std::slice::from_ref(&both)),
            digest(&[a.clone(), b.clone()]),
            digest(&[b, a.clone()]),
        ];
        let different: std::collections::HashSet<_> = all.iter().collect();
        assert_eq!(different.len(), all.len());
        assert_eq!(
            digest(&[both]),
            digest(&[files(&[("b", 1, "1"), ("a", 1, "1")])])
        );
    }

    #[test]
    fn a_two_way_sync_does_not_start_itself() {
        let before = [
            files(&[("mine", 1, "1"), ("both", 2, "1"), ("gone there", 3, "1")]),
            files(&[("theirs", 4, "1"), ("both", 2, "1")]),
        ];
        // It copied one file each way, and deleted one.
        let done = files(&[("mine", 1, "1"), ("theirs", 4, "1"), ("both", 2, "1")]);
        let after = vec![done.clone(), done.clone()];
        let known = explained(&before, after.clone());
        assert!(!matters(JobKind::TwoWay, &known, &after));

        // Meanwhile somebody added a file, changed one, and deleted another.
        let mine = files(&[("mine", 9, "2"), ("theirs", 4, "1"), ("new", 5, "2")]);
        for busy in [
            vec![mine, done.clone()],
            vec![files(&[("mine", 1, "1"), ("theirs", 4, "1")]), done.clone()],
            vec![
                done.clone(),
                files(&[("theirs", 4, "1"), ("both", 7, "2"), ("mine", 1, "1")]),
            ],
        ] {
            let known = explained(&before, busy.clone());
            assert!(matters(JobKind::TwoWay, &known, &busy), "{busy:?}");
        }
    }
}
