mod common;
use common::Env;
use rt_core::runner::Run;
use std::time::{Duration, Instant};

fn args(all: &[&str]) -> Vec<String> {
    all.iter().map(|a| (*a).to_owned()).collect()
}

#[tokio::test]
async fn input_reaches_rclone() {
    let env = Env::new();
    let to = env.dir.path().join("out.txt");
    let a = args(&["rcat", to.to_str().unwrap()]);
    let run = Run::start(&env.rclone, &a, Some("héllo".into())).unwrap();
    run.wait().await.unwrap();
    assert_eq!(std::fs::read_to_string(to).unwrap(), "héllo");
}

#[tokio::test]
async fn output_and_the_last_error_are_kept() {
    let env = Env::new();
    env.file("d/a.txt", b"1");
    env.file("d/b.txt", b"22");
    let dir = env.dir.path().join("d");
    let mut run = Run::start(&env.rclone, &args(&["lsf", dir.to_str().unwrap()]), None).unwrap();
    let mut out = vec![];
    while let Some(l) = run.next().await {
        assert!(!l.err, "{l:?}");
        out.push(l.text);
    }
    out.sort();
    assert_eq!(out, ["a.txt", "b.txt"]);
    run.wait().await.unwrap();

    let run = Run::start(&env.rclone, &args(&["lsf", "nosuch:"]), None).unwrap();
    let e = run.wait().await.unwrap_err();
    assert!(e.contains("nosuch"), "{e}");
}

#[tokio::test]
async fn output_arrives_while_it_runs_and_stopping_ends_it() {
    let env = Env::new();
    let a = args(&["rcd", "--rc-no-auth", "--rc-addr=127.0.0.1:0"]);
    let mut run = Run::start(&env.rclone, &a, None).unwrap();
    // This command never ends on its own.
    let first = tokio::time::timeout(Duration::from_secs(20), run.next()).await;
    assert!(first.unwrap().is_some());
    let begun = Instant::now();
    run.stop().await;
    assert!(run.wait().await.is_err());
    assert!(begun.elapsed() < Duration::from_secs(8));
}
