mod common;
use common::Env;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use rt_core::{
    daemon::Daemon,
    jobs::*,
    location::Location,
    schedule::*,
    store::Store,
    tasks::{Task, TaskId},
};
use std::{sync::Arc, time::Duration};

struct Setup {
    env: Env,
    _d: Daemon,
    store: Arc<Store>,
    jobs: JobManager,
    scheduler: Scheduler,
}

async fn setup() -> Setup {
    let env = Env::new();
    let d = env.daemon().await;
    let store = Arc::new(Store::in_memory().unwrap());
    let jobs = JobManager::new(d.client(), env.rclone.clone(), d.state(), store.clone()).unwrap();
    let scheduler = Scheduler::new(store.clone(), jobs.clone());
    Setup {
        env,
        _d: d,
        store,
        jobs,
        scheduler,
    }
}

fn at(text: &str) -> ZonedDateTime {
    format!("{text}[Europe/Tallinn]").parse().unwrap()
}
const NOON: &str = "2026-12-25T12:00:00";

impl Setup {
    fn spec(&self, kind: JobKind) -> JobSpec {
        let root = Location::local(self.env.dir.path());
        let mut s = JobSpec::new(kind, root.join("src"), vec![], root.join("dst"));
        s.whole = !kind.is_sync();
        s
    }
    /// A task that runs daily at 13:00, saved at noon.
    fn daily(&self, spec: JobSpec) -> TaskId {
        let schedule = Schedule::new("0 13 * * *", &spec, 0, &at(NOON));
        self.save(spec, schedule)
    }
    fn save(&self, spec: JobSpec, schedule: Schedule) -> TaskId {
        let task = Task {
            id: 0,
            name: "t".into(),
            spec,
            last_run: None,
            schedule: Some(schedule),
        };
        self.store.save_task(&task).unwrap()
    }
    fn edit(&self, f: impl FnOnce(&mut Task)) {
        let mut task = self.store.tasks().unwrap().remove(0);
        f(&mut task);
        self.store.save_task(&task).unwrap();
    }
    /// How many jobs there are once all have ended.
    async fn settled(&self) -> usize {
        for _ in 0..400 {
            let jobs = self.jobs.jobs();
            if jobs.iter().all(|j| j.state.is_finished()) {
                return jobs.len();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("stuck: {:?}", self.jobs.jobs());
    }
    fn last(&self) -> Job {
        self.jobs.jobs().remove(0)
    }
}

#[tokio::test]
async fn runs_when_due_and_the_result_is_recorded() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.env.file("dst/a.txt", b"older");
    s.env.file("dst/old.txt", b"old");
    let id = s.daily(s.spec(JobKind::Sync));
    s.scheduler.look(&at("2026-12-25T12:59:59"));
    assert_eq!(s.settled().await, 0);
    s.scheduler.look(&at("2026-12-25T13:00:05"));
    s.scheduler.look(&at("2026-12-25T13:00:25"));
    assert_eq!(s.settled().await, 1);
    let job = s.last();
    assert_eq!((job.state, job.error), (JobState::Succeeded, None));
    assert!(job.spec.scheduled && job.spec.task == Some(id));
    assert!(!s.env.exists("dst/old.txt"));
    let run = s.store.tasks().unwrap()[0].last_run.clone().unwrap();
    assert_eq!(run.state, JobState::Succeeded);
    s.scheduler.look(&at("2026-12-26T13:00:01"));
    assert_eq!(s.settled().await, 2);
}

#[tokio::test]
async fn no_two_runs_at_once() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.daily(s.spec(JobKind::Copy));
    s.jobs.set_paused(true);
    for day in 25..30 {
        s.scheduler.look(&at(&format!("2026-12-{day}T13:00:05")));
    }
    assert_eq!(s.jobs.jobs().len(), 1);
}

