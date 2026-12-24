mod common;
use common::{Env, until};
use rt_core::daemon::{Daemon, DaemonState as S};
use std::{process::Command, time::Duration};

fn alive(pid: u32) -> bool {
    let out = if cfg!(windows) {
        Command::new("tasklist")
            .args(["/NH", "/FI", &format!("PID eq {pid}")])
            .output()
    } else {
        Command::new("ps").args(["-p", &pid.to_string()]).output()
    };
    String::from_utf8_lossy(&out.unwrap().stdout).contains(&pid.to_string())
}

fn kill(pid: u32) {
    let pid = pid.to_string();
    let ok = if cfg!(windows) {
        Command::new("taskkill").args(["/F", "/PID", &pid]).output()
    } else {
        Command::new("kill").args(["-9", &pid]).output()
    };
    assert!(ok.unwrap().status.success());
}

#[tokio::test]
async fn starts_and_reports_version() {
    let env = Env::new();
    let d = env.daemon().await;
    let state = d.state().borrow().clone();
    assert!(matches!(state, S::Ready { version } if version.starts_with('v')));
    assert!(d.client().remotes().await.unwrap().is_empty());
}

#[tokio::test]
async fn missing_binary_is_failed_not_starting() {
    let mut env = Env::new();
    env.rclone.binary = env.dir.path().join("no-such-rclone");
    let d = Daemon::start(env.rclone.clone());
    let s = until(&d, |s| matches!(s, S::Failed(_))).await;
    assert!(matches!(s, S::Failed(m) if m.contains("no-such-rclone")));
}

#[tokio::test]
async fn encrypted_config_asks_until_the_password_is_right() {
    let env = Env::new();
    let conf = env.rclone.config.clone().unwrap();
    std::fs::write(&conf, "[al]\ntype = alias\nremote = /\n").unwrap();
    let echo = if cfg!(windows) {
        "cmd /c echo right"
    } else {
        "echo right"
    };
    let done = env
        .rclone
        .command()
        .args(["config", "encryption", "set"])
        .env("RCLONE_PASSWORD_COMMAND", echo)
        .status()
        .await
        .unwrap();
    assert!(done.success());
    assert!(
        std::fs::read_to_string(&conf)
            .unwrap()
            .contains("RCLONE_ENCRYPT")
    );

    let d = Daemon::start(env.rclone.clone());
    until(&d, |s| *s == S::NeedsConfigPassword { wrong: false }).await;
    d.unlock("nope".into());
    until(&d, |s| *s == S::NeedsConfigPassword { wrong: true }).await;
    d.unlock("right".into());
    until(&d, |s| matches!(s, S::Ready { .. })).await;
    assert_eq!(d.client().remotes().await.unwrap(), ["al"]);

    // The password is remembered if rclone has to be restarted.
    kill(d.pid().unwrap());
    until(&d, |s| matches!(s, S::Restarting { .. })).await;
    until(&d, |s| matches!(s, S::Ready { .. })).await;
}

#[tokio::test]
async fn restarts_with_a_new_identity_after_a_crash() {
    let env = Env::new();
    let d = env.daemon().await;
    let id = async || {
        d.client()
            .raw("job/list", Default::default())
            .await
            .unwrap()["executeId"]
            .clone()
    };
    let (before, pid) = (id().await, d.pid().unwrap());
    kill(pid);
    until(&d, |s| *s == S::Restarting { attempt: 1 }).await;
    assert!(d.client().version().await.is_err());
    until(&d, |s| matches!(s, S::Ready { .. })).await;
    assert_ne!(before, id().await);
}

#[tokio::test]
async fn no_process_is_left_behind() {
    let env = Env::new();
    let d = env.daemon().await;
    let pid = d.pid().unwrap();
    assert!(alive(pid));
    d.shutdown().await;
    assert!(!alive(pid));

    let d = env.daemon().await;
    let pid = d.pid().unwrap();
    drop(d);
    for _ in 0..50 {
        if !alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("rclone survived its owner");
}
