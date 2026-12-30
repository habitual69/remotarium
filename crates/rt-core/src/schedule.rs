//! Starts saved tasks at chosen times, within what a person agreed to.
use crate::{
    jobs::{Consent, Job, JobId, JobManager, JobSpec, SubmitError},
    reconnect::Return,
    safety::{Action, Approved},
    store::Store,
    tasks::Task,
};
use croner::parser::{CronParser, Seconds, Year};
use jiff::{
    Timestamp, ToSpan, ZonedDateTime,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fmt, sync::Arc, time::Duration};
use tokio::sync::watch;

/// How often to look at the clock.
const LOOK: Duration = Duration::from_secs(20);
/// Later than this, a run counts as missed. The computer slept or the app was closed.
const LATE: i64 = 5 * 60;
const USUAL_LIMIT: u32 = 50;
/// Minutes before each new try, for a run that failed without a network or was cut off.
const TRIES: [i64; 4] = [2, 5, 10, 15];
/// A try that is later than this is no longer worth it.
const TOO_LATE: i64 = 60 * 60;

/// Whether a run that ended in this way may be tried again after `tries` earlier tries.
pub(crate) fn may_try(tries: u8) -> bool {
    usize::from(tries) < TRIES.len()
}

/// When a task runs by itself, and what it may do then.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    /// Five fields as in cron, a day and time such as `2026-12-30T20:00` for a single run, or
    /// `changes/5` to run when files change, looking every five minutes in cloud storage, or
    /// `changes/auto` to look as often as makes sense.
    /// In this computer's time.
    pub when: String,
    pub on: bool,
    /// Run once as soon as possible if the time passed while the computer was off.
    pub catch_up: bool,
    /// A sync that would delete more than this does nothing at all.
    pub max_delete: u32,
    /// A sync that would delete or replace files waits for a person's answer.
    #[serde(default = "yes")]
    pub ask: bool,
    /// What the job looked like when a person agreed to it.
    agreed: String,
    /// What its remotes stood for then.
    #[serde(default)]
    places: String,
    /// Nothing runs before this day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    starts: Option<String>,
    /// Everything up to this time is dealt with. Seconds since 1970.
    pub(crate) seen: i64,
    /// Stands for the files that were dealt with, if it runs when files change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) known: Option<String>,
}

fn yes() -> bool {
    true
}

impl Schedule {
    /// A job that needs approval when a person starts it also needs it here. `places` comes
    /// from [`of_job`](crate::places::of_job).
    pub fn new(
        when: &str,
        spec: &JobSpec,
        places: String,
        approved: Option<&Approved>,
        now: &ZonedDateTime,
    ) -> Result<Self, SubmitError> {
        if spec.kind.is_sync() && !approved.is_some_and(|a| spec.is_approved(a)) {
            return Err(SubmitError::NotApproved);
        }
        let shown = match approved.map(Approved::action) {
            Some(Action::Sync { preview: p, .. }) => p.deletes.len() + p.back_deletes.len(),
            _ => 0,
        };
        Ok(Self {
            when: when.trim().to_owned(),
            on: true,
            catch_up: true,
            max_delete: USUAL_LIMIT.max(shown.try_into().unwrap_or(u32::MAX)),
            ask: true,
            agreed: fingerprint(spec),
            places,
            starts: None,
            seen: now.timestamp().as_second(),
            known: None,
        })
    }

    /// Whether a person agreed to this very job. Editing it takes that back.
    pub fn covers(&self, spec: &JobSpec) -> bool {
        self.agreed == fingerprint(spec)
    }

    pub fn starts(&self) -> Option<Date> {
        self.starts.as_ref()?.parse().ok()
    }
    pub fn start_on(&mut self, day: Option<Date>) {
        self.starts = day.map(|d| d.to_string());
    }

    pub fn next(&self, now: &ZonedDateTime) -> Option<ZonedDateTime> {
        let next = || next_from(&self.when, self.starts(), now);
        self.on.then(next).flatten()
    }

    /// If it runs when files change: how often to look in cloud storage.
    pub fn watches(&self) -> Option<Look> {
        self.on.then(|| changes(&self.when)).flatten()
    }
    /// Whether it still runs by itself at all.
    pub fn is_live(&self, now: &ZonedDateTime) -> bool {
        self.watches().is_some() || self.next(now).is_some()
    }
    /// The same job was saved again, so it has the same files behind it.
    pub(crate) fn keep_known(&mut self, old: Self) {
        if self.agreed == old.agreed {
            self.known = old.known;
        }
    }