#[tokio::test]
async fn one_late_run_after_sleep_if_wanted() {
    for (catch_up, runs) in [(true, 1), (false, 0)] {
        let s = setup().await;
        s.env.file("src/a.txt", b"a");
        s.daily(s.spec(JobKind::Copy));
        s.edit(|t| t.schedule.as_mut().unwrap().catch_up = catch_up);
        // Asleep for three days.
        s.scheduler.look(&at("2026-12-28T18:00:00"));
        s.scheduler.look(&at("2026-12-28T18:00:20"));
        assert_eq!(s.settled().await, runs);
        s.scheduler.look(&at("2026-12-29T13:00:20"));
        assert_eq!(s.settled().await, runs + 1);
    }
}

#[tokio::test]
async fn nothing_runs_while_turned_off() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.daily(s.spec(JobKind::Copy));
    s.edit(|t| t.schedule.as_mut().unwrap().on = false);
    s.scheduler.look(&at("2026-12-28T18:00:00"));
    assert_eq!(s.settled().await, 0);
}

#[tokio::test]
async fn a_clock_that_was_wrong_stops_nothing_for_long() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.daily(s.spec(JobKind::Copy));
    s.scheduler.look(&at("2031-01-01T13:00:05"));
    assert_eq!(s.settled().await, 1);
    s.scheduler.look(&at("2026-12-25T12:30:00"));
    assert_eq!(s.settled().await, 1);
    s.scheduler.look(&at("2026-12-25T13:00:05"));
    assert_eq!(s.settled().await, 2);
}

#[test]
fn summer_time_neither_skips_nor_repeats() {
    let runs = |when: &str, from: &str, n: usize| {
        let mut t = at(from);
        let mut all = vec![];
        for _ in 0..n {
            t = next(when, &t).unwrap();
            all.push(t.strftime("%d %H:%M %z").to_string());
        }
        all
    };
    // 03:00 to 04:00 does not exist on March 28 2027, and exists twice on October 31.
    let spring = runs("30 3 * * *", "2027-03-27T04:00:00", 2);
    assert_eq!(spring.len(), 2);
    assert!(spring[0].starts_with("28 "), "{spring:?}");
    assert_eq!(spring[1], "29 03:30 +0300");
    let autumn = runs("30 3 * * *", "2027-10-30T04:00:00", 2);
    assert_eq!(autumn[1], "01 03:30 +0200", "{autumn:?}");
    // Every half hour keeps its pace.
    for from in ["2027-03-28T02:00:00", "2027-10-31T02:00:00"] {
        let (mut t, start) = (at(from), at(from));
        for i in 1..=8 {
            t = next("*/30 * * * *", &t).unwrap();
            let want = start.checked_add((i * 30).minutes()).unwrap();
            assert_eq!(t.timestamp(), want.timestamp(), "{t}");
        }
    }
}

#[tokio::test]
async fn an_edited_task_waits_for_agreement() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.env.file("other/b.txt", b"b");
    s.daily(s.spec(JobKind::Sync));
    let other = Location::local(&s.env.dir.path().join("other"));
    s.edit(|t| t.spec.to = other);
    s.scheduler.look(&at("2026-12-25T13:00:05"));
    assert_eq!(s.settled().await, 1);
    let job = s.last();
    assert_eq!(job.state, JobState::Failed);
    assert!(job.error.unwrap().contains("changed"), "it says why");
    assert!(s.env.exists("other/b.txt"));
}

#[tokio::test]
async fn too_many_deletes_change_nothing() {
    let s = setup().await;
    s.env.file("src/new.txt", b"a");
    for i in 0..5 {
        s.env.file(&format!("dst/{i}.txt"), b"x");
    }
    s.daily(s.spec(JobKind::Sync));
    s.edit(|t| t.schedule.as_mut().unwrap().max_delete = 4);
    s.scheduler.look(&at("2026-12-25T13:00:05"));
    s.settled().await;
    let job = s.last();
    assert_eq!(job.state, JobState::Failed);
    let e = job.error.unwrap();
    assert!(e.contains('5') && e.contains('4'), "{e}");
    assert!(s.env.exists("dst/4.txt") && !s.env.exists("dst/new.txt"));
}

