//! Tests here run the real rclone against a temporary config, never the user's own.
#![allow(dead_code)]
use rt_core::{
    cli::Rclone,
    daemon::{Daemon, DaemonState},
};
use std::{path::PathBuf, time::Duration};
use tempfile::TempDir;

pub struct Env {
    pub dir: TempDir,
    pub rclone: Rclone,
}

impl Env {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("rclone.conf");
        std::fs::write(&config, "").unwrap();
        let binary = std::env::var_os("RCLONE_BIN").map_or("rclone".into(), PathBuf::from);
        Self {
            rclone: Rclone {
                binary,
                memory: dir.path().join("two-way"),
                config: Some(config),
                config_password: Default::default(),
                env: vec![
                    // Mounts and streams must not touch the user's own cache.
                    (
                        "RCLONE_CACHE_DIR".into(),
                        dir.path().join("cache").to_string_lossy().into(),
                    ),
                    // macOS copies within a disk at once, too fast to be stopped halfway.
                    ("RCLONE_LOCAL_NO_CLONE".into(), "true".into()),
                ],
            },
            dir,
        }
    }
    /// Creates a file (and its folders) and returns its path.
    pub fn file(&self, path: &str, content: &[u8]) -> PathBuf {
        let p = self.dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, content).unwrap();
        p
    }
    pub fn exists(&self, path: &str) -> bool {
        self.dir.path().join(path).exists()
    }
    pub async fn daemon(&self) -> Daemon {
        let d = Daemon::start(self.rclone.clone());
        until(&d, |s| matches!(s, DaemonState::Ready { .. })).await;
        d
    }
}

pub async fn until(d: &Daemon, ok: impl Fn(&DaemonState) -> bool) -> DaemonState {
    let mut rx = d.state();
    let r = tokio::time::timeout(Duration::from_secs(20), rx.wait_for(|s| ok(s))).await;
    match r {
        Ok(Ok(s)) => s.clone(),
        _ => panic!("daemon never got there; it is {:?}", *d.state().borrow()),
    }
}

pub fn kill(pid: u32) {
    let pid = pid.to_string();
    let ok = if cfg!(windows) {
        std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid])
            .output()
    } else {
        std::process::Command::new("kill")
            .args(["-9", &pid])
            .output()
    };
    assert!(ok.unwrap().status.success());
}
