//! Tasks that run when files change, against real folders and the real rclone.
mod common;
use common::Env;
use jiff::ZonedDateTime;
use rt_core::{
    daemon::Daemon,
    jobs::*,
    location::Location,
    options::Options,
    preview::{self, Preview, What},
    schedule::Schedule,
    store::Store,
    tasks::{Task, TaskId},
    watching::{Troubles, Watcher},
};
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, task::AbortHandle};

struct Setup {
    env: Env,
    d: Daemon,
    store: Arc<Store>,
    jobs: JobManager,
}

/// Longer than anything here takes, as nothing must happen.
const STILL: Duration = Duration::from_secs(9);

async fn setup() -> Setup {
    let env = Env::new();
    let d = env.daemon().await;
    let store = Arc::new(Store::in_memory().unwrap());
    let jobs = JobManager::new(d.client(), env.rclone.clone(), d.state(), store.clone()).unwrap();
    for dir in ["src", "dst"] {
        std::fs::create_dir(env.dir.path().join(dir)).unwrap();
    }
    Setup {
        env,
        d,
        store,
        jobs,
    }
}

impl Setup {
    fn spec(&self, kind: JobKind) -> JobSpec {
        let root = Location::local(self.env.dir.path());
        let mut s = JobSpec::new(kind, root.join("src"), vec![], root.join("dst"));
        s.whole = !kind.is_sync();
        s
    }
    async fn save(&self, spec: JobSpec, change: impl FnOnce(&mut Schedule)) -> TaskId {
        let client = self.d.client();
        let places = rt_core::places::of_job(&client, &spec).await.unwrap();
        let approved = spec.sync_action(Preview::default()).approve("").ok();
        let approved = approved.filter(|_| spec.kind.is_sync());
        let now = ZonedDateTime::now();
        let new = Schedule::new("changes/1", &spec, places, approved.as_ref(), &now);
        let mut schedule = new.unwrap();
        schedule.ask = false;
        change(&mut schedule);
        let task = Task {
            id: 0,
            name: "t".into(),
            spec,
            last_run: None,
            schedule: Some(schedule),
        };
        self.store.save_task(&task).unwrap()
    }
    /// As a person starts it.
    async fn first_run(&self, spec: &JobSpec) {
        let (rclone, client) = (&self.env.rclone, self.d.client());
        let shown = preview::dry_run(rclone, &client, spec).await.unwrap();
        let approved = spec.sync_action(shown).approve("").unwrap();
        let consent = Consent::Sync(approved);
        self.jobs.submit(spec.clone(), consent).unwrap();
        self.until("the first run", |s| s.ended() == 1).await;
        self.jobs.clear_finished().unwrap();
    }
    fn watch(&self) -> (Stop, watch::Receiver<Troubles>) {
        let (store, jobs) = (self.store.clone(), self.jobs.clone());
        let w = Watcher::new(store, jobs, self.d.client(), self.d.state());
        let w = w.with_minute(Duration::from_secs(3));
        let troubles = w.troubles();
        (Stop(tokio::spawn(w.run()).abort_handle()), troubles)
    }
    async fn until(&self, what: &str, ok: impl Fn(&Self) -> bool) {
        for _ in 0..600 {
            if ok(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what} never happened: {:#?}", self.jobs.jobs());
    }
    /// Waits for this many runs in all, and that there are no more.
    async fn runs(&self, n: usize) {
        let ended = |s: &Self| s.ended() >= n;
        self.until(&format!("run {n}"), ended).await;
        tokio::time::sleep(STILL).await;
        let jobs = self.jobs.jobs();
        assert_eq!(jobs.len(), n, "{jobs:#?}");
        for j in jobs {
            assert_eq!(j.state, JobState::Succeeded, "{:?}", j.error);
            assert!(j.spec.scheduled);
        }
    }
    /// Waits until a job has a question.
    async fn asked(&self) -> JobId {
        let asks = |j: &Job| j.state == JobState::Asking;
        let any = |s: &Self| s.jobs.jobs().iter().any(asks);
        self.until("a question", any).await;
        self.jobs.jobs().into_iter().find(asks).unwrap().id
    }
    /// Agrees to what the job showed.
    fn answer(&self, id: JobId, spec: &JobSpec) {
        let shown = self.jobs.question(id).unwrap().preview.clone();
        let approved = spec.sync_action(shown).approve("").unwrap();
        self.jobs.answer(id, approved).unwrap();
    }
    fn ended(&self) -> usize {
        let jobs = self.jobs.jobs();
        jobs.iter().filter(|j| j.state.is_finished()).count()
    }
    fn read(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.env.dir.path().join(path)).unwrap_or_default()
    }
    fn delete(&self, path: &str) {
        std::fs::remove_file(self.env.dir.path().join(path)).unwrap();
    }
}

struct Stop(AbortHandle);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[tokio::test]
async fn new_and_changed_files_are_copied_at_once() {
    let s = setup().await;
    s.env.file("src/there.txt", b"already");
    s.save(s.spec(JobKind::Copy), |_| {}).await;
    let _w = s.watch();
    // What was there before comes along.
    s.runs(1).await;
    assert_eq!(s.read("dst/there.txt"), b"already");

    let began = std::time::Instant::now();
    s.env.file("src/deep/down/new.txt", b"new");
    s.until("the copy", |s| s.env.exists("dst/deep/down/new.txt"))
        .await;
    // A few seconds, and not the minutes between regular looks.
    assert!(began.elapsed() < Duration::from_secs(15));
    s.runs(2).await;

    s.env.file("src/there.txt", b"changed now");
    s.runs(3).await;
    assert_eq!(s.read("dst/there.txt"), b"changed now");

    // A copy never deletes, so it has nothing to do.
    s.delete("src/there.txt");
    tokio::time::sleep(STILL).await;
    assert_eq!(s.jobs.jobs().len(), 3);
}

#[tokio::test]
async fn a_moving_task_does_not_start_itself() {
    let s = setup().await;
    s.save(s.spec(JobKind::Move), |_| {}).await;
    let _w = s.watch();
    tokio::time::sleep(STILL).await;
    assert_eq!(s.jobs.jobs().len(), 0, "the folder was empty");
    s.env.file("src/a.txt", b"a");
    s.runs(1).await;
    assert!(!s.env.exists("src/a.txt"));
    s.env.file("src/a.txt", b"another");
    s.runs(2).await;
    assert_eq!(s.read("dst/a.txt"), b"another");
}

#[tokio::test]
async fn a_sync_follows_deleted_files_too() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.env.file("src/b.txt", b"b");
    s.save(s.spec(JobKind::Sync), |_| {}).await;
    let _w = s.watch();
    s.runs(1).await;
    s.delete("src/b.txt");
    s.runs(2).await;
    assert!(s.env.exists("dst/a.txt") && !s.env.exists("dst/b.txt"));
}

