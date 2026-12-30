//! The transfer queue.
use crate::{
    cli::Rclone,
    daemon::DaemonState,
    files::Failure,
    location::Location,
    options::{Catalog, OptionError, Options, Request},
    preview::{self, Conflict, Preview, Tally},
    safety::{Action, Approved, Item},
    schedule::{self, Standing},
    store::{Store, StoreError},
    tasks::{LastRun, Task, TaskId},
    two_way::{self, Prefer},
};
use rt_rc::{
    Client, RcError,
    types::{JobStatus, Stats},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::watch,
    time::{sleep, timeout},
};

pub type JobId = i64;

const POLL: Duration = Duration::from_millis(500);
/// rclone answers at once how it is doing. Later than this, the answer was lost.
const PATIENCE: Duration = Duration::from_secs(5);
const MAX_RUNNING: usize = 2;
const HISTORY: u32 = 200;
const LIMIT_KEY: &str = "total_speed_limit";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobKind {
    Copy,
    Move,
    Sync,
    /// Changes on either side are made on the other one.
    TwoWay,
}

impl JobKind {
    /// Always covers whole folders, may delete, and needs approval.
    pub fn is_sync(self) -> bool {
        matches!(self, Self::Sync | Self::TwoWay)
    }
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
    /// Transfer everything inside `from`, not the folder itself. `items` is empty then.
    #[serde(default)]
    pub whole: bool,
    pub to: Location,
    pub existing: Existing,
    /// rclone ignores a total limit for one job, so this applies to each file.
    pub per_file_limit: Option<String>,
    pub dry_run: bool,
    #[serde(default)]
    pub options: Options,
    /// The saved task that this runs.
    #[serde(default)]
    pub task: Option<TaskId>,
    /// Started by the clock, with nobody watching.
    #[serde(default)]
    pub scheduled: bool,
    /// Only for a two-way sync.
    #[serde(default)]
    pub prefer: Prefer,
    /// What its remotes stand for. Found out anew each time, by [`preview::narrowed`].
    #[serde(skip)]
    pub places: String,
}

/// With these, rclone treats some different files as the same. A move then deletes the
/// source without having copied it.
const UNSAFE_FOR_MOVE: [&str; 6] = [
    // Compares sizes only, if the two places have no kind of checksum in common.
    "checksum",
    "size-only",
    "ignore-size",
    "compare-dest",
    "copy-dest",
    "modify-window",
];

impl JobSpec {
    /// Replaces files that differ. A sync, and nothing else, may have no items.
    pub fn new(kind: JobKind, from: Location, items: Vec<Item>, to: Location) -> Self {
        Self {
            kind,
            from,
            items,
            whole: false,
            to,
            existing: Existing::Overwrite,
            per_file_limit: None,
            dry_run: false,
            options: Options::default(),
            task: None,
            scheduled: false,
            prefer: Prefer::default(),
            places: String::new(),
        }
    }

    /// What a person must approve before this sync starts.
    pub fn sync_action(&self, preview: preview::Preview) -> Action {
        Action::Sync {
            from: self.from.clone(),
            to: self.to.clone(),
            options: self.options.clone(),
            both_ways: (self.kind == JobKind::TwoWay).then_some(self.prefer),
            preview: Box::new(preview),
        }
    }

    /// Whether a person agreed to exactly this sync.
    pub(crate) fn is_approved(&self, approved: &Approved) -> bool {
        let Action::Sync {
            from,
            to,
            options,
            both_ways,
            ..
        } = approved.action()
        else {
            return false;
        };
        let both = (self.kind == JobKind::TwoWay).then_some(self.prefer);
        *from == self.from && *to == self.to && *options == self.options && *both_ways == both
    }

    /// Everything in `from` rather than chosen items.
    pub fn is_whole(&self) -> bool {
        self.whole || self.kind.is_sync()
    }

