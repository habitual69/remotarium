//! Downloads from servers in this test, with the real rclone. Tests that need aria2 use
//! `ARIA2_BIN`, and end at once without it.
mod common;
use common::Env;
use rt_core::{
    downloads::{
        Download, DownloadId, Downloads, Need, New, Part, Settings, Source, Stage,
        browser::Browser,
        look::{LookError, look},
    },
    jobs::JobManager,
    location::Location,
    proxy::Proxy,
    store::Store,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

const MB: usize = 1 << 20;

/// Different in every place, so that mixed-up parts are noticed.
fn data(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i ^ (i >> 8) ^ (i >> 16)) as u8).collect()
}

#[derive(Clone, Default)]
struct Request {
    path: String,
    /// In lower case, with one `name: value` a line.
    head: String,
    from: Option<usize>,
}

/// What the server does with one request.
enum Reply {
    /// Status, more headers, and a body.
    Say(u16, String, Vec<u8>),
    /// The file, but the connection breaks after so many bytes.
    File(Arc<Vec<u8>>, &'static str, usize),
    /// The file, in small pieces with a pause after each.
    Slow(Arc<Vec<u8>>, Duration),
}

struct Server {
    port: u16,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    async fn start(answer: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(vec![]));
        let (answer, all) = (Arc::new(answer), seen.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (answer, all) = (answer.clone(), all.clone());
                tokio::spawn(async move {
                    let _ = serve(stream, &*answer, &all).await;
                });
            }
        });
        Self { port, seen }
    }
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
    fn seen(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

async fn serve(
    stream: TcpStream,
    answer: &(impl Fn(&Request) -> Reply + Sync),
    all: &Mutex<Vec<Request>>,
) -> std::io::Result<()> {
    let mut stream = BufReader::new(stream);
    let mut r = Request::default();
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if r.path.is_empty() {
            r.path = line.split(' ').nth(1).unwrap_or_default().into();
            continue;
        }
        let (name, value) = line.split_once(':').unwrap_or_default();
        let name = name.to_lowercase();
        if name == "range" {
            let n = value.trim().trim_start_matches("bytes=");
            r.from = n.split('-').next().and_then(|n| n.parse().ok());
        }
        r.head += &format!("{name}: {}\n", value.trim());
    }
    all.lock().unwrap().push(r.clone());
    let reply = answer(&r);
    let part = |f: &[u8], tag: &str| {
        let (from, all) = (r.from.unwrap_or(0), f.len());
        let status = if r.from.is_some() {
            "206 Partial Content"
        } else {
            "200 OK"
        };
        let to = r
            .head
            .lines()
            .find_map(|l| l.strip_prefix("range: bytes=")?.split_once('-'));
        let to = to
            .and_then(|(_, t)| t.parse::<usize>().ok())
            .unwrap_or(all - 1);
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{to}/{all}\r\n\
             Accept-Ranges: bytes\r\nETag: {tag}\r\nConnection: close\r\n\r\n",
            to + 1 - from
        );
        (head, from..to + 1)
    };
    match reply {
        Reply::Say(status, more, body) => {
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n{more}Connection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).await?;
            stream.write_all(&body).await?;
        }
        Reply::File(f, tag, most) => {
            let (head, range) = part(&f, tag);
            stream.write_all(head.as_bytes()).await?;
            let end = range.end.min(range.start.saturating_add(most));
            // Never much at once. Some previews of Windows 11 (seen with 10.0.26300) lose or
            // hold back what waits in a local connection, with any program.
            for piece in f[range.start..end].chunks(64 << 10) {
                stream.write_all(piece).await?;
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            if end < range.end {
                // Gone without a goodbye, once the other side has read what it got.
                tokio::time::sleep(Duration::from_millis(200)).await;
                return stream.get_ref().set_zero_linger();
            }
        }
        Reply::Slow(f, pause) => {
            let (head, range) = part(&f, "\"slow\"");
            stream.write_all(head.as_bytes()).await?;
            for piece in f[range].chunks(64 << 10) {
                stream.write_all(piece).await?;
                tokio::time::sleep(pause).await;
            }
        }
    }
    stream.flush().await?;
    stream.shutdown().await?;
    // Windows drops what was not read yet when this side closes first.
    let _ = tokio::time::timeout(Duration::from_secs(30), stream.read(&mut [0; 64])).await;
    Ok(())
}

fn say(status: u16, more: &str) -> Reply {
    Reply::Say(status, more.into(), vec![])
}
fn whole(f: &Arc<Vec<u8>>) -> Reply {
    Reply::File(f.clone(), "\"one\"", usize::MAX)
}

struct World {
    env: Env,
    daemon: rt_core::daemon::Daemon,
    store: Arc<Store>,
    jobs: JobManager,
    all: Downloads,
}

