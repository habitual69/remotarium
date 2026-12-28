mod common;
use common::Env;
use rt_core::{
    daemon::{Daemon, DaemonState},
    jobs::*,
    location::Location,
    options::Options,
    preview,
    rc::{CallFuture, Client, Transport},
    safety::{Action, Item},
    store::Store,
    tasks::Task,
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
    JobSpec::new(kind, root.join("src"), items, root.join("dst"))
}

fn manager(env: &Env, d: &Daemon) -> JobManager {
    open(env, d, Store::in_memory().unwrap())
}
fn open(env: &Env, d: &Daemon, store: Store) -> JobManager {
    JobManager::new(d.client(), env.rclone.clone(), d.state(), Arc::new(store)).unwrap()
}

/// Agrees to replace whatever is at the destination now.
async fn agree(d: &Daemon, spec: &JobSpec) -> Consent {
    let now = preview::existing(&d.client(), spec).await.unwrap();
    Consent::Replace(now.conflicts)
}
async fn retry(d: &Daemon, m: &JobManager, id: JobId) -> JobId {
    let spec = m.remaining(id).await.unwrap();
    let consent = agree(d, &spec).await;
    m.submit_again(id, spec, consent).unwrap()
}
async fn approve_sync(env: &Env, d: &Daemon, s: &JobSpec) -> Consent {
    let preview = preview::dry_run(&env.rclone, &d.client(), s).await;
    let action = s.sync_action(preview.unwrap());
    Consent::Sync(action.approve("").unwrap())
}
fn read(env: &Env, path: &str) -> String {
    std::fs::read_to_string(env.dir.path().join(path)).unwrap()
}
/// Sets a file's age in days.
fn age(env: &Env, path: &str, days: u64) {
    let f = std::fs::File::options()
        .write(true)
        .open(env.dir.path().join(path))
        .unwrap();
    let t = std::time::SystemTime::now() - Duration::from_secs(days * 86_400);
    f.set_modified(t).unwrap();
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

/// Never answers the first question of each kind that tells how a transfer is doing.
struct Forgetful(Client, [AtomicUsize; 2]);

impl Transport for Forgetful {
    fn call(&self, path: &str, body: Value) -> CallFuture<'_> {
        let path = path.to_owned();
        Box::pin(async move {
            let kinds = ["job/status", "core/stats"];
            let kind = kinds.iter().position(|k| *k == path);
            if kind.is_some_and(|i| self.1[i].fetch_add(1, SeqCst) == 0) {
                std::future::pending::<()>().await;
            }
            self.0.raw(&path, body).await
        })
    }
}

#[tokio::test]
async fn a_lost_answer_does_not_hold_up_a_transfer() {
    let env = Env::new();
    let d = env.daemon().await;
    let client = Client::new(Arc::new(Forgetful(d.client(), Default::default())));
    let store = Arc::new(Store::in_memory().unwrap());
    let m = JobManager::new(client, env.rclone.clone(), d.state(), store).unwrap();
    env.file("src/a.txt", b"hello");
    let s = spec(&env, JobKind::Copy, vec![item("a.txt", false)]);
    let id = m.submit(s, Consent::NOTHING_REPLACED).unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
}

#[tokio::test]
async fn copies_files_and_folders_keeping_the_folder_name() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    env.file("src/a é.txt", b"hello");
    env.file("src/Trip/day 1/p.jpg", b"img");
    std::fs::create_dir_all(env.dir.path().join("src/Trip/empty")).unwrap();
    let items = vec![item("a é.txt", false), item("Trip", true)];
    let id = m
        .submit(spec(&env, JobKind::Copy, items), Consent::NOTHING_REPLACED)
        .unwrap();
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
    let m = manager(&env, &d);
    env.file("src/Trip/p.jpg", b"img");
    let id = m
        .submit(
            spec(&env, JobKind::Move, vec![item("Trip", true)]),
            Consent::NOTHING_REPLACED,
        )
        .unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
    assert!(env.exists("dst/Trip/p.jpg") && !env.exists("src/Trip") && !env.exists("dst/p.jpg"));
}

