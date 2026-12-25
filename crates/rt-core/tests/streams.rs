mod common;
use common::Env;
use rt_core::{location::Location, streams::Streams};

struct Setup {
    env: Env,
    _daemon: rt_core::daemon::Daemon,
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
        _daemon: daemon,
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
