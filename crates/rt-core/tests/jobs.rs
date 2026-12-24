mod common;
use common::Env;
use rt_core::{
    daemon::{Daemon, DaemonState},
    jobs::*,
    location::Location,
    rc::{CallFuture, Client, Transport},
    safety::{Action, Item},
    store::Store,
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::sync::watch;

fn item(name: &str, is_dir: bool) -> Item {
    Item {
        name: name.into(),
        is_dir,
        size: 0,
    }
}

fn spec(env: &Env, kind: JobKind, items: Vec<Item>) -> JobSpec {
    let root = Location::local(env.dir.path());
    JobSpec {
        kind,
        from: root.join("src"),
        items,
        to: root.join("dst"),
        existing: Existing::Overwrite,
        per_file_limit: None,
        dry_run: false,
    }
}

fn manager(d: &Daemon) -> JobManager {
    JobManager::new(d.client(), d.state(), Arc::new(Store::in_memory().unwrap())).unwrap()
}

async fn wait(m: &JobManager, id: JobId, ok: impl Fn(&Job) -> bool) -> Job {
    let mut rx = m.changes();
    let r = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            rx.borrow_and_update();
            match m.job(id) {
                Some(j) if ok(&j) => return j,
                _ => rx.changed().await.unwrap(),
            }
        }
    });
    r.await.unwrap_or_else(|_| panic!("stuck: {:?}", m.job(id)))
}
async fn finished(m: &JobManager, id: JobId) -> Job {
    wait(m, id, |j| j.state.is_finished()).await
}

#[tokio::test]
async fn copies_files_and_folders_keeping_the_folder_name() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    env.file("src/a é.txt", b"hello");
    env.file("src/Trip/day 1/p.jpg", b"img");
    std::fs::create_dir_all(env.dir.path().join("src/Trip/empty")).unwrap();
    let items = vec![item("a é.txt", false), item("Trip", true)];
    let id = m.submit(spec(&env, JobKind::Copy, items), None).unwrap();
    let j = finished(&m, id).await;
    assert_eq!((j.state, j.error), (JobState::Succeeded, None));
    assert_eq!(j.stats.bytes, 8);
    assert!(env.exists("dst/a é.txt") && env.exists("dst/Trip/day 1/p.jpg"));
    assert!(env.exists("dst/Trip/empty") && env.exists("src/Trip/day 1/p.jpg"));
}

#[tokio::test]
async fn folder_move_keeps_folder_name() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    env.file("src/Trip/p.jpg", b"img");
    let id = m
        .submit(spec(&env, JobKind::Move, vec![item("Trip", true)]), None)
        .unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
    assert!(env.exists("dst/Trip/p.jpg") && !env.exists("src/Trip") && !env.exists("dst/p.jpg"));
}

#[tokio::test]
async fn batch_with_one_failure_is_failed_and_retry_covers_only_it() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    env.file("src/a.txt", b"a");
    let items = vec![item("a.txt", false), item("later.txt", false)];
    let id = m.submit(spec(&env, JobKind::Copy, items), None).unwrap();
    let j = finished(&m, id).await;
    assert_eq!(j.state, JobState::Failed);
    assert_eq!(j.failures.len(), 1);
    assert_eq!(j.failures[0].name, "later.txt");
    assert!(env.exists("dst/a.txt"));

    env.file("src/later.txt", b"b");
    let again = finished(&m, m.retry(id).await.unwrap()).await;
    assert_eq!(again.state, JobState::Succeeded);
    assert_eq!(again.spec.items.len(), 1);
}

#[tokio::test]
async fn existing_files_follow_the_choice() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    env.file("src/f.txt", b"new text");
    env.file("src/D/g.txt", b"new text");
    for (existing, want) in [(Existing::Skip, "old"), (Existing::Overwrite, "new text")] {
        env.file("dst/f.txt", b"old");
        env.file("dst/D/g.txt", b"old");
        let mut s = spec(
            &env,
            JobKind::Copy,
            vec![item("f.txt", false), item("D", true)],
        );
        s.existing = existing;
        let id = m.submit(s, None).unwrap();
        assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
        for f in ["dst/f.txt", "dst/D/g.txt"] {
            let got = std::fs::read_to_string(env.dir.path().join(f)).unwrap();
            assert_eq!(got, want, "{existing:?} {f}");
        }
    }
}

/// Starts a copy slow enough to act on while it runs.
async fn slow(env: &Env, m: &JobManager) -> JobId {
    env.file("src/big.bin", &vec![7; 8_000_000]);
    let mut s = spec(env, JobKind::Copy, vec![item("big.bin", false)]);
    s.per_file_limit = Some("1M".into());
    let id = m.submit(s, None).unwrap();
    wait(m, id, |j| j.state == JobState::Running && j.stats.bytes > 0).await;
    id
}

#[tokio::test]
async fn user_stop_is_cancelled() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    let id = slow(&env, &m).await;
    m.stop(id);
    assert_eq!(finished(&m, id).await.state, JobState::Cancelled);
    assert!(!env.exists("dst/big.bin"));
}