#[tokio::test]
async fn batch_with_one_failure_is_failed_and_retry_covers_only_it() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    env.file("src/a.txt", b"a");
    let items = vec![item("a.txt", false), item("later.txt", false)];
    let id = m
        .submit(spec(&env, JobKind::Copy, items), Consent::NOTHING_REPLACED)
        .unwrap();
    let j = finished(&m, id).await;
    assert_eq!(j.state, JobState::Failed);
    assert_eq!(j.failures.len(), 1);
    assert_eq!(j.failures[0].name, "later.txt");
    assert!(env.exists("dst/a.txt"));

    env.file("src/later.txt", b"b");
    let again = finished(&m, retry(&d, &m, id).await).await;
    assert_eq!(again.state, JobState::Succeeded);
    assert_eq!(again.spec.items.len(), 1);
}

#[tokio::test]
async fn existing_files_follow_the_choice() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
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
        let ok = agree(&d, &s).await;
        let id = m.submit(s, ok).unwrap();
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
    let id = m.submit(s, Consent::NOTHING_REPLACED).unwrap();
    wait(m, id, |j| j.state == JobState::Running && j.stats.bytes > 0).await;
    id
}

#[tokio::test]
async fn user_stop_is_cancelled() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    let id = slow(&env, &m).await;
    m.stop(id);
    assert_eq!(finished(&m, id).await.state, JobState::Cancelled);
    assert!(!env.exists("dst/big.bin"));
}

#[tokio::test]
async fn daemon_restart_marks_running_as_interrupted_and_retry_works() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    let id = slow(&env, &m).await;
    let _ = d.client().quit().await;
    let j = finished(&m, id).await;
    assert_eq!(j.state, JobState::Interrupted);
    common::until(&d, |s| matches!(s, DaemonState::Ready { .. })).await;
    let again = retry(&d, &m, id).await;
    wait(&m, again, |j| j.state == JobState::Running).await;
    m.stop(again);
    finished(&m, again).await;
}

#[tokio::test]
async fn paused_queue_holds_new_jobs() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    env.file("src/a.txt", b"a");
    m.set_paused(true);
    let id = m
        .submit(
            spec(&env, JobKind::Copy, vec![item("a.txt", false)]),
            Consent::NOTHING_REPLACED,
        )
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
    let m = manager(&env, &d);
    env.file("src/a.txt", b"a");
    env.file("dst/extra.txt", b"x");
    let mut s = spec(&env, JobKind::Sync, vec![]);
    assert!(matches!(
        m.submit(s.clone(), Consent::NOTHING_REPLACED),
        Err(SubmitError::NotApproved)
    ));
    let other = Action::Sync {
        from: s.from.clone(),
        to: s.to.join("sub"),
        both_ways: None,
        options: Default::default(),
        preview: Box::default(),
    };
    let other = other.approve("").unwrap();
    assert!(matches!(
        m.submit(s.clone(), Consent::Sync(other)),
        Err(SubmitError::NotApproved)
    ));

    s.dry_run = true;
    let id = m.submit(s.clone(), Consent::NOTHING_REPLACED).unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
    assert!(env.exists("dst/extra.txt") && !env.exists("dst/a.txt"));

    s.dry_run = false;
    let ok = approve_sync(&env, &d, &s).await;
    let id = m.submit(s, ok).unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
    assert!(!env.exists("dst/extra.txt") && env.exists("dst/a.txt"));
}

#[tokio::test]
async fn refuses_a_folder_into_itself_and_the_same_place() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    let mut s = spec(&env, JobKind::Move, vec![item("Trip", true)]);
    s.to = s.from.join("Trip").join("inner");
    assert!(matches!(
        m.submit(s.clone(), Consent::NOTHING_REPLACED),
        Err(SubmitError::IntoItself(_))
    ));
    s.to = s.from.clone();
    assert!(matches!(
        m.submit(s, Consent::NOTHING_REPLACED),
        Err(SubmitError::SamePlace)
    ));
}

#[tokio::test]
async fn history_survives_reopen_and_unfinished_jobs_are_interrupted() {
    let env = Env::new();
    let d = env.daemon().await;
    let db = env.dir.path().join("data.db");
    let m = open(&env, &d, Store::open(&db).unwrap());
    env.file("src/a.txt", b"a");
    let s = spec(&env, JobKind::Copy, vec![item("a.txt", false)]);
    let done = m.submit(s.clone(), Consent::NOTHING_REPLACED).unwrap();
    finished(&m, done).await;
    m.set_paused(true);
    let waiting = m.submit(s, Consent::NOTHING_REPLACED).unwrap();

    let m = open(&env, &d, Store::open(&db).unwrap());
    assert_eq!(m.job(done).unwrap().state, JobState::Succeeded);
    assert_eq!(m.job(waiting).unwrap().state, JobState::Interrupted);
}

