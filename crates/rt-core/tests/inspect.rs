//! Comparing places, and what takes up space.
mod common;
use common::Env;
use rt_core::{
    compare::{Compare, Comparison, How, What},
    live::Live,
    usage,
};
use std::time::Duration;

fn at(env: &Env, p: &str) -> String {
    env.dir.path().join(p).to_str().unwrap().into()
}

async fn done(c: &Live<Comparison>) {
    let mut changes = c.changes();
    let end = async {
        while !c.get().done {
            changes.changed().await.unwrap();
        }
    };
    tokio::time::timeout(Duration::from_secs(30), end)
        .await
        .unwrap();
}

async fn compare(env: &Env, how: How, one: &str, two: &str) -> Live<Comparison> {
    let compare = Compare {
        how,
        one: at(env, one),
        two: at(env, two),
        one_way: false,
    };
    let c = compare.start(env.rclone.clone());
    done(&c).await;
    c.get().found.sort_by(|a, b| a.1.cmp(&b.1));
    c
}

const SIMPLE: How = How::Files { download: false };

#[tokio::test]
async fn finds_every_kind_of_difference() {
    let env = Env::new();
    for (path, text) in [
        ("a/same.txt", "same"),
        ("b/same.txt", "same"),
        ("a/x/diff.txt", "one"),
        ("b/x/diff.txt", "two"),
        ("a/only a.txt", "1"),
        ("b/x/only-b.txt", "2"),
    ] {
        env.file(path, text.as_bytes());
    }
    let expected = [
        (What::OnlyInOne, "only a.txt".to_owned()),
        (What::Differs, "x/diff.txt".into()),
        (What::OnlyInTwo, "x/only-b.txt".into()),
    ];
    for how in [SIMPLE, How::Files { download: true }] {
        let c = compare(&env, how, "a", "b").await;
        let c = c.get();
        assert_eq!((&c.found[..], c.same), (&expected[..], 1));
        assert!(c.problems.is_empty(), "{:?}", c.problems);
    }
}

#[tokio::test]
async fn what_is_not_there_is_an_error_not_a_difference() {
    let env = Env::new();
    env.file("a/x.txt", b"1");
    for (one, two) in [("a", "gone"), ("gone", "a")] {
        let c = compare(&env, SIMPLE, one, two).await;
        let c = c.get();
        assert!(c.found.is_empty(), "{:?}", c.found);
        assert!(c.problems[0].contains("not found"), "{:?}", c.problems);
    }
    let c = Compare {
        how: SIMPLE,
        one: at(&env, "a"),
        two: "nosuch:".into(),
        one_way: false,
    };
    let c = c.start(env.rclone.clone());
    done(&c).await;
    assert!(
        c.get().problems[0].contains("nosuch"),
        "{:?}",
        c.get().problems
    );
}

#[tokio::test]
async fn sums_from_a_file() {
    let env = Env::new();
    env.file("d/a.txt", b"hello");
    env.file("d/b.txt", b"changed");
    let sums = "5d41402abc4b2a76b9719d911017c592  a.txt\n\
                5d41402abc4b2a76b9719d911017c592  b.txt\n\
                5d41402abc4b2a76b9719d911017c592  c.txt\n";
    env.file("sums.txt", sums.as_bytes());
    let c = compare(&env, How::Sums("md5".into()), "sums.txt", "d").await;
    let found = {
        let c = c.get();
        (c.found.clone(), c.same)
    };
    let expected = vec![
        (What::Differs, "b.txt".to_owned()),
        (What::OnlyInOne, "c.txt".into()),
    ];
    assert_eq!(found, (expected, 1));
    // A file of another kind is not taken for an empty list.
    let c = compare(&env, How::Sums("md5".into()), "d/a.txt", "d").await;
    assert!(!c.get().problems.is_empty());
}

#[tokio::test]
async fn an_encrypted_copy_is_compared() {
    let env = Env::new();
    env.file("plain/a.txt", b"hello");
    let config = format!(
        "[secret]\ntype = crypt\nremote = {}\npassword = pDSeRIFsnBqYd6qyTrNHJxLUe3vdUw\n",
        at(&env, "enc").replace('\\', "/")
    );
    env.file("rclone.conf", config.as_bytes());
    let mut copy = env.rclone.command();
    let copy = copy.args(["copy", &at(&env, "plain"), "secret:"]).output();
    let copy = copy.await.unwrap();
    assert!(copy.status.success(), "{copy:?}");
    env.file("plain/b.txt", b"new");
    let c = Compare {
        how: How::Crypt,
        one: at(&env, "plain"),
        two: "secret:".into(),
        one_way: false,
    };
    let c = c.start(env.rclone.clone());
    done(&c).await;
    let c = c.get();
    assert_eq!(c.found, [(What::OnlyInOne, "b.txt".into())]);
    assert!(c.same == 1 && c.problems.is_empty(), "{c:?}");
}

#[tokio::test]
async fn adds_up_what_rclone_lists() {
    let env = Env::new();
    env.file("d/films/big, file.bin", &[0; 3000]);
    env.file("d/films/old/small.bin", &[0; 10]);
    env.file("d/note.txt", &[0; 5]);
    let tree = usage::scan(env.rclone.clone(), at(&env, "d"));
    let mut changes = tree.changes();
    while !tree.get().done {
        changes.changed().await.unwrap();
    }
    {
        let t = tree.get();
        assert_eq!((t.total(""), t.total("films")), ((3015, 3), (3010, 2)));
        assert_eq!(t.parts("films")[0].name, "big, file.bin");
        assert_eq!(t.error, None);
    }
    let tree = usage::scan(env.rclone.clone(), at(&env, "gone"));
    let mut changes = tree.changes();
    while !tree.get().done {
        changes.changed().await.unwrap();
    }
    assert!(tree.get().error.as_ref().unwrap().contains("not found"));
}