#[tokio::test]
async fn both_sides_of_a_two_way_sync_are_followed() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.env.file("dst/b.txt", b"b");
    let spec = s.spec(JobKind::TwoWay);
    s.first_run(&spec).await;

    s.save(spec, |_| {}).await;
    let _w = s.watch();
    s.runs(1).await;
    s.env.file("dst/theirs.txt", b"theirs");
    s.runs(2).await;
    assert_eq!(s.read("src/theirs.txt"), b"theirs");
    s.env.file("src/mine.txt", b"mine");
    s.runs(3).await;
    assert_eq!(s.read("dst/mine.txt"), b"mine");
}

/// A file that somebody adds in the cloud comes here, and the other way round.
#[tokio::test]
async fn a_two_way_sync_brings_what_is_new_in_the_cloud() {
    let s = setup().await;
    let dir = s.env.dir.path().to_string_lossy().replace('\\', "/");
    let config = serde_json::from_value(serde_json::json!({ "remote": dir })).unwrap();
    let client = s.d.client();
    client
        .create_remote("cloud", "alias", &config)
        .await
        .unwrap();
    s.env.file("src/a.txt", b"a");
    let mut spec = s.spec(JobKind::TwoWay);
    spec.to = Location::remote("cloud").join("dst");
    s.first_run(&spec).await;
    s.save(spec, |s| s.when = "changes/auto".into()).await;
    let _w = s.watch();
    s.runs(1).await;
    s.env.file("dst/theirs.txt", b"theirs");
    s.runs(2).await;
    assert_eq!(s.read("src/theirs.txt"), b"theirs");
    s.env.file("src/mine.txt", b"mine");
    s.runs(3).await;
    assert_eq!(s.read("dst/mine.txt"), b"mine");
}