#[tokio::test]
async fn total_limit_is_restored_after_a_restart() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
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
    let m = JobManager::new(Client::new(fake.clone()), env.rclone.clone(), rx, store).unwrap();
    let id = m
        .submit(
            spec(&env, JobKind::Copy, vec![item("a", false)]),
            Consent::NOTHING_REPLACED,
        )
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

#[tokio::test]
async fn a_move_never_deletes_what_it_did_not_copy() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    for dir in ["src", "src/D"] {
        env.file(&format!("{dir}/f.txt"), b"older, only copy");
        age(&env, &format!("{dir}/f.txt"), 5);
    }
    env.file("src/new.txt", b"new");
    env.file("dst/f.txt", b"newer");
    env.file("dst/D/f.txt", b"newer");
    let items = vec![
        item("f.txt", false),
        item("D", true),
        item("new.txt", false),
    ];
    let mut s = spec(&env, JobKind::Move, items);

    // rclone would skip these files and then delete them.
    s.existing = Existing::ReplaceOlder;
    let r = m.submit(s.clone(), Consent::Unchecked);
    assert!(matches!(r, Err(SubmitError::WouldLoseFiles)));

    s.existing = Existing::Skip;
    let j = finished(&m, m.submit(s, Consent::Unchecked).unwrap()).await;
    assert_eq!(
        (j.state, j.left),
        (JobState::Succeeded, vec!["f.txt".into(), "D".into()])
    );
    assert_eq!(read(&env, "src/f.txt"), "older, only copy");
    assert_eq!(read(&env, "src/D/f.txt"), "older, only copy");
    assert_eq!(read(&env, "dst/new.txt"), "new");
}

/// Two different photos with the same name, as cameras make them.
async fn two_photos(env: &Env, m: &JobManager) -> [JobId; 2] {
    let root = Location::local(env.dir.path());
    ["one", "two"].map(|from| {
        let photo = format!("{from}/IMG_1.jpg");
        env.file(&photo, from.as_bytes());
        // Files made in the same moment can get the same time, and are the same to rclone.
        age(env, &photo, if from == "one" { 2 } else { 1 });
        let mut s = spec(env, JobKind::Move, vec![item("IMG_1.jpg", false)]);
        s.from = root.join(from);
        m.submit(s, Consent::NOTHING_REPLACED).unwrap()
    })
}

#[tokio::test]
async fn moves_of_the_same_name_keep_both_files() {
    for paused in [true, false] {
        let env = Env::new();
        let d = env.daemon().await;
        let m = manager(&env, &d);
        m.set_paused(paused);
        let [a, b] = two_photos(&env, &m).await;
        m.set_paused(false);
        let (a, b) = (finished(&m, a).await, finished(&m, b).await);
        assert_eq!((a.state, b.state), (JobState::Succeeded, JobState::Failed));
        assert!(b.error.unwrap().contains("IMG_1.jpg appeared"));
        assert_eq!(read(&env, "dst/IMG_1.jpg"), "one");
        assert_eq!(read(&env, "two/IMG_1.jpg"), "two");
    }
}

#[tokio::test]
async fn jobs_in_the_same_place_wait_for_each_other() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    let first = slow(&env, &m).await;
    env.file("src/other.txt", b"x");
    env.file("two/big.bin", b"other");
    let mut same = spec(&env, JobKind::Copy, vec![item("BIG.bin", false)]);
    same.from = Location::local(env.dir.path()).join("two");
    let same = m.submit(same, Consent::NOTHING_REPLACED).unwrap();
    let other = spec(&env, JobKind::Copy, vec![item("other.txt", false)]);
    let other = m.submit(other, Consent::NOTHING_REPLACED).unwrap();
    // Unrelated work overtakes the waiting job.
    assert_eq!(finished(&m, other).await.state, JobState::Succeeded);
    assert_eq!(m.job(same).unwrap().state, JobState::Queued);
    m.stop(same);
    m.stop(first);
    finished(&m, first).await;
}

