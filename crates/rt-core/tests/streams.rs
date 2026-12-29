mod common;
use common::Env;
use rt_core::{location::Location, streams::Streams};

struct Setup {
    env: Env,
    daemon: rt_core::daemon::Daemon,
    streams: Streams,
    films: Location,
}
const NAMES: [&str; 3] = ["a b #1 100% é.mp4", "फ़िल्म+x&y.mkv", "-dash;semi.mp3"];

async fn setup() -> Setup {
    let env = Env::new();
    for n in NAMES {
        env.file(&format!("films/{n}"), b"0123456789");
    }
    let root = env.dir.path().to_string_lossy().replace('\\', "/");
    let config = format!("[mine]\ntype = alias\nremote = {root}\n");
    std::fs::write(env.rclone.config.as_ref().unwrap(), config).unwrap();
    let daemon = env.daemon().await;
    let streams = Streams::new(daemon.client());
    let films = Location::remote("mine").join("films");
    Setup {
        env,
        daemon,
        streams,
        films,
    }
}

async fn read(url: &str) -> Result<(u16, String), reqwest::Error> {
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let r = http.get(url).header("Range", "bytes=2-4").send().await?;
    Ok((r.status().as_u16(), r.text().await?))
}

#[tokio::test]
async fn serves_ranges_of_awkward_names() {
    let s = setup().await;
    for name in NAMES {
        let url = s.streams.url(&s.films, name).await.unwrap();
        assert!(url.starts_with("http://127.0.0.1:"), "{url}");
        assert_eq!(read(&url).await.unwrap(), (206, "234".into()), "{name}");
    }
}

#[tokio::test]
async fn wrong_path_is_refused_and_stopping_closes_the_port() {
    let s = setup().await;
    let url = s.streams.url(&s.films, NAMES[2]).await.unwrap();
    let parts: Vec<_> = url.split('/').collect();
    assert_eq!(parts[3].len(), 48);
    let open = format!("http://{}/{}", parts[2], parts[4]);
    assert_eq!(read(&open).await.unwrap().0, 404);
    s.streams.stop_all().await;
    assert!(read(&url).await.is_err());
    // It can start again afterwards.
    let again = s.streams.url(&s.films, NAMES[2]).await.unwrap();
    assert_eq!(read(&again).await.unwrap().0, 206);
}

/// Otherwise nothing would play after signing in again, until the app starts anew.
#[tokio::test]
async fn a_changed_remote_streams_with_its_new_settings() {
    let s = setup().await;
    let client = s.daemon.client();
    let client = &client;
    // Two servers, and a remote that moves from one to the other. Not an alias, because
    // rclone knows that by its folder, and others by their name.
    let cloud = async |name: &str, content: &[u8]| {
        s.env.file(&format!("{name}/films/x.mp4"), content);
        let dir = s.env.dir.path().join(name);
        let body = serde_json::json!({ "type": "webdav", "fs": dir, "addr": "127.0.0.1:0" });
        let reply = client.raw("serve/start", body).await.unwrap();
        let url = format!("http://{}", reply["addr"].as_str().unwrap());
        rt_forms::Values::from([("url".into(), url), ("vendor".into(), "other".into())])
    };
    let (a, b) = (
        cloud("a", b"0123456789").await,
        cloud("b", b"abcdefghij").await,
    );
    client.create_remote("box", "webdav", &a).await.unwrap();
    let films = Location::remote("box").join("films");
    let old = s.streams.url(&films, "x.mp4").await.unwrap();
    assert_eq!(read(&old).await.unwrap().1, "234");

    client.update_remote("box", &b).await.unwrap();
    client
        .raw("fscache/clear", Default::default())
        .await
        .unwrap();
    s.streams.renew().await;
    let url = s.streams.url(&films, "x.mp4").await.unwrap();
    assert_eq!(read(&url).await.unwrap().1, "cde");
    // What plays goes on, but not longer than the app.
    assert_eq!(read(&old).await.unwrap().1, "234");
    assert!(!s.streams.is_empty().await);
    s.streams.stop_all().await;
    assert!(s.streams.is_empty().await);
    assert!(read(&old).await.is_err() && read(&url).await.is_err());
}

#[tokio::test]
async fn playlist_holds_the_address_and_is_removed() {
    let s = setup().await;
    let list = s.streams.playable(&s.films, NAMES[0]).await.unwrap();
    let text = std::fs::read_to_string(&list).unwrap();
    let url = text.lines().last().unwrap().to_owned();
    assert_eq!(read(&url).await.unwrap().0, 206);
    s.streams.stop_all().await;
    assert!(!list.exists());

    // A file on this computer needs no server.
    let folder = Location::local(&s.env.dir.path().join("films"));
    let direct = s.streams.playable(&folder, NAMES[1]).await.unwrap();
    assert_eq!(std::fs::read(direct).unwrap(), b"0123456789");
}

/// Otherwise a drive of the same folder never learns whether uploads wait, and every folder
/// that was looked at would keep a server.
#[tokio::test]
async fn what_only_the_preview_used_ends_with_it() {
    let s = setup().await;
    let top = Location::remote("mine");
    s.env.file("x.txt", b"0123456789");
    s.streams.looks(true);
    let film = s.streams.glance(&s.films, NAMES[2]).await.unwrap();
    let text = s.streams.glance(&top, "x.txt").await.unwrap();
    assert_eq!(s.streams.folders(), Some(vec![]));
    // Open again by now.
    s.streams.stop_glances().await;
    assert_eq!(read(&text).await.unwrap().0, 206);
    // A player took this one over.
    assert_eq!(s.streams.url(&s.films, NAMES[2]).await.unwrap(), film);
    assert!(s.streams.looks(false));
    s.streams.stop_glances().await;
    assert!(read(&text).await.is_err());
    assert_eq!(read(&film).await.unwrap().0, 206);
    assert_eq!(s.streams.folders(), Some(vec![s.films.clone()]));
}
