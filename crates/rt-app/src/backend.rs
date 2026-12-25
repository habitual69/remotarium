//! Connects the interface to the engine without ever blocking it.
use crate::state::State;
use eframe::egui::{Context, OpenUrl, ViewportCommand, ViewportId};
use rt_core::{
    cli::Rclone,
    daemon::{Daemon, DaemonState},
    files::FileOps,
    jobs::JobManager,
    mounts::Mounts,
    rc::Client,
    remotes::Remotes,
    store::{Store, StoreError},
    streams::Streams,
};
use std::{
    future::Future,
    path::Path,
    sync::{Arc, mpsc},
    time::Duration,
};
use tokio::{runtime::Handle, sync::watch, task::AbortHandle};

pub type Update = Box<dyn FnOnce(&mut State) + Send>;

/// Runs work in the background. Its result is a change applied to the state on the next frame.
#[derive(Clone)]
pub struct Tasks {
    handle: Handle,
    tx: mpsc::Sender<Update>,
    ctx: Context,
}

impl Tasks {
    pub fn new(handle: Handle, ctx: Context) -> (Self, mpsc::Receiver<Update>) {
        let (tx, rx) = mpsc::channel();
        (Self { handle, tx, ctx }, rx)
    }

    pub fn run<F, U>(&self, work: F) -> AbortHandle
    where
        F: Future<Output = U> + Send + 'static,
        U: FnOnce(&mut State) + Send + 'static,
    {
        let this = self.clone();
        let task = self.handle.spawn(async move {
            let update = work.await;
            this.send(update);
        });
        task.abort_handle()
    }

    /// For work that reports along the way.
    pub fn send(&self, update: impl FnOnce(&mut State) + Send + 'static) {
        let _ = self.tx.send(Box::new(update));
        self.ctx.request_repaint();
    }

    /// Shows a page in the person's browser.
    pub fn open_url(&self, url: String) {
        self.ctx.open_url(OpenUrl::new_tab(url));
        self.ctx.request_repaint();
    }

    pub fn copy_text(&self, text: String) {
        self.ctx.copy_text(text);
        self.ctx.request_repaint();
    }

    /// Asks something of the window. Works while it is hidden, too.
    pub fn window(&self, commands: impl IntoIterator<Item = ViewportCommand>) {
        for c in commands {
            self.ctx.send_viewport_cmd_to(ViewportId::ROOT, c);
        }
        self.ctx.request_repaint();
    }

    /// Like [`run`](Self::run), for changes that quitting would cut in half.
    pub fn run_change<F, U>(&self, state: &mut State, work: F)
    where
        F: Future<Output = U> + Send + 'static,
        U: FnOnce(&mut State) + Send + 'static,
    {
        state.changing += 1;
        self.run(async move {
            let update = work.await;
            move |s: &mut State| {
                s.changing -= 1;
                update(s);
            }
        });
    }

    /// Redraws whenever `rx` changes, until its sender is gone.
    fn repaint_on<T: Send + Sync + 'static>(&self, mut rx: watch::Receiver<T>) {
        let ctx = self.ctx.clone();
        self.handle.spawn(async move {
            while rx.changed().await.is_ok() {
                ctx.request_repaint();
            }
        });
    }
}

/// Waits until rclone answers, but not forever.
pub async fn ready(state: &watch::Receiver<DaemonState>) {
    let mut state = state.clone();
    let ready = state.wait_for(|s| matches!(s, DaemonState::Ready { .. }));
    let _ = tokio::time::timeout(Duration::from_secs(20), ready).await;
}

/// Everything that needs a running rclone.
#[derive(Clone)]
pub struct Core {
    pub rclone: Rclone,
    pub client: Client,
    pub daemon_state: watch::Receiver<DaemonState>,
    pub files: FileOps,
    pub jobs: JobManager,
    pub remotes: Remotes,
    pub mounts: Mounts,
    pub streams: Streams,
    /// Missing in tests that fake rclone's replies.
    pub daemon: Option<Arc<Daemon>>,
}

impl Core {
    pub fn start(
        tasks: &Tasks,
        rclone: Rclone,
        store: Arc<Store>,
        data: &Path,
    ) -> Result<Self, StoreError> {
        let _inside = tasks.handle.enter();
        let daemon = Arc::new(Daemon::start(rclone.clone()));
        let (client, state) = (daemon.client(), daemon.state());
        Self::connect(tasks, rclone, client, state, store, data, Some(daemon))
    }

    pub fn connect(
        tasks: &Tasks,
        rclone: Rclone,
        client: Client,
        daemon_state: watch::Receiver<DaemonState>,
        store: Arc<Store>,
        data: &Path,
        daemon: Option<Arc<Daemon>>,
    ) -> Result<Self, StoreError> {
        let _inside = tasks.handle.enter();
        let (d, saved) = (daemon_state.clone(), store.clone());
        let mounts = Mounts::new(client.clone(), d, saved, data.join("mounts"))?;
        let jobs = JobManager::new(client.clone(), rclone.clone(), daemon_state.clone(), store)?;
        tasks.repaint_on(daemon_state.clone());
        tasks.repaint_on(jobs.changes());
        tasks.repaint_on(mounts.changes());
        Ok(Self {
            files: FileOps(client.clone()),
            remotes: Remotes::new(client.clone(), rclone.clone(), data.join("backups")),
            streams: Streams::new(client.clone()),
            mounts,
            rclone,
            client,
            daemon_state,
            jobs,
            daemon,
        })
    }
}