#[tokio::test]
async fn a_file_that_appears_while_waiting_is_not_replaced() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    env.file("src/D/f.txt", b"from here");
    m.set_paused(true);
    let s = spec(&env, JobKind::Copy, vec![item("D", true)]);
    let id = m.submit(s.clone(), agree(&d, &s).await).unwrap();
    env.file("dst/D/f.txt", b"written meanwhile");
    m.set_paused(false);
    let j = finished(&m, id).await;
    assert_eq!(j.state, JobState::Failed);
    assert!(j.error.unwrap().starts_with("D/f.txt appeared"));
    assert_eq!(read(&env, "dst/D/f.txt"), "written meanwhile");

    // Agreeing to one version is not agreeing to the next.
    m.set_paused(true);
    let id = m.submit(s.clone(), agree(&d, &s).await).unwrap();
    env.file("dst/D/f.txt", b"written once more");
    m.set_paused(false);
    assert_eq!(finished(&m, id).await.state, JobState::Failed);
    assert_eq!(read(&env, "dst/D/f.txt"), "written once more");
}

#[tokio::test]
async fn a_job_is_retried_once() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    let id = slow(&env, &m).await;
    m.stop(id);
    finished(&m, id).await;
    env.file("dst/big.bin", b"made since");
    let s = m.remaining(id).await.unwrap();
    // Without asking about the new file, nothing happens to it.
    let again = m
        .submit_again(id, s.clone(), Consent::NOTHING_REPLACED)
        .unwrap();
    assert_eq!(finished(&m, again).await.state, JobState::Failed);
    assert_eq!(read(&env, "dst/big.bin"), "made since");
    let twice = m.submit_again(id, s, Consent::NOTHING_REPLACED);
    assert!(matches!(twice, Err(SubmitError::NotRetryable)));
}

#[tokio::test]
async fn a_sync_stops_if_the_preview_is_outdated() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    env.file("src/a.txt", b"a");
    env.file("src/b.txt", b"b");
    env.file("dst/extra.txt", b"x");
    let s = spec(&env, JobKind::Sync, vec![]);
    let changes: [&dyn Fn(); 3] = [
        &|| drop(env.file("dst/new.txt", b"n")),
        &|| drop(env.file("dst/b.txt", b"written here")),
        &|| std::fs::remove_file(env.dir.path().join("src/a.txt")).unwrap(),
    ];
    env.file("dst/a.txt", b"old a");
    for change in changes {
        m.set_paused(true);
        let id = m
            .submit(s.clone(), approve_sync(&env, &d, &s).await)
            .unwrap();
        change();
        m.set_paused(false);
        let j = finished(&m, id).await;
        assert_eq!(j.state, JobState::Failed);
        assert!(j.error.unwrap().contains("changed after you checked"));
        assert!(env.exists("dst/extra.txt") && env.exists("dst/a.txt"));
    }
    // Checked again, it does exactly what was shown.
    let id = m
        .submit(s.clone(), approve_sync(&env, &d, &s).await)
        .unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
    assert_eq!(read(&env, "dst/b.txt"), "b");
    let left = std::fs::read_dir(env.dir.path().join("dst")).unwrap();
    assert_eq!(left.count(), 1);
}

fn options(text: &str) -> Options {
    Options::parse(text).unwrap()
}

#[tokio::test]
async fn options_apply_and_bad_ones_stop_the_job() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    env.file("src/D/a.txt", b"a");
    env.file("src/D/a.tmp", b"t");
    env.file("src/D/deep/b.txt", b"b");
    let mut s = spec(&env, JobKind::Copy, vec![item("D", true)]);
    for wrong in [
        "--exclud *.tmp",
        "--drive-chunk-size 8M",
        "--max-depth deep",
    ] {
        s.options = options(wrong);
        assert!(m.confirm(&s.options).await.is_err(), "{wrong}");
        let id = m.submit(s.clone(), Consent::NOTHING_REPLACED).unwrap();
        assert_eq!(finished(&m, id).await.state, JobState::Failed, "{wrong}");
        assert!(!env.exists("dst/D"));
    }
    // Also for files chosen by name, which rclone itself would copy.
    env.file("src/loose.tmp", b"t");
    env.file("src/loose.txt", b"t");
    s.items
        .extend([item("loose.tmp", false), item("loose.txt", false)]);
    s.options = options("--exclude *.tmp --max-depth 1");
    let id = m.submit(s, Consent::NOTHING_REPLACED).unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
    assert!(env.exists("dst/D/a.txt") && env.exists("dst/loose.txt"));
    assert!(!env.exists("dst/D/a.tmp") && !env.exists("dst/loose.tmp"));
    assert!(!env.exists("dst/D/deep/b.txt"));
}

