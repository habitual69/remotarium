mod common;
use common::Env;
use rt_core::{
    files::{FileError, FileOps},
    location::Location,
    safety::{Action, Item},
};

fn item(name: &str, is_dir: bool) -> Item {
    Item {
        name: name.into(),
        is_dir,
        size: 0,
    }
}

#[tokio::test]
async fn odd_names_round_trip() {
    let env = Env::new();
    let d = env.daemon().await;
    let ops = FileOps(d.client());
    let at = Location::local(env.dir.path());
    let names = [
        "a b.txt",
        "é.txt",
        "#h%20.txt",
        "😀.txt",
        "-dash.txt",
        " lead.txt",
        "[x]{y}.txt",
        "परिवार.txt",
    ];
    for n in names {
        env.file(n, b"x");
        assert!(
            ops.list(&at).await.unwrap().iter().any(|e| e.name == n),
            "{n}"
        );
        ops.rename(&at, &item(n, false), &format!("2{n}"))
            .await
            .unwrap();
        assert!(!env.exists(n) && env.exists(&format!("2{n}")), "{n}");
        let gone = Action::Delete {
            from: at.clone(),
            items: vec![item(&format!("2{n}"), false)],
            everything: false,
        };
        assert!(
            ops.delete(gone.approve("").unwrap())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(!env.exists(&format!("2{n}")), "{n}");
    }
}

#[tokio::test]
async fn rename_moves_a_folder_and_never_overwrites() {
    let env = Env::new();
    let d = env.daemon().await;
    let ops = FileOps(d.client());
    let at = Location::local(env.dir.path());
    env.file("old/in/f.txt", b"x");
    env.file("taken/keep.txt", b"keep");
    let r = ops.rename(&at, &item("old", true), "taken").await;
    assert!(matches!(r, Err(FileError::Exists(_))));
    assert!(env.exists("old/in/f.txt") && !env.exists("taken/in"));
    ops.rename(&at, &item("old", true), "new").await.unwrap();
    assert!(env.exists("new/in/f.txt") && !env.exists("old"));
    ops.rename(&at, &item("new", true), "New").await.unwrap();
    assert!(ops.list(&at).await.unwrap().iter().any(|e| e.name == "New"));
    for bad in ["", "  ", "..", "a/b"] {
        assert!(matches!(
            ops.rename(&at, &item("New", true), bad).await,
            Err(FileError::Name(_))
        ));
    }
}

#[tokio::test]
async fn delete_continues_past_failures_and_reports_them() {
    let env = Env::new();
    let d = env.daemon().await;
    env.file("dir/a.txt", b"x");
    env.file("b.txt", b"x");
    let a = Action::Delete {
        from: Location::local(env.dir.path()),
        items: vec![
            item("missing.txt", false),
            item("dir", true),
            item("b.txt", false),
        ],
        everything: false,
    };
    let failed = FileOps(d.client())
        .delete(a.approve("").unwrap())
        .await
        .unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].name, "missing.txt");
    assert!(!env.exists("dir") && !env.exists("b.txt"));
}

#[tokio::test]
async fn unsupported_link_is_reported_by_features() {
    let env = Env::new();
    let d = env.daemon().await;
    let f = FileOps(d.client())
        .features(&Location::local(env.dir.path()))
        .await
        .unwrap();
    assert!(!f.public_link && f.empty_folders);
}
