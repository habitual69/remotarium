//! What the dashboard shows. Every number comes from the app's own records or from rclone.
use crate::{
    format,
    state::{Screen, State, job_title, sentence},
    widgets::job_row,
};
use jiff::{
    ToSpan, ZonedDateTime,
    civil::{Date, Time},
};
use rt_core::{
    advice::advice,
    daemon::DaemonState,
    jobs::{Job, JobState},
    location::Location,
    rc::types::About,
    store::Store,
    tally::Day,
    tasks::{Task, TaskId},
};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Range {
    /// The last minute.
    Live,
    #[default]
    Week,
    Month,
    Year,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Show {
    /// Downloads and uploads.
    #[default]
    Both,
    Received,
    Sent,
    /// What was copied, moved and synced, also without the internet.
    Copies,
}

impl Show {
    pub fn of(self, day: &Day) -> i64 {
        match self {
            Self::Copies => day.bytes,
            _ => self.parts(day).iter().sum(),
        }
    }
    /// The lower and the upper part of a bar.
    pub fn parts(self, day: &Day) -> [i64; 2] {
        match self {
            Self::Both => [day.received, day.sent],
            Self::Received => [day.received, 0],
            Self::Sent => [0, day.sent],
            Self::Copies => [day.bytes, 0],
        }
    }
}

/// Scheduled runs by day: when, and the name of the task.
type Runs = BTreeMap<Date, Vec<(Time, String)>>;

#[derive(Default)]
pub struct Dashboard {
    pub range: Range,
    pub show: Show,
    /// The first day of the month in the calendar. `None` is this month.
    pub month: Option<Date>,
    /// The chosen day. `None` is today.
    pub day: Option<Date>,
    /// Show free instead of used space.
    pub free: bool,
    pub spaces: Vec<Space>,
    /// Places that gave no answer.
    pub silent: Vec<Silent>,
    /// How many bytes were counted in places that can't say it, and when. By the name of rclone.
    pub counted: BTreeMap<String, (i64, i64)>,
    /// They are being counted now.
    pub counting: Vec<Location>,
    asked: Option<Instant>,
    pub asking: bool,
    /// Something changed while they were asked.
    ask_again: bool,
    /// Read again after a transfer ended, or when more was saved.
    pub(crate) days: Option<(u64, Vec<Day>)>,
    /// The runs of a month, and the minute they were looked up in.
    runs: Option<(Date, i64, Runs)>,
}

/// How full one place is.
#[derive(Debug, Clone, PartialEq)]
pub struct Space {
    pub at: Location,
    pub used: i64,
    pub total: Option<i64>,
}

/// Why a place does not say how full it is.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// Its service has no such answer. What is in there can be counted.
    Mute,
    /// The sign-in is no longer valid.
    SignIn,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Silent {
    pub at: Location,
    pub why: Why,
}

impl Why {
    fn of(raw: &str) -> Self {
        if raw.contains("doesn't support about") {
            return Self::Mute;
        }
        match advice(raw) {
            Some(a) if a.contains("sign in again") => Self::SignIn,
            Some(a) => Self::Failed(a.to_owned()),
            None => Self::Failed(sentence(raw)),
        }
    }
}

impl Space {
    fn new(at: Location, about: About) -> Option<Self> {
        let all_but_free = about.total.zip(about.free).map(|(t, f)| t - f);
        // Other things than files can also take up space.
        let used = all_but_free.or(about.used)?.max(0);
        let total = about.total.filter(|t| *t > 0);
        Some(Self { at, used, total })
    }
    pub fn free(&self) -> Option<i64> {
        self.total.map(|t| (t - self.used).max(0))
    }
}

/// Which color of `Tokens::parts` each place has. In a ring the last one is next to the first,
/// also when only the first `known` of `all` places are in it.
pub fn colors(all: usize, known: usize) -> &'static [usize] {
    match (all, known) {
        (0..=4, _) => &[0, 1, 3, 4],
        (_, 3) => &[0, 1, 3, 2, 4],
        _ => &[0, 1, 2, 3, 4],
    }
}