fn aria2() -> Option<PathBuf> {
    let path = std::env::var_os("ARIA2_BIN").map(PathBuf::from);
    if path.is_none() {
        eprintln!("skipped, because ARIA2_BIN is not set");
    }
    path
}

impl World {
    async fn new() -> Self {
        let env = Env::new();
        let store = Arc::new(Store::in_memory().unwrap());
        Self::with(env, store).await
    }
    async fn with(env: Env, store: Arc<Store>) -> Self {
        let daemon = env.daemon().await;
        std::fs::create_dir_all(env.dir.path().join("remote")).unwrap();
        let client = daemon.client();
        let (d, r, s) = (daemon.state(), env.rclone.clone(), store.clone());
        let jobs = JobManager::new(client.clone(), r.clone(), d.clone(), s.clone()).unwrap();
        let data = env.dir.path().join("dätä");
        let all = Downloads::new(client, r, d, s, jobs.clone(), &data).unwrap();
        // Whatever is installed on this computer must not make a difference.
        let aria2 = std::env::var_os("ARIA2_BIN").map_or("none".into(), PathBuf::from);
        let settings = Settings {
            aria2: Some(aria2),
            ..all.settings()
        };
        all.set_settings(settings).unwrap();
        Self {
            env,
            daemon,
            store,
            jobs,
            all,
        }
    }
    /// As if the app was closed and opened again. `gently` is how people close it.
    async fn restart(self, gently: bool) -> Self {
        if gently {
            self.all.close().await;
        }
        self.daemon.shutdown().await;
        let (env, store) = (self.env, self.store);
        drop((self.all, self.jobs));
        tokio::time::sleep(Duration::from_millis(300)).await;
        Self::with(env, store).await
    }
    fn to(&self) -> Location {
        Location::local(&self.env.dir.path().join("remote"))
    }
    fn new_link(&self, url: &str, direct: bool) -> New {
        let mut browser = Browser::default();
        New {
            source: Source::read(url, &mut browser).unwrap(),
            to: self.to(),
            browser,
            direct,
            choose: true,
            name: None,
            size: None,
            files: vec![],
        }
    }
    fn add(&self, url: &str, direct: bool) -> DownloadId {
        self.all.add(self.new_link(url, direct)).unwrap()
    }
    async fn until(&self, id: DownloadId, ok: impl Fn(&Download) -> bool) -> Download {
        let start = Instant::now();
        loop {
            let d = self.all.get(id).expect("still in the list");
            if ok(&d) {
                return d;
            }
            if start.elapsed() > Duration::from_secs(100) {
                panic!("stuck: {d:?}, transfer: {:?}", self.all.job(&d));
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
    async fn ends(&self, id: DownloadId) -> Download {
        self.until(id, |d| {
            d.stage.is_finished() || matches!(d.stage, Stage::Needs(_))
        })
        .await
    }
    fn arrived(&self) -> Vec<String> {
        names(&self.env.dir.path().join("remote"))
    }
    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.env.dir.path().join("remote").join(name)).unwrap()
    }
    async fn left_nothing(&self) {
        let folder = self.env.dir.path().join("dätä/unfinished");
        for _ in 0..100 {
            if names(&folder).is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("left {:?}", names(&folder));
    }
}

fn names(folder: &Path) -> Vec<String> {
    let all = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<_> = all
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

fn secret_browser() -> Browser {
    Browser {
        agent: "Known/1".into(),
        referer: "http://127.0.0.1/page".into(),
        cookies: "sid=topsecret".into(),
        user: "me".into(),
        password: "topsecret".into(),
        headers: vec![("X-Key".into(), "topsecret".into())],
    }
}

#[tokio::test]
async fn looks_behind_links() {
    let f = Arc::new(data(5000));
    let s = Server::start(move |r| match r.path.as_str() {
        "/page" => say(200, "Content-Type: text/html; charset=utf-8\r\n"),
        "/doc.html" => say(200, "Content-Type: text/html\r\n"),
        "/secret" => say(403, ""),
        "/round" => say(302, "Location: /round\r\n"),
        "/out" => say(302, "Location: file:///c:/windows/win.ini\r\n"),
        "/named" => say(
            200,
            "Content-Type: text/html\r\nContent-Disposition: attachment; filename=\"..\\\\b.zip\"\r\n",
        ),
        "/cookie" if r.head.contains("cookie: a=2") => whole(&f),
        "/cookie" => say(302, "Set-Cookie: a=2; Path=/\r\nLocation: /cookie\r\n"),
        "/empty" if r.from.is_some() => say(416, ""),
        "/empty" => say(200, ""),
        "/gone" => say(404, ""),
        _ => whole(&f),
    })
    .await;
    let see = async |path: &str| look(&s.url(path), &Browser::default(), &Proxy::default()).await;
    let found = see("/a%20b.bin?x=1").await.unwrap();
    assert_eq!((found.name.as_str(), found.size), ("a b.bin", Some(5000)));
    assert!(found.resumable && found.tag == "\"one\"");
    assert_eq!(see("/cookie").await.unwrap().size, Some(5000));
    assert_eq!(see("/doc.html").await.unwrap().name, "doc.html");
    assert_eq!(see("/named").await.unwrap().name, "b.zip");
    assert_eq!(see("/empty").await.unwrap().size, Some(0));
    assert_eq!(see("/page").await, Err(LookError::Page));
    assert_eq!(see("/secret").await, Err(LookError::Refused(403)));
    assert_eq!(see("/gone").await, Err(LookError::Missing(404)));
    assert_eq!(see("/round").await, Err(LookError::Endless));
    assert!(matches!(see("/out").await, Err(LookError::Address(_))));
    let closed = "http://127.0.0.1:1/x";
    let r = look(closed, &Browser::default(), &Proxy::default()).await;
    assert!(matches!(r, Err(LookError::Network(_))), "{r:?}");
}

#[tokio::test]
async fn asks_again_when_a_server_hangs_up() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/a.bin", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let n = calls.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.read(&mut [0; 4096]).await;
            if n.fetch_add(1, SeqCst) % 4 != 2 {
                let _ = stream.set_zero_linger();
                continue;
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\n")
                .await;
            let _ = stream.read(&mut [0; 1]).await;
        }
    });
    let (browser, proxy) = (Browser::default(), Proxy::default());
    assert_eq!(look(&url, &browser, &proxy).await.unwrap().size, Some(7));
    assert_eq!(calls.load(SeqCst), 3);
}