#[tokio::test]
async fn excluded_files_survive_a_sync() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    env.file("src/a.txt", b"a");
    env.file("dst/keep.me", b"x");
    env.file("dst/extra.txt", b"x");
    let mut s = spec(&env, JobKind::Sync, vec![]);
    let without = approve_sync(&env, &d, &s).await;
    s.options = options("--exclude *.me");
    // Approving a sync does not approve it with other options.
    let r = m.submit(s.clone(), without);
    assert!(matches!(r, Err(SubmitError::NotApproved)));
    let ok = approve_sync(&env, &d, &s).await;
    let id = m.submit(s, ok).unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
    assert!(env.exists("dst/keep.me") && !env.exists("dst/extra.txt"));
}

#[tokio::test]
async fn whole_folder_transfers_its_contents() {
    let env = Env::new();
    let d = env.daemon().await;
    let m = manager(&env, &d);
    env.file("src/D/f.txt", b"mine");
    env.file("src/new.txt", b"n");
    env.file("dst/D/f.txt", b"there");
    for kind in [JobKind::Copy, JobKind::Move] {
        let mut s = spec(&env, kind, vec![]);
        s.whole = true;
        let found = preview::existing(&d.client(), &s).await.unwrap().conflicts;
        assert_eq!(found.len(), 1, "{kind:?}");
        // Nobody was asked about D/f.txt.
        let id = m.submit(s.clone(), Consent::NOTHING_REPLACED).unwrap();
        assert_eq!(finished(&m, id).await.state, JobState::Failed);
        let id = m.submit(s, Consent::Replace(found)).unwrap();
        assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
        assert_eq!(read(&env, "dst/D/f.txt"), "mine");
        assert!(env.exists("dst/new.txt"));
        env.file("dst/D/f.txt", b"there");
    }
    assert!(!env.exists("src/D") && !env.exists("src/new.txt"));
}

#[test]
fn a_move_refuses_options_that_skip_different_files() {
    let env = Env::new();
    for text in ["--size-only", "--ignore-size", "--modify-window 1h"] {
        let mut s = spec(&env, JobKind::Move, vec![item("f", false)]);
        s.options = options(text);
        assert!(s.check().is_err(), "{text}");
        s.kind = JobKind::Copy;
        assert!(s.check().is_ok(), "{text}");
    }
}

#[tokio::test]
async fn a_task_remembers_how_it_ended() {
    let env = Env::new();
    let d = env.daemon().await;
    let store = Arc::new(Store::in_memory().unwrap());
    let m = JobManager::new(d.client(), env.rclone.clone(), d.state(), store.clone()).unwrap();
    env.file("src/f", b"x");
    let mut spec = spec(&env, JobKind::Copy, vec![]);
    spec.whole = true;
    let mut task = Task {
        id: 0,
        name: "t".into(),
        spec,
        last_run: None,
        schedule: None,
    };
    task.id = store.save_task(&task).unwrap();
    task.spec.task = Some(task.id);
    let id = m.submit(task.spec, Consent::NOTHING_REPLACED).unwrap();
    finished(&m, id).await;
    let run = store.tasks().unwrap()[0].last_run.clone().unwrap();
    assert_eq!(run.state, JobState::Succeeded);
}

#[test]
fn old_history_without_options_still_loads() {
    let env = Env::new();
    let s = spec(&env, JobKind::Copy, vec![item("f", false)]);
    let mut old = serde_json::to_value(&s).unwrap();
    old.as_object_mut()
        .unwrap()
        .retain(|k, _| !["options", "whole", "task"].contains(&k.as_str()));
    assert_eq!(serde_json::from_value::<JobSpec>(old).unwrap(), s);
}

/// The folder `dst`, over a protocol that keeps no times and no checksums.
async fn over_webdav(env: &Env, d: &Daemon) -> Location {
    let body = json!({ "type": "webdav", "fs": env.dir.path().join("dst"), "addr": "127.0.0.1:0" });
    let reply = d.client().raw("serve/start", body).await.unwrap();
    let addr = reply["addr"].as_str().unwrap();
    Location {
        fs: format!(":webdav,url=\"http://{addr}\",vendor=other:"),
        path: String::new(),
    }
}

