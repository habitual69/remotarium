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
    let got = preview::conflicts(&d.client(), &spec).await.unwrap();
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
        preview::conflicts(&d.client(), &spec)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn sync_preview_lists_every_delete() {
    let env = Env::new();
    env.file("src/new é.txt", b"12345");
    for i in 0..150 {
        env.file(&format!("dst/old {i}.txt"), b"x");
    }
    let root = Location::local(env.dir.path());
    let p = preview::sync(&env.rclone, &root.join("src"), &root.join("dst"))
        .await
        .unwrap();
    assert_eq!(p.deletes.len(), 150);
    assert_eq!((p.copies, p.copy_bytes), (vec!["new é.txt".to_owned()], 5));
    assert!(env.exists("dst/old 0.txt") && !env.exists("dst/new é.txt"));

    let missing = preview::sync(&env.rclone, &root.join("nope"), &root.join("dst")).await;
    assert!(missing.unwrap_err().to_string().contains("not found"));
}