    /// Whether a run is due, after which this counts as dealt with.
    fn due(&self, now: &ZonedDateTime) -> Due {
        // The clock was wrong for a while. Waiting until it gets there could take years.
        if self.seen > now.timestamp().as_second() + 86_400 {
            return Due::Missed;
        }
        let seen = Timestamp::from_second(self.seen).unwrap_or(now.timestamp());
        let Some(at) = self.next(&seen.to_zoned_datetime(now.time_zone().clone())) else {
            return Due::No;
        };
        if at > *now {
            return Due::No;
        }
        let late = now.timestamp().as_second() - at.timestamp().as_second() > LATE;
        if late && !self.catch_up {
            return Due::Missed;
        }
        Due::Now
    }
}

#[derive(PartialEq)]
enum Due {
    No,
    Now,
    Missed,
}

/// A person's lasting agreement to one job, within a limit. Only a [`Schedule`] makes one.
#[derive(Debug, Clone)]
pub struct Standing {
    job: String,
    pub(crate) ask: bool,
    pub(crate) places: String,
    pub(crate) max_delete: usize,
}

impl Standing {
    fn of(schedule: &Schedule, spec: &JobSpec) -> Option<Self> {
        schedule.covers(spec).then(|| Self {
            job: schedule.agreed.clone(),
            ask: schedule.ask,
            places: schedule.places.clone(),
            max_delete: schedule.max_delete as usize,
        })
    }
    pub(crate) fn covers(&self, spec: &JobSpec) -> bool {
        self.job == fingerprint(spec)
    }
}

/// Changes with everything that decides what a job does.
fn fingerprint(spec: &JobSpec) -> String {
    let spec = JobSpec {
        task: None,
        scheduled: false,
        per_file_limit: None,
        ..spec.clone()
    };
    let text = serde_json::to_vec(&spec).unwrap_or_default();
    let hash = Sha256::digest(text);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// The first time after `after`, or `None` if there is none or the text makes no sense.
pub fn next(when: &str, after: &ZonedDateTime) -> Option<ZonedDateTime> {
    if let Some(at) = single(when) {
        let at = at.to_zoned_datetime(after.time_zone().clone()).ok()?;
        return (at > *after).then_some(at);
    }
    let parser = CronParser::builder()
        .seconds(Seconds::Disallowed)
        .year(Year::Disallowed)
        .build();
    let cron = parser.parse(when).ok()?;
    cron.find_next_occurrence(after, false).ok()
}

/// As [`next`], but not before the day `starts`.
pub fn next_from(when: &str, starts: Option<Date>, after: &ZonedDateTime) -> Option<ZonedDateTime> {
    let start = starts.and_then(|d| d.to_zoned_datetime(after.time_zone().clone()).ok());
    // A run at midnight still belongs to the day.
    let start = start.and_then(|s| s.checked_sub(1.second()).ok());
    match start.filter(|s| s > after) {
        Some(start) => next(when, &start),
        None => next(when, after),
    }
}

/// The time of a schedule with a single run.
fn single(when: &str) -> Option<DateTime> {
    when.contains('T').then(|| when.parse().ok()).flatten()
}

fn changes(when: &str) -> Option<Look> {
    match when.strip_prefix("changes/")? {
        "auto" => Some(Look::Soon),
        n => n.parse().ok().filter(|n| *n > 0).map(Look::Minutes),
    }
}

/// How often to look for changes in cloud storage, which doesn't tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Every few seconds, or less often where that takes long or costs money.
    Soon,
    Minutes(u8),
}

/// The usual kinds of schedule, for people who don't know cron.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    /// A single run.
    Once(DateTime),
    Minutes(u8),
    Hours(u8),
    Daily(Clock),
    /// Sunday is 0.
    Weekly([bool; 7], Clock),
    /// `None` is the last day.
    Monthly(Option<u8>, Clock),
    /// As soon as files change.
    Changes(Look),
    Custom(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub hour: u8,
    pub minute: u8,
}

impl fmt::Display for Clock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