#[tokio::test]
async fn an_empty_or_missing_source_changes_nothing() {
    for there in [true, false] {
        let s = setup().await;
        s.env.file("dst/only copy.txt", b"x");
        if there {
            std::fs::create_dir_all(s.env.dir.path().join("src/still empty")).unwrap();
        }
        s.daily(s.spec(JobKind::Sync));
        s.scheduler.look(&at("2026-12-25T13:00:05"));
        s.settled().await;
        assert_eq!(s.last().state, JobState::Failed, "{there}");
        assert!(s.env.exists("dst/only copy.txt"));
    }
}

#[tokio::test]
async fn a_two_way_sync_needs_a_first_run_by_hand() {
    let s = setup().await;
    s.env.file("src/a.txt", b"mine");
    s.env.file("dst/a.txt", b"theirs");
    s.daily(s.spec(JobKind::TwoWay));
    s.scheduler.look(&at("2026-12-25T13:00:05"));
    s.settled().await;
    let job = s.last();
    assert_eq!(job.state, JobState::Failed);
    assert!(job.error.unwrap().contains("first run"));
    let read = |p: &str| std::fs::read(s.env.dir.path().join(p)).unwrap();
    assert_eq!(
        (read("src/a.txt"), read("dst/a.txt")),
        (b"mine".into(), b"theirs".into())
    );
}

#[test]
fn the_shown_number_raises_the_limit() {
    let spec = JobSpec::new(
        JobKind::Sync,
        Location::remote("a"),
        vec![],
        Location::remote("b"),
    );
    let new = |shown| Schedule::new("0 13 * * *", &spec, shown, &at(NOON)).max_delete;
    assert_eq!((new(3), new(80)), (50, 80));
}

#[test]
fn presets_and_their_text() {
    for (text, want) in [
        ("*/15 * * * *", "Every 15 minutes"),
        ("0 * * * *", "Every hour"),
        ("0 */6 * * *", "Every 6 hours"),
        ("5 13 * * *", "Every day at 13:05"),
        ("0 8 * * 1,3,5", "Mon, Wed and Fri at 08:00"),
        ("30 22 1 * *", "On day 1 of each month at 22:30"),
        ("30 22 L * *", "On the last day of each month at 22:30"),
    ] {
        let when = When::read(text);
        assert_eq!(when.cron(), text);
        assert_eq!(when.to_string(), want);
        assert!(!matches!(when, When::Custom(_)), "{text}");
    }
    assert_eq!(When::read("1 2 3 4 *"), When::Custom("1 2 3 4 *".into()));
    for bad in [
        "",
        "x",
        "61 * * * *",
        "* * * *",
        "0 0 31 2 *",
        "0 0 0 * * *",
    ] {
        assert!(next(bad, &at(NOON)).is_none(), "{bad}");
    }
    assert!(at(NOON).timestamp() > Timestamp::UNIX_EPOCH);
}

/// Editing a task in the app must not bring back an old result.
#[test]
fn saving_a_task_keeps_its_newer_result() {
    let store = Store::in_memory().unwrap();
    let spec = JobSpec::new(
        JobKind::Sync,
        Location::remote("a"),
        vec![],
        Location::remote("b"),
    );
    let mut task = Task {
        id: 0,
        name: "t".into(),
        spec,
        last_run: None,
        schedule: None,
    };
    task.id = store.save_task(&task).unwrap();
    let run = rt_core::tasks::LastRun {
        at: 5,
        state: JobState::Failed,
        error: None,
    };
    store.task_ran(task.id, &run).unwrap();
    task.name = "new".into();
    store.save_task(&task).unwrap();
    let got = store.tasks().unwrap().remove(0);
    assert_eq!((got.name.as_str(), got.last_run), ("new", Some(run)));
}
