//! The transfer queue.
use crate::{
    daemon::DaemonState,
    files::Failure,
    location::Location,
    safety::{Action, Approved, Item},
    store::{Store, StoreError},
};
use rt_rc::{
    Client, RcError,
    types::{JobStatus, Stats},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::watch, time::sleep};

pub type JobId = i64;

const POLL: Duration = Duration::from_millis(500);
const MAX_RUNNING: usize = 2;
const HISTORY: u32 = 200;
const LIMIT_KEY: &str = "total_speed_limit";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobKind {
    Copy,
    Move,
    Sync,
}

/// What to do when the destination already has a file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Existing {
    #[default]
    Overwrite,
    Skip,
    ReplaceOlder,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobSpec {
    pub kind: JobKind,
    pub from: Location,
    /// Items inside `from`. Empty for a sync, which covers the whole of `from`.
    pub items: Vec<Item>,
    pub to: Location,
    pub existing: Existing,
    /// rclone ignores a total limit for one job, so this applies to each file.
    pub per_file_limit: Option<String>,
    pub dry_run: bool,
}

impl JobSpec {
    /// Whether a copy or move makes sense at all.
    pub fn check(&self) -> Result<(), SubmitError> {
        if self.items.is_empty() {
            return Err(SubmitError::Empty);
        }
        if self.from.contains(&self.to) && self.to.contains(&self.from) {
            return Err(SubmitError::SamePlace);
        }
        for i in self.items.iter().filter(|i| i.is_dir) {
            if self.from.join(&i.name).contains(&self.to) {
                return Err(SubmitError::IntoItself(i.name.clone()));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobState {
    Queued,
    Starting,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
}

impl JobState {
    pub fn is_finished(self) -> bool {
        !matches!(self, Self::Queued | Self::Starting | Self::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub spec: JobSpec,
    pub state: JobState,
    pub stats: Stats,
    /// Top-level items that failed, by name.
    pub failures: Vec<Failure>,
    pub error: Option<String>,
    /// Seconds since 1970.
    pub finished_at: Option<u64>,
}

#[derive(Debug, thiserror::Error)]
pub enum SubmitError {
    #[error("nothing is selected")]
    Empty,
    #[error("the files are already in this folder")]
    SamePlace,
    #[error("{0} can't be copied into itself")]
    IntoItself(String),
    #[error("this sync was not confirmed")]
    NotApproved,
    #[error("this transfer can't be retried")]
    NotRetryable,
    #[error(transparent)]
    Rclone(#[from] RcError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

struct State {
    /// Newest first.
    jobs: Vec<Job>,
    stops: HashMap<JobId, watch::Sender<bool>>,
    paused: bool,
}

struct Inner {
    /// Lets callers outside the runtime, such as the interface, start jobs.
    runtime: tokio::runtime::Handle,
    client: Client,
    daemon: watch::Receiver<DaemonState>,
    store: Arc<Store>,
    state: Mutex<State>,
    changed: watch::Sender<u64>,
}

#[derive(Clone)]
pub struct JobManager(Arc<Inner>);

impl JobManager {
    /// Must be called inside a tokio runtime.
    pub fn new(
        client: Client,
        daemon: watch::Receiver<DaemonState>,
        store: Arc<Store>,
    ) -> Result<Self, StoreError> {
        let mut jobs = store.recent_jobs(HISTORY)?;
        for job in jobs.iter_mut().filter(|j| !j.state.is_finished()) {
            job.state = JobState::Interrupted;
            job.error = Some("Remotarium closed before this finished.".into());
            store.save_job(job)?;
        }
        let inner = Inner {
            runtime: tokio::runtime::Handle::current(),
            client,
            daemon,
            store,
            state: Mutex::new(State {
                jobs,
                stops: HashMap::new(),
                paused: false,
            }),
            changed: watch::Sender::new(0),
        };
        let this = Self(Arc::new(inner));
        tokio::spawn(keep_limit(Arc::downgrade(&this.0)));
        Ok(this)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn jobs(&self) -> Vec<Job> {
        self.state().jobs.clone()
    }
    pub fn job(&self, id: JobId) -> Option<Job> {
        self.state().jobs.iter().find(|j| j.id == id).cloned()
    }
    /// Changes whenever any job does.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    /// A sync also needs approval for exactly these two places.
    pub fn submit(&self, spec: JobSpec, approved: Option<Approved>) -> Result<JobId, SubmitError> {
        check(&spec, approved.as_ref())?;
        let job = Job {
            id: self.0.store.new_job_id()?,
            spec,
            state: JobState::Queued,
            stats: Stats::default(),
            failures: vec![],
            error: None,
            finished_at: None,
        };
        let id = job.id;
        self.0.store.save_job(&job)?;
        self.state().jobs.insert(0, job);
        self.pump();
        Ok(id)
    }

    /// Queues the unfinished part of a job again. Files already copied are skipped by rclone.
    pub async fn retry(&self, id: JobId) -> Result<JobId, SubmitError> {
        let job = self.job(id).ok_or(SubmitError::NotRetryable)?;
        if !job.state.is_finished() || job.spec.kind == JobKind::Sync {
            return Err(SubmitError::NotRetryable);
        }
        let mut spec = job.spec;
        if job.state == JobState::Failed && !job.failures.is_empty() {
            spec.items
                .retain(|i| job.failures.iter().any(|f| f.name == i.name));
        }
        if spec.kind == JobKind::Move {
            // Whatever was already moved is no longer at the source.
            let left = self.0.client.list(&spec.from.fs, &spec.from.path).await?;
            spec.items.retain(|i| left.iter().any(|e| e.name == i.name));
        }
        self.submit(spec, None)
    }

    pub fn stop(&self, id: JobId) {
        let mut s = self.state();
        if let Some(stop) = s.stops.get(&id) {
            stop.send_replace(true);
            return;
        }
        let queued = |j: &&mut Job| j.id == id && j.state == JobState::Queued;
        if let Some(job) = s.jobs.iter_mut().find(queued) {
            job.state = JobState::Cancelled;
            job.finished_at = Some(now());
            let job = job.clone();
            drop(s);
            self.saved(&job);
        }
    }

    pub fn clear_finished(&self) -> Result<(), StoreError> {
        let mut s = self.state();
        for job in s.jobs.iter().filter(|j| j.state.is_finished()) {
            self.0.store.delete_job(job.id)?;
        }
        s.jobs.retain(|j| !j.state.is_finished());
        drop(s);
        self.touch();
        Ok(())
    }

    /// Running transfers continue; waiting ones stay put.
    pub fn set_paused(&self, paused: bool) {
        self.state().paused = paused;
        self.pump();
    }
    pub fn is_paused(&self) -> bool {
        self.state().paused
    }

    /// Limit for all transfers together, e.g. `5M`. Remembered across restarts.
    pub async fn set_total_limit(&self, rate: Option<&str>) -> Result<(), SubmitError> {
        self.0.client.set_total_limit(rate).await?;
        self.0.store.set_setting(LIMIT_KEY, rate)?;
        self.touch();
        Ok(())
    }
    pub fn total_limit(&self) -> Option<String> {
        self.0.store.setting(LIMIT_KEY).ok().flatten()
    }

    fn touch(&self) {
        self.0.changed.send_modify(|n| *n += 1);
    }
    fn saved(&self, job: &Job) {
        // The job itself is unaffected if history cannot be written.
        let _ = self.0.store.save_job(job);
        self.touch();
    }

    fn update(&self, id: JobId, f: impl FnOnce(&mut Job)) {
        let mut s = self.state();
        let Some(job) = s.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        let before = job.state;
        f(job);
        let job = job.clone();
        drop(s);
        if job.state == before {
            self.touch();
        } else {
            self.saved(&job);
        }
    }

    fn pump(&self) {
        let mut s = self.state();
        while !s.paused && s.stops.len() < MAX_RUNNING {
            let next = s.jobs.iter_mut().rev();
            let Some(job) = next.into_iter().find(|j| j.state == JobState::Queued) else {
                break;
            };
            job.state = JobState::Starting;
            let (id, spec) = (job.id, job.spec.clone());
            let (tx, rx) = watch::channel(false);
            s.stops.insert(id, tx);
            let this = self.clone();
            self.0.runtime.spawn(async move {
                let end = this.run(id, &spec, rx).await;
                this.state().stops.remove(&id);
                this.update(id, |j| {
                    j.state = end.state;
                    j.error = end.error;
                    j.failures = end.failures;
                    j.stats.transferring.clear();
                    j.finished_at = Some(now());
                });
                this.pump();
            });
        }
        drop(s);
        self.touch();
    }

    async fn run(&self, id: JobId, spec: &JobSpec, mut stop: watch::Receiver<bool>) -> End {
        let client = &self.0.client;
        let mut daemon = self.0.daemon.clone();
        let ready = daemon.wait_for(|s| {
            matches!(
                s,
                DaemonState::Ready { .. } | DaemonState::Failed(_) | DaemonState::Stopped
            )
        });
        tokio::select! {
            r = ready => match r.map(|s| s.clone()) {
                Ok(DaemonState::Ready { .. }) => {}
                _ => return End::new(JobState::Failed, "rclone is not running."),
            },
            _ = stop.wait_for(|s| *s) => return End::cancelled(),
        }

        let group = format!("rt-{id}");
        let started = match client.start_batch(&group, inputs(spec)).await {
            Ok(s) => s,
            Err(RcError::Connection(_)) => return End::interrupted(),
            Err(e) => return End::new(JobState::Failed, &e.to_string()),
        };
        self.update(id, |j| j.state = JobState::Running);

        let mut asked = false;
        let mut silent = 0;
        loop {
            let stop_now = tokio::select! {
                () = sleep(POLL) => false,
                r = stop.wait_for(|s| *s), if !asked => r.is_ok(),
            };
            if stop_now {
                asked = true;
                let _ = client.stop_job(started.jobid).await;
            }
            match client.job_status(started.jobid).await {
                // The same number after a restart belongs to some other job.
                Ok(s) if s.execute_id != started.execute_id => return End::interrupted(),
                Ok(s) => {
                    silent = 0;
                    if let Ok(stats) = client.stats(&group).await {
                        self.update(id, |j| j.stats = stats);
                    }
                    if s.finished {
                        return self.finish(spec, &group, &s, asked).await;
                    }
                }
                Err(RcError::Connection(_)) => {
                    silent += 1;
                    let running = matches!(*daemon.borrow(), DaemonState::Ready { .. });
                    if !running || silent > 20 {
                        return End::interrupted();
                    }
                }
                Err(_) => return End::interrupted(),
            }
        }
    }

    async fn finish(&self, spec: &JobSpec, group: &str, s: &JobStatus, asked: bool) -> End {
        let results = s.output["results"].as_array();
        // A batch says "success" even when items in it failed.
        let mut failures: Vec<Failure> = results
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, r)| {
                Some(Failure {
                    name: spec.items.get(i).map_or(String::new(), |i| i.name.clone()),
                    error: r["error"].as_str()?.to_owned(),
                })
            })
            .collect();
        if s.success && failures.is_empty() {
            if spec.kind == JobKind::Move && !spec.dry_run {
                for dir in spec.items.iter().filter(|i| i.is_dir) {
                    let at = spec.from.join(&dir.name);
                    // Only ever removes an empty folder; files that were skipped keep theirs.
                    let _ = self.0.client.operate("rmdir", &at.fs, &at.path).await;
                }
            }
            return End::new(JobState::Succeeded, "");
        }
        if asked {
            return End::cancelled();
        }
        let mut error = s.error.clone();
        if error.is_empty() {
            error = failures.first().map_or(String::new(), |f| f.error.clone());
        }
        // Name the files inside a folder that caused it to fail.
        for t in self.0.client.transferred(group).await.unwrap_or_default() {
            if !t.error.is_empty() && !failures.iter().any(|f| f.name == t.name) {
                failures.push(Failure {
                    name: t.name,
                    error: t.error,
                });
            }
        }
        End {
            state: JobState::Failed,
            error: Some(error),
            failures,
        }
    }
}

struct End {
    state: JobState,
    error: Option<String>,
    failures: Vec<Failure>,
}

impl End {
    fn new(state: JobState, error: &str) -> Self {
        Self {
            state,
            error: (!error.is_empty()).then(|| error.to_owned()),
            failures: vec![],
        }
    }
    fn cancelled() -> Self {
        Self::new(JobState::Cancelled, "")
    }
    fn interrupted() -> Self {
        Self::new(
            JobState::Interrupted,
            "rclone stopped before this finished.",
        )
    }
}

/// rclone forgets the limit when it restarts, so set it each time it becomes ready.
async fn keep_limit(inner: std::sync::Weak<Inner>) {
    let Some(mut daemon) = inner.upgrade().map(|i| i.daemon.clone()) else {
        return;
    };
    loop {
        if matches!(*daemon.borrow_and_update(), DaemonState::Ready { .. }) {
            let Some(i) = inner.upgrade() else { return };
            if let Ok(Some(rate)) = i.store.setting(LIMIT_KEY) {
                let _ = i.client.set_total_limit(Some(&rate)).await;
            }
        }
        if daemon.changed().await.is_err() {
            return;
        }
    }
}

fn check(spec: &JobSpec, approved: Option<&Approved>) -> Result<(), SubmitError> {
    if spec.kind == JobKind::Sync {
        let wanted = Action::Sync {
            from: spec.from.clone(),
            to: spec.to.clone(),
        };
        if spec.from.contains(&spec.to) || spec.to.contains(&spec.from) {
            return Err(SubmitError::IntoItself(spec.from.display()));
        }
        return match approved {
            Some(a) if *a.action() == wanted => Ok(()),
            None if spec.dry_run => Ok(()),
            _ => Err(SubmitError::NotApproved),
        };
    }
    spec.check()
}

fn inputs(spec: &JobSpec) -> Vec<Map<String, Value>> {
    let mut config = Map::new();
    if spec.dry_run {
        config.insert("DryRun".into(), true.into());
    }
    match spec.existing {
        Existing::Overwrite => {}
        Existing::Skip => drop(config.insert("IgnoreExisting".into(), true.into())),
        Existing::ReplaceOlder => drop(config.insert("UpdateOlder".into(), true.into())),
    }
    if let Some(rate) = &spec.per_file_limit {
        config.insert("BwLimitFile".into(), rate.as_str().into());
    }
    let input = |v: Value| {
        let Value::Object(mut m) = v else {
            unreachable!("inputs are objects")
        };
        m.insert("_config".into(), config.clone().into());
        m
    };
    if spec.kind == JobKind::Sync {
        return vec![input(
            json!({ "_path": "sync/sync", "createEmptySrcDirs": true,
            "srcFs": spec.from.full(), "dstFs": spec.to.full() }),
        )];
    }
    let moving = spec.kind == JobKind::Move;
    let each = spec.items.iter().map(|i| {
        let (src, dst) = (spec.from.join(&i.name), spec.to.join(&i.name));
        input(if i.is_dir {
            json!({ "_path": if moving { "sync/move" } else { "sync/copy" },
                "srcFs": src.full(), "dstFs": dst.full(),
                "createEmptySrcDirs": true, "deleteEmptySrcDirs": moving })
        } else {
            json!({ "_path": if moving { "operations/movefile" } else { "operations/copyfile" },
                "srcFs": src.fs, "srcRemote": src.path, "dstFs": dst.fs, "dstRemote": dst.path })
        })
    });
    each.collect()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