/// Gives the file only to someone who says everything, at a second address.
async fn guarded(f: Arc<Vec<u8>>) -> (Server, Server) {
    let other = Server::start(move |r| {
        let known = r.head.contains("user-agent: Known/1");
        if known { whole(&f) } else { say(403, "") }
    })
    .await;
    let to = other.url("/real.bin");
    let first = Server::start(move |r| {
        let all = [
            "user-agent: Known/1",
            "referer: http://127.0.0.1/page",
            "cookie: sid=topsecret",
            "authorization: Basic bWU6dG9wc2VjcmV0",
            "x-key: topsecret",
        ];
        if all.iter().all(|h| r.head.contains(h)) {
            say(302, &format!("Location: {to}\r\n"))
        } else {
            say(401, "")
        }
    })
    .await;
    (first, other)
}

async fn a_known_browser_gets_the_file(direct: bool) {
    let f = Arc::new(data(3 * MB));
    let (first, other) = guarded(f.clone()).await;
    let w = World::new().await;
    let id = w.add(&first.url("/get"), direct);
    let d = w.ends(id).await;
    assert_eq!(d.stage, Stage::Needs(Need::SignIn), "{d:?}");
    w.all.sign_in(id, None, secret_browser());
    let d = w.ends(id).await;
    assert_eq!(
        (d.stage, d.name.as_str()),
        (Stage::Done, "real.bin"),
        "{d:?}"
    );
    assert!(w.read("real.bin") == *f);
    for r in other.seen() {
        assert!(!r.head.contains("topsecret") && !r.head.contains("authorization"));
    }
    let saved = serde_json::to_string(&w.store.downloads().unwrap()).unwrap();
    assert!(!saved.contains("topsecret"), "{saved}");
    w.left_nothing().await;
}

#[tokio::test]
async fn a_known_browser_gets_the_file_directly() {
    a_known_browser_gets_the_file(true).await;
}
#[tokio::test]
async fn a_known_browser_gets_the_file_with_aria2() {
    if aria2().is_some() {
        a_known_browser_gets_the_file(false).await;
    }
}

#[tokio::test]
async fn direct_goes_on_after_a_break() {
    let f = Arc::new(data(5 * MB));
    let file = f.clone();
    let s = Server::start(move |_| Reply::File(file.clone(), "\"one\"", 2 * MB)).await;
    let w = World::new().await;
    let id = w.add(&s.url("/a.bin"), true);
    let d = w.ends(id).await;
    assert_eq!((d.stage, d.done), (Stage::Done, 5 * MB as i64), "{d:?}");
    assert!(w.read("a.bin") == *f);
    assert!(
        s.seen()
            .iter()
            .any(|r| r.head.contains("if-range: \"one\""))
    );
    // Nothing else is replaced.
    let id = w.add(&s.url("/a.bin"), true);
    assert_eq!(w.ends(id).await.name, "a (2).bin");
    assert_eq!(w.arrived(), ["a (2).bin", "a.bin"]);
    let day = w.store.days(jiff::civil::Date::MIN).unwrap();
    assert_eq!((day[0].files, day[0].received), (2, 10 * MB as i64));
}

