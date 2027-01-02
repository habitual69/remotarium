//! Storage behind a network that goes away without a word, and comes back.
mod common;
use common::{Env, until};
use rt_core::{
    daemon::{Daemon, DaemonState},
    files::FileOps,
    jobs::JobManager,
    location::Location,
    mounts::*,
    reconnect::Reconnect,
    secrets::Session,
    shares::Shares,
    store::Store,
    streams::Streams,
};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{sleep, timeout},
};

/// Passes everything on, until the network is lost. What was connected then never hears
/// anything again, not even that it is over.
struct Relay {
    port: u16,
    lost: watch::Sender<u64>,
}

impl Relay {
    async fn new(to: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let lost = watch::Sender::new(0);
        let rx = lost.clone();
        tokio::spawn(async move {
            loop {
                let (mut near, _) = listener.accept().await.unwrap();
                let mut lost = rx.subscribe();
                tokio::spawn(async move {
                    let mut far = TcpStream::connect(("127.0.0.1", to)).await.unwrap();
                    let (mut a, mut b) = (vec![0; 65536], vec![0; 65536]);
                    loop {
                        tokio::select! {
                            _ = lost.changed() => break,
                            n = near.read(&mut a) => match n {
                                Ok(n) if n > 0 => far.write_all(&a[..n]).await.unwrap(),
                                _ => return,
                            },
                            n = far.read(&mut b) => match n {
                                Ok(n) if n > 0 => near.write_all(&b[..n]).await.unwrap(),
                                _ => return,
                            },
                        }
                    }
                    while near.read(&mut a).await.is_ok_and(|n| n > 0) {}
                });
            }
        });
        Self { port, lost }
    }
    fn lose_all(&self) {
        self.lost.send_modify(|n| *n += 1);
    }
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Setup {
    env: Env,
    relay: Relay,
    d: Daemon,
    files: FileOps,
    mounts: Mounts,
    net: Reconnect,
    _server: Server,
}

/// A remote called `far` that is reached through the relay.
async fn setup() -> Setup {
    let env = Env::new();
    env.file("far/a.txt", b"hello");
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let server = Command::new(&env.rclone.binary)
        .args(["serve", "webdav"])
        .arg(env.dir.path().join("far"))
        .args(["--addr", &format!("127.0.0.1:{port}")])
        // So that it sees a new file at once.
        .args(["--dir-cache-time", "0s"])
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let server = Server(server);
    while TcpStream::connect(("127.0.0.1", port)).await.is_err() {
        sleep(Duration::from_millis(50)).await;
    }
    let relay = Relay::new(port).await;
    let config = format!(
        "[far]\ntype = webdav\nvendor = other\nurl = http://127.0.0.1:{}\n",
        relay.port
    );
    std::fs::write(env.dir.path().join("rclone.conf"), config).unwrap();
    let d = env.daemon().await;
    let store = Arc::new(Store::in_memory().unwrap());
    let (client, state) = (d.client(), d.state());
    let folder = env.dir.path().join("mounts");
    let mounts = Mounts::new(
        client.clone(),
        state.clone(),
        store.clone(),
        MountFolder::own(folder),
    )
    .unwrap();
    let secrets = Arc::new(Session::default());
    let shares = Shares::new(client.clone(), state.clone(), store.clone(), secrets).unwrap();
    let jobs = JobManager::new(client.clone(), env.rclone.clone(), state, store).unwrap();
    let streams = Streams::new(client.clone());
    let net = Reconnect::new(
        client.clone(),
        jobs,
        mounts.clone(),
        shares,
        streams,
        Some(d.restarter()),
    );
    Setup {
        env,
        relay,
        d,
        files: FileOps(client),
        mounts,
        net,
        _server: server,
    }
}

const SOON: Duration = Duration::from_secs(5);

impl Setup {
    /// Uses several connections, which rclone then keeps for later.
    async fn use_it(&self) {
        let far = Location::remote("far");
        let (a, b) = tokio::join!(self.files.list(&far), self.files.list(&far));
        let (c, d) = tokio::join!(self.files.list(&far), self.files.list(&far));
        assert!([a, b, c, d].iter().all(|r| r.as_ref().unwrap().len() == 1));
    }
    async fn answers(&self) -> bool {
        let far = Location::remote("far");
        matches!(timeout(SOON, self.files.list(&far)).await, Ok(Ok(_)))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn storage_answers_after_the_network_returns() {
    let s = setup().await;
    s.use_it().await;
    s.relay.lose_all();
    // This is what people see without our help: the network works, and rclone does not.
    assert!(!s.answers().await, "rclone helps itself now");
    let mut returns = s.net.returns();
    s.net.back().await;
    assert!(s.answers().await);
    assert!(returns.has_changed().unwrap());
    assert_eq!(returns.borrow_and_update().count, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_opens_although_nobody_noticed_the_break() {
    let s = setup().await;
    s.use_it().await;
    s.relay.lose_all();
    let began = Instant::now();
    let far = Location::remote("far");
    let all = timeout(Duration::from_secs(40), s.net.list(&far));
    assert_eq!(all.await.expect("an answer").unwrap().len(), 1);
    assert!(began.elapsed() > Duration::from_secs(10), "it was not lost");
    assert!(!*s.net.stuck().borrow());
    // Everything else hears of it.
    let mut returns = s.net.returns();
    let told = returns.wait_for(|r| r.count == 1);
    timeout(SOON, told).await.unwrap().unwrap();
}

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

/// The folder where `far` is mounted.
async fn mount(s: &Setup) -> (MountId, String) {
    let spec = MountSpec {
        id: 0,
        from: Location::remote("far"),
        target: Target::Auto,
        preset: Preset::Browse,
        read_only: false,
        at_start: false,
    };
    let id = s.mounts.save(spec).unwrap();
    s.mounts.mount(id).await;
    let at = s.mounts.list()[0].state.at().expect("mounted").to_owned();
    (id, at)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dead_drive_returns_to_its_place() {
    if no_driver() {
        return;
    }
    let s = setup().await;
    s.use_it().await;
    let (id, at) = mount(&s).await;
    assert!(s.mounts.answers(id, SOON).await);
    s.net.back().await;
    sleep(Duration::from_secs(1)).await;
    assert!(s.mounts.list()[0].state.is_on(), "a good one is left alone");

    s.relay.lose_all();
    assert!(!s.mounts.answers(id, SOON).await);
    let before = s.d.pid();
    s.net.back().await;
    // Other things work at once.
    assert!(s.answers().await);
    let restarted = async {
        while s.d.pid().is_none() || s.d.pid() == before || !s.mounts.list()[0].state.is_on() {
            sleep(Duration::from_millis(100)).await;
        }
    };
    let restarted = timeout(Duration::from_secs(90), restarted).await;
    let (pid, state, stuck) = (
        s.d.pid(),
        &s.mounts.list()[0].state,
        *s.net.stuck().borrow(),
    );
    assert!(
        restarted.is_ok(),
        "{before:?} {pid:?} {state:?} stuck: {stuck}"
    );
    until(&s.d, |s| matches!(s, DaemonState::Ready { .. })).await;
    assert_eq!(s.mounts.list()[0].state.at(), Some(at.as_str()));
    s.env.file("far/b.txt", b"more");
    assert!(s.mounts.answers(id, SOON).await);
    assert!(folder(&at).join("b.txt").exists());
    s.mounts.unmount(id).await.unwrap();
}