/// One bar of the chart.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    /// Below the bar. Empty where there is no room for all of them.
    pub name: String,
    pub full: String,
    pub sum: Day,
}

pub struct Period {
    pub bars: Vec<Bar>,
    /// All bars together.
    pub sum: Day,
    pub total: i64,
    /// The same length of time before that.
    pub before: i64,
}

fn month_of(date: Date) -> Date {
    date.first_of_month()
}

/// Adds up `days` for the bars that end with today.
pub fn period(days: &[Day], today: Date, range: Range, show: Show) -> Period {
    let sum = |from: Date, to: Date| {
        let mut sum = Day::default();
        let inside = days.iter().filter(|d| (from..to).contains(&d.date));
        inside.for_each(|d| sum.add(d));
        sum
    };
    let day = |n: i32| today.saturating_sub(n.days());
    let month = |n: i32| month_of(today).saturating_sub(n.months());
    let tomorrow = today.saturating_add(1.day());
    let (n, bars): (i32, Vec<Bar>) = match range {
        Range::Year => {
            let bar = |i| {
                let (from, to) = (month(i), month(i).saturating_add(1.month()));
                Bar {
                    name: from.strftime("%b").to_string(),
                    full: from.strftime("%B %Y").to_string(),
                    sum: sum(from, to),
                }
            };
            (12, (0..12).rev().map(bar).collect())
        }
        _ => {
            let n = if range == Range::Week { 7 } else { 30 };
            let bar = |i| {
                let date = day(i);
                let name = match range {
                    Range::Week => date.strftime("%a").to_string(),
                    _ if i % 5 == 0 => date.strftime("%-d %b").to_string(),
                    _ => String::new(),
                };
                Bar {
                    name,
                    full: date.strftime("%A, %-d %B").to_string(),
                    sum: sum(date, date.saturating_add(1.day())),
                }
            };
            (n, (0..n).rev().map(bar).collect())
        }
    };
    let before = match range {
        // As much of the last month as there is of this one.
        Range::Year => sum(month(2 * n - 1), tomorrow.saturating_sub(n.months())),
        _ => sum(day(2 * n - 1), day(n - 1)),
    };
    let mut all = Day::default();
    bars.iter().for_each(|b| all.add(&b.sum));
    Period {
        sum: all,
        total: bars.iter().map(|b| show.of(&b.sum)).sum(),
        before: show.of(&before),
        bars,
    }
}

/// How much more or less than before, in percent. `None` if there is nothing to compare with.
pub fn change(now: i64, before: i64) -> Option<i64> {
    (before > 0).then(|| ((now - before) as f64 / before as f64 * 100.0).round() as i64)
}

/// Part of the transfers since `from` that ended well.
pub fn success(days: &[Day], from: Date) -> Option<f32> {
    let recent = days.iter().filter(|d| d.date >= from);
    let (done, failed) = recent.fold((0, 0), |s, d| (s.0 + d.done, s.1 + d.failed));
    (done + failed > 0).then(|| done as f32 / (done + failed) as f32)
}

/// The first run of every task on each day of a month, from now on.
pub fn runs(tasks: &[Task], month: Date, now: &ZonedDateTime) -> Runs {
    let mut all = Runs::new();
    let end = month.saturating_add(1.month());
    let Ok(start) = month.to_zoned_datetime(now.time_zone().clone()) else {
        return all;
    };
    for task in tasks {
        let Some(schedule) = task.schedule.as_ref().filter(|s| s.covers(&task.spec)) else {
            continue;
        };
        // A run at midnight still belongs to the month.
        let before = start.saturating_sub(1.second());
        let mut after = if *now > before { now.clone() } else { before };
        while let Some(at) = schedule.next(&after).filter(|at| at.date() < end) {
            all.entry(at.date())
                .or_default()
                .push((at.time(), task.name.clone()));
            let Ok(next) = at
                .date()
                .tomorrow()
                .and_then(|d| d.to_zoned_datetime(now.time_zone().clone()))
            else {
                break;
            };
            after = next.saturating_sub(1.second());
        }
    }
    all.values_mut().for_each(|day| day.sort());
    all
}

