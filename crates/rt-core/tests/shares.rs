mod common;
use common::{Env, kill};
use rt_core::{
    daemon::{Daemon, DaemonState},
    location::Location,
    secrets::{Secrets, Session},
    shares::*,
    store::Store,
};
use serde_json::json;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    time::Duration,
};

struct Setup {
    env: Env,
    d: Daemon,
    store: Arc<Store>,
    secrets: Arc<Session>,
    shares: Shares,
}

async fn setup() -> Setup {
    let env = Env::new();
    env.file("cloud/a.txt", b"hello");
    let d = env.daemon().await;
    let store = Arc::new(Store::open(&env.dir.path().join("x.db")).unwrap());
    let secrets = Arc::new(Session::default());
    let shares = Shares::new(d.client(), d.state(), store.clone(), secrets.clone()).unwrap();
    Setup {
        env,
        d,
        store,
        secrets,
        shares,
    }
}

impl Setup {
    fn spec(&self, kind: Kind) -> ShareSpec {
        ShareSpec {
            id: 0,
            from: Location::local(&self.env.dir.path().join("cloud")),
            kind,
            reach: Reach::ThisComputer,
            port: None,
            user: "me".into(),
            read_only: false,
            at_start: false,
        }
    }
    fn state(&self, id: ShareId) -> ShareState {
        let all = self.shares.list();
        all.into_iter().find(|s| s.spec.id == id).unwrap().state
    }
    async fn start(&self, id: ShareId) -> u16 {
        self.shares.start(id).await;
        match self.state(id) {
            ShareState::On { port, .. } => port,
            s => panic!("{s:?}"),
        }
    }
}

