mod common;
use common::Env;
use rt_core::{
    command_line::{self, Shell},
    jobs::*,
    location::Location,
    options::Options,
    preview,
    safety::Item,
};

#[tokio::test]
async fn conflicts_are_listed_before_start() {
    let env = Env::new();
    let d = env.daemon().await;
    env.file("src/a.txt", b"longer");
    env.file("src/new.txt", b"x");
    env.file("src/D/in/b.txt", b"longer");
    env.file("src/D/same.txt", b"same");
    env.file("dst/a.txt", b"old");
    env.file("dst/D/in/B.txt", b"old");
    let (a, b) = (
        env.dir.path().join("src/D/same.txt"),
        env.dir.path().join("dst/D/same.txt"),
    );
    std::fs::copy(&a, &b).unwrap();
    let t = std::fs::metadata(&a).unwrap().modified().unwrap();
    std::fs::File::options()
        .write(true)
        .open(&b)
        .unwrap()
        .set_modified(t)
        .unwrap();

    let root = Location::local(env.dir.path());
    let item = |name: &str, is_dir| Item {
        name: name.into(),
        is_dir,
        size: 0,
    };
    let mut spec = JobSpec::new(
        JobKind::Copy,
        root.join("src"),
        vec![
            item("a.txt", false),
            item("new.txt", false),
            item("D", true),
        ],
        root.join("dst"),
    );
    let got = preview::existing(&d.client(), &spec).await.unwrap();
    assert_eq!(got.identical, 1);
    let got = got.conflicts;
    let mut paths: Vec<_> = got.iter().map(|c| c.path.as_str()).collect();
    paths.sort();
    // Windows and macOS treat b.txt and B.txt as the same file.
    let want: &[&str] = if cfg!(target_os = "linux") {
        &["a.txt"]
    } else {
        &["D/in/b.txt", "a.txt"]
    };
    assert_eq!(paths, want);
    assert!(got.iter().all(|c| c.new_size == 6 && c.old_size == 3));

    spec.to = root.join("not there yet");
    assert!(
        preview::existing(&d.client(), &spec)
            .await
            .unwrap()
            .conflicts
            .is_empty()
    );
}

#[tokio::test]
async fn sync_preview_lists_every_delete() {
    let env = Env::new();
    let d = env.daemon().await;
    let c = d.client();
    env.file("src/new é.txt", b"12345");
    for i in 0..150 {
        env.file(&format!("dst/old {i}.txt"), b"x");
    }
    let root = Location::local(env.dir.path());
    let p = preview::dry_run(
        &env.rclone,
        &c,
        &JobSpec::new(JobKind::Sync, root.join("src"), vec![], root.join("dst")),
    )
    .await
    .unwrap();
    assert_eq!(p.deletes.len(), 150);
    assert_eq!((p.copies, p.copy_bytes), (vec!["new é.txt".to_owned()], 5));
    assert!(env.exists("dst/old 0.txt") && !env.exists("dst/new é.txt"));

    let missing = preview::dry_run(
        &env.rclone,
        &c,
        &JobSpec::new(JobKind::Sync, root.join("nope"), vec![], root.join("dst")),
    )
    .await;
    assert!(missing.unwrap_err().to_string().contains("not found"));
}

#[tokio::test]
async fn sync_preview_names_what_it_replaces() {
    let env = Env::new();
    let d = env.daemon().await;
    let old = env.file("src/D/f.txt", b"older");
    env.file("src/new.txt", b"x");
    env.file("dst/D/f.txt", b"newer here");
    let day = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    let f = std::fs::File::options().write(true).open(old).unwrap();
    f.set_modified(day).unwrap();
    drop(f);
    let root = Location::local(env.dir.path());
    let (c, from, to) = (d.client(), root.join("src"), root.join("dst"));
    let p = preview::dry_run(
        &env.rclone,
        &c,
        &JobSpec::new(JobKind::Sync, from, vec![], to),
    )
    .await
    .unwrap();
    assert_eq!((p.copies.len(), p.deletes.len()), (2, 0));
    assert_eq!(p.replaces.len(), 1);
    assert_eq!(p.replaces[0].path, "D/f.txt");
    assert!(p.replaces[0].loses_newer());
}

/// Like OneDrive or Dropbox: a remote that treats `Report.txt` and `report.txt` as one file.
#[cfg(windows)]
#[tokio::test]
async fn conflicts_follow_the_remotes_rules() {
    let env = Env::new();
    env.file("src/report.txt", b"new text");
    let old = env.file("cloud/Report.txt", b"old");
    let same = env.file("src/same.txt", b"abc");
    let late = env.file("cloud/same.txt", b"xyz");
    let root = env.dir.path().to_string_lossy().replace('\\', "/");
    let config = format!("[mine]\ntype = alias\nremote = {root}/cloud\n");
    std::fs::write(env.rclone.config.as_ref().unwrap(), config).unwrap();
    // rclone replaces a file of the same size that is only 0.6 seconds apart.
    let time = std::fs::metadata(&same).unwrap().modified().unwrap();
    let f = std::fs::File::options().write(true).open(late).unwrap();
    f.set_modified(time + std::time::Duration::from_millis(600))
        .unwrap();
    drop(f);
    let d = env.daemon().await;
    let item = |name: &str| Item {
        name: name.into(),
        is_dir: false,
        size: 0,
    };
    let spec = JobSpec::new(
        JobKind::Copy,
        Location::local(&env.dir.path().join("src")),
        vec![item("report.txt"), item("same.txt")],
        Location::remote("mine"),
    );
    let found = preview::existing(&d.client(), &spec).await.unwrap();
    assert_eq!(found.conflicts.len(), 2);
    assert_eq!(std::fs::read(old).unwrap(), b"old");
}

