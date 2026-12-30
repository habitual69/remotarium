//! Remotes that other programs or devices can reach over a protocol they know.
//!
//! rclone lists the passwords of its servers in clear text, so its replies are never shown.
use crate::{
    daemon::DaemonState,
    jobs::is_offline,
    location::Location,
    mounts::reach,
    places,
    secrets::Secrets,
    store::{Store, StoreError},
};
use rt_rc::{Client, RcError};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::Duration,
};
use tokio::{net::TcpListener, sync::watch, time::sleep};

pub type ShareId = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// Read-only pages for a browser.
    Web,
    WebDav,
    Ftp,
    Sftp,
    /// For TVs and media players.
    Dlna,
    S3,
    Restic,
}

impl Kind {
    pub const ALL: [Self; 7] = [
        Self::Web,
        Self::WebDav,
        Self::Sftp,
        Self::Ftp,
        Self::Dlna,
        Self::S3,
        Self::Restic,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Web => "http",
            Self::WebDav => "webdav",
            Self::Ftp => "ftp",
            Self::Sftp => "sftp",
            Self::Dlna => "dlna",
            Self::S3 => "s3",
            Self::Restic => "restic",
        }
    }
    pub fn has_login(self) -> bool {
        self != Self::Dlna
    }
    /// Whether others can only read, whatever is chosen.
    pub fn only_reads(self) -> bool {
        matches!(self, Self::Web | Self::Dlna)
    }
    /// Backups with restic need to write, and rclone has no other mode for it.
    pub fn always_writes(self) -> bool {
        self == Self::Restic
    }
    /// Whether passwords and files travel unreadable for others in the network.
    pub fn is_encrypted(self) -> bool {
        self == Self::Sftp
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reach {
    ThisComputer,
    Network,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShareSpec {
    /// 0 until it is saved.
    #[serde(skip)]
    pub id: ShareId,
    pub from: Location,
    pub kind: Kind,
    pub reach: Reach,
    /// `None` takes any that is free.
    pub port: Option<u16>,
    /// Empty for no login. The password is in the password store.
    pub user: String,
    pub read_only: bool,
    /// Start when the app starts.
    pub at_start: bool,
    /// What its remote stood for when a person last started it.
    #[serde(default)]
    pub places: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Can't work.
    Wrong(&'static str),
    /// Works, but everyone in the network can open it.
    OpenToAnyone,
}

impl ShareSpec {
    pub fn problem(&self, has_password: bool) -> Option<Problem> {
        if self.kind.always_writes() && self.read_only {
            return Some(Problem::Wrong("A share for restic can't be read-only."));
        }
        if !self.kind.has_login() {
            return (self.kind == Kind::Dlna).then_some(Problem::OpenToAnyone);
        }
        if self.user.is_empty() == has_password {
            return Some(Problem::Wrong("A login needs both a name and a password."));
        }
        let plain = self.user.len() > 2 && self.user.chars().all(|c| c.is_ascii_alphanumeric());
        if self.kind == Kind::S3 && has_password && !plain {
            return Some(Problem::Wrong(
                "The access key needs at least 3 letters or digits, and nothing else.",
            ));
        }
        if has_password {
            return None;
        }
        if self.kind == Kind::Sftp {
            return Some(Problem::Wrong("SFTP needs a name and a password."));
        }
        (self.reach == Reach::Network).then_some(Problem::OpenToAnyone)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareState {
    Off,
    Starting,
    /// `url` is what to enter elsewhere. DLNA devices find it by themselves.
    On {
        url: Option<String>,
        port: u16,
    },
    Failed(String),
}

impl ShareState {
    pub fn is_on(&self) -> bool {
        matches!(self, Self::On { .. })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    pub spec: ShareSpec,
    pub state: ShareState,
}

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error("{0}")]
    Wrong(&'static str),
    #[error("everyone in the network could open this share")]
    OpenToAnyone,
    #[error("the password could not be stored: {0}")]
    Secret(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

struct Entry {
    share: Share,
    /// rclone's name for the server.
    server: Option<String>,
    /// Goes up with every change, so a start that is under way notices.
    version: u64,
}

struct Inner {
    client: Client,
    store: Arc<Store>,
    secrets: Arc<dyn Secrets>,
    shares: Mutex<Vec<Entry>>,
    /// Starting and stopping one after the other keeps ports and states clear.
    busy: tokio::sync::Mutex<()>,
    changed: watch::Sender<u64>,
    /// For changes that come from other threads.
    runtime: tokio::runtime::Handle,
}

#[derive(Clone, Copy, PartialEq)]
enum By {
    Person,
    /// The start of the app, or of another rclone.
    Itself,
}

#[derive(Clone)]
pub struct Shares(Arc<Inner>);

fn secret(id: ShareId) -> String {
    format!("share-{id}")
}

impl Shares {
    /// Must run inside tokio. Starts what is meant to run, and everything again after rclone
    /// had to be restarted.
    pub fn new(
        client: Client,
        daemon: watch::Receiver<DaemonState>,
        store: Arc<Store>,
        secrets: Arc<dyn Secrets>,
    ) -> Result<Self, StoreError> {
        let entry = |spec| Entry {
            share: Share {
                spec,
                state: ShareState::Off,
            },
            server: None,
            version: 0,
        };
        let this = Self(Arc::new(Inner {
            shares: Mutex::new(store.shares()?.into_iter().map(entry).collect()),
            client,
            store,
            secrets,
            busy: tokio::sync::Mutex::default(),
            changed: watch::Sender::new(0),
            runtime: tokio::runtime::Handle::current(),
        }));
        tokio::spawn(Self::follow(Arc::downgrade(&this.0), daemon));
        Ok(this)
    }

    pub fn list(&self) -> Vec<Share> {
        self.lock().iter().map(|e| e.share.clone()).collect()
    }
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    /// Adds or changes a share. One that is on starts again, so that what the list says is
    /// also true for whoever uses it. `password` is `None` to keep the stored one, and empty for
    /// none. May wait for the password store, so call it off the interface.
    /// `open` says that the person knows that everyone can use it.
    pub fn save(
        &self,
        mut spec: ShareSpec,
        password: Option<&str>,
        open: bool,
    ) -> Result<ShareId, ShareError> {
        let has = match password {
            Some(p) => !p.is_empty(),
            None if spec.id == 0 => false,
            None => {
                let stored = self.0.secrets.get(&secret(spec.id));
                stored.map_err(ShareError::Secret)?.is_some()
            }
        };
        if !spec.kind.has_login() {
            spec.user.clear();
            spec.reach = Reach::Network;
        }
        match spec.problem(has) {
            Some(Problem::Wrong(why)) => return Err(ShareError::Wrong(why)),
            Some(Problem::OpenToAnyone) if !open => return Err(ShareError::OpenToAnyone),
            _ => {}
        }
        if spec.kind == Kind::S3 && password.is_some_and(|p| p.contains(',')) {
            return Err(ShareError::Wrong("The secret key can't have a comma."));
        }
        let new = spec.id == 0;
        let old = self.list().into_iter().find(|s| s.spec.id == spec.id);
        let old = old.map(|s| s.spec);
        // Another folder is a new decision.
        let same = old.as_ref().filter(|o| o.from == spec.from);
        spec.places = same.and_then(|o| o.places.clone());
        spec.id = self.0.store.save_share(&spec)?;
        if let Some(p) = password {
            let value = Some(p).filter(|p| !p.is_empty());
            if let Err(e) = self.0.secrets.set(&secret(spec.id), value) {
                if new {
                    self.0.store.delete_share(spec.id)?;
                }
                return Err(ShareError::Secret(e));
            }
        }
        let id = spec.id;
        let at_start = spec.at_start;
        let matters = password.is_some() || old.is_none_or(|o| ShareSpec { at_start, ..o } != spec);
        let mut all = self.lock();
        let mut again = None;
        match all.iter_mut().find(|e| e.share.spec.id == id) {
            Some(e) => {
                e.version += u64::from(matters);
                if let ShareState::On { port, .. } = e.share.state
                    && matters
                {
                    e.share.state = ShareState::Starting;
                    // The same address, unless another one was chosen.
                    again = Some(spec.port.unwrap_or(port));
                }
                e.share.spec = spec;
            }
            None => all.push(Entry {
                share: Share {
                    spec,
                    state: ShareState::Off,
                },
                server: None,
                version: 0,
            }),
        }
        drop(all);
        self.touch();
        if let Some(port) = again {
            let me = self.clone();
            let start = async move { me.start_at(id, Some(port), By::Person).await };
            self.0.runtime.spawn(start);
        }
        Ok(id)
    }

    /// Forgets a share that is off, and its password.
    pub fn remove(&self, id: ShareId) -> Result<(), ShareError> {
        let off = |e: &Entry| matches!(e.share.state, ShareState::Off | ShareState::Failed(_));
        if self.lock().iter().any(|e| e.share.spec.id == id && off(e)) {
            let forgotten = self.0.secrets.set(&secret(id), None);
            forgotten.map_err(ShareError::Secret)?;
            self.0.store.delete_share(id)?;
            self.lock().retain(|e| e.share.spec.id != id);
            self.touch();
        }
        Ok(())
    }

    pub async fn start(&self, id: ShareId) {
        self.start_at(id, None, By::Person).await;
    }

    /// Shares what failed because there was no network, and tells the new address of this
    /// computer. Must run inside tokio.
    pub fn again(&self) {
        let mut lost = vec![];
        for e in self.lock().iter_mut() {
            match &mut e.share.state {
                ShareState::Failed(why) if is_offline(why) => lost.push(e.share.spec.id),
                ShareState::On { url, port } => *url = address(&e.share.spec, *port),
                _ => {}
            }
        }
        self.touch();
        for id in lost {
            let me = self.clone();
            tokio::spawn(async move { me.start_at(id, None, By::Itself).await });
        }
    }

    /// `port` is where it was before, if it returns there.
    async fn start_at(&self, id: ShareId, port: Option<u16>, by: By) {
        {
            let mut all = self.lock();
            let Some(e) = all.iter_mut().find(|e| e.share.spec.id == id) else {
                return;
            };
            let returning = port.is_some() && e.share.state == ShareState::Starting;
            if !returning && !matches!(e.share.state, ShareState::Off | ShareState::Failed(_)) {
                return;
            }
            e.share.state = ShareState::Starting;
        }
        self.touch();
        // The old rclone may hold the port a little longer.
        let mut tries = if port.is_some() { 8 } else { 1 };
        loop {
            let found = self.lock().iter().find(|e| e.share.spec.id == id).map(|e| {
                let old = e.server.clone();
                (e.share.spec.clone(), e.version, old)
            });
            let Some((spec, version, old)) = found else {
                return;
            };
            // Whoever uses the old one must not keep what the change takes away.
            if let Some(old) = old {
                if let Err(e) = self.end(&old).await {
                    let why =
                        format!("The old share could not be ended and may still be open: {e}");
                    let on = Some(old);
                    return self.set(id, on, ShareState::Failed(why));
                }
                self.set(id, None, ShareState::Starting);
            }
            tries -= 1;
            let (server, state) = match self.serve(&spec, port, by).await {
                Ok((server, port)) => {
                    let url = address(&spec, port);
                    (Some(server), ShareState::On { url, port })
                }
                Err(_) if tries > 0 => {
                    sleep(Duration::from_secs(1)).await;
                    continue;
                }
                Err(e) => (None, ShareState::Failed(e)),
            };
            if let Some(e) = self.lock().iter_mut().find(|e| e.share.spec.id == id) {
                e.server = server;
                if e.version != version {
                    // Changed meanwhile, so that was the old one.
                    tries += 1;
                    continue;
                }
                e.share.state = state;
            }
            return self.touch();
        }
    }

    /// Makes sure that the remote still leads where it did when a person started the share.
    async fn check_places(&self, spec: &ShareSpec, by: By) -> Result<(), String> {
        let now = places::of_folder(&self.0.client, &spec.from).await;
        let now = Some(now.map_err(|e| e.to_string())?);
        if by == By::Itself && spec.places.is_some() && spec.places != now {
            return Err(format!(
                "{} was changed since you shared it, or another rclone configuration is in \
                 use. Start it yourself if that is right.",
                spec.from.root_name()
            ));
        }
        if spec.places != now {
            let mut all = self.lock();
            if let Some(e) = all.iter_mut().find(|e| e.share.spec.id == spec.id)
                && e.share.spec.from == spec.from
            {
                e.share.spec.places = now;
                // Otherwise it is asked again after the next start, which does no harm.
                let _ = self.0.store.save_share(&e.share.spec);
            }
        }
        Ok(())
    }

    async fn serve(
        &self,
        spec: &ShareSpec,
        port: Option<u16>,
        by: By,
    ) -> Result<(String, u16), String> {
        self.check_places(spec, by).await?;
        reach(&self.0.client, &spec.from).await?;
        let _turn = self.0.busy.lock().await;
        let host: IpAddr = match spec.reach {
            Reach::ThisComputer => Ipv4Addr::LOCALHOST.into(),
            Reach::Network => Ipv4Addr::UNSPECIFIED.into(),
        };
        // rclone does not tell which port it took for FTP, so take a free one here.
        let wanted = port.or(spec.port).unwrap_or(0);
        let free = TcpListener::bind((host, wanted)).await;
        let port = free
            .and_then(|l| l.local_addr())
            .map_err(|_| format!("Port {wanted} is in use by another program."))?
            .port();
        let mut body = json!({
            "type": spec.kind.name(),
            "fs": spec.from.full(),
            "addr": SocketAddr::from((host, port)).to_string(),
        });
        // restic's server does not use the cache, and has none of these options.
        if spec.kind != Kind::Restic {
            body["read_only"] = (spec.read_only || spec.kind.only_reads()).into();
            // Nothing waits in a cache, so a device learns whether its file arrived.
            body["vfs_cache_mode"] = "off".into();
            body["dir_cache_time"] = "30s".into();
        }
        if spec.kind == Kind::Dlna {
            body["name"] = format!("Remotarium: {}", spec.from.name()).into();
        } else if !spec.user.is_empty() {
            let (secrets, name) = (self.0.secrets.clone(), secret(spec.id));
            let found = tokio::task::spawn_blocking(move || secrets.get(&name)).await;
            let found = found.map_err(|e| e.to_string())?;
            // Without this, a lost password would open the share to everyone.
            let password =
                found?.ok_or("Its password is gone. Edit the share to set a new one.")?;
            if spec.kind == Kind::S3 {
                if password.contains(',') {
                    return Err("The secret key can't have a comma.".into());
                }
                // A list with one entry, in which a comma separates name and password.
                let password = password.replace('"', "\"\"");
                body["auth_key"] = format!("\"{},{password}\"", spec.user).into();
            } else {
                body["user"] = spec.user.as_str().into();
                body["pass"] = password.into();
            }
        }
        let reply = self.0.client.raw("serve/start", body).await;
        let reply = reply.map_err(|e| match e {
            RcError::Api { message, .. } => reason(&message),
            e => e.to_string(),
        })?;
        let id = reply["id"].as_str().ok_or("rclone gave no answer.")?;
        Ok((id.to_owned(), port))
    }

    pub async fn stop(&self, id: ShareId) -> Result<(), String> {
        let _turn = self.0.busy.lock().await;
        let server = {
            let all = self.lock();
            let found = all.iter().find(|e| e.share.spec.id == id);
            found.and_then(|e| e.server.clone())
        };
        let Some(server) = server else { return Ok(()) };
        self.end(&server).await?;
        self.set(id, None, ShareState::Off);
        Ok(())
    }

    async fn end(&self, server: &str) -> Result<(), String> {
        let body = json!({ "id": server });
        match self.0.client.raw("serve/stop", body).await {
            // It ended on its own.
            Err(RcError::Api { message, .. }) if message.contains("not found") => Ok(()),
            Err(RcError::NotFound(_)) => Ok(()),
            r => r.map(drop).map_err(|e| e.to_string()),
        }
    }

    pub async fn stop_all(&self) {
        let on = self.list().into_iter().filter(|s| s.state.is_on());
        for s in on.collect::<Vec<_>>() {
            let _ = self.stop(s.spec.id).await;
        }
    }

    async fn follow(this: Weak<Inner>, mut daemon: watch::Receiver<DaemonState>) {
        let is_ready = |s: &DaemonState| matches!(s, DaemonState::Ready { .. });
        let mut wanted: Vec<(ShareId, Option<u16>)> = {
            let Some(inner) = this.upgrade() else { return };
            let all = Self(inner).list().into_iter();
            all.filter(|s| s.spec.at_start)
                .map(|s| (s.spec.id, None))
                .collect()
        };
        loop {
            let over = |s: &DaemonState| matches!(s, DaemonState::Failed(_) | DaemonState::Stopped);
            let next = daemon.wait_for(|s| is_ready(s) || over(s)).await;
            let Ok(ready) = next.map(|s| is_ready(&s)) else {
                return;
            };
            let Some(inner) = this.upgrade() else { return };
            if !ready {
                let me = Self(inner);
                for (id, _) in wanted.extract_if(.., |(_, port)| port.is_some()) {
                    let why = "rclone stopped, so this is no longer shared.";
                    me.set(id, None, ShareState::Failed(why.into()));
                }
                drop(me);
                if daemon.wait_for(is_ready).await.is_err() {
                    return;
                }
                continue;
            }
            for (id, port) in wanted.drain(..) {
                let me = Self(inner.clone());
                tokio::spawn(async move { me.start_at(id, port, By::Itself).await });
            }
            drop(inner);
            if daemon.wait_for(|s| !is_ready(s)).await.is_err() {
                return;
            }
            let Some(inner) = this.upgrade() else { return };
            let me = Self(inner);
            for e in me.lock().iter_mut() {
                if let ShareState::On { port, .. } = e.share.state {
                    wanted.push((e.share.spec.id, Some(port)));
                    e.server = None;
                    e.share.state = ShareState::Starting;
                }
            }
            me.touch();
        }
    }

    fn set(&self, id: ShareId, server: Option<String>, state: ShareState) {
        if let Some(e) = self.lock().iter_mut().find(|e| e.share.spec.id == id) {
            (e.server, e.share.state) = (server, state);
        }
        self.touch();
    }
    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.0.shares.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn touch(&self) {
        self.0.changed.send_modify(|n| *n += 1);
    }
}

fn reason(message: &str) -> String {
    let text = message
        .rsplit_once("failed to init server: ")
        .map_or(message, |(_, m)| m);
    text.to_owned()
}

/// What to enter on the other device.
fn address(spec: &ShareSpec, port: u16) -> Option<String> {
    let scheme = match spec.kind {
        Kind::Dlna => return None,
        Kind::Ftp => "ftp",
        Kind::Sftp => "sftp",
        _ => "http",
    };
    let host = match spec.reach {
        Reach::ThisComputer => Ipv4Addr::LOCALHOST.into(),
        Reach::Network => own_address().unwrap_or(Ipv4Addr::LOCALHOST.into()),
    };
    Some(format!("{scheme}://{host}:{port}/"))
}

/// This computer's address in its network. Asks the system for a route; sends nothing.
pub(crate) fn own_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // An address that is reserved for examples.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}
