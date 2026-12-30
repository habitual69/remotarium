//! `remotarium-cli`, as a program of its own.
mod common;
use common::{Real, rclone};
use rt_core::{
    jobs::{JobKind, JobSpec},
    link::{Caller, LinkError},
    location::Location,
    mounts::{MountSpec, Preset, Target},
    safety::Item,
    store::Store,
    tasks::Task,
};
use serde_json::{Value, json};
use std::{
    io::Write,
    net::UdpSocket,
    path::Path,
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
};

fn program(data: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_remotarium-cli"));
    c.arg("--data").arg(data);
    c
}

/// Ends the program even if a test fails.
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server {
    env: Real,
    port: u16,
    _running: Running,
}

impl Server {
    fn start() -> Self {
        let env = Real::new("");
        env.file("left/new.txt", "new");
        env.file("left/f.txt", "changed");
        env.file("right/f.txt", "old");
        env.file("right/gone.txt", "x");
        let data = env.path("server");
        std::fs::create_dir_all(&data).unwrap();
        let store = Store::open(&data.join("remotarium.db")).unwrap();
        let path = rclone();
        let set = |key, value: &str| store.set_setting(key, Some(value)).unwrap();
        set("rclone_path", &path.to_string_lossy());
        set("check_updates", "no");
        let place = |p| Location::local(&env.path(p));
        let add = |name: &str, kind, items, to| {
            let spec = JobSpec::new(kind, place("left"), items, place(to));
            let task = Task {
                id: 0,
                name: name.into(),
                spec,
                last_run: None,
                schedule: None,
            };
            store.save_task(&task).unwrap();
        };
        let one = |name: &str| {
            vec![Item {
                name: name.into(),
                is_dir: false,
                size: 3,
            }]
        };
        add("Mirror", JobKind::Sync, vec![], "right");
        add("Copy new", JobKind::Copy, one("new.txt"), "copies");
        add("Copy f", JobKind::Copy, one("f.txt"), "right");
        let mount = MountSpec {
            id: 0,
            from: place("left"),
            target: Target::Auto,
            preset: Preset::Browse,
            read_only: true,
            at_start: false,
        };
        store.save_mount(&mount).unwrap();
        drop(store);
        // Free a moment ago.
        let port = {
            let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
            socket.local_addr().unwrap().port()
        };
        let running = program(&data)
            .args(["run", "--no-announce", "--port", &port.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let me = Self {
            env,
            port,
            _running: Running(running),
        };
        let begun = Instant::now();
        while me.json(&["status"])["ready"] != json!(true) {
            assert!(begun.elapsed() < Duration::from_secs(30), "it starts");
            std::thread::sleep(Duration::from_millis(100));
        }
        me
    }

    fn run(&self, arguments: &[&str]) -> Output {
        let mut c = program(&self.env.path("server"));
        c.args(arguments).stdin(Stdio::null()).output().unwrap()
    }
    fn json(&self, arguments: &[&str]) -> Value {
        let out = self.run(&[arguments, &["--json"]].concat());
        serde_json::from_slice(&out.stdout).unwrap_or_default()
    }
    fn text(&self, arguments: &[&str]) -> String {
        let out = self.run(arguments);
        assert!(out.status.success(), "{arguments:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
    fn fails(&self, arguments: &[&str]) -> String {
        let out = self.run(arguments);
        assert_eq!(out.status.code(), Some(1), "{arguments:?}: {out:?}");
        String::from_utf8(out.stderr).unwrap()
    }
    fn wait(&self, what: &str, ok: impl Fn() -> bool) {
        let begun = Instant::now();
        while !ok() {
            assert!(begun.elapsed() < Duration::from_secs(30), "waited: {what}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[test]
fn a_server_is_run_and_checked_from_a_terminal() {
    let s = Server::start();
    let status = s.json(&["status"]);
    assert_eq!(status["paired_devices"], 0);
    assert!(
        status["rclone"].as_str().unwrap().starts_with('v'),
        "{status}"
    );
    assert!(
        s.text(&["status"])
            .contains("Nothing is being transferred.")
    );

    let tasks = s.json(&["tasks"]);
    let names: Vec<_> = tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|t| &t["name"])
        .collect();
    assert_eq!(names.len(), 3, "{tasks}");
    assert!(s.text(&["tasks"]).starts_with("NAME"));

    // Nothing is replaced, so nothing is asked.
    assert!(s.text(&["tasks", "run", "copy NEW"]).contains("Started"));
    let copied = s.env.path("copies/new.txt");
    s.wait("the copy", || copied.exists());
    s.wait("the end", || {
        s.json(&["transfers"])["transfers"][0]["state"] == "done"
    });

    // These need a person, and nobody is there.
    let why = s.fails(&["tasks", "run", "Mirror"]);
    assert!(
        why.contains("needs your OK: 1 new, 1 updated, 1 deleted"),
        "{why}"
    );
    let why = s.fails(&["tasks", "run", "Copy f"]);
    assert!(why.contains("1 file in"), "{why}");
    let read = |p: &str| std::fs::read_to_string(s.env.path(p)).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        (read("right/f.txt"), read("right/gone.txt")),
        ("old".into(), "x".into())
    );

    assert!(
        s.fails(&["tasks", "run", "Nothing"])
            .contains("nothing called Nothing")
    );
    let error = s.json(&["tasks", "run", "Nothing"]);
    assert!(error["error"].is_string(), "{error}");

    s.text(&["pause"]);
    assert_eq!(s.json(&["transfers"])["paused"], true);
    s.text(&["resume"]);
    assert_eq!(s.json(&["transfers"])["paused"], false);
    assert!(
        s.fails(&["transfers", "stop", "999"])
            .contains("no transfer")
    );
    let mounts = s.json(&["mounts"]);
    assert_eq!(mounts[0]["state"], "off", "{mounts}");
    s.text(&["log"]);
    assert_eq!(s.json(&["devices"]), json!([]));
}

#[test]
fn devices_come_and_go() {
    let s = Server::start();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let folder = s.env.path("me");
    std::fs::create_dir_all(&folder).unwrap();
    let at = [([127, 0, 0, 1], s.port).into()];
    let version = remotarium_app::remote::wire::VERSION;
    let me = runtime.block_on(async { Caller::new(&folder, version).unwrap() });
    let code = s.json(&["--pair"]);
    let code = code["code"].as_str().unwrap();
    let link = runtime.block_on(me.pair(&at, code)).unwrap();
    let name = link.peer.name.clone();
    assert_eq!(s.json(&["devices"]).as_array().unwrap().len(), 1);
    assert!(s.text(&["devices"]).contains("PAIRED"));

    s.text(&["devices", "remove", &name]);
    runtime.block_on(link.connection.closed());
    let again = runtime.block_on(me.call(&at, &link.peer.key));
    assert_eq!(again.err(), Some(LinkError::Unpaired));

    // A lost device is shut out by the next one.
    let text = s.text(&["--pair", "--forget-others"]);
    assert!(text.contains("Type this code: "), "{text}");
}

#[test]
fn it_says_so_when_nothing_runs() {
    let env = Real::new("");
    for what in ["status", "tasks", "mounts", "log"] {
        let out = program(&env.path("nothing")).arg(what).output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        let said = String::from_utf8(out.stderr).unwrap();
        assert!(said.contains("does not run on this computer"), "{said}");
    }
}

/// What a person at a terminal is asked. Pipes are no terminal, so this talks to the program as
/// the terminal does.
#[test]
fn a_sync_that_deletes_waits_for_a_yes() {
    use remotarium_app::remote::{
        commands::{Reply, Request},
        control::Line,
    };
    let s = Server::start();
    let line = Line::open(&s.env.path("server")).unwrap();
    let run = || {
        let (name, alone) = ("Mirror".into(), false);
        line.ask(&Request::Run { name, alone }).unwrap()
    };
    let yes = |typed: &str| {
        line.ask(&Request::Yes {
            typed: typed.into(),
        })
    };
    let Reply::Ask { lines, name: None } = run() else {
        panic!("it asks");
    };
    let all = lines.join("\n");
    assert!(all.contains("deleted") && all.contains("gone.txt"), "{all}");
    assert!(s.env.path("right/gone.txt").exists());
    // Something else was done meanwhile, so the question is void.
    line.ask(&Request::Status).unwrap();
    assert!(matches!(yes("y").unwrap(), Reply::Error(_)));
    assert!(s.env.path("right/gone.txt").exists());

    assert!(matches!(run(), Reply::Ask { .. }));
    assert!(matches!(yes("y").unwrap(), Reply::Done(_)));
    s.wait("the sync", || !s.env.path("right/gone.txt").exists());
    s.wait("the end", || {
        s.json(&["transfers"])["transfers"][0]["state"] == "done"
    });
    let Reply::Done(text) = run() else {
        panic!("nothing to ask");
    };
    assert!(text.contains("Nothing to do"), "{text}");
    let _ = std::io::stdout().flush();
}
