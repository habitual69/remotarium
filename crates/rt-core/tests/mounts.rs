//! Real mounts. They need WinFsp or FUSE, and are skipped without it.
mod common;
use common::{Env, until};
use rt_core::{
    daemon::{Daemon, DaemonState},
    location::Location,
    mounts::*,
    store::Store,
};
use serde_json::json;
use std::{path::Path, sync::Arc, time::Duration};
use tokio::time::sleep;

/// Other tests must not take the letter that one is about to get.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn no_driver() -> bool {
    let there = if cfg!(windows) {
        let base = std::env::var("ProgramFiles(x86)").unwrap_or_default();
        Path::new(&base).join("WinFsp/bin").exists()
    } else {
        cfg!(target_os = "linux") && Path::new("/dev/fuse").exists()
    };
    if !there {
        println!("SKIPPED: there is no mount driver");
    }
    !there
}

fn mounts(env: &Env, d: &Daemon) -> Mounts {
    let store = Arc::new(Store::in_memory().unwrap());
    Mounts::new(
        d.client(),
        d.state(),
        store,
        MountFolder::own(env.dir.path().join("mounts")),
    )
    .unwrap()
}

fn spec(env: &Env, folder: &str) -> MountSpec {
    let from = env.dir.path().join(folder);
    std::fs::create_dir_all(&from).unwrap();
    MountSpec {
        id: 0,
        from: Location::local(&from),
        target: Target::Auto,
        preset: Preset::Edit,
        read_only: false,
        at_start: false,
    }
}

async fn wait(m: &Mounts, what: &str, ok: impl Fn(&[Mount]) -> bool) -> Vec<Mount> {
    for _ in 0..300 {
        let all = m.list();
        if ok(&all) {
            return all;
        }
        sleep(Duration::from_millis(100)).await;
    }
    panic!("never {what}: {:?}", m.list());
}

