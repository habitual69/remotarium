//! Tasks that run when files change, against real folders and the real rclone.
mod common;
use common::Env;
use jiff::ZonedDateTime;
use rt_core::{
    daemon::Daemon,
    jobs::*,
    location::Location,
    options::Options,
    preview::{self, Preview},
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
    s.save(spec, |s| s.when = "changes/1".into()).await;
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