/// What still runs on one day: when first, and which task.
pub fn on_day(tasks: &[Task], day: Date, now: &ZonedDateTime) -> Vec<(String, TaskId, String)> {
    let start = day.to_zoned_datetime(now.time_zone().clone());
    let Ok(before) = start.map(|s| s.saturating_sub(1.second())) else {
        return vec![];
    };
    let after = if *now > before { now } else { &before };
    let runs = tasks.iter().filter_map(|t| {
        let schedule = t.schedule.as_ref().filter(|s| s.covers(&t.spec))?;
        let at = schedule.next(after).filter(|at| at.date() == day)?;
        Some((at.strftime("%H:%M").to_string(), t.id, t.name.clone()))
    });
    let mut runs: Vec<_> = runs.collect();
    runs.sort();
    runs
}

/// The next scheduled run of all.
pub fn next_run(tasks: &[Task], now: &ZonedDateTime) -> Option<(ZonedDateTime, String)> {
    let next = tasks.iter().filter_map(|t| {
        let schedule = t.schedule.as_ref().filter(|s| s.covers(&t.spec))?;
        Some((schedule.next(now)?, t.name.clone()))
    });
    next.min_by(|a, b| a.0.cmp(&b.0))
}

/// `22:00 today`, `06:00 tomorrow` or `06:00 on 4 Jan`.
pub fn when(at: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let time = at.strftime("%H:%M");
    let day = at.date();
    if day == now.date() {
        format!("{time} today")
    } else if now.date().tomorrow().ok() == Some(day) {
        format!("{time} tomorrow")
    } else {
        format!("{time} on {}", at.strftime("%-d %b"))
    }
}

/// What goes on, in whole sentences.
pub fn news(
    jobs: &[Job],
    paused: bool,
    next: Option<(ZonedDateTime, String)>,
    now: &ZonedDateTime,
) -> Vec<String> {
    let mut out = vec![];
    let open: Vec<_> = jobs.iter().filter(|j| j.state.is_active()).collect();
    let running = open.iter().rev().find(|j| j.state == JobState::Running);
    match running.or(open.last()) {
        Some(job) if job.state == JobState::Running => {
            let mut text = format!("{} to {}", job_title(&job.spec), job.spec.to.display());
            text.push_str(&format!(
                ", {} done",
                job_row::percent(job_row::fraction(job))
            ));
            if let Some(left) = job.stats.eta {
                text.push_str(&format!(", {}", format::eta(left)));
            }
            out.push(text + ".");
            if open.len() > 1 {
                out.push(format!("{} more to do after it.", open.len() - 1));
            }
        }
        Some(_) if paused => {
            let n = format::count(open.len(), "transfer");
            out.push(format!("The queue is paused, with {n} in it."));
        }
        Some(_) => out.push("The next transfer is about to start.".into()),
        None => out.push("Nothing is being transferred.".into()),
    }
    let asking = jobs.iter().filter(|j| j.state == JobState::Asking);
    match asking.count() {
        0 => {}
        1 => out.push("One sync is waiting for your OK.".into()),
        n => out.push(format!("{n} syncs are waiting for your OK.")),
    }
    let failed = recent_failures(jobs, now);
    if failed > 0 {
        let n = format::count(failed, "transfer");
        out.push(format!("{n} did not finish in the last 7 days."));
    }
    if let Some((at, name)) = next {
        out.push(format!("Next scheduled: {name}, {}.", when(&at, now)));
    }
    out
}

pub fn recent_failures(jobs: &[Job], now: &ZonedDateTime) -> usize {
    let week = now.timestamp().as_second() - 7 * 86_400;
    let bad = |j: &&Job| {
        matches!(j.state, JobState::Failed | JobState::Interrupted)
            && !j.again
            && j.finished_at.is_some_and(|t| t as i64 >= week)
    };
    jobs.iter().filter(bad).count()
}

/// These show the files of another remote, whose space would be counted twice.
pub(crate) const WRAPPERS: [&str; 9] = [
    "alias", "cache", "chunker", "combine", "compress", "crypt", "hasher", "union", "memory",
];
const VIEW_KEY: &str = "dashboard_view";
const COUNTED_KEY: &str = "counted_space";

