//! Keeps one private `rclone rcd` running.
use crate::cli::{Leash, Rclone};
use rt_rc::{Client, Endpoint, HttpTransport, RcError};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Child,
    sync::{mpsc, oneshot, watch},
    time::{Instant, sleep, timeout},
};

/// The processor and the memory of a cheap TV take their time.
const START_TIMEOUT: Duration =
    Duration::from_secs(if cfg!(target_os = "android") { 40 } else { 10 });
const BACKOFF: [u64; 4] = [1, 2, 4, 8];
/// Running this long means the last start was healthy, so the next failure starts afresh.
const HEALTHY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq)]
pub enum DaemonState {
    Starting,
    NeedsConfigPassword { wrong: bool },
    Ready { version: String },
    Restarting { attempt: u32 },
    Failed(String),
    Stopped,
}

/// For rclone to finish by itself when it is started again.
const QUIT_TIMEOUT: Duration = Duration::from_secs(10);

enum Request {
    Unlock(String),
    Restart,
    Shutdown(oneshot::Sender<()>),
}

/// Starts rclone again, also if it hangs.
#[derive(Clone)]
pub struct Restarter(mpsc::UnboundedSender<Request>);

impl Restarter {
    pub fn restart(&self) {
        let _ = self.0.send(Request::Restart);
    }
}

pub struct Daemon {
    client: Client,
    state: watch::Receiver<DaemonState>,
    requests: mpsc::UnboundedSender<Request>,
    pid: watch::Receiver<Option<u32>>,
}

impl Daemon {
    /// Must be called inside a tokio runtime.
    pub fn start(rclone: Rclone) -> Self {
        let transport = Arc::new(HttpTransport::new(None));
        let (state_tx, state) = watch::channel(DaemonState::Starting);
        let (requests, request_rx) = mpsc::unbounded_channel();
        let (pid_tx, pid) = watch::channel(None);
        let client = Client::new(transport.clone());
        tokio::spawn(
            Supervisor {
                rclone,
                transport,
                client: client.clone(),
                state: state_tx,
                pid: pid_tx,
                requests: request_rx,
            }
            .run(),
        );
        Self {
            client,
            state,
            requests,
            pid,
        }
    }

    /// Stays valid across restarts.
    pub fn client(&self) -> Client {
        self.client.clone()
    }
    pub fn state(&self) -> watch::Receiver<DaemonState> {
        self.state.clone()
    }
    pub fn pid(&self) -> Option<u32> {
        *self.pid.borrow()
    }
    pub fn unlock(&self, password: String) {
        let _ = self.requests.send(Request::Unlock(password));
    }
    pub fn restarter(&self) -> Restarter {
        Restarter(self.requests.clone())
    }
    pub async fn shutdown(&self) {
        let (tx, rx) = oneshot::channel();
        if self.requests.send(Request::Shutdown(tx)).is_ok() {
            let _ = rx.await;
        }
    }
}

struct Supervisor {
    rclone: Rclone,
    transport: Arc<HttpTransport>,
    client: Client,
    state: watch::Sender<DaemonState>,
    pid: watch::Sender<Option<u32>>,
    requests: mpsc::UnboundedReceiver<Request>,
}

enum End {
    Died(String),
    Fatal(String),
    Stop(Option<oneshot::Sender<()>>),
}

impl Supervisor {
    async fn run(mut self) {
        let mut failures = 0;
        loop {
            let started = Instant::now();
            let end = self.run_once().await;
            self.transport.set_endpoint(None);
            self.pid.send_replace(None);
            let reason = match end {
                End::Stop(done) => {
                    self.state.send_replace(DaemonState::Stopped);
                    if let Some(done) = done {
                        let _ = done.send(());
                    }
                    return;
                }
                End::Fatal(reason) => {
                    failures = BACKOFF.len();
                    reason
                }
                End::Died(reason) => reason,
            };
            if started.elapsed() > HEALTHY {
                failures = 0;
            }
            let Some(&secs) = BACKOFF.get(failures) else {
                self.state.send_replace(DaemonState::Failed(reason));
                return;
            };
            failures += 1;
            self.state.send_replace(DaemonState::Restarting {
                attempt: failures as u32,
            });
            let wait = sleep(Duration::from_secs(secs));
            tokio::pin!(wait);
            loop {
                tokio::select! {
                    () = &mut wait => break,
                    r = self.requests.recv() => match r {
                        Some(Request::Unlock(p)) => self.rclone.config_password.set(Some(p)),
                        // That is going on already.
                        Some(Request::Restart) => {}
                        Some(Request::Shutdown(done)) => {
                            self.state.send_replace(DaemonState::Stopped);
                            let _ = done.send(());
                            return;
                        }
                        None => return,
                    }
                }
            }
        }
    }

