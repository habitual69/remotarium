mod common;
use common::Env;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use rt_core::{
    daemon::Daemon,
    jobs::*,
    location::Location,
    options::Options,
    places,
    preview::{self, Preview},
    safety::Approved,
    schedule::*,
    store::Store,
    tasks::{Task, TaskId},
};
use serde_json::json;
use std::{sync::Arc, time::Duration};

struct Setup {
    env: Env,
    d: Daemon,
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
        d,
        store,
        jobs,
        scheduler,
    }
}

fn at(text: &str) -> ZonedDateTime {
    format!("{text}[Europe/Tallinn]").parse().unwrap()
}
const NOON: &str = "2026-12-25T12:00:00";

fn agree(spec: &JobSpec, typed: &str) -> Option<Approved> {
    let action = spec.sync_action(Preview::default());
    action.approve(typed).ok().filter(|_| spec.kind.is_sync())
}
fn plan(when: &str, spec: &JobSpec, places: String, now: &ZonedDateTime) -> Schedule {
    let approved = agree(spec, "");
    let mut plan = Schedule::new(when, spec, places, approved.as_ref(), now).unwrap();
    // Most of these are about what happens without a person.
    plan.ask = false;
    plan
}

impl Setup {
    fn spec(&self, kind: JobKind) -> JobSpec {
        let root = Location::local(self.env.dir.path());
        let mut s = JobSpec::new(kind, root.join("src"), vec![], root.join("dst"));
        s.whole = !kind.is_sync();
        s
    }
    /// A task that runs daily at 13:00, saved at noon.
    fn daily(&self, spec: JobSpec) -> TaskId {
        let schedule = plan("0 13 * * *", &spec, String::new(), &at(NOON));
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
    let new = |shown| {
        let deletes = vec![String::new(); shown];
        let shown = Preview {
            deletes,
            ..Preview::default()
        };
        let approved = spec.sync_action(shown).approve("b").unwrap();
        let places = String::new();
        let s = Schedule::new("0 13 * * *", &spec, places, Some(&approved), &at(NOON));
        s.unwrap().max_delete
    };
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

/// Asking is new, and tasks from before don't mention it.
#[test]
fn an_older_schedule_asks_too() {
    let spec = JobSpec::new(
        JobKind::Copy,
        Location::remote("a"),
        vec![],
        Location::remote("b"),
    );
    let new = plan("changes/5", &spec, String::new(), &at(NOON));
    let mut old = serde_json::to_value(&new).unwrap();
    old.as_object_mut().unwrap().remove("ask").unwrap();
    let read: Schedule = serde_json::from_value(old).unwrap();
    assert!(read.ask);
    assert_eq!(read.watches(), Some(Look::Minutes(5)));
    for (text, look) in [
        ("changes/auto", Some(Look::Soon)),
        ("changes/0", None),
        ("changes/x", None),
    ] {
        let when = When::read(text);
        let found = match when {
            When::Changes(look) => Some(look),
            _ => None,
        };
        assert_eq!((found, when.cron().as_str()), (look, text));
    }
}

/// With a person to ask, what looks wrong is a warning and no failure.
#[tokio::test]
async fn an_unusual_sync_asks_with_a_warning() {
    let s = setup().await;
    s.env.file("src/still.txt", b"x");
    for i in 0..5 {
        s.env.file(&format!("dst/{i}.txt"), b"x");
    }
    s.daily(s.spec(JobKind::Sync));
    s.edit(|t| {
        let s = t.schedule.as_mut().unwrap();
        (s.ask, s.max_delete) = (true, 4);
    });
    s.scheduler.look(&at("2026-12-25T13:00:05"));
    for _ in 0..200 {
        if s.last().state == JobState::Asking {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let q = s.jobs.question(s.last().id).expect("a question");
    assert!(q.warning.as_ref().unwrap().contains('5'), "{q:?}");
    assert_eq!(q.preview.deletes.len(), 5);
    // The next day it still waits, and doesn't ask twice.
    s.scheduler.look(&at("2026-12-26T13:00:05"));
    assert_eq!(s.jobs.jobs().len(), 1);
    // Turned off, there is nothing to answer.
    s.edit(|t| t.schedule.as_mut().unwrap().on = false);
    s.scheduler.look(&at("2026-12-26T13:00:25"));
    assert_eq!(s.last().state, JobState::Cancelled);
    assert!(s.env.exists("dst/4.txt"));
}

/// The folder is still there, but nothing in it matches the filters any more.
#[tokio::test]
async fn a_source_without_matching_files_changes_nothing() {
    let s = setup().await;
    s.env.file("src/notes.txt", b"x");
    s.env.file("dst/1.jpg", b"x");
    let mut spec = s.spec(JobKind::Sync);
    spec.options = Options::parse("--include *.jpg").unwrap();
    s.daily(spec);
    s.scheduler.look(&at("2026-12-25T13:00:05"));
    s.settled().await;
    let job = s.last();
    assert_eq!(job.state, JobState::Failed);
    let e = job.error.unwrap();
    assert!(e.contains("has no files for this task"), "{e}");
    assert!(s.env.exists("dst/1.jpg"));
}

/// Such as a folder that was only half restored.
#[tokio::test]
async fn half_a_source_changes_nothing() {
    for (kept, state) in [(1, JobState::Failed), (2, JobState::Succeeded)] {
        let s = setup().await;
        for i in 0..4 {
            s.env.file(&format!("dst/{i}.txt"), b"x");
        }
        for i in 0..kept {
            s.env.file(&format!("src/{i}.txt"), b"x");
        }
        s.daily(s.spec(JobKind::Sync));
        s.scheduler.look(&at("2026-12-25T13:00:05"));
        s.settled().await;
        let job = s.last();
        assert_eq!(job.state, state, "{:?}", job.error);
        assert_eq!(s.env.exists("dst/3.txt"), state == JobState::Failed);
        if state == JobState::Failed {
            assert!(job.error.unwrap().contains("more than half"));
        }
    }
}

impl Setup {
    /// Makes a remote that leads to a folder here.
    async fn alias(&self, name: &str, dir: &str) {
        let to = self.env.dir.path().join(dir);
        std::fs::create_dir_all(&to).unwrap();
        let to = to.to_string_lossy().replace('\\', "/");
        let body = json!({ "name": name, "type": "alias", "parameters": { "remote": to } });
        self.d.client().raw("config/create", body).await.unwrap();
    }
}

#[tokio::test]
async fn a_remote_that_leads_elsewhere_waits_for_agreement() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.alias("box", "one").await;
    let mut spec = s.spec(JobKind::Sync);
    spec.to = Location::remote("box").join("in");
    let places = places::of_job(&s.d.client(), &spec).await.unwrap();
    let schedule = plan("0 13 * * *", &spec, places, &at(NOON));
    s.save(spec, schedule);
    s.scheduler.look(&at("2026-12-25T13:00:05"));
    s.settled().await;
    assert_eq!(
        (s.last().state, s.last().error),
        (JobState::Succeeded, None)
    );
    assert!(s.env.exists("one/in/a.txt"));

    s.env.file("two/in/other.txt", b"x");
    s.alias("box", "two").await;
    s.scheduler.look(&at("2026-12-26T13:00:05"));
    s.settled().await;
    assert_eq!(s.last().state, JobState::Failed);
    assert!(
        s.last()
            .error
            .unwrap()
            .contains("remote of this task was changed")
    );
    assert!(s.env.exists("two/in/other.txt") && !s.env.exists("two/in/a.txt"));
}

#[test]
fn a_whole_remote_needs_its_name() {
    let (a, b) = (Location::remote("a"), Location::remote("b"));
    let spec = JobSpec::new(JobKind::Sync, a.join("x"), vec![], b);
    let new = |typed| {
        let approved = agree(&spec, typed);
        Schedule::new(
            "0 13 * * *",
            &spec,
            String::new(),
            approved.as_ref(),
            &at(NOON),
        )
        .is_ok()
    };
    assert!(!new("") && new("b"));
    // Approval of another sync does not count.
    let other = JobSpec::new(JobKind::Sync, a.join("y"), vec![], Location::remote("b"));
    let approved = agree(&other, "b");
    let r = Schedule::new(
        "0 13 * * *",
        &spec,
        String::new(),
        approved.as_ref(),
        &at(NOON),
    );
    assert!(matches!(r, Err(SubmitError::NotApproved)));
}

fn minutes_later(n: i64) -> ZonedDateTime {
    ZonedDateTime::now().checked_add(n.minutes()).unwrap()
}
fn once() -> (&'static str, ZonedDateTime) {
    // The last time was long ago, and the next one is far away.
    let month = ZonedDateTime::now().month();
    let when = if month < 7 { "0 0 1 9 *" } else { "0 0 1 3 *" };
    (when, ZonedDateTime::now().checked_sub(1.year()).unwrap())
}

/// A computer that wakes up has no network for a while.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_without_network_is_tried_again() {
    let s = setup().await;
    let port = {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        free.local_addr().unwrap().port()
    };
    let mut spec = s.spec(JobKind::Copy);
    spec.from = Location {
        fs: format!(":http,url=\"http://127.0.0.1:{port}\":"),
        path: String::new(),
    };
    let (when, then) = once();
    let schedule = plan(when, &spec, String::new(), &then);
    s.save(spec, schedule);
    s.scheduler.look(&minutes_later(0));
    s.settled().await;
    let first = s.last();
    assert_eq!(first.state, JobState::Failed);
    assert!(first.again, "{:?} {:?}", first.error, first.failures);
    s.scheduler.look(&minutes_later(1));
    assert_eq!((s.settled().await, s.last().id), (1, first.id));
    // Still nothing, so it waits longer.
    s.scheduler.look(&minutes_later(3));
    assert_eq!((s.settled().await, s.last().tries), (1, 1));
    s.scheduler.look(&minutes_later(3));
    assert_eq!((s.settled().await, s.last().tries), (1, 1));

    let server = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    std::thread::spawn(move || serve(&server));
    s.scheduler.look(&minutes_later(4));
    assert_eq!((s.settled().await, s.last().tries), (1, 1));
    // Nobody has to wait any more once the network is there again.
    s.scheduler.look_after(&minutes_later(4), true);
    assert_eq!(s.settled().await, 1);
    let job = s.last();
    assert_eq!(
        (job.state, job.error, job.again),
        (JobState::Succeeded, None, false)
    );
    assert!(s.env.exists("dst/a.txt"));
    s.scheduler.look(&minutes_later(30));
    assert_eq!((s.settled().await, s.last().id), (1, job.id));
}

/// A folder with one file.
fn serve(server: &std::net::TcpListener) {
    use std::io::{Read, Write};
    for c in server.incoming().flatten() {
        let mut c = c;
        let mut buf = [0; 4096];
        let n = c.read(&mut buf).unwrap_or(0);
        let ask = String::from_utf8_lossy(&buf[..n]).into_owned();
        let (kind, body) = match ask.split(' ').nth(1) {
            Some("/a.txt") => ("text/plain", "hello"),
            _ => ("text/html", "<a href=\"a.txt\">a.txt</a>"),
        };
        let sent = if ask.starts_with("HEAD") { "" } else { body };
        let len = body.len();
        let _ = write!(
            c,
            "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{sent}"
        );
        // Windows sometimes drops the answer if we hang up first.
        let _ = c.shutdown(std::net::Shutdown::Write);
        let _ = c.set_read_timeout(Some(std::time::Duration::from_secs(1)));
        let _ = c.read(&mut buf);
    }
}

#[tokio::test]
async fn a_run_that_was_cut_off_is_noted_and_made_up_for() {
    for catch_up in [true, false] {
        let s = setup().await;
        s.env.file("src/a.txt", b"a");
        let spec = s.spec(JobKind::Copy);
        let (when, _) = once();
        let mut schedule = plan(when, &spec, String::new(), &minutes_later(0));
        schedule.catch_up = catch_up;
        let id = s.save(spec, schedule);
        // The computer lost power while it waited.
        s.jobs.set_paused(true);
        s.scheduler.look(&minutes_later(60 * 24 * 366));
        assert_eq!(s.jobs.jobs().len(), usize::from(catch_up));
        let mut job = s.jobs.jobs().first().cloned().unwrap_or_else(|| {
            let id = s.store.new_job_id().unwrap();
            let text = json!({ "id": id, "spec": s.spec(JobKind::Copy), "state": "Queued",
                "stats": {}, "failures": [], "error": null, "finished_at": null });
            serde_json::from_value(text).unwrap()
        });
        job.state = JobState::Running;
        (job.spec.task, job.spec.scheduled) = (Some(id), true);
        s.store.save_job(&job).unwrap();

        let jobs = JobManager::new(
            s.d.client(),
            s.env.rclone.clone(),
            s.d.state(),
            s.store.clone(),
        );
        let jobs = jobs.unwrap();
        assert_eq!(jobs.cut_off(), [job.id]);
        let run = s.store.tasks().unwrap()[0].last_run.clone().unwrap();
        assert_eq!(run.state, JobState::Interrupted);
        s.edit(|t| {
            let schedule = t.schedule.as_mut().unwrap();
            schedule.when = "0 0 31 12 *".into();
        });
        assert_eq!(jobs.jobs()[0].again, catch_up);
        let s = Setup {
            scheduler: Scheduler::new(s.store.clone(), jobs.clone()),
            jobs,
            ..s
        };
        s.scheduler.look(&minutes_later(3));
        assert_eq!(s.settled().await, 1);
        assert_eq!(s.last().state == JobState::Succeeded, catch_up);
    }
}

/// With one or two files, all of them change often.
#[tokio::test]
async fn small_two_way_folders_can_change_as_a_whole() {
    let s = setup().await;
    s.env.file("src/a.txt", b"first");
    s.env.file("src/b.txt", b"first");
    s.env.file("src/c.txt", b"first");
    std::fs::create_dir(s.env.dir.path().join("dst")).unwrap();
    let spec = s.spec(JobKind::TwoWay);
    let shown = preview::dry_run(&s.env.rclone, &s.d.client(), &spec)
        .await
        .unwrap();
    let approved = spec.sync_action(shown).approve("").unwrap();
    s.jobs
        .submit(spec.clone(), Consent::Sync(approved))
        .unwrap();
    s.settled().await;
    assert_eq!(s.last().error, None);
    s.daily(spec);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    for f in ["a", "b", "c"] {
        s.env.file(&format!("src/{f}.txt"), b"second");
    }
    s.scheduler.look(&at("2026-12-25T13:00:05"));
    s.settled().await;
    assert_eq!(
        (s.last().state, s.last().error),
        (JobState::Succeeded, None)
    );
    let there = std::fs::read(s.env.dir.path().join("dst/a.txt")).unwrap();
    assert_eq!(there, b"second");

    for f in ["a", "b"] {
        std::fs::remove_file(s.env.dir.path().join(format!("src/{f}.txt"))).unwrap();
    }
    s.scheduler.look(&at("2026-12-26T13:00:05"));
    s.settled().await;
    let e = s.last().error.unwrap();
    assert!(e.contains("more than half"), "{e}");
    assert!(s.env.exists("dst/a.txt"));
}

#[tokio::test]
async fn the_history_stays_short() {
    let s = setup().await;
    // Agreed to for other files, so each run is only noted.
    let spec = s.spec(JobKind::Copy);
    s.daily(spec);
    let other = Location::local(&s.env.dir.path().join("other"));
    s.edit(|t| t.spec.to = other);
    s.edit(|t| t.schedule.as_mut().unwrap().when = "0 * * * *".into());
    let mut now = at("2026-12-25T13:00:05");
    for _ in 0..205 {
        s.scheduler.look(&now);
        now = now.checked_add(1.hours()).unwrap();
    }
    assert_eq!(s.jobs.jobs().len(), 200);
    assert_eq!(s.store.recent_jobs(1000).unwrap().len(), 200);
}

#[tokio::test]
async fn a_run_for_one_day_runs_once() {
    let when = When::Once(jiff::civil::date(2026, 12, 30).at(20, 5, 0, 0));
    assert_eq!(when.cron(), "2026-12-30T20:05");
    assert_eq!(When::read(&when.cron()), when);
    assert_eq!(when.to_string(), "Once, on 30 Dec 2026 at 20:05");
    for (catch_up, look, runs) in [
        (true, "2026-12-30T20:05:10", 1),
        // The app was closed for days.
        (true, "2027-01-04T09:00:00", 1),
        (false, "2027-01-04T09:00:00", 0),
    ] {
        let s = setup().await;
        s.env.file("src/a.txt", b"a");
        let spec = s.spec(JobKind::Copy);
        let mut schedule = plan(&when.cron(), &spec, String::new(), &at(NOON));
        schedule.catch_up = catch_up;
        let next = schedule.next(&at(NOON)).unwrap();
        assert_eq!(next, at("2026-12-30T20:05:00"));
        s.save(spec, schedule.clone());
        s.scheduler.look(&at("2026-12-30T20:04:50"));
        assert_eq!(s.settled().await, 0);
        for time in [look, "2027-01-05T20:05:10", "2027-12-30T20:05:10"] {
            s.scheduler.look(&at(time));
            assert_eq!(s.settled().await, runs, "{time}");
        }
        assert!(schedule.next(&at(look)).is_none());
    }
    for bad in ["2026-12-30", "2026-02-30T10:00", "2026-12-30T25:00"] {
        assert!(next(bad, &at(NOON)).is_none(), "{bad}");
    }
}

#[tokio::test]
async fn a_schedule_can_start_on_a_later_day() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    let spec = s.spec(JobKind::Copy);
    let mut schedule = plan("0 13 * * *", &spec, String::new(), &at(NOON));
    let day = jiff::civil::date(2026, 12, 30);
    schedule.start_on(Some(day));
    assert_eq!(schedule.starts(), Some(day));
    assert_eq!(schedule.next(&at(NOON)), Some(at("2026-12-30T13:00:00")));
    s.save(spec, schedule);
    for (time, runs) in [
        ("2026-12-25T13:00:10", 0),
        ("2026-12-29T13:00:10", 0),
        ("2026-12-30T13:00:10", 1),
        ("2026-12-31T13:00:10", 2),
    ] {
        s.scheduler.look(&at(time));
        assert_eq!(s.settled().await, runs, "{time}");
    }
    // Midnight belongs to the first day.
    let mut early = s.store.tasks().unwrap()[0].schedule.clone().unwrap();
    early.when = "0 0 * * *".into();
    assert_eq!(early.next(&at(NOON)), Some(at("2026-12-30T00:00:00")));
}