impl Dashboard {
    /// As it was left.
    pub fn saved(store: &Store) -> Self {
        let text = store.setting(VIEW_KEY).ok().flatten().unwrap_or_default();
        let mut parts = text.split(' ').map(str::parse::<usize>);
        let mut next = || parts.next().and_then(Result::ok);
        let ranges = [Range::Live, Range::Week, Range::Month, Range::Year];
        let shows = [Show::Both, Show::Received, Show::Sent, Show::Copies];
        let range = next().and_then(|i| ranges.get(i).copied());
        let show = next().and_then(|i| shows.get(i).copied());
        let counted = store.setting(COUNTED_KEY).ok().flatten();
        let counted = counted.and_then(|t| serde_json::from_str(&t).ok());
        Self {
            range: range.unwrap_or_default(),
            show: show.unwrap_or_default(),
            counted: counted.unwrap_or_default(),
            ..Self::default()
        }
    }
}

impl Dashboard {
    /// Fills in what was counted, for places that can't say it.
    fn use_counted(&mut self) {
        let Self {
            spaces,
            silent,
            counted,
            ..
        } = self;
        for space in spaces.iter_mut().filter(|s| s.total.is_none()) {
            if let Some((bytes, _)) = counted.get(&space.at.fs) {
                space.used = *bytes;
            }
        }
        silent.retain(|one| {
            let known = counted.get(&one.at.fs).filter(|_| one.why == Why::Mute);
            if let Some((used, _)) = known {
                spaces.push(Space {
                    at: one.at.clone(),
                    used: *used,
                    total: None,
                });
            }
            known.is_none()
        });
        // So that those in the ring of free space are the first ones of the other ring.
        spaces.sort_by_key(|space| space.total.is_none());
    }
}

/// How long an answer about free space is good enough.
const FRESH: Duration = Duration::from_secs(15 * 60);

impl State {
    /// Days with transfers, for as long as the charts reach back.
    /// With today as far as it got.
    pub fn days(&mut self) -> Vec<Day> {
        let today = self.now().date();
        let (saves, [sent, received]) = self.unsaved();
        let known = self.dashboard.days.take();
        let known = known.filter(|(n, _)| *n == saves);
        let (_, mut days) = self
            .dashboard
            .days
            .insert(known.unwrap_or_else(|| {
                let from = month_of(today).saturating_sub(24.months());
                (saves, self.store.days(from).unwrap_or_default())
            }))
            .clone();
        let mut now = Day {
            date: today,
            sent,
            received,
            opened: received,
            ..Day::default()
        };
        for job in self.core().map(|c| c.jobs.jobs()).unwrap_or_default() {
            // One that ended in this moment is in the saved days from the next frame on.
            if self.is_open(job.id) && !job.spec.dry_run {
                now.add(&Day::so_far(&job));
            }
        }
        if now.moved() > 0 {
            match days.iter_mut().find(|d| d.date == today) {
                Some(d) => d.add(&now),
                None => days.push(now),
            }
        }
        days
    }

    /// Remembers what the large chart shows.
    pub fn look_at(&mut self, range: Range, show: Show) {
        (self.dashboard.range, self.dashboard.show) = (range, show);
        let text = format!("{} {}", range as u8, show as u8);
        if let Err(e) = self.store.set_setting(VIEW_KEY, Some(&text)) {
            self.complain(e.to_string());
        }
    }

    /// Scheduled runs of a month. Looking them up for every frame would be slow.
    pub fn runs(&mut self, month: Date) -> &Runs {
        let now = self.now();
        let minute = now.timestamp().as_second() / 60;
        let known = self.dashboard.runs.take();
        let known = known.filter(|(m, at, _)| (*m, *at) == (month, minute));
        let found = known.unwrap_or_else(|| (month, minute, runs(&self.saved, month, &now)));
        &self.dashboard.runs.insert(found).2
    }
    pub fn forget_runs(&mut self) {
        self.dashboard.runs = None;
    }