/// Remotes don't tell about changes, so this one is listed again and again.
#[tokio::test]
async fn a_remote_is_looked_at_regularly_and_after_a_restart() {
    let s = setup().await;
    let dir = s.env.dir.path().join("src");
    let dir = dir.to_string_lossy().replace('\\', "/");
    let config = serde_json::from_value(serde_json::json!({ "remote": dir })).unwrap();
    let client = s.d.client();
    client
        .create_remote("cloud", "alias", &config)
        .await
        .unwrap();
    s.env.file("src/a.txt", b"a");
    let mut spec = s.spec(JobKind::Copy);
    spec.from = Location::remote("cloud");
    let id = s.save(spec, |_| {}).await;
    let w = s.watch();
    s.runs(1).await;
    s.env.file("src/b.txt", b"b");
    s.runs(2).await;

    // Nothing changed while it was closed.
    drop(w);
    let w = s.watch();
    s.runs(2).await;
    drop(w);
    s.env.file("src/c.txt", b"c");
    let w = s.watch();
    s.runs(3).await;
    drop(w);

    // Unless that is not wanted.
    let mut task = s.store.tasks().unwrap().remove(0);
    assert_eq!(task.id, id);
    task.schedule.as_mut().unwrap().catch_up = false;
    s.store.save_task(&task).unwrap();
    s.env.file("src/d.txt", b"d");
    let _w = s.watch();
    s.runs(3).await;
    s.env.file("src/e.txt", b"e");
    s.runs(4).await;
}

#[tokio::test]
async fn what_the_task_leaves_out_does_not_start_it() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    let mut spec = s.spec(JobKind::Copy);
    spec.options = Options::default();
    spec.options.set("exclude", ["*.tmp".to_owned()]);
    s.save(spec, |_| {}).await;
    let _w = s.watch();
    s.runs(1).await;
    s.env.file("src/half.tmp", b"half");
    s.runs(1).await;
    s.env.file("src/whole.txt", b"whole");
    s.runs(2).await;
    assert!(!s.env.exists("dst/half.tmp"));
}

#[tokio::test]
async fn a_missing_folder_is_told_and_followed_once_it_is_there() {
    let s = setup().await;
    s.env.file("dst/keep.txt", b"keep");
    let mut spec = s.spec(JobKind::Sync);
    spec.from.path = spec.from.path.replace("/src", "/usb");
    let id = s.save(spec, |_| {}).await;
    let (_w, troubles) = s.watch();
    let told = |t: &Troubles| t.get(&id).is_some_and(|t| t.contains("is not there"));
    s.until("the trouble", |_| told(&troubles.borrow())).await;
    assert_eq!(s.jobs.jobs().len(), 0);
    assert!(s.env.exists("dst/keep.txt"));
    // Both at once, as when a drive is plugged in.
    s.env.file("usb/keep.txt", b"keep");
    s.env.file("usb/a.txt", b"a");
    let spec = s.store.tasks().unwrap().remove(0).spec;
    s.until("the copy", |s| s.env.exists("dst/a.txt")).await;
    assert!(troubles.borrow().is_empty(), "{}", spec.from.display());
}

