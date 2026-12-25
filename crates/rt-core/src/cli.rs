//! Starting rclone processes with a predictable environment.
use std::{
    path::PathBuf,
    process::Stdio,
    sync::{Arc, PoisonError, RwLock},
};
use tokio::process::{Child, Command};

/// Unlocks an encrypted config. Clones share it, so every rclone we start knows it.
#[derive(Clone, Default)]
pub struct Password(Arc<RwLock<Option<String>>>);

impl Password {
    pub fn get(&self) -> Option<String> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    pub fn set(&self, password: Option<String>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = password;
    }
}

/// Which rclone to run, and with which config.
#[derive(Clone, Default)]
pub struct Rclone {
    pub binary: PathBuf,
    /// `None` uses rclone's own default location.
    pub config: Option<PathBuf>,
    pub config_password: Password,
    /// More settings by environment, such as a proxy.
    pub env: Vec<(String, String)>,
    /// Where two-way syncs remember what both sides looked like.
    pub memory: PathBuf,
}

impl Rclone {
    /// Secrets go in the environment, never in arguments, which other programs can read.
    pub fn command(&self) -> Command {
        let mut c = Command::new(&self.binary);
        for (key, _) in std::env::vars_os() {
            // The user's own settings could redirect our log or turn off the API login.
            let k = key.to_string_lossy().to_uppercase();
            let ours = ["RCLONE_RC", "RCLONE_LOG", "RCLONE_METRICS"];
            let exact = [
                "RCLONE_QUIET",
                "RCLONE_SYSLOG",
                "RCLONE_DRY_RUN",
                "RCLONE_INTERACTIVE",
            ];
            if ours.iter().any(|p| k.starts_with(p)) || exact.contains(&k.as_str()) {
                c.env_remove(&key);
            }
        }
        c.env("RCLONE_ASK_PASSWORD", "false");
        if let Some(path) = &self.config {
            c.env("RCLONE_CONFIG", path);
        }
        if let Some(p) = self.config_password.get() {
            c.env("RCLONE_CONFIG_PASS", p);
        }
        c.envs(self.env.iter().map(|(k, v)| (k, v)));
        c.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        #[cfg(any(target_os = "linux", target_os = "android"))]
        // SAFETY: prctl is async-signal-safe and touches no memory.
        unsafe {
            c.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        c
    }
}

/// Ends the child when the app ends, even if the app is killed.
pub struct Leash {
    #[cfg(windows)]
    _job: win32job::Job,
}

impl Leash {
    pub fn attach(child: &Child) -> std::io::Result<Self> {
        #[cfg(windows)]
        {
            let mut limits = win32job::ExtendedLimitInfo::new();
            limits.limit_kill_on_job_close();
            let other = |e: win32job::JobError| std::io::Error::other(e.to_string());
            let job = win32job::Job::create_with_limit_info(&limits).map_err(other)?;
            if let Some(handle) = child.raw_handle() {
                job.assign_process(handle as isize).map_err(other)?;
            }
            Ok(Self { _job: job })
        }
        #[cfg(not(windows))]
        {
            let _ = child;
            Ok(Self {})
        }
    }
}
