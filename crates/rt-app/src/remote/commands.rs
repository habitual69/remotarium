//! What can be asked from a terminal, and the answers. Everything goes the same ways as the
//! buttons of the app, with the same questions before something is lost.
use super::server::Handle;
use crate::{
    asking::counted,
    backend::{Core, Tasks, ready},
    dashboard,
    dialogs::transfer::Check,
    state::{Phase, State, job_title, sentence},
    transfers,
    widgets::job_row,
};
use rt_core::{
    daemon::DaemonState,
    jobs::{Consent, Existing, JobId, JobSpec, JobState},
    mounts::{Mount, MountState},
    network::Network,
    preview::{self, Conflict, Preview, What},
    safety::Risk,
    schedule,
    tasks::Task,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Files that are named in a question. The app shows all of them.
const NAMED: usize = 20;
/// For rclone, right after a start.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Status,
    Pair {
        forget: bool,
    },
    Devices,
    RemoveDevice(String),
    Tasks,
    /// `alone` if nobody is there to answer a question.
    Run {
        name: String,
        alone: bool,
    },
    /// Agrees to what the last answer asked.
    Yes {
        typed: String,
    },
    Transfers,
    Stop(JobId),
    Pause(bool),
    Mounts,
    Mount {
        name: String,
        on: bool,
        /// Does not wait for uploads.
        now: bool,
    },
    Log,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Error(String),
    Done(String),
    Code(Code),
    Status(Status),
    Devices(Vec<Device>),
    Tasks(Vec<TaskLine>),
    Transfers(Transfers),
    Mounts(Vec<MountLine>),
    Log(Vec<Line>),
    /// Nothing happens before a `Yes`. `name` has to be typed for it, if there is one.
    Ask {
        lines: Vec<String>,
        name: Option<String>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Code {
    pub code: String,
    pub name: String,
    pub address: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Status {
    pub name: String,
    pub version: String,
    pub address: Option<String>,
    pub paired_devices: usize,
    /// Who shows the interface now.
    pub viewer: Option<String>,
    pub rclone: String,
    pub ready: bool,
    pub network: String,
    pub remotes: usize,
    pub mounted: usize,
    /// Which things wait for a person.
    pub questions: usize,
    pub news: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    /// Seconds since 1970, like all times here.
    pub paired_at: i64,
    pub last_address: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TaskLine {
    pub name: String,
    pub what: String,
    pub to: String,
    pub state: String,
    pub last_run: Option<i64>,
    pub last_result: Option<String>,
    pub last_error: Option<String>,
    pub next_run: Option<i64>,
    pub when_files_change: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Transfers {
    pub paused: bool,
    pub transfers: Vec<TransferLine>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TransferLine {
    pub id: JobId,
    pub what: String,
    pub to: String,
    pub state: String,
    pub percent: Option<u8>,
    pub bytes_per_second: Option<f64>,
    pub seconds_left: Option<f64>,
    pub finished_at: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MountLine {
    pub name: String,
    pub state: String,
    pub at: Option<String>,
    pub waiting_uploads: Option<u64>,
    pub at_start: bool,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Line {
    pub at: i64,
    pub bad: bool,
    pub text: String,
}

/// What a person at this terminal was asked.
enum Pending {
    Sync(Box<Core>, JobSpec, Preview),
    Question(Box<Core>, JobId, JobSpec, Preview),
    Replace(Box<Core>, JobSpec, Consent),
}

/// One terminal.
#[derive(Default)]
pub struct Talk {
    pending: Option<Pending>,
    tasks: Option<Tasks>,
}

const GONE: &str = "Remotarium is ending";
const NOT_READY: &str = "rclone is not ready yet. See `remotarium-cli status`.";

type Answer = Result<Reply, String>;

impl Talk {
    pub fn answer(&mut self, request: Request, to: &Handle) -> Reply {
        let pending = self.pending.take();
        let r = match request {
            Request::Status => ask(to, status).map(|mut s| {
                s.name = to.host.name().into();
                s.address = to.host.address();
                s.paired_devices = to.host.devices().len();
                Reply::Status(s)
            }),
            Request::Pair { forget } => pair(to, forget),
            Request::Devices => Ok(devices(to)),
            Request::RemoveDevice(name) => remove_device(to, &name),
            Request::Tasks => ask(to, |s| Reply::Tasks(task_lines(s))),
            Request::Run { name, alone } => self.run(to, name, alone),
            Request::Yes { typed } => self.yes(pending, &typed),
            Request::Transfers => ask(to, transfer_lines),
            Request::Stop(id) => ask(to, move |s| stop(s, id)).flatten(),
            Request::Pause(on) => ask(to, move |s| pause(s, on)).flatten(),
            Request::Mounts => ask(to, |s| Reply::Mounts(mount_lines(s))),
            Request::Mount { name, on, now } => self.mount(to, name, on, now),
            Request::Log => ask(to, log),
        };
        r.unwrap_or_else(|e| Reply::Error(sentence(&e)))
    }

    /// Waits for something that needs tokio.
    fn wait<T>(&self, work: impl Future<Output = T>) -> Result<T, String> {
        let tasks = self.tasks.as_ref().ok_or(GONE)?;
        Ok(tasks.wait(work))
    }

    fn run(&mut self, to: &Handle, name: String, alone: bool) -> Answer {
        let found = ask(to, move |s| {
            let core = s.core().cloned().ok_or(NOT_READY)?;
            let task = find(&s.saved, &name, |t| vec![t.name.clone()])?.clone();
            if s.is_running(task.id) {
                return Err(format!("{} is already running", task.name));
            }
            let question = s.question_of(task.id);
            Ok((core, task, question, s.tasks.clone()))
        });
        let (core, task, question, tasks) = found.flatten()?;
        self.tasks = Some(tasks);
        let mut spec = task.spec.clone();
        spec.task = Some(task.id);
        if let Some((job, q)) = question {
            let preview = q.preview.clone();
            if alone {
                return Err(format!("{} waits for an answer already", task.name));
            }
            let reply = question_about(&spec, &preview);
            self.pending = Some(Pending::Question(Box::new(core), job, spec, preview));
            return Ok(reply);
        }
        if alone && schedule::start_now(&core.jobs, &task) {
            let text = "It starts as at its time, and asks in the app before it deletes or \
                        replaces files.";
            return Ok(Reply::Done(text.into()));
        }
        spec.check().map_err(|e| e.to_string())?;
        let there =
            self.wait(async { tokio::time::timeout(PATIENCE, ready(&core.daemon_state)).await })?;
        there.map_err(|_| NOT_READY)?;
        if spec.kind.is_sync() {
            return self.sync(core, spec, alone);
        }
        let (check, _) = self.wait(transfers::look(&core, &spec, false))?;
        let consent = match check {
            Check::Refused(e) => return Err(e),
            Check::Working => return Err(NOT_READY.into()),
            Check::Unknown(e) => {
                if alone {
                    return Err(format!("the destination could not be checked: {e}"));
                }
                let lines = vec![
                    format!("The destination could not be checked: {e}"),
                    "Files that are already there may be replaced.".into(),
                ];
                self.pending = Some(Pending::Replace(Box::new(core), spec, Consent::Unchecked));
                return Ok(Reply::Ask { lines, name: None });
            }
            Check::Found(c) => {
                if !c.is_empty() && spec.existing == Existing::Overwrite {
                    let lines = replaced(&spec, &c);
                    if alone {
                        return Err(format!("this needs your OK. {}", lines[0]));
                    }
                    let consent = Consent::Replace(c);
                    self.pending = Some(Pending::Replace(Box::new(core), spec, consent));
                    return Ok(Reply::Ask { lines, name: None });
                }
                Consent::Replace(c)
            }
        };
        self.submit(&core, spec, consent)
    }

    fn sync(&mut self, core: Core, spec: JobSpec, alone: bool) -> Answer {
        let dry = preview::dry_run(&core.rclone, &core.client, &spec);
        let p = self.wait(dry)?.map_err(|e| e.to_string())?;
        if p.tally().total() == 0 && !p.first && !p.retimes {
            return Ok(Reply::Done(
                "Nothing to do. Both sides are the same.".into(),
            ));
        }
        let action = spec.sync_action(p.clone());
        let types = matches!(action.risk(), Risk::TypeName { .. });
        if !types && !p.is_risky() && !p.first {
            let approved = action.approve("").map_err(|e| e.to_string())?;
            return self.submit(&core, spec, Consent::Sync(approved));
        }
        if alone {
            let n = counted(p.tally());
            return Err(format!(
                "this sync needs your OK: {n}. Run it in a terminal or in the app"
            ));
        }
        let reply = question_about(&spec, &p);
        self.pending = Some(Pending::Sync(Box::new(core), spec, p));
        Ok(reply)
    }

    fn yes(&mut self, pending: Option<Pending>, typed: &str) -> Answer {
        match pending.ok_or("nothing was asked")? {
            Pending::Replace(core, spec, consent) => self.submit(&core, spec, consent),
            Pending::Sync(core, spec, p) => {
                let action = spec.sync_action(p);
                let approved = action.approve(typed).map_err(|e| e.to_string())?;
                self.submit(&core, spec, Consent::Sync(approved))
            }
            Pending::Question(core, job, spec, p) => {
                let action = spec.sync_action(p);
                let approved = action.approve(typed).map_err(|e| e.to_string())?;
                let r = self.wait(async { core.jobs.answer(job, approved) })?;
                r.map_err(|e| e.to_string())?;
                Ok(Reply::Done("It goes on.".into()))
            }
        }
    }

    fn submit(&self, core: &Core, spec: JobSpec, consent: Consent) -> Answer {
        let title = job_title(&spec);
        // It starts others of its own.
        let id = self.wait(async { core.jobs.submit(spec, consent) })?;
        let id = id.map_err(|e| e.to_string())?;
        Ok(Reply::Done(format!("Started as number {id}: {title}")))
    }

    fn mount(&mut self, to: &Handle, name: String, on: bool, now: bool) -> Answer {
        let found = ask(to, move |s| {
            let mounts = s.core().ok_or(NOT_READY)?.mounts.clone();
            let all = mounts.list();
            let names = |m: &Mount| {
                let at = m.state.at().map(str::to_owned);
                let from = &m.spec.from;
                at.into_iter()
                    .chain([from.display(), from.name().into()])
                    .collect()
            };
            let one = find(&all, &name, names)?.clone();
            Ok((mounts, one, s.tasks.clone()))
        });
        let (mounts, one, tasks) = found.flatten()?;
        self.tasks = Some(tasks);
        let (id, name) = (one.spec.id, one.spec.from.display());
        let is_on = one.state.is_on();
        if on && is_on {
            let at = one.state.at().unwrap_or_default();
            return Ok(Reply::Done(format!("{name} is mounted already, at {at}.")));
        }
        if !on && !is_on {
            return Ok(Reply::Done(format!("{name} is not mounted.")));
        }
        if !on {
            // It goes on, however long this terminal waits.
            let work = self.wait(async {
                let work = tokio::spawn(async move {
                    match now {
                        true => mounts.unmount(id).await,
                        false => mounts.unmount_when_done(id).await,
                    }
                });
                tokio::time::timeout(PATIENCE, work).await
            })?;
            let Ok(done) = work else {
                return Ok(Reply::Done(format!(
                    "{name} is still in use or has files to upload. It is unmounted as soon as \
                     that is over. `--now` does not wait for it."
                )));
            };
            done.map_err(|e| e.to_string())??;
            return Ok(Reply::Done(format!("{name} is no longer mounted.")));
        }
        let get = || mounts.list().into_iter().find(|m| m.spec.id == id);
        self.wait(async {
            mounts.mount(id).await;
            // Perhaps it was being mounted already.
            let ends = Instant::now() + PATIENCE;
            while get().is_some_and(|m| m.state == MountState::Mounting) && Instant::now() < ends {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })?;
        let state = get();
        match state.map(|m| m.state) {
            Some(MountState::On { at, .. }) => {
                Ok(Reply::Done(format!("{name} is mounted at {at}.")))
            }
            Some(MountState::Failed(e)) => Err(e),
            _ => Err(format!("{name} could not be mounted")),
        }
    }
}

fn ask<T: Send + 'static>(
    to: &Handle,
    what: impl FnOnce(&mut State) -> T + Send + 'static,
) -> Result<T, String> {
    to.ask(what).ok_or_else(|| GONE.into())
}

/// The only one that is called like this. Capitals do not matter, unless they make a difference.
fn find<'a, T>(
    all: &'a [T],
    name: &str,
    names: impl Fn(&T) -> Vec<String>,
) -> Result<&'a T, String> {
    let exact: Vec<_> = all
        .iter()
        .filter(|t| names(t).iter().any(|n| n == name))
        .collect();
    let lower = name.to_lowercase();
    let close = || {
        let same = |t: &&T| names(t).iter().any(|n| n.to_lowercase() == lower);
        all.iter().filter(same).collect::<Vec<_>>()
    };
    let found = if exact.is_empty() { close() } else { exact };
    match found[..] {
        [one] => Ok(one),
        [] => Err(format!("there is nothing called {name}")),
        _ => Err(format!("{name} could mean several")),
    }
}

fn pair(to: &Handle, forget: bool) -> Answer {
    if forget {
        to.host.forget(|_| true).map_err(|e| e.to_string())?;
    }
    let code = to.host.let_in().map_err(|e| e.to_string())?;
    Ok(Reply::Code(Code {
        code,
        name: to.host.name().into(),
        address: to.host.address(),
    }))
}

fn devices(to: &Handle) -> Reply {
    let all = to.host.devices().into_iter().map(|d| Device {
        name: d.name,
        paired_at: d.since.as_second(),
        last_address: d.address,
    });
    Reply::Devices(all.collect())
}

fn remove_device(to: &Handle, name: &str) -> Answer {
    let all = to.host.devices();
    let key = find(&all, name, |d| vec![d.name.clone()])?.key.clone();
    to.host.forget(|k| k == key).map_err(|e| e.to_string())?;
    Ok(Reply::Done(format!("{name} can no longer connect.")))
}

fn status(s: &mut State) -> Status {
    let (rclone, ready) = match (&s.phase, s.daemon_state()) {
        (Phase::Locating, _) => ("starting".into(), false),
        (Phase::NeedRclone(why), _) => (why.clone(), false),
        (Phase::Installing { .. }, _) => ("being downloaded".into(), false),
        (Phase::Running(_), Some(DaemonState::Ready { version })) => (version, true),
        (Phase::Running(_), Some(DaemonState::NeedsConfigPassword { .. })) => {
            let text = "waits for the password of its settings. Enter it in the app.";
            (text.into(), false)
        }
        (Phase::Running(_), Some(DaemonState::Failed(e))) => (e, false),
        (Phase::Running(_), _) => ("starting".into(), false),
    };
    let jobs = s.core().map(|c| c.jobs.jobs()).unwrap_or_default();
    let paused = s.core().is_some_and(|c| c.jobs.is_paused());
    let mounts = s.core().map(|c| c.mounts.list()).unwrap_or_default();
    let now = s.now();
    let network = match s.network(&jobs) {
        Network::Online => "connected",
        Network::Off => "no network",
        Network::NoAnswer => "the storage does not answer",
    };
    Status {
        name: String::new(),
        address: None,
        paired_devices: 0,
        version: env!("CARGO_PKG_VERSION").into(),
        viewer: s.visitor().map(|v| v.link.peer.name.clone()),
        rclone,
        ready,
        network: network.into(),
        remotes: s.places.remotes.len(),
        mounted: mounts.iter().filter(|m| m.state.is_on()).count(),
        questions: jobs.iter().filter(|j| j.state == JobState::Asking).count(),
        news: dashboard::news(&jobs, paused, dashboard::next_run(&s.saved, &now), &now),
    }
}

fn word(state: JobState) -> &'static str {
    match state {
        JobState::Queued => "waiting",
        JobState::Starting | JobState::Running => "running",
        JobState::Asking => "needs your OK",
        JobState::Succeeded => "done",
        JobState::Failed => "failed",
        JobState::Cancelled => "stopped",
        JobState::Interrupted => "cut off",
    }
}

fn task_lines(s: &State) -> Vec<TaskLine> {
    let now = s.now();
    let line = |t: &Task| {
        let schedule = t.schedule.as_ref();
        let state = match (s.is_running(t.id), s.question_of(t.id), schedule) {
            (_, Some(_), _) => "needs your OK",
            (true, ..) => "running",
            (_, _, Some(p)) if p.is_live(&now) => "scheduled",
            _ => "by hand",
        };
        let last = t.last_run.as_ref();
        TaskLine {
            name: t.name.clone(),
            what: job_title(&t.spec),
            to: t.spec.to.display(),
            state: state.into(),
            last_run: last.map(|l| l.at as i64),
            last_result: last.map(|l| word(l.state).into()),
            last_error: last.and_then(|l| l.error.clone()),
            next_run: schedule
                .and_then(|p| p.next(&now))
                .map(|at| at.timestamp().as_second()),
            when_files_change: schedule.is_some_and(|p| p.watches().is_some()),
        }
    };
    s.saved.iter().map(line).collect()
}

fn transfer_lines(s: &mut State) -> Reply {
    let jobs = s.core().map(|c| c.jobs.jobs()).unwrap_or_default();
    let line = |j: &rt_core::jobs::Job| {
        let runs = j.state == JobState::Running;
        let failure = j.failures.first().map(|f| f.error.clone());
        TransferLine {
            id: j.id,
            what: job_title(&j.spec),
            to: j.spec.to.display(),
            state: word(j.state).into(),
            percent: runs.then(|| (job_row::fraction(j) * 100.0) as u8),
            bytes_per_second: runs.then_some(j.stats.speed),
            seconds_left: j.stats.eta.filter(|_| runs),
            finished_at: j.finished_at.map(|t| t as i64),
            error: j.error.clone().or(failure),
        }
    };
    Reply::Transfers(Transfers {
        paused: s.core().is_some_and(|c| c.jobs.is_paused()),
        transfers: jobs.iter().map(line).collect(),
    })
}

fn stop(s: &mut State, id: JobId) -> Answer {
    let jobs = &s.core().ok_or(NOT_READY)?.jobs;
    let job = jobs
        .job(id)
        .ok_or_else(|| format!("there is no transfer with number {id}"))?;
    if job.state.is_finished() {
        return Err(format!("number {id} has ended already"));
    }
    jobs.stop(id);
    Ok(Reply::Done(format!("Stopped: {}", job_title(&job.spec))))
}

fn pause(s: &mut State, on: bool) -> Answer {
    s.core().ok_or(NOT_READY)?.jobs.set_paused(on);
    let text = match on {
        true => "No more transfers start. What runs already goes on.",
        false => "Transfers start again.",
    };
    Ok(Reply::Done(text.into()))
}

fn mount_lines(s: &State) -> Vec<MountLine> {
    let all = s.core().map(|c| c.mounts.list()).unwrap_or_default();
    let line = |m: Mount| {
        let (state, pending) = match &m.state {
            MountState::Off => ("off", None),
            MountState::Mounting => ("starting", None),
            MountState::On { pending, .. } => ("on", *pending),
            MountState::Unmounting { pending, .. } => ("ending", *pending),
            MountState::Failed(_) => ("failed", None),
        };
        MountLine {
            name: m.spec.from.display(),
            state: state.into(),
            at: m.state.at().map(Into::into),
            waiting_uploads: pending,
            at_start: m.spec.at_start,
            error: match m.state {
                MountState::Failed(e) => Some(e),
                _ => None,
            },
        }
    };
    all.into_iter().map(line).collect()
}

fn log(s: &mut State) -> Reply {
    let all = s.recent.iter().map(|n| Line {
        at: n.at,
        bad: n.bad,
        text: n.text.clone(),
    });
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(|l| l.at);
    Reply::Log(all)
}

fn some(all: Vec<String>) -> impl Iterator<Item = String> {
    let more = all.len().saturating_sub(NAMED);
    let more = (more > 0).then(|| format!("  and {more} more"));
    all.into_iter().take(NAMED).chain(more)
}

fn replaced(spec: &JobSpec, all: &[Conflict]) -> Vec<String> {
    let n = crate::format::count(all.len(), "file");
    let mut lines = vec![format!("{n} in {} would be replaced:", spec.to.display())];
    lines.extend(some(all.iter().map(|c| format!("  {}", c.path)).collect()));
    lines
}

fn question_about(spec: &JobSpec, p: &Preview) -> Reply {
    let mut lines = vec![
        format!("{} to {}", job_title(spec), spec.to.display()),
        format!("{}:", counted(p.tally())),
    ];
    let all = p.changes().into_iter().map(|c| {
        let what = match c.what {
            What::New => "new",
            What::Updated => "updated",
            What::Deleted => "deleted",
            What::Both => "kept twice",
        };
        let side = if c.back { &spec.from } else { &spec.to };
        format!("  {what:<10} {}", side.join(&c.path).display())
    });
    lines.extend(some(all.collect()));
    let name = match spec.sync_action(p.clone()).risk() {
        Risk::TypeName { name, note } => {
            lines.push(note);
            Some(name)
        }
        Risk::Confirm { note, .. } => {
            lines.push(note);
            None
        }
    };
    Reply::Ask { lines, name }
}