    /// Asks every place how full it is, now and then, while someone looks.
    pub fn look_at_space(&mut self, now: bool) {
        let ready = matches!(self.daemon_state(), Some(DaemonState::Ready { .. }));
        let fresh = self.dashboard.asked.is_some_and(|a| a.elapsed() < FRESH);
        if !ready || !self.places.loaded || self.dashboard.asking || fresh && !now {
            return;
        }
        let Some(files) = self.core().map(|c| c.files.clone()) else {
            return;
        };
        let mut all: Vec<Location> = vec![];
        let own = |r: &&rt_core::remotes::RemoteInfo| !WRAPPERS.contains(&r.kind.as_str());
        let remotes = self.places.remotes.iter().filter(own);
        let remotes = remotes.map(|r| Location::remote(&r.name));
        let top = |l: &Location| Location {
            fs: l.fs.clone(),
            path: String::new(),
        };
        for at in remotes.chain(self.places.local.iter().map(top)) {
            if !all.contains(&at) {
                all.push(at);
            }
        }
        self.dashboard.asking = true;
        self.dashboard.ask_again = false;
        let engine = self.engine;
        self.tasks.run(async move {
            // A few at a time, and none of them can hold up the others for long.
            let few = Arc::new(tokio::sync::Semaphore::new(4));
            let asked: Vec<_> = all
                .into_iter()
                .map(|at| {
                    let (files, few) = (files.clone(), few.clone());
                    tokio::spawn(async move {
                        let _turn = few.acquire().await;
                        let about = tokio::time::timeout(Duration::from_secs(20), files.about(&at));
                        let why = match about.await {
                            Ok(Ok(about)) => match Space::new(at.clone(), about) {
                                Some(space) => return Ok(space),
                                None => Why::Mute,
                            },
                            Ok(Err(e)) => Why::of(&e.to_string()),
                            Err(_) => Why::Failed("It did not answer in time.".into()),
                        };
                        Err(Silent { at, why })
                    })
                })
                .collect();
            let (mut found, mut silent) = (vec![], vec![]);
            for one in asked {
                match one.await {
                    Ok(Ok(space)) => found.push(space),
                    Ok(Err(one)) => silent.push(one),
                    Err(_) => {}
                }
            }
            move |s: &mut Self| {
                s.dashboard.asking = false;
                if s.engine != engine {
                    return;
                }
                let again = std::mem::take(&mut s.dashboard.ask_again);
                s.dashboard.asked = (!again).then(Instant::now);
                // What a place says itself is better than what was counted once.
                let says = |fs: &String| found.iter().any(|f| f.at.fs == *fs);
                s.dashboard.counted.retain(|fs, _| !says(fs));
                (s.dashboard.spaces, s.dashboard.silent) = (found, silent);
                s.dashboard.use_counted();
            }
        });
    }

    /// Looks at every file there. Only when somebody wants it: it can take long, and some
    /// services charge for long lists.
    pub fn count_space(&mut self, at: Location) {
        let Some(files) = self.core().map(|c| c.files.clone()) else {
            return;
        };
        if self.dashboard.counting.contains(&at) {
            return;
        }
        self.dashboard.counting.push(at.clone());
        let engine = self.engine;
        self.tasks.run(async move {
            let size = files.size(&at).await;
            move |s: &mut Self| {
                s.dashboard.counting.retain(|c| *c != at);
                if s.engine != engine {
                    return;
                }
                let bytes = match size {
                    Ok(size) => size.bytes,
                    Err(e) => {
                        let why = e.to_string();
                        let why = advice(&why).map_or_else(|| sentence(&why), str::to_owned);
                        let name = at.root_name();
                        return s.complain(format!("{name} could not be counted. {why}"));
                    }
                };
                let now = s.now().timestamp().as_second();
                s.dashboard.counted.insert(at.fs.clone(), (bytes, now));
                s.dashboard.use_counted();
                let text = serde_json::to_string(&s.dashboard.counted).expect("plain numbers");
                if let Err(e) = s.store.set_setting(COUNTED_KEY, Some(&text)) {
                    s.complain(e.to_string());
                }
            }
        });
    }