#[tokio::test]
async fn daemon_restart_marks_running_as_interrupted_and_retry_works() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    let id = slow(&env, &m).await;
    let _ = d.client().quit().await;
    let j = finished(&m, id).await;
    assert_eq!(j.state, JobState::Interrupted);
    // A retry waits for rclone to come back by itself.
    let again = m.retry(id).await.unwrap();
    wait(&m, again, |j| j.state == JobState::Running).await;
    m.stop(again);
    finished(&m, again).await;
}

#[tokio::test]
async fn paused_queue_holds_new_jobs() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    env.file("src/a.txt", b"a");
    m.set_paused(true);
    let id = m
        .submit(spec(&env, JobKind::Copy, vec![item("a.txt", false)]), None)
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(m.job(id).unwrap().state, JobState::Queued);
    m.set_paused(false);
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
}

#[tokio::test]
async fn sync_needs_matching_approval_and_dry_run_deletes_nothing() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    env.file("src/a.txt", b"a");
    env.file("dst/extra.txt", b"x");
    let mut s = spec(&env, JobKind::Sync, vec![]);
    assert!(matches!(
        m.submit(s.clone(), None),
        Err(SubmitError::NotApproved)
    ));
    let other = Action::Sync {
        from: s.from.clone(),
        to: s.to.join("sub"),
    };
    let other = other.approve("").unwrap();
    assert!(matches!(
        m.submit(s.clone(), Some(other)),
        Err(SubmitError::NotApproved)
    ));

    s.dry_run = true;
    let id = m.submit(s.clone(), None).unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
    assert!(env.exists("dst/extra.txt") && !env.exists("dst/a.txt"));

    s.dry_run = false;
    let ok = Action::Sync {
        from: s.from.clone(),
        to: s.to.clone(),
    }
    .approve("")
    .unwrap();
    let id = m.submit(s, Some(ok)).unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
    assert!(!env.exists("dst/extra.txt") && env.exists("dst/a.txt"));
}

#[tokio::test]
async fn refuses_a_folder_into_itself_and_the_same_place() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    let mut s = spec(&env, JobKind::Move, vec![item("Trip", true)]);
    s.to = s.from.join("Trip").join("inner");
    assert!(matches!(
        m.submit(s.clone(), None),
        Err(SubmitError::IntoItself(_))
    ));
    s.to = s.from.clone();
    assert!(matches!(m.submit(s, None), Err(SubmitError::SamePlace)));
}

#[tokio::test]
async fn history_survives_reopen_and_unfinished_jobs_are_interrupted() {
    let env = Env::new();
    let d = env.daemon().await;
    let db = env.dir.path().join("data.db");
    let m = JobManager::new(d.client(), d.state(), Arc::new(Store::open(&db).unwrap())).unwrap();
    env.file("src/a.txt", b"a");
    let s = spec(&env, JobKind::Copy, vec![item("a.txt", false)]);
    let done = m.submit(s.clone(), None).unwrap();
    finished(&m, done).await;
    m.set_paused(true);
    let waiting = m.submit(s, None).unwrap();

    let m = JobManager::new(d.client(), d.state(), Arc::new(Store::open(&db).unwrap())).unwrap();
    assert_eq!(m.job(done).unwrap().state, JobState::Succeeded);
    assert_eq!(m.job(waiting).unwrap().state, JobState::Interrupted);
}

#[tokio::test]
async fn total_limit_is_restored_after_a_restart() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&d);
    m.set_total_limit(Some("2M")).await.unwrap();
    let _ = d.client().quit().await;
    common::until(&d, |s| matches!(s, DaemonState::Restarting { .. })).await;
    common::until(&d, |s| matches!(s, DaemonState::Ready { .. })).await;
    for _ in 0..40 {
        let r = d.client().raw("core/bwlimit", json!({})).await.unwrap();
        if r["bytesPerSecond"] == 2 * 1024 * 1024 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("limit was lost");
}

/// Answers like rclone, with a job cancelled by someone else.
struct Fake(AtomicUsize);
impl Transport for Fake {
    fn call(&self, path: &str, _: Value) -> CallFuture<'_> {
        self.0.fetch_add(1, SeqCst);
        let v = match path {
            "job/batch" => json!({ "jobid": 1, "executeId": "x" }),
            "job/status" => json!({ "finished": true, "success": false,
                "error": "context canceled", "executeId": "x", "output": {} }),
            _ => json!({}),
        };
        Box::pin(async move { Ok(v) })
    }
}

#[tokio::test]
async fn external_cancel_is_failed_and_polling_stops_when_idle() {
    let env = Env::new();
    let fake = Arc::new(Fake(AtomicUsize::new(0)));
    let (_tx, rx) = watch::channel(DaemonState::Ready {
        version: "v1".into(),
    });
    let store = Arc::new(Store::in_memory().unwrap());
    let m = JobManager::new(Client::new(fake.clone()), rx, store).unwrap();
    let id = m
        .submit(spec(&env, JobKind::Copy, vec![item("a", false)]), None)
        .unwrap();
    let j = finished(&m, id).await;
    assert_eq!(
        (j.state, j.error.as_deref()),
        (JobState::Failed, Some("context canceled"))
    );
    let calls = fake.0.load(SeqCst);
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert_eq!(fake.0.load(SeqCst), calls);
}