#[tokio::test]
async fn nothing_is_followed_while_it_is_off_or_changed() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    let id = s.save(s.spec(JobKind::Copy), |x| x.on = false).await;
    let _w = s.watch();
    tokio::time::sleep(STILL).await;
    let mut task = s.store.tasks().unwrap().remove(0);
    let other = task.spec.to.join("other");
    let old = std::mem::replace(&mut task.spec.to, other);
    task.schedule.as_mut().unwrap().on = true;
    s.store.save_task(&task).unwrap();
    tokio::time::sleep(STILL).await;
    // Nobody agreed to the other folder.
    assert_eq!(s.jobs.jobs().len(), 0);
    (task.id, task.spec.to) = (id, old);
    s.store.save_task(&task).unwrap();
    s.runs(1).await;
    s.store.delete_task(id).unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    s.env.file("src/b.txt", b"b");
    tokio::time::sleep(STILL).await;
    assert_eq!(s.jobs.jobs().len(), 1);
}

/// As while another program still copies it there.
#[cfg(windows)]
#[tokio::test]
async fn a_file_that_is_still_written_is_waited_for() {
    use std::{io::Write, os::windows::fs::OpenOptionsExt};
    let s = setup().await;
    s.save(s.spec(JobKind::Copy), |_| {}).await;
    let _w = s.watch();
    tokio::time::sleep(Duration::from_secs(4)).await;
    let path = s.env.dir.path().join("src/film.mkv");
    let mut open = std::fs::File::options();
    open.write(true).create(true).share_mode(0);
    let mut film = open.open(path).unwrap();
    film.write_all(b"first half").unwrap();
    tokio::time::sleep(STILL).await;
    assert_eq!(s.jobs.jobs().len(), 0);
    film.write_all(b", second half").unwrap();
    drop(film);
    s.runs(1).await;
    assert_eq!(s.read("dst/film.mkv"), b"first half, second half");
}

/// New files go through. What would be lost waits, and then only for as long as it is true.
#[tokio::test]
async fn a_sync_asks_before_something_is_lost() {
    let s = setup().await;
    for name in [
        "src/a.txt",
        "src/b.txt",
        "src/c.txt",
        "src/d.txt",
        "src/e.txt",
    ] {
        s.env.file(name, b"x");
    }
    let spec = s.spec(JobKind::TwoWay);
    s.first_run(&spec).await;
    s.save(spec.clone(), |s| s.ask = true).await;
    let _w = s.watch();
    s.runs(1).await;
    s.env.file("dst/theirs.txt", b"theirs");
    s.runs(2).await;
    assert!(s.env.exists("src/theirs.txt"));
    let plan = s.jobs.jobs()[0].plan.unwrap();
    assert_eq!(
        (plan.new, plan.updated, plan.deleted, plan.back),
        (1, 0, 0, 1)
    );

    s.delete("src/a.txt");
    let id = s.asked().await;
    let q = s.jobs.question(id).unwrap();
    assert_eq!(q.preview.deletes, ["a.txt"]);
    assert!(q.warning.is_none(), "{:?}", q.warning);
    tokio::time::sleep(STILL).await;
    assert!(s.env.exists("dst/a.txt"));

    // "Not now" holds until something else changes.
    s.jobs.stop(id);
    tokio::time::sleep(STILL).await;
    assert_eq!(s.jobs.job(id).unwrap().state, JobState::Cancelled);
    assert_eq!(s.jobs.jobs().len(), 3);
    assert!(s.env.exists("dst/a.txt"));

    s.env.file("dst/b.txt", b"changed there");
    let id = s.asked().await;
    let q = s.jobs.question(id).unwrap();
    let all: Vec<_> = (q.preview.changes().into_iter())
        .map(|c| (c.path, c.what, c.back, c.size))
        .collect();
    let want = [
        ("a.txt".to_owned(), What::Deleted, false, Some(1)),
        ("b.txt".to_owned(), What::Updated, true, Some(13)),
    ];
    assert_eq!(all, want);

    // More would be lost by now than was shown, so it asks once more.
    s.delete("src/c.txt");
    s.answer(id, &spec);
    s.until("another look", |s| {
        let q = s.jobs.question(id);
        q.is_some_and(|q| q.preview.deletes.len() == 2)
    })
    .await;
    assert!(s.env.exists("dst/a.txt") && s.env.exists("dst/c.txt"));
    assert!(s.jobs.question(id).unwrap().warning.is_some());
    s.answer(id, &spec);
    s.until("the sync", |s| s.jobs.job(id).unwrap().state.is_finished())
        .await;
    let job = s.jobs.job(id).unwrap();
    assert_eq!((job.state, job.error), (JobState::Succeeded, None));
    assert!(!s.env.exists("dst/a.txt") && !s.env.exists("dst/c.txt"));
    assert_eq!(s.read("src/b.txt"), b"changed there");
    // What changed while it waited starts it again, with nothing left to do.
    tokio::time::sleep(STILL).await;
    let jobs = s.jobs.jobs();
    assert!(jobs.len() <= 5, "{jobs:#?}");
    assert!(jobs[0].id == id || jobs[0].plan.unwrap().total() == 0);
}

