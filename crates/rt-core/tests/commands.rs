mod common;
use common::Env;
use rt_core::{
    commands::{self, *},
    daemon::Daemon,
    remotes::Remotes,
};
use std::time::Duration;

fn runner(env: &Env, d: &Daemon) -> Commands {
    let backups = env.dir.path().join("backups");
    let remotes = Remotes::new(d.client(), env.rclone.clone(), backups);
    Commands::new(env.rclone.clone(), remotes)
}

async fn call(env: &Env, path: &str, values: &[&str]) -> Call {
    let help = commands::help(&env.rclone, path).await.unwrap();
    let mut call = Call::new(path, &help);
    assert!(call.params.len() >= values.len(), "{:?}", help.params);
    for ((_, to), v) in call.params.iter_mut().zip(values) {
        *to = (*v).to_owned();
    }
    call
}

async fn ended(c: &Commands, id: RunId) -> RunInfo {
    let mut changes = c.changes();
    let done = async {
        loop {
            let info = c.get(id).unwrap();
            if info.state != RunState::Running {
                return info;
            }
            changes.changed().await.unwrap();
        }
    };
    let r = tokio::time::timeout(Duration::from_secs(30), done).await;
    r.expect("the command ends")
}

/// The promise of the app: nothing that rclone can do is forgotten.
#[tokio::test]
async fn every_command_has_a_home() {
    let env = Env::new();
    let all = commands::all(&env.rclone).await.unwrap();
    assert!(all.len() > 85, "{}", all.len());
    let unknown: Vec<_> = all.iter().filter(|c| home(&c.path).is_none()).collect();
    assert!(unknown.is_empty(), "decide where these belong: {unknown:?}");
    // Each form can be made, and says what to fill in.
    let bare = [
        "config dump",
        "config encryption check",
        "config file",
        "config paths",
        "config providers",
        "config touch",
        "obscure",
        "version",
        "help backends",
    ];
    for c in all.iter().filter(|c| home(&c.path) == Some(Home::Form)) {
        let help = commands::help(&env.rclone, &c.path).await.unwrap();
        assert!(help.flag("help").is_some(), "{}: {help:?}", c.path);
        assert_eq!(
            help.params.is_empty(),
            bare.contains(&&c.path[..]),
            "{}: {:?}",
            c.path,
            help.params
        );
        let kinds: Vec<_> = help.params.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, expected(&c.path), "{}: {:?}", c.path, help.params);
        if let Some(name) = needs(&c.path) {
            let own = help.flag(name).is_some();
            assert!(own, "{} lost --{name}", c.path);
        }
    }
}

/// What each parameter of a command is chosen from.
fn expected(path: &str) -> Vec<Kind> {
    use Kind::*;
    match path {
        "about" | "cleanup" | "convmv" | "dedupe" | "lsd" | "rmdirs" | "tree" => vec![Folder],
        "serve nfs" => vec![Folder],
        "cat" | "delete" | "ls" | "lsf" | "lsjson" | "lsl" | "md5sum" | "sha1sum" | "size" => {
            vec![Any]
        }
        "archive list" | "index" => vec![Any],
        "archive create" => vec![Any, NewFile],
        "archive extract" => vec![Any, Folder],
        "copyurl" => vec![Text, NewFile],
        "rcat" | "touch" => vec![NewFile],
        "backend" => vec![Text, Any, Text],
        "hashsum" | "settier" => vec![Text, Any],
        "cryptdecode" => vec![Remote, Text],
        "config disconnect" | "config redacted" | "config show" | "config string"
        | "config userinfo" => vec![Remote],
        "config unset" => vec![Remote, Text],
        "authorize" => vec![Text; 4],
        "listremotes" | "help backend" | "help flags" => vec![Text],
        _ => vec![],
    }
}

#[tokio::test]
async fn running_shows_its_output() {
    let env = Env::new();
    env.file("d/-odd name.txt", b"1");
    let d = env.daemon().await;
    let c = runner(&env, &d);
    let dir = env.dir.path().join("d");
    let id = c
        .start(call(&env, "lsf", &[dir.to_str().unwrap()]).await, None)
        .unwrap();
    let r = ended(&c, id).await;
    assert_eq!(r.state, RunState::Done);
    assert_eq!(r.output().text(), "-odd name.txt");

    let gone = env.dir.path().join("gone");
    let id = c
        .start(call(&env, "lsf", &[gone.to_str().unwrap()]).await, None)
        .unwrap();
    let r = ended(&c, id).await;
    assert!(
        matches!(&r.state, RunState::Failed(e) if e.contains("not found")),
        "{:?}",
        r.state
    );
    c.remove(id);
    assert_eq!(c.list().len(), 1);
}

