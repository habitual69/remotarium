//! Goes on after the network was away.
//!
//! When a network goes away without a word, rclone does not learn that its connections are
//! dead. It keeps using them, and every new request extends their time limit, so storage can
//! stay silent for as long as rclone runs. `fscache/clear` makes it open new ones.
use crate::{
    daemon::Restarter,
    files::FileOps,
    jobs::JobManager,
    location::Location,
    mounts::{MountState, Mounts},
    network::{self, Trace},
    places,
    shares::Shares,
    streams::Streams,
};
use rt_rc::{Client, RcError, types::Entry};
use std::{
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{
    sync::{Mutex, watch},
    time::{sleep, timeout},
};

/// How often to look at this computer's address.
const LOOK: Duration = Duration::from_secs(3);
/// A folder that takes longer may be asked for over a dead connection.
const SLOW: Duration = Duration::from_secs(20);
/// A mounted drive that takes longer to read its first folder may be dead.
const SILENT: Duration = Duration::from_secs(30);

/// Storage that rclone may let go of while something uses it: that goes on, and only new
/// requests get new connections. Others stop working then, such as uploads to Dropbox.
const FREE: [&str; 26] = [
    "alias",
    "azureblob",
    "azurefiles",
    "b2",
    "box",
    "chunker",
    "combine",
    "compress",
    "crypt",
    "drive",
    "ftp",
    "googlecloudstorage",
    "http",
    "iclouddrive",
    "jottacloud",
    "koofr",
    "local",
    "mega",
    "onedrive",
    "pcloud",
    "pikpak",
    "protondrive",
    "s3",
    "sftp",
    "smb",
    "webdav",
];

/// The network was away and is there again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Return {
    /// How often that happened.
    pub count: u64,
    /// When, in seconds since 1970. What failed before says nothing about now.
    pub at: i64,
}

struct Inner {
    client: Client,
    /// `None` if rclone is not ours.
    daemon: Option<Restarter>,
    files: FileOps,
    jobs: JobManager,
    mounts: Mounts,
    shares: Shares,
    streams: Streams,
    returned: watch::Sender<Return>,
    /// Only a restart of rclone helps, and that would cut something off.
    stuck: watch::Sender<bool>,
    /// One return at a time.
    turn: Mutex<()>,
    waking: Mutex<()>,
}

#[derive(Clone)]
pub struct Reconnect(Arc<Inner>);

impl Reconnect {
    /// Must run inside tokio. Follows the network until the last copy is dropped.
    pub fn new(
        client: Client,
        jobs: JobManager,
        mounts: Mounts,
        shares: Shares,
        streams: Streams,
        daemon: Option<Restarter>,
    ) -> Self {
        let this = Self(Arc::new(Inner {
            files: FileOps(client.clone()),
            client,
            daemon,
            jobs,
            mounts,
            shares,
            streams,
            returned: watch::Sender::default(),
            stuck: watch::Sender::default(),
            turn: Mutex::default(),
            waking: Mutex::default(),
        }));
        tokio::spawn(Self::follow(Arc::downgrade(&this.0)));
        this
    }

    /// Tells after everything here was set right.
    pub fn returns(&self) -> watch::Receiver<Return> {
        self.0.returned.subscribe()
    }
    pub fn stuck(&self) -> watch::Receiver<bool> {
        self.0.stuck.subscribe()
    }

    async fn follow(this: Weak<Inner>) {
        let mut trace = Trace::default();
        loop {
            let back = trace.note(network::now());
            let Some(inner) = this.upgrade() else { return };
            if back {
                Self(inner).back().await;
            } else {
                drop(inner);
            }
            sleep(LOOK).await;
        }
    }

    /// The network is there again: gives rclone new connections, and starts again what
    /// failed without a network.
    pub async fn back(&self) {
        let turn = self.0.turn.lock().await;
        let renewed = self.renew().await;
        self.0.mounts.again();
        self.0.shares.again();
        drop(turn);
        let at = jiff::Timestamp::now().as_second();
        self.0.returned.send_modify(|r| {
            r.count += 1;
            r.at = at;
        });
        // Takes a while if one is silent, so last.
        let me = self.clone();
        tokio::spawn(async move { me.wake_mounts(renewed).await });
    }