    /// Whether a copy or move makes sense at all.
    pub fn check(&self) -> Result<(), SubmitError> {
        if self.kind == JobKind::Move
            && let Some(name) = UNSAFE_FOR_MOVE
                .iter()
                .find(|n| self.options.get(n).is_some())
        {
            let why = "a move could delete files that it did not copy";
            return Err(OptionError::Refused((*name).into(), why).into());
        }
        if self.kind == JobKind::TwoWay {
            let bad = |(n, _): &&(&str, &str)| self.options.get(n).is_some();
            if let Some((name, why)) = two_way::REFUSED.iter().find(bad) {
                return Err(OptionError::Refused((*name).into(), why).into());
            }
        }
        if self.is_whole() {
            if self.from.contains(&self.to) || self.to.contains(&self.from) {
                return Err(SubmitError::IntoItself(self.from.display()));
            }
        } else if self.items.is_empty() {
            return Err(SubmitError::Empty);
        }
        if self.kind == JobKind::Move && self.existing == Existing::ReplaceOlder {
            return Err(SubmitError::WouldLoseFiles);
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

/// What the person agreed to when they started a job. Checked again just before it runs,
/// because folders change while a job waits.
#[derive(Debug)]
pub enum Consent {
    /// Exactly these files may be replaced.
    Replace(Vec<Conflict>),
    /// The destination could not be checked, and the person chose what to do anyway.
    Unchecked,
    Sync(Approved),
    /// Whatever this job does, up to a limit.
    Standing(Standing),
    /// The answer to a [`Question`] of such a job.
    Answer(Approved, Standing),
}

/// A sync started by itself, would delete or replace files, and waits for an answer.
#[derive(Debug)]
pub struct Question {
    pub preview: Preview,
    pub count: Tally,
    /// Why it looks wrong, if it does.
    pub warning: Option<String>,
    /// When it looked. Seconds since 1970.
    pub at: u64,
    standing: Standing,
}

impl Consent {
    pub const NOTHING_REPLACED: Self = Self::Replace(vec![]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobState {
    Queued,
    Starting,
    Running,
    /// Waits for the answer to a [`Question`]. Others may start meanwhile.
    Asking,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
}

impl JobState {
    /// Whether it runs, or will without anybody's help.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Starting | Self::Running)
    }
    pub fn is_finished(self) -> bool {
        !self.is_active() && self != Self::Asking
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
    /// Items a move left where they were, because the destination already had files there.
    #[serde(default)]
    pub left: Vec<String>,
    /// Seconds since 1970.
    pub finished_at: Option<u64>,
    /// How often a scheduled run was already tried again.
    #[serde(default)]
    pub tries: u8,
    /// Ended early for a reason that may pass, and is soon tried again.
    #[serde(default)]
    pub again: bool,
    /// What a sync that began by itself found to do, just before.
    #[serde(skip)]
    pub plan: Option<Tally>,
}

impl Job {
    fn new(id: JobId, spec: JobSpec) -> Self {
        Self {
            id,
            spec,
            state: JobState::Queued,
            stats: Stats::default(),
            failures: vec![],
            error: None,
            left: vec![],
            finished_at: None,
            tries: 0,
            again: false,
            plan: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SubmitError {
    #[error("nothing is selected")]
    Empty,
    #[error("the files are already in this folder")]
    SamePlace,
    #[error("{0} can't be copied into itself")]
    IntoItself(String),
    #[error("a move can't replace only older files, because rclone would delete the others")]
    WouldLoseFiles,
    #[error("this sync was not confirmed")]
    NotApproved,
    #[error("this transfer can't be retried")]
    NotRetryable,
    #[error("this sync no longer waits for an answer")]
    Withdrawn,
    #[error(transparent)]
    Options(#[from] OptionError),
    #[error(transparent)]
    Rclone(#[from] RcError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

struct State {
    /// Newest first.
    jobs: Vec<Job>,
    stops: HashMap<JobId, watch::Sender<bool>>,
    /// For jobs that have not started. Never saved: after a restart, people are asked again.
    consents: HashMap<JobId, Consent>,
    questions: HashMap<JobId, Arc<Question>>,
    paused: bool,
}

struct Inner {
    /// Lets callers outside the runtime, such as the interface, start jobs.
    runtime: tokio::runtime::Handle,
    client: Client,
    /// For checking a sync again before it starts.
    rclone: Rclone,
    catalog: tokio::sync::OnceCell<Catalog>,
    daemon: watch::Receiver<DaemonState>,
    store: Arc<Store>,
    state: Mutex<State>,
    changed: watch::Sender<u64>,
    /// Scheduled runs that ended because the app did.
    cut_off: Vec<JobId>,
}

#[derive(Clone)]
pub struct JobManager(Arc<Inner>);

impl JobManager {
    /// Must be called inside a tokio runtime.
    pub fn new(
        client: Client,
        rclone: Rclone,
        daemon: watch::Receiver<DaemonState>,
        store: Arc<Store>,
    ) -> Result<Self, StoreError> {
        two_way::unlock_all(&rclone);
        store.forget_old_jobs(HISTORY)?;
        let mut jobs = store.recent_jobs(HISTORY)?;
        let mut cut_off = vec![];
        for job in jobs.iter_mut().filter(|j| !j.state.is_finished()) {
            let asked = job.state == JobState::Asking;
            job.state = JobState::Interrupted;
            job.error = Some("Remotarium closed before this finished.".into());
            job.finished_at = Some(now());
            job.again = is_worth_another_try(&store, job);
            if asked {
                job.state = JobState::Cancelled;
                job.error = Some("Remotarium closed before you answered.".into());
                // It asks again, however often that happens.
                (job.again, job.tries) = (true, 0);
            }
            store.save_job(job)?;
            note_run(&store, job);
            store.count(job)?;
            if job.spec.scheduled && !asked {
                cut_off.push(job.id);
            }
        }
        let inner = Inner {
            runtime: tokio::runtime::Handle::current(),
            client,
            rclone,
            catalog: tokio::sync::OnceCell::new(),
            daemon,
            store,
            state: Mutex::new(State {
                jobs,
                stops: HashMap::new(),
                consents: HashMap::new(),
                questions: HashMap::new(),
                paused: false,
            }),
            changed: watch::Sender::new(0),
            cut_off,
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
    /// What a job in the state [`JobState::Asking`] wants to know.
    pub fn question(&self, id: JobId) -> Option<Arc<Question>> {
        self.state().questions.get(&id).cloned()
    }

    /// Starts a sync that waits for this answer. It looks once more, and asks again if more
    /// would be lost by then. [`stop`](Self::stop) is the other answer.
    pub fn answer(&self, id: JobId, approved: Approved) -> Result<(), SubmitError> {
        self.withdraw(&self.0.store.tasks()?);
        let asked = self.job(id).filter(|j| j.state == JobState::Asking);
        let asked = asked.ok_or(SubmitError::Withdrawn)?;
        if !asked.spec.is_approved(&approved) {
            return Err(SubmitError::NotApproved);
        }
        self.go_on(id, |standing| Consent::Answer(approved, standing))
    }

    /// Finds out anew what a sync that waits for an answer would do. It starts by itself if
    /// nothing would be lost any more.
    pub fn look_again(&self, id: JobId) -> Result<(), SubmitError> {
        self.go_on(id, Consent::Standing)
    }

    fn go_on(&self, id: JobId, with: impl FnOnce(Standing) -> Consent) -> Result<(), SubmitError> {
        let mut s = self.state();
        let question = s.questions.remove(&id).ok_or(SubmitError::Withdrawn)?;
        // In one step, or a stop in between would be forgotten.
        let Some(job) = s.jobs.iter_mut().find(|j| j.id == id) else {
            return Err(SubmitError::Withdrawn);
        };
        job.state = JobState::Queued;
        self.saved(job);
        s.consents.insert(id, with(question.standing.clone()));
        drop(s);
        self.pump();
        Ok(())
    }

    /// Takes back the questions of tasks that were changed, turned off or removed since.
    pub fn withdraw(&self, tasks: &[Task]) {
        let asked = |j: &Job| {
            let task = tasks.iter().find(|t| Some(t.id) == j.spec.task);
            let schedule = task.and_then(|t| t.schedule.as_ref());
            !schedule.is_some_and(|s| s.on && s.covers(&j.spec))
        };
        let jobs = self.jobs().into_iter();
        for j in jobs.filter(|j| j.state == JobState::Asking && asked(j)) {
            self.stop(j.id);
        }
    }

    /// Scheduled runs that did not finish before the app closed. Nobody was told yet.
    pub fn cut_off(&self) -> &[JobId] {
        &self.0.cut_off
    }
    /// Changes whenever any job does.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    /// Whether rclone would apply all of these. Checked again when a job starts.
    pub async fn confirm(&self, options: &Options) -> Result<(), OptionError> {
        self.request(options).await.map(drop)
    }

    async fn request(&self, options: &Options) -> Result<Request, OptionError> {
        if options.is_empty() {
            return Ok(Request::default());
        }
        let load = || Catalog::load(&self.0.client);
        let catalog = self.0.catalog.get_or_try_init(load).await?;
        catalog.confirmed(&self.0.client, options).await
    }

    /// A sync needs approval for exactly these places and options.
    pub fn submit(&self, spec: JobSpec, consent: Consent) -> Result<JobId, SubmitError> {
        self.add(None, spec, consent)
    }

    /// Takes the place of the finished job `old`, so it can only be done once.
    pub fn submit_again(
        &self,
        old: JobId,
        spec: JobSpec,
        consent: Consent,
    ) -> Result<JobId, SubmitError> {
        self.add(Some(old), spec, consent)
    }

    pub(crate) fn add(
        &self,
        old: Option<JobId>,
        mut spec: JobSpec,
        consent: Consent,
    ) -> Result<JobId, SubmitError> {
        // A person who starts it again is watching.
        spec.scheduled = matches!(consent, Consent::Standing(_));
        check(&spec, &consent)?;
        let mut s = self.state();
        let mut tries = 0;
        if let Some(old) = old {
            let is_old = |j: &&Job| j.id == old && j.state.is_finished();
            let old = s.jobs.iter().find(is_old);
            let old = old.ok_or(SubmitError::NotRetryable)?;
            if spec.scheduled {
                tries = old.tries + 1;
            }
        }
        let mut job = Job::new(self.0.store.new_job_id()?, spec);
        job.tries = tries;
        let id = job.id;
        self.0.store.save_job(&job)?;
        if let Some(old) = old {
            self.0.store.delete_job(old)?;
            s.jobs.retain(|j| j.id != old);
        }
        s.jobs.insert(0, job);
        s.consents.insert(id, consent);
        self.forget_old(&mut s);
        drop(s);
        self.pump();
        Ok(id)
    }

    /// Notes in the history that a job could not even start.
    pub(crate) fn refused(&self, spec: JobSpec, why: &str) {
        let Ok(id) = self.0.store.new_job_id() else {
            return;
        };
        let mut job = Job::new(id, spec);
        job.state = JobState::Failed;
        job.error = Some(why.to_owned());
        job.finished_at = Some(now());
        let mut s = self.state();
        s.jobs.insert(0, job.clone());
        self.forget_old(&mut s);
        drop(s);
        self.saved(&job);
        self.touch();
    }

    /// A schedule adds a job every few minutes, for months.
    fn forget_old(&self, s: &mut State) {
        let ended = s.jobs.iter().filter(|j| j.state.is_finished());
        let old: Vec<_> = ended.skip(HISTORY as usize).map(|j| j.id).collect();
        // What can't be deleted now goes at the next start.
        s.jobs
            .retain(|j| !old.contains(&j.id) || self.0.store.delete_job(j.id).is_err());
    }

    /// The unfinished part of a job. The destination may have changed since, so check it
    /// again before passing this to [`submit_again`](Self::submit_again).
    pub async fn remaining(&self, id: JobId) -> Result<JobSpec, SubmitError> {
        let job = self.job(id).ok_or(SubmitError::NotRetryable)?;
        if !job.state.is_finished() || job.spec.kind.is_sync() {
            return Err(SubmitError::NotRetryable);
        }
        let mut spec = job.spec;
        // Failures inside a folder carry the file's name, which matches no item.
        let failed = |i: &Item| job.failures.iter().any(|f| f.name == i.name);
        if job.state == JobState::Failed && spec.items.iter().any(failed) {
            spec.items.retain(failed);
        }
        if spec.kind == JobKind::Move {
            // Whatever was already moved is no longer at the source.
            let left = self.0.client.list(&spec.from.fs, &spec.from.path).await?;
            spec.items.retain(|i| left.iter().any(|e| e.name == i.name));
            if spec.existing == Existing::ReplaceOlder {
                spec.existing = Existing::Overwrite;
            }
        }
        spec.check()?;
        Ok(spec)
    }

    pub fn stop(&self, id: JobId) {
        let mut s = self.state();
        if let Some(stop) = s.stops.get(&id) {
            stop.send_replace(true);
            return;
        }
        let waits = [JobState::Queued, JobState::Asking];
        let waiting = |j: &&mut Job| j.id == id && waits.contains(&j.state);
        if let Some(job) = s.jobs.iter_mut().find(waiting) {
            job.state = JobState::Cancelled;
            job.error = Some("This did not start, so nothing was changed.".into());
            job.finished_at = Some(now());
            let job = job.clone();
            s.consents.remove(&id);
            s.questions.remove(&id);
            drop(s);
            self.saved(&job);
            self.touch();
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
        note_run(&self.0.store, job);
        // Every job gets here once after it ended.
        let _ = self.0.store.count(job);
    }

    fn update(&self, id: JobId, f: impl FnOnce(&mut Job)) {
        let mut s = self.state();
        let Some(job) = s.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        let before = job.state;
        f(job);
        if job.state != before {
            // Before anyone sees that it ended, or its bytes would be missing for a moment.
            self.saved(job);
        }
        drop(s);
        self.touch();
    }

    fn pump(&self) {
        let mut s = self.state();
        while !s.paused && s.stops.len() < MAX_RUNNING {
            let Some(id) = next(&s.jobs) else { break };
            let consent = s.consents.remove(&id).unwrap_or(Consent::NOTHING_REPLACED);
            let Some(job) = s.jobs.iter_mut().find(|j| j.id == id) else {
                break;
            };
            job.state = JobState::Starting;
            let spec = job.spec.clone();
            let (tx, rx) = watch::channel(false);
            s.stops.insert(id, tx);
            let this = self.clone();
            self.0.runtime.spawn(async move {
                let mut end = this.run(id, &spec, consent, rx).await;
                let mut s = this.state();
                s.stops.remove(&id);
                let asks = end.asks.take();
                let is_asking = asks.is_some();
                s.questions.extend(asks.map(|q| (id, Arc::new(*q))));
                drop(s);
                this.update(id, |j| {
                    if is_asking {
                        j.state = JobState::Asking;
                        return;
                    }
                    j.state = end.state;
                    j.error = end.error;
                    j.failures = end.failures;
                    j.left = end.left;
                    j.stats.transferring.clear();
                    j.finished_at = Some(now());
                    j.again = is_worth_another_try(&this.0.store, j);
                });
                this.pump();
            });
        }
        drop(s);
        self.touch();
    }

    async fn run(
        &self,
        id: JobId,
        spec: &JobSpec,
        consent: Consent,
        mut stop: watch::Receiver<bool>,
    ) -> End {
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

        let (spec, guard) = tokio::select! {
            r = self.check_again(id, spec, consent) => match r {
                Ok(g) => g,
                Err(end) => return end,
            },
            _ = stop.wait_for(|s| *s) => return End::cancelled(),
        };
        if spec.kind == JobKind::TwoWay {
            return self.run_two_way(id, &spec, guard, stop).await;
        }
        let group = format!("rt-{id}");
        let started = match client.start_batch(&group, inputs(&spec, &guard)).await {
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
                let _ = soon(client.stop_job(started.jobid)).await;
            }
            match soon(client.job_status(started.jobid)).await {
                // The same number after a restart belongs to some other job.
                Ok(s) if s.execute_id != started.execute_id => return End::interrupted(),
                Ok(s) => {
                    silent = 0;
                    if let Ok(stats) = soon(client.stats(&group)).await {
                        self.update(id, |j| j.stats = stats);
                    }
                    if s.finished {
                        return self.finish(&spec, &group, &s, asked).await;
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

    async fn run_two_way(
        &self,
        id: JobId,
        spec: &JobSpec,
        mut guard: Guard,
        mut stop: watch::Receiver<bool>,
    ) -> End {
        let rclone = &self.0.rclone;
        // Files that are deleted all the time could keep it from ever starting.
        for _ in 0..3 {
            self.update(id, |j| j.state = JobState::Running);
            let first = match spec.dry_run {
                true => two_way::is_first(rclone, spec),
                false => guard.first,
            };
            let how = (first, guard.drastic, guard.no_deletes);
            let progress = |s| self.update(id, |j| j.stats = s);
            let ended = two_way::run(rclone, spec, how, stop.clone(), progress).await;
            let error = match ended {
                Ok(true) => return End::new(JobState::Succeeded, ""),
                Ok(false) => return End::cancelled(),
                Err(e) => e,
            };
            if !(guard.no_deletes && two_way::is_drastic(&error)) {
                return End::new(JobState::Failed, &error);
            }
            // A file was deleted after the last look. Nothing was changed yet.
            let Some(standing) = guard.standing.take() else {
                return End::new(JobState::Failed, CHANGED);
            };
            let again = tokio::select! {
                r = self.check_again(id, spec, Consent::Standing(standing)) => r,
                _ = stop.wait_for(|s| *s) => return End::cancelled(),
            };
            match again {
                Ok((_, g)) => guard = g,
                Err(end) => return end,
            }
        }
        End::new(JobState::Failed, CHANGED)
    }

    /// Makes sure that the job still destroys nothing beyond what was agreed to.
    /// Returns it without the chosen files that its filters exclude.
    async fn check_again(
        &self,
        id: JobId,
        spec: &JobSpec,
        consent: Consent,
    ) -> Result<(JobSpec, Guard), End> {
        let request = match self.request(&spec.options).await {
            Err(OptionError::Rclone(RcError::Connection(_))) => return Err(End::interrupted()),
            r => r.map_err(|e| End::new(JobState::Failed, &e.to_string()))?,
        };
        let mut guard = Guard {
            request,
            ..Default::default()
        };
        let failed = |e: String| End::new(JobState::Failed, &e);
        let lost = |e: RcError| match e {
            RcError::Connection(_) => End::interrupted(),
            e => End::new(JobState::Failed, &e.to_string()),
        };
        let (rclone, client) = (&self.0.rclone, &self.0.client);
        let check = |e: preview::PreviewError| match e {
            preview::PreviewError::Rclone(e) => lost(e),
            e => failed(e.to_string()),
        };
        let spec = preview::narrowed(client, spec).await.map_err(check)?;
        if spec.dry_run {
            return Ok((spec, guard));
        }
        match consent {
            Consent::Unchecked | Consent::Replace(_) if spec.kind.is_sync() => {
                return Err(failed("this sync was not confirmed".into()));
            }
            // Copies again rather than trust that two files are the same.
            Consent::Unchecked => guard.copy_all = spec.kind == JobKind::Move,
            Consent::Standing(s) | Consent::Answer(_, s) if s.places != spec.places => {
                return Err(failed(
                    "A remote of this task was changed after its schedule was made, or another \
                     rclone configuration is in use. Open the schedule and save it again."
                        .into(),
                ));
            }
            Consent::Standing(_) if !spec.kind.is_sync() => {
                guard.copy_all = spec.kind == JobKind::Move;
            }
            Consent::Standing(standing) => {
                let now = preview::dry_run(rclone, client, &spec).await;
                let now = now.map_err(check)?;
                let filter = match spec.options.get("delete-excluded") {
                    // Then it also deletes what the filters leave out.
                    Some(_) => Map::new(),
                    None => guard.request.1.clone(),
                };
                let why = too_much(client, &spec, &filter, &now, standing.max_delete);
                let mut why = why.await.map_err(lost)?;
                let copies = !(now.copies.is_empty() && now.back.is_empty());
                let hides = copies && spec.options.get("name-transform").is_some();
                if standing.ask && hides && why.is_none() {
                    let text = "This task gives files other names, so some of these may replace \
                                files that are not named here.";
                    why = Some(text.into());
                }
                // A first run is agreed to by hand, with all that it says about it.
                if standing.ask && !now.first && (hides || now.is_risky()) {
                    let why = why.map(|w| w.replace(BY_HAND, ""));
                    return Err(End::asks(now, why, standing));
                }
                if let Some(why) = why {
                    return Err(failed(format!("{why} Nothing was changed.")));
                }
                self.update(id, |j| j.plan = Some(now.tally()));
                guard.hold(&spec, &now, standing.ask);
                guard.standing = Some(standing);
            }
            Consent::Answer(approved, standing) => {
                let Action::Sync { preview, .. } = approved.action() else {
                    return Err(failed("this sync was not confirmed".into()));
                };
                let now = preview::dry_run(rclone, client, &spec).await;
                let now = now.map_err(check)?;
                if !preview.covers(&now) {
                    let why = "The folders changed since you looked, so please look again.";
                    return Err(End::asks(now, Some(why.into()), standing));
                }
                guard.hold(&spec, &now, true);
                guard.standing = Some(standing);
            }
            Consent::Replace(_) if spec.existing != Existing::Overwrite => {}
            Consent::Replace(shown) => {
                let now = preview::existing(client, &spec).await.map_err(lost)?;
                if let Some(c) = preview::unexpected(&shown, &now.conflicts) {
                    return Err(failed(format!(
                        "{} appeared or changed at the destination, so nothing was started. \
                         Retry to choose what to do with it.",
                        c.path
                    )));
                }
                guard.copy_all = spec.kind == JobKind::Move && now.unsure;
                // Covers files that appear while the job runs. A move would leave files
                // behind that are already identical, so there it needs an empty place.
                // These options replace files that look the same by size and time.
                let by_content = ["checksum", "ignore-times"];
                guard.keep_existing = now.conflicts.is_empty()
                    && (spec.kind == JobKind::Copy || now.identical == 0)
                    && !by_content.iter().any(|n| spec.options.get(n).is_some());
            }
            Consent::Sync(approved) => {
                let Action::Sync { preview, .. } = approved.action() else {
                    return Err(failed("this sync was not confirmed".into()));
                };
                let now = preview::dry_run(rclone, client, &spec).await;
                let now = now.map_err(check)?;
                if !preview.covers(&now) {
                    return Err(failed(CHANGED.into()));
                }
                guard.hold(&spec, &now, true);
            }
        }
        Ok((spec, guard))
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
            let mut end = End::new(JobState::Succeeded, "");
            if spec.kind == JobKind::Move && !spec.dry_run {
                for dir in spec.items.iter().filter(|i| i.is_dir) {
                    let at = spec.from.join(&dir.name);
                    // Only ever removes an empty folder; files that were skipped keep theirs.
                    let _ = self.0.client.operate("rmdir", &at.fs, &at.path).await;
                }
                // rclone calls it a success even if it skipped files.
                let from = &spec.from;
                let still = self.0.client.list(&from.fs, &from.path).await;
                let still: HashSet<_> = still.iter().flatten().map(|e| &e.name).collect();
                let names = spec.items.iter().map(|i| &i.name);
                end.left = if spec.whole {
                    still.into_iter().cloned().collect()
                } else {
                    names.filter(|n| still.contains(n)).cloned().collect()
                };
            }
            return end;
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
            asks: None,
            state: JobState::Failed,
            error: Some(error),
            failures,
            left: vec![],
        }
    }
}

struct End {
    /// It has not ended, but wants to know something first.
    asks: Option<Box<Question>>,
    state: JobState,
    error: Option<String>,
    failures: Vec<Failure>,
    left: Vec<String>,
}

const CHANGED: &str = "The folders changed after you checked this sync, so nothing was started. \
                       Sync again to see what would change now.";

/// Limits given to rclone, for changes that happen while a job runs.
#[derive(Default)]
struct Guard {
    /// The job's own options, as rclone takes them.
    request: Request,
    keep_existing: bool,
    /// Transfer files even if they look the same at the destination.
    copy_all: bool,
    max_delete: Option<usize>,
    /// For two-way syncs, as the last look found them.
    first: bool,
    drastic: bool,
    /// The last look found none, so a two-way sync must not delete one.
    no_deletes: bool,
    /// For another look, if that happens.
    standing: Option<Standing>,
}

impl Guard {
    /// Holds rclone to what it said it would do. Files may change while it looks and runs.
    /// `strictly` also keeps files from being replaced if there was nothing to replace.
    /// rclone has nothing like that for a two-way sync.
    fn hold(&mut self, spec: &JobSpec, now: &Preview, strictly: bool) {
        self.max_delete = Some(now.deletes.len());
        (self.first, self.drastic) = (now.first, now.drastic);
        if !strictly {
            return;
        }
        match spec.kind {
            // It would also keep the wrong times.
            JobKind::Sync => self.keep_existing = now.replaces.is_empty() && !now.retimes,
            _ => {
                let gone = now.deletes.len() + now.back_deletes.len();
                self.no_deletes = !now.first && !now.drastic && gone == 0;
            }
        }
    }
}

impl End {
    fn new(state: JobState, error: &str) -> Self {
        Self {
            asks: None,
            state,
            error: (!error.is_empty()).then(|| error.to_owned()),
            failures: vec![],
            left: vec![],
        }
    }
    fn cancelled() -> Self {
        Self::new(JobState::Cancelled, "")
    }
    fn asks(preview: Preview, warning: Option<String>, standing: Standing) -> Self {
        let mut end = Self::new(JobState::Asking, "");
        end.asks = Some(Box::new(Question {
            count: preview.tally(),
            preview,
            warning,
            at: now(),
            standing,
        }));
        end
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

const BY_HAND: &str = " Run the task yourself if that is right.";

/// Why a sync should not run while nobody watches, if there is a reason.
async fn too_much(
    client: &Client,
    spec: &JobSpec,
    filter: &Map<String, Value>,
    now: &preview::Preview,
    limit: usize,
) -> Result<Option<String>, RcError> {
    if now.first {
        let why = "A two-way sync needs a first run that you start yourself.";
        return Ok(Some(why.into()));
    }
    let deletes = now.deletes.len() + now.back_deletes.len();
    if deletes > limit {
        return Ok(Some(format!(
            "It would delete {deletes} files, and its schedule allows {limit}."
        )));
    }
    if deletes == 0 {
        // Usual in a small folder. In a large one something is wrong, such as a virus.
        let changed = now.copies.len() + now.back.len();
        let why = "Every file on one side changed, which is unusual.";
        return Ok((now.drastic && changed > limit).then(|| format!("{why}{BY_HAND}")));
    }
    if spec.kind == JobKind::Sync && preview::count(client, &spec.from, filter).await?.0 == 0 {
        let from = spec.from.display();
        return Ok(Some(format!("{from} has no files for this task.")));
    }
    let mut most = now.drastic;
    for (at, gone) in [(&spec.to, &now.deletes), (&spec.from, &now.back_deletes)] {
        // A source that is only half there looks like this.
        most |= !gone.is_empty() && gone.len() * 2 > preview::count(client, at, filter).await?.1;
    }
    let why = "It would delete more than half of the files in a folder.";
    Ok(most.then(|| format!("{why}{BY_HAND}")))
}

/// Whether a scheduled run ended for a reason that may be gone in a few minutes.
fn is_worth_another_try(store: &Store, job: &Job) -> bool {
    if !job.spec.scheduled || !schedule::may_try(job.tries) {
        return false;
    }
    match job.state {
        JobState::Failed => {
            let failed = job.failures.iter().map(|f| &f.error);
            job.error.iter().chain(failed).any(|e| is_offline(e))
        }
        JobState::Interrupted => {
            let tasks = store.tasks().unwrap_or_default();
            let mine = tasks.into_iter().find(|t| job.spec.task == Some(t.id));
            let schedule = mine.and_then(|t| t.schedule);
            schedule.is_some_and(|s| s.catch_up)
        }
        _ => false,
    }
}

/// What mounts and shares say when their storage is silent.
pub(crate) const NO_ANSWER: &str = "The storage did not answer in time.";

/// Whether rclone could not reach a server. A computer that wakes up has no network yet.
pub fn is_offline(error: &str) -> bool {
    let signs = [
        "dial tcp",
        "no such host",
        "network is unreachable",
        "i/o timeout",
        "TLS handshake timeout",
        "connection reset",
        "forcibly closed",
        "Client.Timeout",
        "client connection lost",
        NO_ANSWER,
    ];
    signs.iter().any(|s| error.contains(s))
}

/// Shows how a job ended at its task.
fn note_run(store: &Store, job: &Job) {
    if let (Some(task), Some(at)) = (job.spec.task, job.finished_at) {
        let (state, error) = (job.state, job.error.clone());
        let _ = store.task_ran(task, &LastRun { at, state, error });
    }
}

fn check(spec: &JobSpec, consent: &Consent) -> Result<(), SubmitError> {
    spec.check()?;
    if !spec.kind.is_sync() {
        return Ok(());
    }
    let approved = match consent {
        Consent::Sync(a) => spec.is_approved(a),
        Consent::Standing(s) => s.covers(spec),
        _ => spec.dry_run,
    };
    approved.then_some(()).ok_or(SubmitError::NotApproved)
}

/// The oldest waiting job that touches nothing an earlier unfinished job is working on.
fn next(jobs: &[Job]) -> Option<JobId> {
    let mut busy = Touched::default();
    // One that waits for an answer looks again before it does anything.
    let open = |j: &&Job| !j.state.is_finished() && j.state != JobState::Asking;
    for job in jobs.iter().rev().filter(open) {
        let mine = Touched::by(&job.spec);
        if job.state == JobState::Queued && !busy.clashes(&mine) {
            return Some(job.id);
        }
        busy.add(mine);
    }
    None
}

/// Places a job reads and changes, in lower case because many services ignore case.
#[derive(Default)]
struct Touched {
    read: HashSet<String>,
    changed: HashSet<String>,
    /// Every folder above those, to find a job working inside another's folder.
    above_read: HashSet<String>,
    above_changed: HashSet<String>,
}

impl Touched {
    fn by(spec: &JobSpec) -> Self {
        let mut t = Self::default();
        if spec.is_whole() {
            t.note(
                &spec.from,
                matches!(spec.kind, JobKind::Move | JobKind::TwoWay),
            );
            t.note(&spec.to, true);
        }
        for i in &spec.items {
            t.note(&spec.from.join(&i.name), spec.kind == JobKind::Move);
            t.note(&spec.to.join(&i.name), true);
        }
        t
    }
    fn note(&mut self, at: &Location, changed: bool) {
        let (places, above) = if changed {
            (&mut self.changed, &mut self.above_changed)
        } else {
            (&mut self.read, &mut self.above_read)
        };
        places.insert(at.full().to_lowercase());
        let mut up = at.parent();
        while let Some(p) = up {
            above.insert(p.full().to_lowercase());
            up = p.parent();
        }
    }
    fn add(&mut self, o: Self) {
        self.read.extend(o.read);
        self.changed.extend(o.changed);
        self.above_read.extend(o.above_read);
        self.above_changed.extend(o.above_changed);
    }
    fn clashes(&self, o: &Self) -> bool {
        let meets = |a: &HashSet<_>, above_a: &HashSet<_>, b: &HashSet<_>, above_b: &HashSet<_>| {
            !a.is_disjoint(b) || !a.is_disjoint(above_b) || !above_a.is_disjoint(b)
        };
        let (c, ac) = (&self.changed, &self.above_changed);
        meets(c, ac, &o.changed, &o.above_changed)
            || meets(c, ac, &o.read, &o.above_read)
            || meets(&self.read, &self.above_read, &o.changed, &o.above_changed)
    }
}

fn inputs(spec: &JobSpec, guard: &Guard) -> Vec<Map<String, Value>> {
    let (mut config, filter) = guard.request.clone();
    if spec.dry_run {
        config.insert("DryRun".into(), true.into());
    }
    if let Some(n) = guard.max_delete {
        // A lower limit chosen by the person stays.
        let own = config.get("MaxDelete").and_then(Value::as_u64);
        let n = own.map_or(n as u64, |own| own.min(n as u64));
        config.insert("MaxDelete".into(), n.into());
    }
    match spec.existing {
        Existing::Overwrite if guard.keep_existing => {
            config.insert("IgnoreExisting".into(), true.into());
        }
        Existing::Overwrite if guard.copy_all => {
            config.insert("IgnoreTimes".into(), true.into());
        }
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
        m.insert("_filter".into(), filter.clone().into());
        m
    };
    let moving = spec.kind == JobKind::Move;
    if spec.is_whole() {
        let path = match spec.kind {
            JobKind::Copy => "sync/copy",
            JobKind::Move => "sync/move",
            JobKind::Sync => "sync/sync",
            JobKind::TwoWay => unreachable!("runs as a process"),
        };
        return vec![input(json!({ "_path": path, "createEmptySrcDirs": true,
            "deleteEmptySrcDirs": moving, "srcFs": spec.from.full(), "dstFs": spec.to.full() }))];
    }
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

/// For questions that may be asked again.
async fn soon<T>(answer: impl Future<Output = Result<T, RcError>>) -> Result<T, RcError> {
    let lost = |_| RcError::Connection("no answer".into());
    timeout(PATIENCE, answer).await.map_err(lost)?
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(kind: JobKind, now: &Preview) -> Guard {
        let here = Location::remote("a");
        let mut guard = Guard::default();
        let spec = JobSpec::new(kind, here.clone(), vec![], here);
        guard.hold(&spec, now, true);
        guard
    }

    #[test]
    fn what_changes_after_the_look_is_not_lost() {
        let new = Preview {
            copies: vec!["new".into()],
            ..Preview::default()
        };
        let guard = held(JobKind::Sync, &new);
        assert_eq!((guard.max_delete, guard.keep_existing), (Some(0), true));
        assert!(held(JobKind::TwoWay, &new).no_deletes);

        let more = Preview {
            deletes: vec!["old".into()],
            replaces: vec![Conflict {
                path: "new".into(),
                new_size: 1,
                old_size: 1,
                new_time: String::new(),
                old_time: String::new(),
            }],
            ..new
        };
        let guard = held(JobKind::Sync, &more);
        assert_eq!((guard.max_delete, guard.keep_existing), (Some(1), false));
        assert!(!held(JobKind::TwoWay, &more).no_deletes);
        // A first run deletes nothing anyway, and has its own rules.
        let first = Preview {
            first: true,
            ..Preview::default()
        };
        assert!(!held(JobKind::TwoWay, &first).no_deletes);
    }
}