fn at(m: &Mounts, id: MountId) -> String {
    let all = m.list();
    let m = all.iter().find(|m| m.spec.id == id).unwrap();
    m.state
        .at()
        .unwrap_or_else(|| panic!("{:?}", m.state))
        .to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_are_counted_and_waited_for() {
    if no_driver() {
        return;
    }
    let _turn = TURN.lock().await;
    let env = Env::new();
    let d = env.daemon().await;
    let m = mounts(&env, &d);
    env.file("cloud/a.txt", b"hello");
    let id = m.save(spec(&env, "cloud")).unwrap();
    m.mount(id).await;
    let root = folder(&at(&m, id));
    assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), b"hello");
    assert_eq!(m.pending(id).await, Some(0));

    std::fs::write(root.join("new.txt"), b"written").unwrap();
    assert_eq!(m.pending(id).await, Some(1));
    assert!(!env.exists("cloud/new.txt"));
    // The screen learns about it without asking.
    wait(&m, "showed the upload", |all| {
        matches!(
            all[0].state,
            MountState::On {
                pending: Some(1),
                ..
            }
        )
    })
    .await;
    m.unmount_when_done(id).await.unwrap();
    assert!(env.exists("cloud/new.txt"));
    assert_eq!(m.list()[0].state, MountState::Off);
    assert!(std::fs::read_dir(&root).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_place_returns_after_rclone_dies() {
    if no_driver() {
        return;
    }
    let _turn = TURN.lock().await;
    let env = Env::new();
    let d = env.daemon().await;
    let m = mounts(&env, &d);
    env.file("cloud/a.txt", b"hello");
    let id = m.save(spec(&env, "cloud")).unwrap();
    m.mount(id).await;
    let before = at(&m, id);
    let _ = d.client().quit().await;
    until(&d, |s| !matches!(s, DaemonState::Ready { .. })).await;
    until(&d, |s| matches!(s, DaemonState::Ready { .. })).await;
    wait(&m, "came back", |all| all[0].state.is_on()).await;
    assert_eq!(at(&m, id), before);
    assert_eq!(
        std::fs::read(folder(&before).join("a.txt")).unwrap(),
        b"hello"
    );
    m.unmount(id).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_is_unmounted_and_reported() {
    if no_driver() {
        return;
    }
    let _turn = TURN.lock().await;
    let env = Env::new();
    let d = env.daemon().await;
    let m = mounts(&env, &d);
    let mut ids = vec![];
    for name in ["one", "two"] {
        let id = m.save(spec(&env, name)).unwrap();
        m.mount(id).await;
        ids.push(id);
    }
    // The same folder twice would hide its waiting uploads.
    let twin = m.save(spec(&env, "one")).unwrap();
    m.mount(twin).await;
    let state = m.list()[2].state.clone();
    assert!(
        matches!(&state, MountState::Failed(e) if e.contains("already mounted")),
        "{state:?}"
    );

    let places: Vec<_> = ids.iter().map(|id| folder(&at(&m, *id))).collect();
    let done = m.unmount_all().await;
    assert_eq!(done.len(), 2);
    assert!(done.iter().all(|(_, r)| r.is_ok()), "{done:?}");
    assert!(places.iter().all(|p| std::fs::read_dir(p).is_err()));
}

#[tokio::test(flavor = "multi_thread")]
async fn presets_reach_rclone() {
    if no_driver() {
        return;
    }
    let _turn = TURN.lock().await;
    let env = Env::new();
    let d = env.daemon().await;
    let m = mounts(&env, &d);
    // rclone numbers its cache modes: off, minimal, writes, full.
    let expected = [
        (Preset::Browse, 2, 0, 5_000_000_000_u64),
        (Preset::Stream, 3, 128 << 20, 5_000_000_000),
        (Preset::Edit, 3, 0, 5_000_000_000),
    ];
    for (preset, mode, ahead, write_back) in expected {
        let mut s = spec(&env, "cloud");
        (s.preset, s.read_only) = (preset, preset == Preset::Stream);
        let id = m.save(s).unwrap();
        m.mount(id).await;
        let root = folder(&at(&m, id));
        let stats = async {
            loop {
                // The one before takes a moment to close.
                match d.client().raw("vfs/stats", json!({})).await {
                    Ok(s) => return s,
                    Err(_) => sleep(Duration::from_millis(50)).await,
                }
            }
        };
        let stats = tokio::time::timeout(Duration::from_secs(5), stats)
            .await
            .unwrap();
        let o = &stats["opt"];
        assert_eq!(o["CacheMode"], mode);
        assert_eq!(o["ReadAhead"], ahead);
        assert_eq!(o["WriteBack"], write_back);
        let wrote = std::fs::write(root.join("f"), b"x").is_ok();
        assert_eq!(wrote, preset != Preset::Stream);
        m.unmount(id).await.unwrap();
        m.remove(id).unwrap();
        assert!(m.list().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_are_told() {
    let _turn = TURN.lock().await;
    let env = Env::new();
    let d = env.daemon().await;
    let m = mounts(&env, &d);
    let mut s = spec(&env, "cloud");
    s.from = Location::remote("nowhere");
    let id = m.save(s).unwrap();
    m.mount(id).await;
    assert!(matches!(&m.list()[0].state, MountState::Failed(e) if e.contains("nowhere")));
    if cfg!(windows) && !no_driver() {
        let mut s = spec(&env, "cloud");
        s.target = Target::Path("C:".into());
        let id = m.save(s).unwrap();
        m.mount(id).await;
        assert!(matches!(&m.list()[1].state, MountState::Failed(e) if e.contains("exists")));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mounts_at_start_by_itself() {
    if no_driver() {
        return;
    }
    let _turn = TURN.lock().await;
    let env = Env::new();
    let d = env.daemon().await;
    let store = Arc::new(Store::in_memory().unwrap());
    let mut s = spec(&env, "cloud");
    s.at_start = true;
    store.save_mount(&s).unwrap();
    store.save_mount(&spec(&env, "other")).unwrap();
    let m = Mounts::new(
        d.client(),
        d.state(),
        store,
        MountFolder::own(env.dir.path().join("mounts")),
    )
    .unwrap();
    let all = wait(&m, "mounted", |all| all[0].state.is_on()).await;
    assert_eq!(all[1].state, MountState::Off);
    m.unmount_all().await;
}

/// Such as a network drive that is asleep.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_server_blocks_only_itself() {
    if no_driver() {
        return;
    }
    let _turn = TURN.lock().await;
    let env = Env::new();
    let d = env.daemon().await;
    let m = mounts(&env, &d);
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let mut stuck = spec(&env, "x");
    stuck.from = Location {
        fs: format!(":http,url=\"http://127.0.0.1:{port}\":"),
        // The root would not be asked for before somebody opens it.
        path: "folder".into(),
    };
    let good = m.save(spec(&env, "good")).unwrap();
    m.mount(good).await;
    let stuck = m.save(stuck).unwrap();
    let me = m.clone();
    tokio::spawn(async move { me.mount(stuck).await });
    wait(&m, "tried", |all| all[1].state == MountState::Mounting).await;
    sleep(Duration::from_secs(1)).await;
    let others = async {
        m.unmount(good).await.unwrap();
        let next = m.save(spec(&env, "next")).unwrap();
        m.mount(next).await;
        assert!(std::fs::read_dir(folder(&at(&m, next))).is_ok());
        m.unmount(next).await.unwrap();
    };
    let r = tokio::time::timeout(Duration::from_secs(30), others).await;
    assert!(r.is_ok(), "{:?}", m.list());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drive_is_gone_if_rclone_does_not_come_back() {
    if no_driver() {
        return;
    }
    let _turn = TURN.lock().await;
    let env = Env::new();
    let d = env.daemon().await;
    let ready = d.state().borrow().clone();
    let (tx, rx) = tokio::sync::watch::channel(ready.clone());
    let store = Arc::new(Store::in_memory().unwrap());
    let m = Mounts::new(
        d.client(),
        rx,
        store,
        MountFolder::own(env.dir.path().join("mounts")),
    )
    .unwrap();
    let id = m.save(spec(&env, "a")).unwrap();
    m.mount(id).await;
    let place = at(&m, id);
    tx.send_replace(DaemonState::Restarting { attempt: 1 });
    wait(&m, "noticed", |all| all[0].state == MountState::Mounting).await;
    tx.send_replace(DaemonState::Failed("no".into()));
    let gone = |all: &[Mount]| matches!(&all[0].state, MountState::Failed(_));
    wait(&m, "gave up", gone).await;
    // And it can be mounted by hand once rclone runs again.
    let _ = d
        .client()
        .raw("mount/unmount", json!({ "mountPoint": place }))
        .await;
    sleep(Duration::from_secs(1)).await;
    tx.send_replace(ready);
    m.mount(id).await;
    assert!(m.list()[0].state.is_on());
    m.unmount(id).await.unwrap();
}