    /// What is in a folder. If that takes long, it is asked for again over a new connection,
    /// and the first answer counts.
    pub async fn list(&self, at: &Location) -> Result<Vec<Entry>, RcError> {
        let first = self.0.files.list(at);
        tokio::pin!(first);
        if let Ok(r) = timeout(SLOW, &mut first).await {
            return r;
        }
        if at.is_local() {
            return first.await;
        }
        let renewed = self.renew().await;
        let second = self.0.files.list(at);
        tokio::pin!(second);
        let both = async {
            tokio::select! {
                r = &mut first => match r {
                    Ok(all) => Ok(all),
                    Err(_) => second.await,
                },
                r = &mut second => match r {
                    Ok(all) => {
                        // So the old connection is dead, and mounts may have one like it.
                        let me = self.clone();
                        tokio::spawn(async move { me.back().await });
                        Ok(all)
                    }
                    Err(_) => first.await,
                },
            }
        };
        tokio::pin!(both);
        if renewed {
            return both.await;
        }
        if let Ok(r) = timeout(SLOW, &mut both).await {
            return r;
        }
        self.set_stuck(true);
        let r = both.await;
        self.set_stuck(false);
        r
    }

    /// Restarts rclone. Its mounts and shares return to the same place, and what was being
    /// transferred is tried again.
    pub fn restart(&self) {
        self.set_stuck(false);
        if let Some(d) = &self.0.daemon {
            d.restart();
        }
    }

    fn set_stuck(&self, stuck: bool) {
        let set = |s: &mut bool| std::mem::replace(s, stuck) != stuck;
        self.0.stuck.send_if_modified(set);
    }

    /// Makes rclone open new connections. Not if that would harm what goes on now.
    async fn renew(&self) -> bool {
        self.is_free().await
            && self
                .0
                .client
                .raw("fscache/clear", Default::default())
                .await
                .is_ok()
    }

    /// Whether nothing in use suffers when rclone forgets its connections.
    async fn is_free(&self) -> bool {
        let mut used: Vec<String> = vec![];
        for m in self.0.mounts.list() {
            if !matches!(m.state, MountState::Off | MountState::Failed(_)) {
                used.push(m.spec.from.full());
            }
        }
        let shares = self.0.shares.list().into_iter();
        used.extend(
            shares
                .filter(|s| s.state.is_on())
                .map(|s| s.spec.from.full()),
        );
        for j in self.0.jobs.jobs().iter().filter(|j| j.state.is_active()) {
            used.extend([j.spec.from.full(), j.spec.to.full()]);
        }
        let Some(plays) = self.0.streams.folders() else {
            return false;
        };
        used.extend(plays.iter().map(Location::full));
        if used.is_empty() {
            return true;
        }
        // `:s3,…:` has no name to look up.
        if used.iter().any(|u| u.starts_with(':')) {
            return false;
        }
        let Ok(config) = self.0.client.dump_config().await else {
            return false;
        };
        let kind = |name: &str| config[name].get("type").map(String::as_str);
        let free = |name: &str| kind(name).is_some_and(|k| FREE.contains(&k));
        places::used(&config, &used).into_iter().all(free)
    }

    /// A mounted drive keeps the connections that it began with. If they are dead, it only
    /// comes back with a new rclone.
    async fn wake_mounts(&self, renewed: bool) {
        let _turn = self.0.waking.lock().await;
        let (mut silent, mut waits) = (false, false);
        for m in self.0.mounts.list().into_iter().filter(|m| m.state.is_on()) {
            // rclone can't count them any more once the drive is silent.
            waits |= !matches!(
                m.state,
                MountState::On {
                    pending: Some(0),
                    ..
                }
            );
            if m.spec.from.is_local() || self.0.mounts.answers(m.spec.id, SILENT).await {
                continue;
            }
            // It may only be slow, or the storage is not there for anybody.
            let fresh = timeout(SILENT, self.0.files.list(&m.spec.from)).await;
            silent |= match fresh {
                Ok(answer) => answer.is_ok(),
                Err(_) => !renewed,
            };
        }
        if !silent {
            return self.set_stuck(false);
        }
        let works = self.0.jobs.jobs().iter().any(|j| j.state.is_active());
        if works || waits || !self.0.streams.is_empty().await {
            return self.set_stuck(true);
        }
        self.restart();
    }
}