impl When {
    pub fn read(cron: &str) -> Self {
        let when = Self::preset(cron).filter(|w| w.cron() == cron);
        when.unwrap_or_else(|| Self::Custom(cron.to_owned()))
    }

    fn preset(cron: &str) -> Option<Self> {
        if let Some(at) = single(cron) {
            return Some(Self::Once(at));
        }
        if let Some(look) = changes(cron) {
            return Some(Self::Changes(look));
        }
        let fields: Vec<_> = cron.split(' ').collect();
        let [minute, hour, day, "*", weekday] = fields[..] else {
            return None;
        };
        let every = |f: &str| match f.strip_prefix("*/") {
            Some(n) => n.parse().ok(),
            None => (f == "*").then_some(1),
        };
        let any_day = (day, weekday) == ("*", "*");
        if any_day && hour == "*" && minute.starts_with('*') {
            return Some(Self::Minutes(every(minute)?));
        }
        if any_day && minute == "0" && hour.starts_with('*') {
            return Some(Self::Hours(every(hour)?));
        }
        let clock = Clock {
            hour: hour.parse().ok().filter(|h| *h < 24)?,
            minute: minute.parse().ok().filter(|m| *m < 60)?,
        };
        match (day, weekday) {
            ("*", "*") => Some(Self::Daily(clock)),
            ("*", days) => {
                let mut chosen = [false; 7];
                for d in days.split(',') {
                    *chosen.get_mut(d.parse::<usize>().ok()?)? = true;
                }
                Some(Self::Weekly(chosen, clock))
            }
            ("L", "*") => Some(Self::Monthly(None, clock)),
            (d, "*") => Some(Self::Monthly(Some(d.parse().ok()?), clock)),
            _ => None,
        }
    }

    pub fn cron(&self) -> String {
        let every = |n: u8| match n {
            1 => "*".to_owned(),
            n => format!("*/{n}"),
        };
        let at = |c: &Clock| format!("{} {}", c.minute, c.hour);
        match self {
            Self::Once(at) => at.strftime("%Y-%m-%dT%H:%M").to_string(),
            Self::Minutes(n) => format!("{} * * * *", every(*n)),
            Self::Hours(n) => format!("0 {} * * *", every(*n)),
            Self::Daily(c) => format!("{} * * *", at(c)),
            Self::Weekly(days, c) => {
                let chosen = (0..7).filter(|d| days[*d]).map(|d| d.to_string());
                format!("{} * * {}", at(c), chosen.collect::<Vec<_>>().join(","))
            }
            Self::Monthly(None, c) => format!("{} L * *", at(c)),
            Self::Monthly(Some(d), c) => format!("{} {d} * *", at(c)),
            Self::Changes(Look::Soon) => "changes/auto".into(),
            Self::Changes(Look::Minutes(n)) => format!("changes/{n}"),
            Self::Custom(text) => text.clone(),
        }
    }
}

pub const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

impl fmt::Display for When {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Once(at) => write!(f, "Once, on {}", at.strftime("%-d %b %Y at %H:%M")),
            Self::Minutes(1) => write!(f, "Every minute"),
            Self::Minutes(n) => write!(f, "Every {n} minutes"),
            Self::Hours(1) => write!(f, "Every hour"),
            Self::Hours(n) => write!(f, "Every {n} hours"),
            Self::Daily(c) => write!(f, "Every day at {c}"),
            Self::Weekly(days, c) => {
                // The week starts on Monday, as in most of the world.
                let names = [1, 2, 3, 4, 5, 6, 0].into_iter().filter(|d| days[*d]);
                let names: Vec<_> = names.map(|d| WEEKDAYS[d]).collect();
                match names.split_last() {
                    Some((last, rest)) if !rest.is_empty() => {
                        write!(f, "{} and {last} at {c}", rest.join(", "))
                    }
                    _ => write!(f, "{} at {c}", names.concat()),
                }
            }
            Self::Monthly(None, c) => write!(f, "On the last day of each month at {c}"),
            Self::Monthly(Some(d), c) => write!(f, "On day {d} of each month at {c}"),
            Self::Changes(_) => write!(f, "Whenever the folder changes"),
            Self::Custom(text) => write!(f, "At the times “{text}”"),
        }
    }
}

pub struct Scheduler {
    store: Arc<Store>,
    jobs: JobManager,
    returns: Option<watch::Receiver<Return>>,
}