    pub fn sign_in_again(&mut self, at: &Location) {
        self.screen = Screen::Remotes;
        self.edit_remote(at.root_name().to_owned());
    }
    /// After the remotes changed, or when the network is there again.
    pub fn forget_space(&mut self) {
        self.dashboard.asked = None;
        self.dashboard.ask_again = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{civil::date, tz::TimeZone};
    use rt_core::{
        jobs::{JobKind, JobSpec},
        schedule::Schedule,
    };

    const TODAY: Date = date(2026, 12, 26);

    #[test]
    fn the_chart_stays_as_it_was_left() {
        let store = Store::in_memory().unwrap();
        let view = |s: &Store| (Dashboard::saved(s).range, Dashboard::saved(s).show);
        assert_eq!(view(&store), (Range::Week, Show::Both));
        let all = [Range::Live, Range::Week, Range::Month, Range::Year];
        let shows = [Show::Both, Show::Received, Show::Sent, Show::Copies];
        for (range, show) in all.into_iter().zip(shows) {
            let text = format!("{} {}", range as u8, show as u8);
            store.set_setting(VIEW_KEY, Some(&text)).unwrap();
            assert_eq!(view(&store), (range, show));
        }
        store.set_setting(VIEW_KEY, Some("9 x")).unwrap();
        assert_eq!(view(&store), (Range::Week, Show::Both));
    }

    fn day(date: Date, bytes: i64) -> Day {
        Day {
            date,
            bytes,
            sent: bytes / 4,
            done: 1,
            ..Day::default()
        }
    }
    fn noon() -> ZonedDateTime {
        TODAY
            .at(12, 0, 0, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap()
    }
    fn spec() -> JobSpec {
        let mut spec = JobSpec::new(
            JobKind::Copy,
            Location::remote("a"),
            vec![],
            Location::remote("b"),
        );
        spec.whole = true;
        spec
    }
    fn task(name: &str, cron: &str) -> Task {
        let schedule = Schedule::new(cron, &spec(), String::new(), None, &noon()).unwrap();
        Task {
            id: 1,
            name: name.into(),
            spec: spec(),
            last_run: None,
            schedule: Some(schedule),
        }
    }

    #[test]
    fn a_week_ends_today_and_is_compared_with_the_one_before() {
        let days = [
            day(date(2026, 12, 12), 1000),
            day(date(2026, 12, 13), 40),
            day(date(2026, 12, 19), 60),
            day(date(2026, 12, 20), 8),
            day(TODAY, 100),
        ];
        let p = period(&days, TODAY, Range::Week, Show::Copies);
        let names: Vec<_> = p.bars.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]);
        assert_eq!((p.bars[0].sum.bytes, p.bars[6].sum.bytes), (8, 100));
        assert_eq!((p.total, p.before), (108, 100));
        assert_eq!(change(p.total, p.before), Some(8));
        assert_eq!(period(&days, TODAY, Range::Week, Show::Sent).total, 27);
    }

    #[test]
    fn a_month_and_a_year_reach_back_as_far_as_they_say() {
        let days = [
            day(date(2024, 12, 31), 1),
            day(date(2025, 1, 1), 20),
            day(date(2025, 12, 26), 300),
            day(date(2025, 12, 27), 4000),
            day(date(2026, 1, 1), 50_000),
            day(date(2026, 11, 26), 600_000),
            day(date(2026, 11, 27), 7_000_000),
        ];
        let p = period(&days, TODAY, Range::Year, Show::Copies);
        assert_eq!((p.bars.len(), &p.bars[0].name[..]), (12, "Jan"));
        assert_eq!((p.total, p.before), (7_650_000, 320));
        let p = period(&days, TODAY, Range::Month, Show::Copies);
        assert_eq!((p.bars.len(), p.total), (30, 7_000_000));
        assert_eq!(p.before, 600_000);
        assert_eq!(p.bars[29].name, "26 Dec");
    }

    #[test]
    fn nothing_is_compared_with_nothing() {
        assert_eq!(change(5, 0), None);
        assert_eq!(change(0, 5), Some(-100));
        assert_eq!(success(&[], TODAY), None);
        let mut bad = day(TODAY, 1);
        (bad.done, bad.failed) = (3, 1);
        assert_eq!(success(&[bad], TODAY), Some(0.75));
        assert_eq!(success(&[bad], date(2026, 12, 27)), None);
    }