/// rclone then takes any two files of the same size for the same file, and a move deletes
/// the source without having copied it.
#[tokio::test]
async fn a_move_never_trusts_size_alone() {
    for checked in [true, false] {
        let env = Env::new();
        let d = env.daemon().await;
        env.file("src/f.txt", b"NEWNEW");
        env.file("dst/f.txt", b"OLDOLD");
        let mut s = spec(&env, JobKind::Move, vec![item("f.txt", false)]);
        s.to = over_webdav(&env, &d).await;
        let m = manager(&env, &d);
        let consent = if checked {
            let found = preview::existing(&d.client(), &s).await.unwrap();
            assert_eq!((found.conflicts.len(), found.identical), (1, 0));
            Consent::Replace(found.conflicts)
        } else {
            Consent::Unchecked
        };
        let id = m.submit(s, consent).unwrap();
        assert_eq!(finished(&m, id).await.state, JobState::Succeeded);
        assert_eq!(read(&env, "dst/f.txt"), "NEWNEW");
        assert!(!env.exists("src/f.txt"));
    }
    let env = Env::new();
    let mut s = spec(&env, JobKind::Move, vec![item("f.txt", false)]);
    s.options = Options::parse("--checksum").unwrap();
    assert!(matches!(s.check(), Err(SubmitError::Options(_))));
}

#[tokio::test]
async fn a_sync_that_keeps_backups_shows_what_goes() {
    for extra in ["--backup-dir", "--suffix .old", "--track-renames"] {
        let env = Env::new();
        let d = env.daemon().await;
        env.file("src/changed.txt", b"new text");
        env.file("dst/changed.txt", b"old");
        env.file("src/after.txt", b"same content");
        env.file("dst/before.txt", b"same content");
        env.file("dst/gone.txt", b"x");
        let mut s = spec(&env, JobKind::Sync, vec![]);
        let mut text = extra.to_owned();
        if extra == "--backup-dir" {
            text = format!("{extra} '{}'", env.dir.path().join("kept").display());
        }
        s.options = Options::parse(&text).unwrap();
        let shown = preview::dry_run(&env.rclone, &d.client(), &s)
            .await
            .unwrap();
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        assert_eq!(sorted(shown.deletes), ["before.txt", "gone.txt"], "{extra}");
        let mut copies = sorted(shown.copies);
        copies.retain(|c| c != "after.txt");
        assert_eq!(copies, ["changed.txt"], "{extra}");
        let m = manager(&env, &d);
        let id = m
            .submit(s.clone(), approve_sync(&env, &d, &s).await)
            .unwrap();
        let job = finished(&m, id).await;
        assert_eq!(
            (job.state, job.error),
            (JobState::Succeeded, None),
            "{extra}"
        );
        assert!(!env.exists("dst/gone.txt") && env.exists("dst/after.txt"));
    }
}

#[tokio::test]
async fn what_was_transferred_stays_counted_when_the_history_is_cleared() {
    let env = Env::new();
    let d = env.daemon().await;
    let store = Arc::new(Store::in_memory().unwrap());
    let m = JobManager::new(d.client(), env.rclone.clone(), d.state(), store.clone()).unwrap();
    env.file("src/a.txt", b"hello");
    let mut copy = spec(&env, JobKind::Copy, vec![item("a.txt", false)]);
    copy.dry_run = true;
    let id = m.submit(copy.clone(), Consent::NOTHING_REPLACED).unwrap();
    finished(&m, id).await;
    copy.dry_run = false;
    let id = m.submit(copy, Consent::NOTHING_REPLACED).unwrap();
    finished(&m, id).await;
    let lost = spec(&env, JobKind::Copy, vec![item("missing.txt", false)]);
    let id = m.submit(lost, Consent::NOTHING_REPLACED).unwrap();
    finished(&m, id).await;
    m.clear_finished().unwrap();
    let days = store.days(jiff::civil::date(2020, 1, 1)).unwrap();
    let sum = |f: fn(&rt_core::tally::Day) -> i64| days.iter().map(f).sum::<i64>();
    assert_eq!(sum(|d| d.bytes), 5);
    assert_eq!((sum(|d| d.done), sum(|d| d.failed)), (1, 1));
    // Both places are on this computer.
    assert_eq!(sum(|d| d.sent + d.received), 0);
}