/// The status of one plain HTTP request.
fn ask(port: u16, method: &str, path: &str, login: &str, body: &str) -> u16 {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let login = match login {
        // "me:secret" and "me:wrong"
        "good" => "Authorization: Basic bWU6c2VjcmV0\r\n",
        "bad" => "Authorization: Basic bWU6d3Jvbmc=\r\n",
        _ => "",
    };
    let len = body.len();
    write!(s, "{method} {path} HTTP/1.1\r\nHost: x\r\n{login}Content-Length: {len}\r\nConnection: close\r\n\r\n{body}").unwrap();
    let mut reply = vec![];
    let _ = s.read_to_end(&mut reply);
    String::from_utf8_lossy(&reply)[9..12].parse().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_share_needs_its_login() {
    let s = setup().await;
    for kind in [Kind::Web, Kind::WebDav] {
        let id = s.shares.save(s.spec(kind), Some("secret"), false).unwrap();
        let port = s.start(id).await;
        assert_eq!(ask(port, "GET", "/a.txt", "good", ""), 200);
        assert_eq!(ask(port, "GET", "/a.txt", "bad", ""), 401);
        assert_eq!(ask(port, "GET", "/a.txt", "", ""), 401);
        s.shares.stop(id).await.unwrap();
        assert_eq!(s.state(id), ShareState::Off);
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        // A lost password must not turn into no password.
        s.secrets.set(&format!("share-{id}"), None).unwrap();
        s.shares.start(id).await;
        assert!(matches!(s.state(id), ShareState::Failed(e) if e.contains("password is gone")));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_kind_starts() {
    let s = setup().await;
    for kind in Kind::ALL.into_iter().filter(|k| *k != Kind::Dlna) {
        let mut spec = s.spec(kind);
        spec.user = "user1".into();
        let id = s.shares.save(spec, Some("a \"b\" c"), false).unwrap();
        let port = s.start(id).await;
        assert!(TcpStream::connect(("127.0.0.1", port)).is_ok(), "{kind:?}");
        if matches!(kind, Kind::S3) {
            assert!(ask(port, "GET", "/", "", "") >= 400);
            for (password, works) in [("a \"\"b\"\" c", true), ("no", false)] {
                let fs = format!(
                    ":s3,provider=Rclone,endpoint=\"http://127.0.0.1:{port}\",\
                     access_key_id=user1,secret_access_key=\"{password}\":"
                );
                let body = json!({ "fs": fs, "remote": "" });
                let got = s.d.client().raw("operations/list", body).await;
                assert_eq!(got.is_ok(), works, "{got:?}");
            }
        }
        s.shares.stop(id).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_refuses_changes() {
    let s = setup().await;
    let mut spec = s.spec(Kind::WebDav);
    let id = s.shares.save(spec.clone(), Some("secret"), false).unwrap();
    let port = s.start(id).await;
    assert_eq!(ask(port, "PUT", "/new.txt", "good", "text"), 201);
    // Arrived, and does not wait in a cache.
    let there = std::fs::read(s.env.dir.path().join("cloud/new.txt")).unwrap();
    assert_eq!(there, b"text");
    spec.read_only = true;
    let id = s.shares.save(spec, Some("secret"), false).unwrap();
    let port = s.start(id).await;
    assert!(ask(port, "PUT", "/other.txt", "good", "text") >= 400);
    assert!(ask(port, "DELETE", "/a.txt", "good", "") >= 400);
    assert!(s.env.exists("cloud/a.txt") && !s.env.exists("cloud/other.txt"));
}

#[tokio::test(flavor = "multi_thread")]
async fn it_returns_after_rclone_dies() {
    let s = setup().await;
    let mut spec = s.spec(Kind::Web);
    spec.at_start = true;
    let id = s.shares.save(spec, Some("secret"), false).unwrap();
    let port = s.start(id).await;
    kill(s.d.pid().unwrap());
    let mut changes = s.shares.changes();
    let back = async {
        while s.state(id).is_on() {
            changes.changed().await.unwrap();
        }
        while !s.state(id).is_on() {
            changes.changed().await.unwrap();
        }
    };
    tokio::time::timeout(Duration::from_secs(30), back)
        .await
        .unwrap();
    assert!(matches!(s.state(id), ShareState::On { port: p, .. } if p == port));
    assert_eq!(ask(port, "GET", "/a.txt", "good", ""), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_taken_port_is_named() {
    let s = setup().await;
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    let mut spec = s.spec(Kind::Web);
    spec.port = Some(port);
    let id = s.shares.save(spec, Some("secret"), false).unwrap();
    s.shares.start(id).await;
    let want = format!("Port {port} is in use by another program.");
    assert_eq!(s.state(id), ShareState::Failed(want));
}

#[tokio::test(flavor = "multi_thread")]
async fn no_password_in_the_database_or_errors() {
    let s = setup().await;
    let mut spec = s.spec(Kind::Web);
    spec.from = Location::remote("nosuch");
    let id = s.shares.save(spec, Some("pass-w0rd-x"), false).unwrap();
    s.shares.start(id).await;
    let state = format!("{:?}", s.shares.list());
    assert!(
        state.contains("Failed") && !state.contains("pass-w0rd-x"),
        "{state}"
    );
    drop(s.store);
    for f in std::fs::read_dir(s.env.dir.path()).unwrap().flatten() {
        if f.path().is_file() {
            let bytes = std::fs::read(f.path()).unwrap();
            let found = bytes.windows(11).any(|w| w == b"pass-w0rd-x");
            assert!(!found, "{:?}", f.path());
        }
    }
    s.shares.remove(id).unwrap();
    assert_eq!(s.secrets.get(&format!("share-{id}")).unwrap(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn open_to_anyone_must_be_confirmed() {
    let s = setup().await;
    let mut spec = s.spec(Kind::WebDav);
    // Half a login is a mistake, not an open share.
    let r = s.shares.save(spec.clone(), Some(""), true);
    assert!(matches!(r, Err(ShareError::Wrong(_))));
    spec.user.clear();
    let r = s.shares.save(spec.clone(), Some("secret"), true);
    assert!(matches!(r, Err(ShareError::Wrong(_))));
    // Fine on this computer.
    s.shares.save(spec.clone(), Some(""), false).unwrap();
    spec.reach = Reach::Network;
    let r = s.shares.save(spec.clone(), Some(""), false);
    assert!(matches!(r, Err(ShareError::OpenToAnyone)));
    s.shares.save(spec, Some(""), true).unwrap();
    // rclone's server for restic would write all the same.
    let mut restic = s.spec(Kind::Restic);
    restic.read_only = true;
    let r = s.shares.save(restic, Some("secret"), true);
    assert!(matches!(r, Err(ShareError::Wrong(_))));
    let r = s.shares.save(s.spec(Kind::Dlna), Some(""), false);
    assert!(matches!(r, Err(ShareError::OpenToAnyone)));
    assert_eq!(s.store.shares().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_keys_it_would_refuse_are_named() {
    let s = setup().await;
    let mut spec = s.spec(Kind::S3);
    for (user, password, ok) in [
        ("me", "secret", false),
        ("film fan", "secret", false),
        ("user1", "sec,ret", false),
        ("user1", "secret", true),
    ] {
        spec.user = user.into();
        let r = s.shares.save(spec.clone(), Some(password), false);
        assert_eq!(r.is_ok(), ok, "{user} {password}");
        if !ok {
            assert!(matches!(r, Err(ShareError::Wrong(_))));
        }
    }
}

/// Such as a network drive that is asleep.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_server_blocks_only_itself() {
    let s = setup().await;
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut stuck = s.spec(Kind::Web);
    stuck.from = Location {
        fs: format!(":http,url=\"http://{}\":", silent.local_addr().unwrap()),
        path: "folder".into(),
    };
    let stuck = s.shares.save(stuck, Some("secret"), false).unwrap();
    let me = s.shares.clone();
    tokio::spawn(async move { me.start(stuck).await });
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(s.state(stuck), ShareState::Starting);
    let others = async {
        let id = s.shares.save(s.spec(Kind::Web), Some("secret"), false);
        let id = id.unwrap();
        s.start(id).await;
        s.shares.stop(id).await.unwrap();
    };
    let r = tokio::time::timeout(Duration::from_secs(20), others).await;
    assert!(r.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_share_is_over_if_rclone_does_not_come_back() {
    let s = setup().await;
    let ready = s.d.state().borrow().clone();
    let (tx, rx) = tokio::sync::watch::channel(ready);
    let shares = Shares::new(s.d.client(), rx, s.store.clone(), s.secrets.clone()).unwrap();
    let id = shares
        .save(s.spec(Kind::Web), Some("secret"), false)
        .unwrap();
    shares.start(id).await;
    tx.send_replace(DaemonState::Failed("no".into()));
    let mut changes = shares.changes();
    let over = async {
        while !matches!(shares.list()[0].state, ShareState::Failed(_)) {
            changes.changed().await.unwrap();
        }
    };
    let r = tokio::time::timeout(Duration::from_secs(5), over).await;
    assert!(r.is_ok(), "{:?}", shares.list());
}