    async fn run_once(&mut self) -> End {
        let (user, password) = match (secret(), secret()) {
            (Ok(u), Ok(p)) => (u, p),
            _ => return End::Fatal("the system could not provide random numbers".into()),
        };
        let mut child = match self
            .rclone
            .command()
            .arg("rcd")
            .env("RCLONE_RC_ADDR", "127.0.0.1:0")
            .env("RCLONE_RC_USER", &user)
            .env("RCLONE_RC_PASS", &password)
            .env("RCLONE_RC_JOB_EXPIRE_DURATION", "24h")
            .stdout(std::process::Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                let path = self.rclone.binary.display();
                return End::Fatal(format!("could not start {path}: {e}"));
            }
        };
        let _leash = match Leash::attach(&child) {
            Ok(l) => l,
            Err(e) => return End::Fatal(format!("could not supervise rclone: {e}")),
        };
        self.pid.send_replace(child.id());

        let mut lines = BufReader::new(child.stderr.take().expect("stderr is piped")).lines();
        let mut last = String::new();
        let address = timeout(START_TIMEOUT, async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(url) = served_url(&line) {
                    return Some(url);
                }
                last = line;
            }
            None
        })
        .await;
        let url = match address {
            Ok(Some(url)) => url,
            Ok(None) => return End::Died(format!("rclone stopped while starting. {last}")),
            Err(_) => return End::Died("rclone took too long to start".into()),
        };
        // Keep reading, or rclone blocks once the pipe is full.
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        self.transport.set_endpoint(Some(Endpoint {
            url,
            user,
            password,
        }));

        let version = match self.client.version().await {
            Ok(v) => v.version,
            Err(e) => return End::Died(e.to_string()),
        };
        let wrong = self.rclone.config_password.get().is_some();
        if let Err(end) = self.check_config(&version, wrong).await {
            return end;
        }
        loop {
            tokio::select! {
                status = child.wait() => {
                    let status = status.map(|s| s.to_string()).unwrap_or_default();
                    return End::Died(format!("rclone stopped unexpectedly ({status})"));
                }
                r = self.requests.recv() => match r {
                    Some(Request::Unlock(p)) => {
                        // rclone answers "ok" even to a wrong password, so check by reading.
                        let _ = self.client.unlock_config(&p).await;
                        self.rclone.config_password.set(Some(p));
                        if let Err(end) = self.check_config(&version, true).await {
                            return end;
                        }
                    }
                    Some(Request::Restart) => {
                        stop(&self.client, &mut child, QUIT_TIMEOUT).await;
                        return End::Died("rclone was started again".into());
                    }
                    Some(Request::Shutdown(done)) => {
                        stop(&self.client, &mut child, Duration::from_secs(3)).await;
                        return End::Stop(Some(done));
                    }
                    None => {
                        stop(&self.client, &mut child, Duration::from_secs(3)).await;
                        return End::Stop(None);
                    }
                }
            }
        }
    }

    async fn check_config(&mut self, version: &str, tried: bool) -> Result<(), End> {
        let next = match self.client.remotes().await {
            Ok(_) => DaemonState::Ready {
                version: version.to_owned(),
            },
            Err(RcError::Api { message, .. }) if is_locked(&message) => {
                self.rclone.config_password.set(None);
                DaemonState::NeedsConfigPassword { wrong: tried }
            }
            Err(RcError::Connection(e)) => return Err(End::Died(e)),
            Err(e) => return Err(End::Fatal(e.to_string())),
        };
        self.state.send_replace(next);
        Ok(())
    }
}

async fn stop(client: &Client, child: &mut Child, patience: Duration) {
    let _ = timeout(Duration::from_secs(1), client.quit()).await;
    // It can hang while it takes away a drive whose storage is silent.
    if timeout(patience, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

fn is_locked(message: &str) -> bool {
    let m = message.to_lowercase();
    m.contains("decrypt config") || m.contains("rclone_config_pass")
}

fn served_url(line: &str) -> Option<String> {
    let rest = &line[line.find("Serving remote control on ")? + 26..];
    Some(rest.split_whitespace().next()?.to_owned())
}

/// 48 characters that nobody can guess.
pub fn secret() -> Result<String, getrandom::Error> {
    let mut b = [0u8; 24];
    getrandom::fill(&mut b)?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_address_in_the_log() {
        let line = "2026/12/25 NOTICE: Serving remote control on http://127.0.0.1:6123/";
        assert_eq!(served_url(line).as_deref(), Some("http://127.0.0.1:6123/"));
        assert_eq!(served_url("other"), None);
    }

    #[test]
    fn secrets_are_long_and_differ() {
        let (a, b) = (secret().unwrap(), secret().unwrap());
        assert_eq!(a.len(), 48);
        assert_ne!(a, b);
    }
}