#[tokio::test]
async fn a_changing_command_needs_a_yes() {
    let env = Env::new();
    let file = env.file("d/a.txt", b"1");
    let d = env.daemon().await;
    let c = runner(&env, &d);
    let dir = env.dir.path().join("d");
    let mut delete = call(&env, "delete", &[dir.to_str().unwrap()]).await;
    let help = commands::help(&env.rclone, "delete").await.unwrap();
    assert!(delete.can_try(&help));
    assert!(matches!(
        c.start(delete.clone(), None),
        Err(Refused::NotAgreed)
    ));
    delete.dry_run = true;
    let id = c.start(delete.clone(), None).unwrap();
    let r = ended(&c, id).await;
    assert!(
        r.output().text().contains("a.txt: Skipped delete"),
        "{}",
        r.output().text()
    );
    assert!(file.exists());
    delete.dry_run = false;
    // A whole remote needs its name, too.
    let mut all = delete.clone();
    all.params[0].1 = "box:".into();
    assert!(matches!(c.start(all, Some("y")), Err(Refused::NotAgreed)));
    let id = c.start(delete, Some("")).unwrap();
    assert_eq!(ended(&c, id).await.state, RunState::Done);
    assert!(!file.exists());
}

/// The app offers a trial run where the help has `--dry-run`. It must be true.
#[tokio::test]
async fn trials_change_nothing() {
    let env = Env::new();
    env.file("d/a.txt", b"same");
    env.file("d/b.txt", b"same");
    std::fs::create_dir(env.dir.path().join("d/empty")).unwrap();
    let d = env.daemon().await;
    let c = runner(&env, &d);
    let look = || {
        let all = std::fs::read_dir(env.dir.path().join("d"))
            .unwrap()
            .flatten();
        let one = |f: std::fs::DirEntry| {
            let m = f.metadata().unwrap();
            (
                f.file_name(),
                m.is_file().then(|| m.modified().unwrap()),
                m.len(),
            )
        };
        let mut all: Vec<_> = all.map(one).collect();
        all.sort();
        all
    };
    let before = look();
    let dir = env.dir.path().join("d");
    let (dir, new) = (dir.to_str().unwrap(), dir.join("new.txt"));
    let new = new.to_str().unwrap();
    let flag = |n: &str, v: &str| (n.to_owned(), v.to_owned());
    for (path, at, flags) in [
        ("delete", dir, vec![]),
        ("rmdirs", dir, vec![]),
        ("touch", new, vec![]),
        ("rcat", new, vec![]),
        ("convmv", dir, vec![flag("name-transform", "suffix=.x")]),
        (
            "dedupe",
            dir,
            vec![flag("dedupe-mode", "newest"), flag("by-hash", "true")],
        ),
    ] {
        let mut one = call(&env, path, &[at]).await;
        let help = commands::help(&env.rclone, path).await.unwrap();
        one.flags = flags;
        assert!(one.can_try(&help), "{path}");
        one.dry_run = true;
        one.input = (path == "rcat").then(|| b"text".to_vec());
        let id = c.start(one, None).unwrap();
        let r = ended(&c, id).await;
        assert_eq!(r.state, RunState::Done, "{path}: {}", r.output().text());
        assert_eq!(look(), before, "{path}");
    }
}

#[tokio::test]
async fn input_is_used_and_forgotten() {
    let env = Env::new();
    let d = env.daemon().await;
    let c = runner(&env, &d);
    let mut obscure = call(&env, "obscure", &[]).await;
    assert!(c.start(obscure.clone(), None).is_err());
    obscure.input = Some(b"hunter2".to_vec());
    assert!(!obscure.text().contains("hunter2"));
    let id = c.start(obscure, None).unwrap();
    let r = ended(&c, id).await;
    let hidden = r.output().text();
    assert_eq!(r.state, RunState::Done);
    assert!(hidden.len() > 20 && !hidden.contains("hunter2"));
    assert!(r.call.input.is_none());
}

#[tokio::test]
async fn stopping_ends_it() {
    let env = Env::new();
    env.file("d/a.txt", b"1");
    let d = env.daemon().await;
    let c = runner(&env, &d);
    let dir = env.dir.path().join("d");
    let mut slow = call(&env, "cat", &[dir.to_str().unwrap()]).await;
    slow.more = "--bwlimit 1B".into();
    env.file("d/big.bin", &[b'x'; 5000]);
    let id = c.start(slow, None).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(c.running(), 1);
    c.remove(id);
    assert_eq!(c.list().len(), 1, "a running command stays");
    let start = std::time::Instant::now();
    c.stop_all().await;
    assert!(start.elapsed() < Duration::from_secs(8));
    assert_eq!(c.get(id).unwrap().state, RunState::Stopped);
}

#[tokio::test]
async fn config_commands_make_a_backup_first() {
    let env = Env::new();
    let config = env.file("rclone.conf", b"[x]\ntype = local\n");
    let d = env.daemon().await;
    let c = runner(&env, &d);
    let id = c.start(call(&env, "config show", &[]).await, None).unwrap();
    assert!(ended(&c, id).await.output().text().contains("[x]"));
    assert!(!env.exists("backups"));
    let id = c
        .start(call(&env, "config touch", &[]).await, Some(""))
        .unwrap();
    assert_eq!(ended(&c, id).await.state, RunState::Done);
    let kept = std::fs::read_dir(env.dir.path().join("backups")).unwrap();
    assert_eq!(kept.count(), 1);
    assert!(config.exists());
}