/// Two may wait at once, others run meanwhile, and a changed task takes its question back.
#[tokio::test]
async fn what_waits_for_an_answer_holds_nothing_up() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.env.file("src/b.txt", b"b");
    for dir in ["one", "two"] {
        s.env.file(&format!("{dir}/old.txt"), b"old");
        s.env.file(&format!("{dir}/a.txt"), b"a");
    }
    let root = Location::local(s.env.dir.path());
    let mut ids = vec![];
    for dir in ["one", "two"] {
        let mut spec = s.spec(JobKind::Sync);
        spec.to = root.join(dir);
        ids.push(s.save(spec, |s| s.ask = true).await);
    }
    let _w = s.watch();
    let asking = |s: &Setup| {
        let jobs = s.jobs.jobs().into_iter();
        let ids = jobs.filter(|j| j.state == JobState::Asking).map(|j| j.id);
        ids.collect::<Vec<_>>()
    };
    s.until("both questions", |s| asking(s).len() == 2).await;

    let copy = s.spec(JobKind::Copy);
    let id = (s.jobs.submit(copy, Consent::NOTHING_REPLACED)).unwrap();
    s.until("the copy", |s| {
        s.jobs.job(id).unwrap().state == JobState::Succeeded
    })
    .await;
    assert!(s.env.exists("dst/b.txt"));

    // The reason is gone, so it goes on by itself.
    s.delete("one/old.txt");
    let one = |j: &Job| j.spec.task == Some(ids[0]);
    let job = s.jobs.jobs().into_iter().find(one).unwrap();
    s.jobs.look_again(job.id).unwrap();
    s.until("the first sync", |s| {
        s.jobs.job(job.id).unwrap().state == JobState::Succeeded
    })
    .await;
    assert!(s.env.exists("one/b.txt"));

    let id = asking(&s)[0];
    let spec = s.jobs.job(id).unwrap().spec;
    s.store.delete_task(ids[1]).unwrap();
    let shown = s.jobs.question(id).unwrap().preview.clone();
    let approved = spec.sync_action(shown).approve("").unwrap();
    assert!(s.jobs.answer(id, approved).is_err());
    assert_eq!(s.jobs.job(id).unwrap().state, JobState::Cancelled);
    assert!(s.env.exists("two/old.txt"));
}

#[tokio::test]
async fn an_unanswered_question_comes_back_after_a_restart() {
    let s = setup().await;
    s.env.file("src/a.txt", b"a");
    s.env.file("dst/a.txt", b"a");
    s.env.file("dst/old.txt", b"old");
    s.save(s.spec(JobKind::Sync), |s| s.ask = true).await;
    let w = s.watch();
    let id = s.asked().await;
    drop(w);
    let (env, store) = (&s.env, s.store.clone());
    let jobs = JobManager::new(s.d.client(), env.rclone.clone(), s.d.state(), store).unwrap();
    let old = jobs.job(id).unwrap();
    // The clock asks again too, for tasks that follow no folder.
    assert_eq!((old.state, old.again), (JobState::Cancelled, true));
    assert!(jobs.cut_off().is_empty());
    let s = Setup { jobs, ..s };
    let _w = s.watch();
    let again = s.asked().await;
    assert_ne!(again, id);
    assert!(s.env.exists("dst/old.txt"));
}