#[tokio::test]
async fn dry_run_lists_and_changes_nothing() {
    let env = Env::new();
    let d = env.daemon().await;
    env.file("src/D/a.txt", b"mine");
    env.file("src/D/a.tmp", b"t");
    env.file("src/b.txt", b"b");
    env.file("src/-dash.txt", b"d");
    env.file("dst/D/a.txt", b"there");
    let root = Location::local(env.dir.path());
    let item = |name: &str, is_dir| Item {
        name: name.into(),
        is_dir,
        size: 1,
    };
    env.file("src/loose.tmp", b"t");
    let loose = ["b.txt", "loose.tmp", "-dash.txt"].map(|n| item(n, false));
    let items = [vec![item("D", true)], loose.into()].concat();
    for kind in [JobKind::Copy, JobKind::Move] {
        let mut s = JobSpec::new(kind, root.join("src"), items.clone(), root.join("dst"));
        s.options = Options::parse("--exclude *.tmp").unwrap();
        let p = preview::dry_run(&env.rclone, &d.client(), &s)
            .await
            .unwrap();
        assert_eq!(p.copies, ["D/a.txt", "b.txt", "-dash.txt"], "{kind:?}");
        assert_eq!((p.replaces.len(), p.deletes.len()), (1, 0));
        assert_eq!(p.replaces[0].path, "D/a.txt");
        assert!(env.exists("src/D/a.txt") && !env.exists("dst/b.txt"));
    }
}

/// Pastes the command into a real shell.
#[tokio::test]
async fn copied_command_survives_the_shell() {
    let env = Env::new();
    let names = ["it's $HOME `x`.txt", "a ’b‘ 100% & (é) ;#.txt", "-dash.txt"];
    for n in names {
        env.file(&format!("src/{n}"), b"x");
    }
    let root = Location::local(env.dir.path());
    let items = names.map(|n| Item {
        name: n.into(),
        is_dir: false,
        size: 1,
    });
    let mut s = JobSpec::new(
        JobKind::Copy,
        root.join("src"),
        items.into(),
        root.join("dst"),
    );
    s.options = Options::parse("--user-agent 'no $such; thing'").unwrap();
    let text = command_line::text(&s, &env.rclone, Shell::HERE);
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("powershell");
        // The older PowerShell reads files without a mark in the system's own encoding.
        std::fs::write(env.dir.path().join("t.ps1"), format!("\u{feff}{text}")).unwrap();
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(env.dir.path().join("t.ps1"));
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", &text]);
        c
    };
    let out = c.output().unwrap();
    for n in names {
        assert!(env.exists(&format!("dst/{n}")), "{n}\n{text}\n{out:?}");
    }
}

#[tokio::test]
async fn an_accent_written_in_two_ways_is_one_file() {
    let env = Env::new();
    let d = env.daemon().await;
    // One letter here, and a letter with a sign there, as a Mac does it.
    env.file("src/\u{e9}.txt", b"newer");
    env.file("dst/e\u{301}.txt", b"old");
    let root = Location::local(env.dir.path());
    let spec = JobSpec::new(JobKind::Sync, root.join("src"), vec![], root.join("dst"));
    let c = d.client();
    let p = preview::dry_run(&env.rclone, &c, &spec).await.unwrap();
    assert_eq!((p.replaces.len(), p.is_risky()), (1, true));
}

#[tokio::test]
async fn a_yes_is_for_the_deleted_file_that_was_shown() {
    let env = Env::new();
    let d = env.daemon().await;
    let c = d.client();
    env.file("src/a.txt", b"x");
    env.file("dst/a.txt", b"x");
    env.file("dst/only here.txt", b"x");
    let root = Location::local(env.dir.path());
    let spec = JobSpec::new(JobKind::Sync, root.join("src"), vec![], root.join("dst"));
    let look = async || preview::dry_run(&env.rclone, &c, &spec).await.unwrap();
    let shown = look().await;
    assert!(shown.covers(&look().await));
    let file = env.dir.path().join("dst/only here.txt");
    // Of the same size, and later of another one.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    let f = std::fs::File::options().write(true).open(&file).unwrap();
    f.set_modified(later).unwrap();
    drop(f);
    assert!(!shown.covers(&look().await));
    std::fs::write(&file, b"another text").unwrap();
    assert!(!shown.covers(&look().await));
}