impl Scheduler {
    pub fn new(store: Arc<Store>, jobs: JobManager) -> Self {
        Self {
            store,
            jobs,
            returns: None,
        }
    }

    /// Runs that failed without a network get their next try as soon as it is there again.
    pub fn on_return(mut self, returns: watch::Receiver<Return>) -> Self {
        self.returns = Some(returns);
        self
    }

    /// Looks at the clock until it is dropped.
    pub async fn run(mut self) {
        let mut returned = false;
        loop {
            // Asked each time, because people travel.
            let zone = TimeZone::try_system().unwrap_or(TimeZone::UTC);
            self.look_after(&Timestamp::now().to_zoned_datetime(zone), returned);
            returned = came_back(&mut self.returns, LOOK).await;
        }
    }

    /// Starts what is due.
    pub fn look(&self, now: &ZonedDateTime) {
        self.look_after(now, false);
    }

    /// `returned` if the network was away until now.
    pub fn look_after(&self, now: &ZonedDateTime, returned: bool) {
        // Tried again soon if the data can't be read.
        let Ok(tasks) = self.store.tasks() else {
            return;
        };
        self.jobs.withdraw(&tasks);
        let jobs = self.jobs.jobs();
        for task in tasks {
            let Some(schedule) = &task.schedule else {
                continue;
            };
            let latest = jobs.iter().find(|j| j.spec.task == Some(task.id));
            let due = schedule.due(now);
            // Without this note it would start again and again, so it does not start.
            let noted = || {
                let seen = now.timestamp().as_second();
                self.store.task_seen(task.id, seen).is_ok()
            };
            if due != Due::No && noted() && due == Due::Now {
                start(&self.jobs, &task, schedule, None);
            } else if let Some(old) = latest.filter(|j| schedule.on && is_time(j, now, returned)) {
                start(&self.jobs, &task, schedule, Some(old.id));
            }
        }
    }
}

/// Starts a task that a person agreed to, unless it runs already. `old` is the run that this
/// one tries again. Whether it was taken care of, even if only by noting why it can't run.
pub(crate) fn start(
    jobs: &JobManager,
    task: &Task,
    schedule: &Schedule,
    old: Option<JobId>,
) -> bool {
    let mine = |j: &Job| j.spec.task == Some(task.id) && !j.state.is_finished();
    if jobs.jobs().iter().any(mine) {
        return false;
    }
    let mut spec = task.spec.clone();
    (spec.task, spec.scheduled) = (Some(task.id), true);
    let why = match Standing::of(schedule, &spec) {
        Some(s) => match jobs.add(old, spec.clone(), Consent::Standing(s)) {
            Ok(_) => return true,
            Err(e) => e.to_string(),
        },
        None => "This task was changed after its schedule was made. Open the schedule and save \
                 it again to agree to the change."
            .into(),
    };
    jobs.refused(spec, &why);
    true
}

/// Starts a task as at its time, so a person answers in the app before files are lost. `false` if
/// nobody agreed to a schedule for it.
pub fn start_now(jobs: &JobManager, task: &Task) -> bool {
    let schedule = task.schedule.as_ref();
    let agreed = schedule.filter(|s| task.spec.kind.is_sync() && s.covers(&task.spec));
    agreed.is_some_and(|s| start(jobs, task, s, None))
}

/// Waits, but not longer than until the network returns. Whether it did.
pub(crate) async fn came_back(
    returns: &mut Option<watch::Receiver<Return>>,
    most: Duration,
) -> bool {
    let back = async {
        let changed = match returns {
            Some(r) => r.changed().await.is_ok(),
            None => false,
        };
        // Without anyone who tells, only the time counts.
        if !changed {
            std::future::pending().await
        }
    };
    tokio::time::timeout(most, back).await.is_ok()
}

/// Whether a run that ended early gets its next try now.
fn is_time(job: &Job, now: &ZonedDateTime, returned: bool) -> bool {
    let (Some(ended), Some(wait)) = (job.finished_at, TRIES.get(usize::from(job.tries))) else {
        return false;
    };
    let since = now.timestamp().as_second() - ended as i64;
    let wait = if returned { 0 } else { wait * 60 };
    job.again && (wait..TOO_LATE).contains(&since)
}
