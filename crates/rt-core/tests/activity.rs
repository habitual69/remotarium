//! What rclone tells about files that are played, opened and saved on drives.
mod common;
use common::Env;
use jiff::{ToSpan, ZonedDateTime};
use rt_core::{
    activity::{Activity, Use, Way},
    daemon::Daemon,
    location::Location,
    store::Store,
    streams::Streams,
};
use serde_json::json;
use std::{path::Path, sync::Arc, time::Duration};
use tokio::time::sleep;

const SIZE: usize = 3_000_000;

struct Setup {
    env: Env,
    daemon: Daemon,
    store: Arc<Store>,
    activity: Activity,
    /// Behind a server, because rclone knows an alias by the folder that it stands for.
    films: Location,
    /// The server itself also counts what is read from it, if it is in the same rclone.
    _cloud: Daemon,
}

async fn setup() -> Setup {
    let env = Env::new();
    env.file("cloud/films/film.mkv", &vec![7; SIZE]);
    let cloud = env.daemon().await;
    let body = json!({ "type": "webdav", "fs": env.dir.path().join("cloud"),
                       "addr": "127.0.0.1:0" });
    let reply = cloud.client().raw("serve/start", body).await.unwrap();
    let url = format!("http://{}", reply["addr"].as_str().unwrap());
    let daemon = env.daemon().await;
    let values = rt_forms::Values::from([("url".into(), url), ("vendor".into(), "other".into())]);
    let client = daemon.client();
    client
        .create_remote("box", "webdav", &values)
        .await
        .unwrap();
    let store = Arc::new(Store::in_memory().unwrap());
    let activity = Activity::new(client, daemon.state(), store.clone());
    Setup {
        env,
        daemon,
        store,
        activity,
        films: Location::remote("box").join("films"),
        _cloud: cloud,
    }
}

impl Setup {
    async fn wait(&self, what: &str, ok: impl Fn(&[Use]) -> bool) -> Vec<Use> {
        for _ in 0..200 {
            let all = self.activity.list();
            if ok(&all) {
                return all;
            }
            sleep(Duration::from_millis(100)).await;
        }
        panic!("never {what}: {:?}", self.activity.list());
    }
    /// Saved: sent, received, opened.
    fn saved(&self) -> [i64; 3] {
        let from = ZonedDateTime::now().date().saturating_sub(2.days());
        let days = self.store.days(from).unwrap();
        days.iter().fold([0; 3], |s, d| {
            [s[0] + d.sent, s[1] + d.received, s[2] + d.opened]
        })
    }
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_plays_is_seen_and_saved_once() {
    let s = setup().await;
    let streams = Streams::new(s.daemon.client());
    let url = streams.url(&s.films, "film.mkv").await.unwrap();
    let mut slow = http().get(&url).send().await.unwrap();
    slow.chunk().await.unwrap();
    let all = s.wait("seen", |all| !all.is_empty()).await;
    assert_eq!(
        (all[0].name.as_str(), all[0].way),
        ("film.mkv", Way::Received)
    );
    assert_eq!((&all[0].at, all[0].size), (&s.films, SIZE as i64));
    assert!(all[0].active);
    while slow.chunk().await.unwrap().is_some() {}
    let whole = |all: &[Use]| all[0].bytes == SIZE as i64;
    s.wait("complete", whole).await;

    // Two at once, and rclone lists only one of them.
    let get = async || {
        http()
            .get(&url)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap()
    };
    let (a, b) = tokio::join!(get(), get());
    assert_eq!((a.len(), b.len()), (SIZE, SIZE));
    let three = 3 * SIZE as i64;
    s.wait("three times", |all| all[0].bytes == three).await;
    s.activity.flush().await;
    assert_eq!(s.saved(), [0, three, three]);
    assert_eq!(s.activity.unsaved().1, [0, 0]);
    s.activity.flush().await;
    assert_eq!(s.saved(), [0, three, three]);
    s.wait("ended", |all| !all[0].active).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn counting_goes_on_after_rclone_dies() {
    let s = setup().await;
    let streams = Streams::new(s.daemon.client());
    for round in 1..=2 {
        let url = streams.url(&s.films, "film.mkv").await.unwrap();
        let all = http().get(&url).send().await.unwrap().bytes().await;
        assert_eq!(all.unwrap().len(), SIZE);
        let so_far = round * SIZE as i64;
        s.wait("read", |all| all.first().is_some_and(|u| u.bytes == so_far))
            .await;
        if round == 1 {
            let old = s.daemon.pid().unwrap();
            common::kill(old);
            for _ in 0..200 {
                if s.daemon.pid().is_some_and(|p| p != old) {
                    break;
                }
                sleep(Duration::from_millis(50)).await;
            }
            let ready = |s: &_| matches!(s, rt_core::daemon::DaemonState::Ready { .. });
            common::until(&s.daemon, ready).await;
        }
    }
    s.activity.flush().await;
    assert_eq!(s.saved()[1], 2 * SIZE as i64);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drive_shows_what_is_opened_and_uploaded() {
    let base = std::env::var("ProgramFiles(x86)").unwrap_or_default();
    if !cfg!(windows) || !Path::new(&base).join("WinFsp/bin").exists() {
        println!("SKIPPED: there is no mount driver");
        return;
    }
    let s = setup().await;
    let client = s.daemon.client();
    // Not the letters that other tests take, from Z down.
    let at = s.env.dir.path().join("drive");
    let body = json!({ "fs": s.films.full(), "mountPoint": at,
                       "vfsOpt": { "CacheMode": "full", "WriteBack": "1s" } });
    client.raw("mount/mount", body).await.unwrap();
    for _ in 0..100 {
        if at.join("film.mkv").exists() {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    // The second time it comes from the cache, and nothing is downloaded.
    for _ in 0..2 {
        assert_eq!(std::fs::read(at.join("film.mkv")).unwrap().len(), SIZE);
    }
    std::fs::write(at.join("new.bin"), vec![1; 1000]).unwrap();
    let sent = |u: &Use| u.way == Way::Sent && u.bytes == 1000;
    let all = s.wait("uploaded", |all| all.iter().any(sent)).await;
    let up = all.iter().find(|u| sent(u)).unwrap();
    assert_eq!((up.name.as_str(), &up.at), ("new.bin", &s.films));
    s.activity.flush().await;
    let read = SIZE as i64;
    assert_eq!(s.saved(), [1000, read, read]);
    let body = json!({ "mountPoint": at });
    client.raw("mount/unmount", body).await.unwrap();
}
