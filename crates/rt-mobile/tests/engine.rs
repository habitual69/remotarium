//! What the Android app calls, with the real rclone and a config of its own.
use rt_core::handover;
use rt_mobile::{Engine, Entry, Fault, Folders, Kind, Progress};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tempfile::TempDir;

struct Env {
    dir: TempDir,
}

/// Windows allows no `?` in names.
const ODD: &str = "a #1 100% é फ़िल्म+x&y;'.mkv";

impl Env {
    fn new() -> Self {
        let env = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        let root = env.path("cloud").to_string_lossy().replace('\\', "/");
        std::fs::create_dir_all(env.path("cloud")).unwrap();
        std::fs::create_dir_all(env.path("app")).unwrap();
        let config = format!("[mine]\ntype = alias\nremote = {root}\n");
        std::fs::write(env.path("app/rclone.conf"), config).unwrap();
        env
    }
    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    fn file(&self, p: &str, content: &[u8]) {
        let p = self.path("cloud").join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
    async fn engine(&self) -> Arc<Engine> {
        let text = |p: PathBuf| p.to_string_lossy().into_owned();
        let engine = Engine::start(Folders {
            rclone: std::env::var("RCLONE_BIN").unwrap_or("rclone".into()),
            private: text(self.path("app")),
            cache: text(self.path("cache")),
        })
        .unwrap();
        engine.ready().await.unwrap();
        engine
    }
}

fn names(all: &[Entry]) -> Vec<&str> {
    all.iter().map(|e| e.name.as_str()).collect()
}
fn says(r: Result<impl Sized, Fault>) -> String {
    match r {
        Err(e) => e.to_string(),
        Ok(_) => panic!("it worked"),
    }
}

#[tokio::test]
async fn lists_folders_first_and_knows_what_plays() {
    let env = Env::new();
    for f in [
        "E10.mkv",
        "e2.mkv",
        "song.FLAC",
        "z/x.txt",
        "b.jpg",
        "notes",
    ] {
        env.file(f, b"12345");
    }
    let e = env.engine().await;
    let remotes = e.remotes().await.unwrap();
    assert_eq!(
        (remotes.len(), &*remotes[0].name, &*remotes[0].service),
        (1, "mine", "alias")
    );
    let all = e.list(remotes[0].place.clone()).await.unwrap();
    assert_eq!(
        names(&all),
        ["z", "b.jpg", "e2.mkv", "E10.mkv", "notes", "song.FLAC"]
    );
    let kinds: Vec<_> = all.iter().map(|e| e.kind).collect();
    use Kind::*;
    assert_eq!(kinds, [Folder, Picture, Video, Video, Other, Audio]);
    assert_eq!((all[1].size, all[0].size), (5, -1));
    let now = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap()
        .as_millis() as i64;
    assert!((now - all[1].modified.unwrap()).abs() < 600_000);
    let gone = says(e.list("mine:nowhere".into()).await);
    assert!(gone.contains("no longer there"), "{gone}");
    e.stop().await;
}

#[tokio::test]
async fn streams_ranges_of_odd_names() {
    let env = Env::new();
    env.file(&format!("d/{ODD}"), b"0123456789");
    let e = env.engine().await;
    let all = e.list("mine:d".into()).await.unwrap();
    let url = e.stream(all[0].place.clone()).await.unwrap();
    assert!(url.starts_with("http://127.0.0.1:"));
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let r = http
        .get(&url)
        .header("Range", "bytes=2-4")
        .send()
        .await
        .unwrap();
    assert_eq!(
        (r.status().as_u16(), &*r.text().await.unwrap()),
        (206, "234")
    );
    e.stop().await;
    assert!(http.get(&url).send().await.is_err());
}

#[tokio::test]
async fn plays_a_folder_with_subtitles() {
    let env = Env::new();
    let films = ["F 2.mkv", "F.mkv", "G.mp4"];
    for f in ["F.srt", "F.en.vtt", "F 2.srt", "F.jpg", "song.mp3"] {
        env.file(f, b"x");
    }
    for f in films {
        env.file(f, f.as_bytes());
    }
    let e = env.engine().await;
    let list = e.playlist("mine:F.mkv".into()).await.unwrap();
    let files: Vec<_> = list.tracks.iter().map(|t| t.file.name.as_str()).collect();
    assert_eq!(
        (list.start as usize, files.len()),
        (files.iter().position(|f| *f == "F.mkv").unwrap(), 3)
    );
    let track = &list.tracks[list.start as usize];
    let texts: Vec<_> = track.subtitles.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(texts, ["F.en.vtt", "F.srt"]);
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    for t in &list.tracks {
        let got = http.get(&t.url).send().await.unwrap().text().await.unwrap();
        assert_eq!(got, t.file.name);
    }
    let songs = e.playlist("mine:song.mp3".into()).await.unwrap();
    assert_eq!(songs.tracks.len(), 1);
    assert!(says(e.playlist("mine:gone.mkv".into()).await).contains("no longer there"));
    e.stop().await;
}

#[tokio::test]
async fn goes_on_where_one_stopped() {
    let env = Env::new();
    env.file("a.mkv", b"x");
    let seen = async |e: &Engine| {
        let all = e.list("mine:".into()).await.unwrap();
        (all[0].seen, all[0].length)
    };
    let e = env.engine().await;
    e.remember("mine:a.mkv".into(), 60_000, 600_000);
    e.stop().await;
    let e = env.engine().await;
    assert_eq!(seen(&e).await, (60_000, 600_000));
    // A new name keeps it.
    e.rename("mine:a.mkv".into(), false, "b.mkv".into())
        .await
        .unwrap();
    assert_eq!(seen(&e).await, (60_000, 600_000));
    // Watched to the end, or hardly begun.
    for at in [580_000, 5_000] {
        e.remember("mine:b.mkv".into(), 60_000, 600_000);
        e.remember("mine:b.mkv".into(), at, 600_000);
        assert_eq!(seen(&e).await, (0, 0), "{at}");
    }
    e.stop().await;
}

#[tokio::test]
async fn rename_and_delete_change_only_that_item() {
    let env = Env::new();
    for f in ["d/a.txt", "d/b.txt", "d2/c.txt", "d/sub/1", "d/sub/22"] {
        env.file(f, b"xy");
    }
    let e = env.engine().await;
    let size = e.measure("mine:d/sub".into()).await.unwrap();
    assert_eq!((size.count, size.bytes), (2, 4));
    e.delete("mine:d/sub".into(), true).await.unwrap();
    e.delete("mine:d/a.txt".into(), false).await.unwrap();
    let taken = says(
        e.rename("mine:d/b.txt".into(), false, "b.txt/x".into())
            .await,
    );
    assert!(!taken.is_empty());
    e.rename("mine:d/b.txt".into(), false, ODD.into())
        .await
        .unwrap();
    assert_eq!(names(&e.list("mine:d".into()).await.unwrap()), [ODD]);
    assert_eq!(names(&e.list("mine:d2".into()).await.unwrap()), ["c.txt"]);
    // A remote is not a thing in a folder.
    assert!(!says(e.delete("mine:".into(), true).await).is_empty());
    e.stop().await;
}

#[tokio::test]
async fn a_name_that_ends_in_a_space_is_another_one() {
    let env = Env::new();
    // rclone's way to write it on Windows, which has no such names.
    let spaced = if cfg!(windows) {
        "Trip\u{2420}"
    } else {
        "Trip "
    };
    env.file("Trip/keep.txt", b"keep");
    env.file(&format!("{spaced}/other.txt"), b"other");
    let e = env.engine().await;
    let all = e.list("mine:".into()).await.unwrap();
    assert_eq!(names(&all), ["Trip", "Trip "]);
    let place = all[1].place.clone();
    let inside = e.list(place.clone()).await.unwrap();
    assert_eq!(names(&inside), ["other.txt"]);
    e.delete(place, true).await.unwrap();
    assert_eq!(names(&e.list("mine:".into()).await.unwrap()), ["Trip"]);
    assert!(env.path("cloud/Trip/keep.txt").exists());
    e.stop().await;
}

#[tokio::test]
async fn downloads_into_the_app_folder() {
    let env = Env::new();
    env.file("one/a.txt", b"first");
    env.file("two/a.txt", b"second");
    env.file(&format!("dir/{ODD}"), b"odd");
    let e = env.engine().await;
    let done = async |n: usize| {
        for _ in 0..200 {
            let all = e.downloads();
            if all.len() == n && all.iter().all(|d| d.state == Progress::Done) {
                return;
            }
            assert!(all.iter().all(|d| d.state != Progress::Failed), "{all:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{:?}", e.downloads());
    };
    e.download("mine:one/a.txt".into(), false).unwrap();
    e.download("mine:two/a.txt".into(), false).unwrap();
    e.download("mine:dir".into(), true).unwrap();
    done(3).await;
    let root = env.path("app/downloads/mine");
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
    assert_eq!(
        (read("one/a.txt"), read("two/a.txt")),
        ("first".into(), "second".into())
    );
    assert_eq!(read(&format!("dir/{ODD}")), "odd");
    // Again, after it changed.
    env.file("one/a.txt", b"newer version");
    e.download("mine:one/a.txt".into(), false).unwrap();
    done(4).await;
    assert_eq!(read("one/a.txt"), "newer version");
    // They can be looked at and played like everything else, but not downloaded.
    let here = e.list(e.downloads_place()).await.unwrap();
    assert_eq!(names(&here), ["mine"]);
    assert!(e.download(here[0].place.clone(), true).is_err());
    e.clear_downloads().unwrap();
    assert!(e.downloads().is_empty() && root.join("one/a.txt").exists());
    e.stop().await;
}

#[tokio::test]
async fn takes_remotes_and_asks_before_replacing() {
    let env = Env::new();
    let e = env.engine().await;
    let set = |all: &[(&str, &str)]| {
        let one = |(k, v): &(&str, &str)| (k.to_string(), v.to_string());
        all.iter().map(one).collect()
    };
    let sent = handover::Remotes::from([
        ("mine".into(), set(&[("type", "memory")])),
        (
            "new".into(),
            set(&[("type", "memory"), ("description", "x = y")]),
        ),
        ("pc".into(), set(&[("type", "alias"), ("remote", "D:/x")])),
    ]);
    let mailbox = e.clone().receiver().await.unwrap();
    let port = mailbox.address().unwrap_or("x:47620".into());
    let at = format!("127.0.0.1:{}", port.rsplit_once(':').unwrap().1);
    let code = mailbox.code();
    let both = async { tokio::join!(mailbox.receive(), handover::send(&at, &code, sent)) };
    // Such as when another program has the port on 127.0.0.1.
    let (got, r) = tokio::time::timeout(Duration::from_secs(30), both)
        .await
        .expect("the parcel arrives");
    r.unwrap();
    let got = got.unwrap();
    assert_eq!(got.names(), ["mine", "new"]);
    assert_eq!(
        (got.taken(), got.useless()),
        (vec!["mine".into()], vec!["pc".into()])
    );
    let kinds = async || {
        let all = e.remotes().await.unwrap();
        all.into_iter()
            .map(|r| (r.name, r.service))
            .collect::<Vec<_>>()
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(kinds().await, [pair("mine", "alias")]);
    e.accept(got.clone(), false).await.unwrap();
    assert_eq!(
        kinds().await,
        [pair("mine", "alias"), pair("new", "memory")]
    );
    env.file("x.mkv", b"0123456789");
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let status = async || {
        let url = e.stream("mine:x.mkv".into()).await.unwrap();
        http.get(url).send().await.unwrap().status().as_u16()
    };
    assert_eq!(status().await, 200);
    e.accept(got, true).await.unwrap();
    assert_eq!(status().await, 404, "it plays from the old remote");
    assert_eq!(
        kinds().await,
        [pair("mine", "memory"), pair("new", "memory")]
    );
    e.forget_remote("mine".into()).await.unwrap();
    assert_eq!(kinds().await, [pair("new", "memory")]);
    e.stop().await;
}

#[tokio::test]
async fn opens_an_encrypted_config() {
    let env = Env::new();
    let file = env.path("other.conf");
    std::fs::write(&file, "[box]\ntype = memory\n").unwrap();
    let rclone = std::env::var("RCLONE_BIN").unwrap_or("rclone".into());
    let mut child = std::process::Command::new(rclone)
        .args(["config", "encryption", "set", "--config"])
        .arg(&file)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), b"pw\npw\n").unwrap();
    assert!(child.wait().unwrap().success());
    let e = env.engine().await;
    let path = file.to_string_lossy().into_owned();
    let open = |p: Option<&str>| e.open_config(path.clone(), p.map(str::to_owned));
    assert_eq!(open(None).await.err(), Some(Fault::Locked { wrong: false }));
    assert_eq!(
        open(Some("no")).await.err(),
        Some(Fault::Locked { wrong: true })
    );
    let got = open(Some("pw")).await.unwrap();
    assert_eq!(got.names(), ["box"]);
    // Any other file.
    std::fs::write(&file, "hello").unwrap();
    assert!(says(open(None).await).contains("not a file of rclone"));
    std::fs::write(&file, "# nothing yet\n").unwrap();
    assert!(says(open(None).await).contains("no remotes"));
    e.stop().await;
}

#[tokio::test]
async fn stop_ends_rclone() {
    let env = Env::new();
    let e = env.engine().await;
    let mailbox = e.clone().receiver().await.unwrap();
    // Leaving the screen ends the waiting.
    let wait = tokio::time::timeout(Duration::from_millis(200), mailbox.receive());
    assert!(wait.await.is_err());
    e.stop().await;
    let r = tokio::time::timeout(Duration::from_secs(5), e.remotes())
        .await
        .unwrap();
    assert!(!says(r).is_empty());
}
