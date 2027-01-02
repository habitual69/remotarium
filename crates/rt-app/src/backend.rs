//! Connects the interface to the engine without ever blocking it.
use crate::state::State;
use eframe::egui::{Context, OpenUrl, ViewportCommand, ViewportId};
use rt_core::{
    activity::Activity,
    cli::Rclone,
    commands::Commands,
    daemon::{Daemon, DaemonState},
    downloads::Downloads,
    files::FileOps,
    jobs::JobManager,
    mounts::{MountFolder, Mounts},
    rc::Client,
    reconnect::{Reconnect, Return},
    remotes::Remotes,
    schedule::Scheduler,
    secrets::Secrets,
    shares::Shares,
    store::{Store, StoreError},
    streams::Streams,
    watching::{Troubles, Watcher},
};
use std::{
    future::Future,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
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

    #[cfg(target_os = "linux")]
    pub fn handle(&self) -> &Handle {
        &self.handle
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
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    /// Tells how far a download is, but not for every piece of it.
    pub fn reporter(
        &self,
        tell: fn(&mut State, u64, Option<u64>),
    ) -> impl Fn(u64, Option<u64>) + Send + Sync + use<> {
        let (this, last) = (self.clone(), Mutex::new(Instant::now()));
        move |done, total| {
            let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
            if last.elapsed() > Duration::from_millis(50) {
                *last = Instant::now();
                this.send(move |s| tell(s, done, total));
            }
        }
    }

    /// The window, for loading pictures.
    pub fn context(&self) -> &Context {
        &self.ctx
    }

    /// For starting something that needs tokio around it.
    pub fn enter(&self) -> tokio::runtime::EnterGuard<'_> {
        self.handle.enter()
    }

    /// Waits for work, from a thread that may stand still.
    pub fn wait<T>(&self, work: impl Future<Output = T>) -> T {
        self.handle.block_on(work)
    }

    /// Shows a page in the person's browser.
    pub fn open_url(&self, url: String) {
        self.ctx.open_url(OpenUrl::new_tab(url));
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub fn copy_text(&self, text: String) {
        self.ctx.copy_text(text);
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    /// Asks something of the window. Works while it is hidden, too.
    pub fn window(&self, commands: impl IntoIterator<Item = ViewportCommand>) {
        for c in commands {
            self.ctx.send_viewport_cmd_to(ViewportId::ROOT, c);
        }
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    /// Draws other windows than the main one anew.
    pub fn redraw(&self, windows: impl IntoIterator<Item = ViewportId>) {
        for w in windows {
            self.ctx.request_repaint_of(w);
        }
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
    pub fn repaint_on<T: Send + Sync + 'static>(&self, mut rx: watch::Receiver<T>) {
        let ctx = self.ctx.clone();
        self.handle.spawn(async move {
            while rx.changed().await.is_ok() {
                ctx.request_repaint_of(ViewportId::ROOT);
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

/// Stops with the engine it belongs to, so that no two of them start the same task.
pub struct Clock(AbortHandle);

impl Clock {
    pub fn stop(&self) {
        self.0.abort();
    }
}
impl Drop for Clock {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Everything that needs a running rclone.
#[derive(Clone)]
pub struct Core {
    pub rclone: Rclone,
    pub client: Client,
    pub daemon_state: watch::Receiver<DaemonState>,
    pub files: FileOps,
    pub jobs: JobManager,
    pub downloads: Downloads,
    pub remotes: Remotes,
    pub mounts: Mounts,
    pub streams: Streams,
    pub activity: Activity,
    pub shares: Shares,
    pub commands: Commands,
    /// Starts scheduled tasks.
    pub clock: Arc<Clock>,
    /// Starts tasks when files change.
    pub watcher: Arc<Clock>,
    pub troubles: watch::Receiver<Troubles>,
    pub network: Reconnect,
    /// The network was away and is there again.
    pub returns: watch::Receiver<Return>,
    /// Only a restart of rclone brings some storage back.
    pub stuck: watch::Receiver<bool>,
    /// Missing in tests that fake rclone's replies.
    pub daemon: Option<Arc<Daemon>>,
}

impl Core {
    pub fn start(
        tasks: &Tasks,
        rclone: Rclone,
        store: Arc<Store>,
        secrets: Arc<dyn Secrets>,
        data: &Path,
        mounts: MountFolder,
    ) -> Result<Self, StoreError> {
        let _inside = tasks.handle.enter();
        let daemon = Arc::new(Daemon::start(rclone.clone()));
        let (client, state) = (daemon.client(), daemon.state());
        Self::connect(
            tasks,
            rclone,
            client,
            state,
            store,
            secrets,
            data,
            mounts,
            Some(daemon),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn connect(
        tasks: &Tasks,
        rclone: Rclone,
        client: Client,
        daemon_state: watch::Receiver<DaemonState>,
        store: Arc<Store>,
        secrets: Arc<dyn Secrets>,
        data: &Path,
        mounts: MountFolder,
        daemon: Option<Arc<Daemon>>,
    ) -> Result<Self, StoreError> {
        let _inside = tasks.handle.enter();
        let (d, saved) = (daemon_state.clone(), store.clone());
        let mounts = Mounts::new(client.clone(), d, saved, mounts)?;
        let (d, saved) = (daemon_state.clone(), store.clone());
        let shares = Shares::new(client.clone(), d, saved, secrets)?;
        let (d, saved) = (daemon_state.clone(), store.clone());
        let jobs = JobManager::new(client.clone(), rclone.clone(), d, saved)?;
        let (d, saved) = (daemon_state.clone(), store.clone());
        let (c, r) = (client.clone(), rclone.clone());
        let downloads = Downloads::new(c, r, d, saved, jobs.clone(), data)?;
        tasks.repaint_on(downloads.changes());
        let streams = Streams::new(client.clone());
        let (m, s) = (mounts.clone(), shares.clone());
        let (c, j, again) = (client.clone(), jobs.clone(), daemon.as_ref());
        let again = again.map(|d| d.restarter());
        let network = Reconnect::new(c, j, m, s, streams.clone(), again);
        let (returns, stuck) = (network.returns(), network.stuck());
        tasks.repaint_on(returns.clone());
        tasks.repaint_on(stuck.clone());
        let scheduler = Scheduler::new(store.clone(), jobs.clone()).on_return(returns.clone());
        let clock = tasks.handle.spawn(scheduler.run());
        let (d, saved) = (daemon_state.clone(), store.clone());
        let watcher = Watcher::new(saved, jobs.clone(), client.clone(), d);
        let watcher = watcher.on_return(returns.clone());
        let troubles = watcher.troubles();
        tasks.repaint_on(troubles.clone());
        let watcher = tasks.handle.spawn(watcher.run());
        tasks.repaint_on(daemon_state.clone());
        tasks.repaint_on(jobs.changes());
        tasks.repaint_on(mounts.changes());
        tasks.repaint_on(shares.changes());
        let activity = Activity::new(client.clone(), daemon_state.clone(), store.clone());
        tasks.repaint_on(activity.changes());
        let remotes = Remotes::new(client.clone(), rclone.clone(), data.join("backups"));
        let commands = Commands::new(rclone.clone(), remotes.clone());
        tasks.repaint_on(commands.changes());
        Ok(Self {
            files: FileOps(client.clone()),
            remotes,
            commands,
            streams,
            activity,
            mounts,
            shares,
            clock: Arc::new(Clock(clock.abort_handle())),
            watcher: Arc::new(Clock(watcher.abort_handle())),
            troubles,
            network,
            returns,
            stuck,
            rclone,
            client,
            daemon_state,
            jobs,
            downloads,
            daemon,
        })
    }
}