#[tokio::test]
async fn direct_never_leaves_half_a_file() {
    let f = Arc::new(data(5 * MB));
    let n = Arc::new(AtomicUsize::new(0));
    let s = Server::start(move |r| match r.path.as_str() {
        // Another file when asked again.
        "/changes.bin" => {
            let tag = ["\"one\"", "\"two\""][n.fetch_add(1, SeqCst).min(1)];
            if r.head.contains("if-range") {
                return Reply::Say(200, String::new(), vec![1; 10]);
            }
            Reply::File(f.clone(), tag, 2 * MB)
        }
        // No tag, so nobody knows whether the rest belongs to the same file.
        _ => {
            let mut body = f[..2 * MB].to_vec();
            body.truncate(2 * MB);
            Reply::Say(200, format!("Content-Length: {}\r\n", 5 * MB), body)
        }
    })
    .await;
    let w = World::new().await;
    for path in ["/changes.bin", "/plain.bin"] {
        let id = w.add(&s.url(path), true);
        let d = w.ends(id).await;
        assert_eq!(d.stage, Stage::Failed, "{path}: {d:?}");
        assert_eq!(w.arrived(), [""; 0], "{path}");
    }
}

#[tokio::test]
async fn direct_is_stopped_without_a_trace() {
    let f = Arc::new(data(40 * MB));
    let s = Server::start(move |_| Reply::Slow(f.clone(), Duration::from_millis(5))).await;
    let w = World::new().await;
    let id = w.add(&s.url("/a.bin"), true);
    w.until(id, |d| d.done > MB as i64).await;
    assert_eq!(w.all.active(), 1);
    assert!(w.all.speeds()[1] > 0.0);
    w.all.cancel(id);
    for _ in 0..100 {
        if w.arrived().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(w.arrived(), [""; 0]);
    assert_eq!(w.all.get(id).unwrap().stage, Stage::Cancelled);
    // The same when the app closes, and it starts over the next time.
    let id = w.add(&s.url("/b.bin"), true);
    w.until(id, |d| d.done > MB as i64).await;
    let start = Instant::now();
    let remote = w.env.dir.path().join("remote");
    w.all.close().await;
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(names(&remote), [""; 0]);
    assert_eq!(w.store.downloads().unwrap()[1].stage, Stage::Waiting);
}

#[tokio::test]
async fn pages_and_missing_files_are_not_saved() {
    let s = Server::start(|r| match r.path.as_str() {
        "/movie.mkv" => say(200, "Content-Type: text/html\r\n"),
        _ => say(404, ""),
    })
    .await;
    let w = World::new().await;
    let id = w.add(&s.url("/movie.mkv"), true);
    assert_eq!(w.ends(id).await.stage, Stage::Needs(Need::Page));
    let id = w.add(&s.url("/x"), true);
    assert_eq!(w.ends(id).await.stage, Stage::Failed);
    assert_eq!(w.arrived(), [""; 0]);
    // What failed stays until someone has seen to it.
    w.all.clear_finished();
    assert_eq!(w.all.list().len(), 2);
    w.all.remove(id);
    assert_eq!(w.all.list().len(), 1);
}

#[tokio::test]
async fn refuses_what_makes_no_sense() {
    let w = World::new().await;
    let mut new = w.new_link("ftp://e.com/x", true);
    assert!(w.all.add(new.clone()).is_err());
    new.direct = false;
    new.to = Location::local(&w.env.dir.path().join("dätä/unfinished/x"));
    assert!(w.all.add(new).is_err());
    let mut new = w.new_link("https://e.com/x", true);
    new.browser.cookies = "a=1\r\nHost: other".into();
    assert!(w.all.add(new).is_err());
    assert!(w.all.list().is_empty());
}

#[tokio::test]
async fn secrets_are_asked_for_again_after_a_restart() {
    let w = World::new().await;
    // Waits, because there is no aria2 here.
    let settings = Settings {
        aria2: Some("none".into()),
        ..w.all.settings()
    };
    w.all.set_settings(settings).unwrap();
    let mut new = w.new_link("https://e.invalid/x", false);
    new.browser = secret_browser();
    w.all.pause(w.all.add(new).unwrap());
    let plain = w.add("https://e.invalid/y", false);
    w.all.pause(plain);
    let w = w.restart(true).await;
    let all = w.all.list();
    assert_eq!(all[1].stage, Stage::Needs(Need::SignIn));
    assert_eq!(all[1].browser.agent, "Known/1");
    assert_eq!(all[0].stage, Stage::Paused);
}

impl World {
    /// A download as an earlier run of the app left it. `set` replaces what was saved.
    async fn found_again(self, url: &str, direct: bool, set: Value) -> (Self, DownloadId) {
        let settings = Settings {
            aria2: Some("none".into()),
            ..self.all.settings()
        };
        self.all.set_settings(settings).unwrap();
        self.all.set_paused(true);
        let id = self.add(url, direct);
        let mut saved = serde_json::to_value(self.all.get(id).unwrap()).unwrap();
        for (key, value) in set.as_object().unwrap() {
            saved[key] = value.clone();
        }
        let d: Download = serde_json::from_value(saved).unwrap();
        self.store.save_download(&d).unwrap();
        (self.restart(false).await, id)
    }
    /// The folder of a download on this computer.
    fn folder(&self, id: DownloadId) -> PathBuf {
        let name = format!("dätä/unfinished/remotarium-download-{id}");
        self.env.dir.path().join(name)
    }
}

#[tokio::test]
async fn two_files_with_one_name_both_arrive() {
    let (a, b) = (Arc::new(data(6 * MB)), Arc::new(vec![7; 6 * MB]));
    let files = (a.clone(), b.clone());
    let s = Server::start(move |r| {
        let f = if r.path.starts_with("/v1") {
            &files.0
        } else {
            &files.1
        };
        Reply::Slow(f.clone(), Duration::from_millis(8))
    })
    .await;
    let w = World::new().await;
    let ids = [
        w.add(&s.url("/v1/app.bin"), true),
        w.add(&s.url("/v2/App.bin"), true),
    ];
    for id in ids {
        w.until(id, |d| d.done > MB as i64).await;
    }
    // Nothing looks complete before it is.
    let now = w.arrived();
    assert!(!now.iter().any(|n| n.ends_with(".bin")), "{now:?}");
    let mut found = vec![];
    for id in ids {
        let d = w.ends(id).await;
        assert_eq!(d.stage, Stage::Done, "{d:?}");
        found.push(w.read(&d.name));
    }
    assert_eq!(w.arrived().len(), 2);
    assert!(found == [(*a).clone(), (*b).clone()]);
}

#[tokio::test]
async fn what_an_ended_app_left_on_the_remote_goes() {
    let f = Arc::new(data(MB));
    let s = Server::start(move |_| whole(&f)).await;
    let part = "remotarium-0123456789abcdef.part";
    // Of unknown size, so nothing tells how much of it could be there.
    for stage in ["Waiting", "Failed"] {
        let w = World::new().await;
        w.env.file(&format!("remote/{part}"), &data(3 * MB));
        w.env.file("remote/other.part", b"mine");
        let set = json!({ "target": part, "stage": stage });
        let (w, id) = w.found_again(&s.url("/a.bin"), true, set).await;
        if stage == "Failed" {
            w.all.remove(id);
            for _ in 0..200 {
                if w.all.get(id).is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(w.all.get(id).is_none());
            assert_eq!(w.arrived(), ["other.part"]);
        } else {
            assert_eq!(w.ends(id).await.stage, Stage::Done);
            assert_eq!(w.arrived(), ["a.bin", "other.part"]);
        }
    }
}

#[tokio::test]
async fn a_folder_goes_on_into_the_same_folder() {
    let fill = |at: PathBuf, names: &[&str]| {
        std::fs::create_dir_all(&at).unwrap();
        for name in names {
            std::fs::write(at.join(name), name).unwrap();
        }
    };
    let w = World::new().await;
    let remote = |w: &World, name: &str| w.env.dir.path().join("remote").join(name);
    fill(remote(&w, "Set"), &["mine"]);
    let mut set = json!({ "stage": "Paused", "fetched": true, "name": "Set" });
    let (w, id) = w
        .found_again("https://e.invalid/x", false, set.clone())
        .await;
    fill(w.folder(id).join("Set"), &["a", "b"]);
    w.all.resume(id);
    let d = w.ends(id).await;
    assert_eq!((d.stage, d.name.as_str()), (Stage::Done, "Set (2)"));
    let saved = serde_json::to_value(&w.store.downloads().unwrap()[0]).unwrap();
    assert_eq!(saved["target"], "Set (2)");

    // The same, but the app ended when half of it was there.
    set["target"] = "Set (2)".into();
    let (w, id) = w.found_again("https://e.invalid/x", false, set).await;
    fill(w.folder(id).join("Set (2)"), &["c"]);
    w.all.resume(id);
    assert_eq!(w.ends(id).await.stage, Stage::Done);
    assert_eq!(w.arrived(), ["Set", "Set (2)"]);
    assert_eq!(names(&remote(&w, "Set")), ["mine"]);
    assert_eq!(names(&remote(&w, "Set (2)")), ["a", "b", "c"]);
}

#[tokio::test]
async fn an_upload_does_not_hold_up_older_ones() {
    let w = World::new().await;
    let set = json!({ "stage": "Paused", "fetched": true });
    let (w, a) = w
        .found_again("https://e.invalid/a", false, set.clone())
        .await;
    let (w, b) = w.found_again("https://e.invalid/b", false, set).await;
    w.jobs.set_paused(true);
    for id in [b, a] {
        std::fs::create_dir_all(w.folder(id)).unwrap();
        std::fs::write(w.folder(id).join(format!("{id}.bin")), b"x").unwrap();
        w.all.resume(id);
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
    for id in [a, b] {
        assert!(w.all.job(&w.all.get(id).unwrap()).is_some(), "{id}");
    }
}

/// The server leads to another site only after aria2 has begun, as when a login ends.
#[tokio::test]
async fn aria2_never_takes_secrets_to_another_site() {
    if aria2().is_none() {
        return;
    }
    let f = Arc::new(data(12 * MB));
    let file = f.clone();
    let other = Server::start(move |_| whole(&file)).await;
    let (to, file) = (other.url("/real.bin"), f.clone());
    let counts = [AtomicUsize::new(0), AtomicUsize::new(0)];
    let first = Server::start(move |r| {
        if !r.head.contains("cookie: sid=topsecret") {
            return say(401, "");
        }
        let ends = r.path == "/ends.bin";
        match counts[usize::from(ends)].fetch_add(1, SeqCst) {
            i if ends && i > 0 => say(200, "Content-Type: text/html\r\n"),
            i if i % 3 == 2 => say(302, &format!("Location: {to}\r\n")),
            _ => whole(&file),
        }
    })
    .await;
    let w = World::new().await;
    let mut new = w.new_link(&first.url("/ends.bin"), false);
    new.browser = secret_browser();
    let id = w.all.add(new.clone()).unwrap();
    let d = w.ends(id).await;
    assert_eq!(d.stage, Stage::Needs(Need::SignIn), "{d:?}");
    new.source = Source::Link(first.url("/a.bin"));
    let id = w.all.add(new).unwrap();
    let d = w.ends(id).await;
    assert_eq!(d.stage, Stage::Done, "{d:?}");
    assert!(w.read("a.bin") == *f);
    assert!(!other.seen().is_empty(), "nobody was sent there");
    for r in other.seen() {
        assert!(!r.head.contains("topsecret"), "{}", r.head);
        assert!(!r.head.contains("authorization"), "{}", r.head);
    }
    let parts = first
        .seen()
        .iter()
        .filter(|r| r.from.is_some_and(|n| n > 0))
        .count();
    assert!(parts >= 2, "{parts}");
}

// From here on with the real aria2.

#[tokio::test]
async fn aria2_downloads_and_uploads() {
    if aria2().is_none() {
        return;
    }
    let f = Arc::new(data(12 * MB));
    let file = f.clone();
    let s = Server::start(move |_| whole(&file)).await;
    let w = World::new().await;
    w.env.file("remote/a.bin", b"mine");
    let id = w.add(&s.url("/a.bin"), false);
    let d = w.ends(id).await;
    assert_eq!(
        (d.stage, d.name.as_str()),
        (Stage::Done, "a (2).bin"),
        "{d:?}"
    );
    assert!(w.read("a (2).bin") == *f);
    assert_eq!(w.read("a.bin"), b"mine");
    // In several connections.
    let parts = s
        .seen()
        .iter()
        .filter(|r| r.from.is_some_and(|n| n > 0))
        .count();
    assert!(parts >= 3, "{parts}");
    w.left_nothing().await;
    // Nothing of aria2 stays behind when it has nothing to do.
    let left = names(&w.env.dir.path().join("dätä/aria2"));
    assert!(!left.iter().any(|n| n.ends_with(".conf")), "{left:?}");
}

#[tokio::test]
async fn aria2_goes_on_after_a_pause_and_a_restart() {
    if aria2().is_none() {
        return;
    }
    let f = Arc::new(data(30 * MB));
    let file = f.clone();
    // Slow enough to be seen at work, also with eight connections at once.
    let s = Server::start(move |_| Reply::Slow(file.clone(), Duration::from_millis(60))).await;
    let w = World::new().await;
    let id = w.add(&s.url("/a.bin"), false);
    w.until(id, |d| d.done > 4 * MB as i64).await;
    w.all.pause(id);
    let d = w
        .until(id, |d| d.speed == 0.0 && d.stage == Stage::Paused)
        .await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let quiet = s.seen().len();
    let had = d.done;
    w.all.resume(id);
    let d = w
        .until(id, |d| d.stage == Stage::Downloading && d.speed > 0.0)
        .await;
    assert!(d.done >= had, "{} after {had}", d.done);
    assert!(s.seen().len() > quiet);
    w.until(id, |d| d.done > 10 * MB as i64).await;
    let w = w.restart(true).await;
    let d = w
        .until(id, |d| d.stage == Stage::Downloading && d.speed > 0.0)
        .await;
    assert!(d.done > 9 * MB as i64, "{}", d.done);
    let d = w.ends(id).await;
    assert_eq!(d.stage, Stage::Done, "{d:?}");
    assert!(w.read("a.bin") == *f);
}

/// A file that aria2 wrote in many places has holes. Without its notes nobody knows where.
#[tokio::test]
async fn holes_never_reach_the_remote() {
    if aria2().is_none() {
        return;
    }
    let old = Arc::new(vec![7; 20 * MB]);
    let new = Arc::new(data(20 * MB));
    let (files, n) = ([old, new.clone()], Arc::new(AtomicUsize::new(0)));
    let which = n.clone();
    let s = Server::start(move |_| {
        let i = which.load(SeqCst);
        match i {
            0 => Reply::Slow(files[0].clone(), Duration::from_millis(15)),
            _ => Reply::File(files[1].clone(), "\"new\"", usize::MAX),
        }
    })
    .await;
    let w = World::new().await;
    let id = w.add(&s.url("/a.bin"), false);
    w.until(id, |d| d.done > 4 * MB as i64).await;
    w.all.pause(id);
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let folder = w.env.dir.path().join("dätä/unfinished");
    let folder = folder.join(&names(&folder)[0]);
    assert_eq!(names(&folder), ["a.bin", "a.bin.aria2"]);
    // Another file of the same size is there now.
    n.store(1, SeqCst);
    w.all.resume(id);
    assert_eq!(w.ends(id).await.stage, Stage::Done);
    assert!(w.read("a.bin") == *new);
}

#[tokio::test]
async fn a_full_disk_is_noticed_first() {
    if aria2().is_none() {
        return;
    }
    let s = Server::start(|_| {
        say(
            206,
            "Content-Range: bytes 0-0/900000000000000\r\nETag: \"x\"\r\n",
        )
    })
    .await;
    let w = World::new().await;
    let id = w.add(&s.url("/a.bin"), false);
    let d = w.ends(id).await;
    assert_eq!(d.stage, Stage::Needs(Need::Space), "{d:?}");
    assert_eq!(d.size, Some(900_000_000_000_000));
}

/// A tiny tracker, and a torrent with three files.
async fn swarm() -> (Server, Vec<u8>, String, PathBuf, tempfile::TempDir) {
    use sha1::{Digest, Sha1};
    let peers = Arc::new(Mutex::new(std::collections::BTreeMap::new()));
    let tracker = Server::start(move |r| {
        let get = |k: &str| {
            let mut all = r.path.split(['?', '&']);
            all.find_map(|p| p.strip_prefix(k))
                .unwrap_or_default()
                .to_owned()
        };
        let mut all = peers.lock().unwrap();
        all.insert(get("peer_id="), get("port=").parse::<u16>().unwrap_or(0));
        let mut body = b"d8:intervali1e5:peers".to_vec();
        body.extend(format!("{}:", all.len() * 6).bytes());
        for port in all.values() {
            body.extend([127, 0, 0, 1]);
            body.extend(port.to_be_bytes());
        }
        body.push(b'e');
        Reply::Say(200, String::new(), body)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let set = dir.path().join("Set");
    std::fs::create_dir_all(set.join("sub")).unwrap();
    let files = [
        ("a.bin", data(3 * MB)),
        ("b.bin", data(MB)),
        ("c.txt", b"hello".to_vec()),
    ];
    let mut info = b"d5:filesl".to_vec();
    let mut all = vec![];
    for (name, content) in &files {
        std::fs::write(set.join(name), content).unwrap();
        info.extend(format!("d6:lengthi{}e4:pathl5:{name}ee", content.len()).bytes());
        all.extend_from_slice(content);
    }
    info.extend(b"e4:name3:Set12:piece lengthi65536e6:pieces");
    let sums: Vec<u8> = all
        .chunks(65536)
        .flat_map(|p| Sha1::digest(p).to_vec())
        .collect();
    info.extend(format!("{}:", sums.len()).bytes());
    info.extend(sums);
    info.push(b'e');
    let hash: String = Sha1::digest(&info)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let at = tracker.url("/announce");
    let mut torrent = format!("d8:announce{}:{at}4:info", at.len()).into_bytes();
    torrent.extend(info);
    torrent.push(b'e');
    let at = at.replace(':', "%3A").replace('/', "%2F");
    let magnet = format!("magnet:?xt=urn:btih:{hash}&dn=Set&tr={at}");
    let seed = set.parent().unwrap().to_owned();
    (tracker, torrent, magnet, seed, dir)
}

/// Gives the files of [`swarm`] to others, until it is dropped.
fn giver(torrent: &[u8], seed: &Path) -> tokio::process::Child {
    let file = seed.join("set.torrent");
    std::fs::write(&file, torrent).unwrap();
    let mut c = tokio::process::Command::new(aria2().unwrap());
    c.args([
        "--no-conf",
        "--check-integrity=true",
        "--seed-ratio=0.0",
        "--quiet=true",
    ])
    .args(["--enable-dht=false", "--enable-dht6=false"])
    .arg(format!("--dir={}", seed.display()))
    .arg(&file)
    .kill_on_drop(true);
    c.stdout(std::process::Stdio::null()).spawn().unwrap()
}

#[tokio::test]
async fn torrents_and_magnets() {
    if aria2().is_none() {
        return;
    }
    let (_tracker, torrent, magnet, seed, _dir) = swarm().await;
    let _giver = giver(&torrent, &seed);
    let w = World::new().await;

    // A magnet link asks which files to take.
    let id = w.add(&magnet, false);
    let d = w.ends(id).await;
    assert_eq!(
        (d.stage, d.files.len()),
        (Stage::Needs(Need::Files), 3),
        "{d:?}"
    );
    w.all.choose(id, &[false, true, true]);
    let d = w.ends(id).await;
    assert_eq!(
        (d.stage, d.size),
        (Stage::Done, Some(MB as i64 + 5)),
        "{d:?}"
    );
    assert_eq!(
        names(&w.env.dir.path().join("remote/Set")),
        ["b.bin", "c.txt"]
    );
    assert_eq!(w.arrived(), ["Set"]);
    assert!(w.read("Set/b.bin") == data(MB));

    // The whole file, shared afterwards until the person has enough.
    let settings = Settings {
        ratio: Some(5.0),
        at_once: 1,
        ..w.all.settings()
    };
    w.all.set_settings(settings).unwrap();
    let (source, t) = Source::torrent(&torrent).unwrap();
    let mut new = w.new_link(&magnet, false);
    (new.source, new.files, new.name) = (source, Part::all(&t), Some(t.name));
    let id = w.all.add(new).unwrap();
    w.until(id, |d| d.stage == Stage::Sharing).await;
    // Others don't wait for that.
    let s = Server::start(|_| whole(&Arc::new(data(MB)))).await;
    let other = w.add(&s.url("/other.bin"), false);
    assert_eq!(w.ends(other).await.stage, Stage::Done);
    assert_eq!(w.all.get(id).unwrap().stage, Stage::Sharing);
    w.all.stop_sharing(id);
    let d = w.ends(id).await;
    assert_eq!(
        (d.stage, d.name.as_str()),
        (Stage::Done, "Set (2)"),
        "{d:?}"
    );
    assert!(w.read("Set (2)/a.bin") == data(3 * MB));
    w.left_nothing().await;
}

#[tokio::test]
async fn a_crash_of_aria2_is_survived() {
    let Some(real) = aria2() else { return };
    let f = Arc::new(data(20 * MB));
    let file = f.clone();
    let s = Server::start(move |_| Reply::Slow(file.clone(), Duration::from_millis(15))).await;
    let w = World::new().await;
    // Under a name of its own, so that no other aria2 is hit.
    let name = format!(
        "aria2-{}",
        w.store.new_job_id().unwrap() + i64::from(std::process::id())
    );
    let own = w.env.dir.path().join(name).with_extension("exe");
    std::fs::copy(real, &own).unwrap();
    let settings = Settings {
        aria2: Some(own.clone()),
        ..w.all.settings()
    };
    w.all.set_settings(settings).unwrap();
    let kill = || {
        let name = own.file_name().unwrap();
        let tool = if cfg!(windows) { "taskkill" } else { "pkill" };
        let args: &[&str] = if cfg!(windows) {
            &["/F", "/IM"]
        } else {
            &["-9", "-f"]
        };
        let mut c = std::process::Command::new(tool);
        assert!(c.args(args).arg(name).output().unwrap().status.success());
    };
    let (a, b) = (
        w.add(&s.url("/a.bin"), false),
        w.add(&s.url("/b.bin"), false),
    );
    w.until(a, |d| d.done > MB as i64).await;
    w.until(b, |d| d.done > MB as i64).await;
    kill();
    // Now one after the other.
    w.until(b, |d| d.stage == Stage::Waiting).await;
    let more = w.all.get(a).unwrap().done + MB as i64;
    w.until(a, |d| d.stage == Stage::Downloading && d.done > more)
        .await;
    assert_eq!(w.all.get(b).unwrap().stage, Stage::Waiting);
    kill();
    let d = w.ends(a).await;
    assert_eq!(d.stage, Stage::Failed, "{d:?}");
    let d = w.ends(b).await;
    assert_eq!(d.stage, Stage::Done, "{d:?}");
    assert!(w.read("b.bin") == *f);
}
