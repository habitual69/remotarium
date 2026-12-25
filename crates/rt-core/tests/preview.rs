mod common;
use common::Env;
use rt_core::{jobs::*, location::Location, preview, safety::Item};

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
    let mut spec = JobSpec {
        kind: JobKind::Copy,
        from: root.join("src"),
        items: vec![
            item("a.txt", false),
            item("new.txt", false),
            item("D", true),
        ],
        to: root.join("dst"),
        existing: Existing::Overwrite,
        per_file_limit: None,
        dry_run: false,
    };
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
    let p = preview::sync(&env.rclone, &c, &root.join("src"), &root.join("dst"))
        .await
        .unwrap();
    assert_eq!(p.deletes.len(), 150);
    assert_eq!((p.copies, p.copy_bytes), (vec!["new é.txt".to_owned()], 5));
    assert!(env.exists("dst/old 0.txt") && !env.exists("dst/new é.txt"));

    let missing = preview::sync(&env.rclone, &c, &root.join("nope"), &root.join("dst")).await;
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
    let p = preview::sync(&env.rclone, &c, &from, &to).await.unwrap();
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
    let spec = JobSpec {
        kind: JobKind::Copy,
        from: Location::local(&env.dir.path().join("src")),
        items: vec![item("report.txt"), item("same.txt")],
        to: Location::remote("mine"),
        existing: Existing::Overwrite,
        per_file_limit: None,
        dry_run: false,
    };
    let found = preview::existing(&d.client(), &spec).await.unwrap();
    assert_eq!(found.conflicts.len(), 2);
    assert_eq!(std::fs::read(old).unwrap(), b"old");
}