    #[test]
    fn a_calendar_has_each_task_once_a_day_and_nothing_that_is_over() {
        let mut changed = task("Changed", "0 9 * * *");
        changed.spec.whole = false;
        let mut off = task("Off", "0 9 * * *");
        off.schedule.as_mut().unwrap().on = false;
        let all = [
            task("Often", "*/5 * * * *"),
            task("Midnight", "0 0 * * *"),
            changed,
            off,
        ];
        let december = runs(&all, date(2026, 12, 1), &noon());
        assert_eq!(december.keys().next(), Some(&TODAY));
        assert_eq!(december.len(), 6);
        // Midnight of today is over.
        assert_eq!(december[&TODAY].len(), 1);
        assert_eq!(december[&date(2026, 12, 31)].len(), 2);
        let january = runs(&all, date(2027, 1, 1), &noon());
        assert_eq!((january.len(), january[&date(2027, 1, 1)].len()), (31, 2));
        assert!(runs(&all, date(2026, 11, 1), &noon()).is_empty());
        assert_eq!(next_run(&all, &noon()).unwrap().1, "Often");
        let names = |day| -> Vec<_> {
            let runs = on_day(&all, day, &noon()).into_iter();
            runs.map(|(at, _, name)| format!("{at} {name}")).collect()
        };
        assert_eq!(names(TODAY).len(), 1);
        assert_eq!(names(date(2026, 12, 31)), ["00:00 Midnight", "00:00 Often"]);
    }

    #[test]
    fn news_say_what_matters_first() {
        let next = || {
            let at = date(2026, 12, 27).at(6, 0, 0, 0);
            Some((
                at.to_zoned_datetime(TimeZone::UTC).unwrap(),
                "Photos".to_owned(),
            ))
        };
        assert_eq!(
            news(&[], false, next(), &noon()),
            [
                "Nothing is being transferred.",
                "Next scheduled: Photos, 06:00 tomorrow."
            ]
        );
        let job = |state: JobState, ago: i64| -> Job {
            serde_json::from_value(serde_json::json!({
                "id": 1, "spec": spec(), "state": state, "failures": [], "error": null,
                "stats": { "bytes": 68, "totalBytes": 100, "eta": 118 },
                "finished_at": noon().timestamp().as_second() - ago,
            }))
            .unwrap()
        };
        let jobs = [
            job(JobState::Queued, 0),
            job(JobState::Running, 0),
            job(JobState::Failed, 60),
            job(JobState::Failed, 8 * 86_400),
        ];
        assert_eq!(
            news(&jobs, false, None, &noon()),
            [
                "Copy everything in a to b:, 68% done, 2 min left.",
                "1 more to do after it.",
                "1 transfer did not finish in the last 7 days."
            ]
        );
        assert_eq!(
            news(&jobs[..1], true, None, &noon())[0],
            "The queue is paused, with 1 transfer in it."
        );
    }

    #[test]
    fn neighbors_in_a_ring_never_look_alike() {
        let alike = |a: usize, b: usize| [(0, 2), (1, 4)].contains(&(a.min(b), a.max(b)));
        for all in 2..9 {
            for known in 0..=all {
                let colors = colors(all, known);
                for shown in [known, all] {
                    let ring = &colors[..shown.min(colors.len())];
                    for (i, &color) in ring.iter().enumerate() {
                        // The rest is gray and between the last and the first.
                        if i + 1 < ring.len() || shown <= colors.len() {
                            assert!(!alike(color, ring[(i + 1) % ring.len()]), "{all} {known}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn space_that_is_not_known_is_not_made_up() {
        let at = || Location::remote("a");
        let about = |free, used, total| Space::new(at(), About { free, used, total });
        assert_eq!(about(None, None, None), None);
        let s = about(Some(30), Some(50), Some(100)).unwrap();
        assert_eq!((s.used, s.free()), (70, Some(30)));
        let s = about(None, Some(50), None).unwrap();
        assert_eq!((s.used, s.free()), (50, None));
    }
}
