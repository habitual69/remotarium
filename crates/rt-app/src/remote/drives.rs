//! The drives of the computer that somebody sits at, as a remote of the one without a window.
//!
//! rclone serves them on the first computer, with a password and only to programs there. The
//! second one has a port of its own that leads to it, and a remote in its rclone settings for that
//! port. So everything works with them that works with any remote, also by schedule, while
//! Remotarium runs on both.
use super::{
    client::reach,
    port::{Way, join},
    server::{Event, ask},
    talk::{Here, Say, There},
};
use crate::{
    dialogs::Dialog,
    pane::{Listing, Side},
    state::{Screen, State, sentence},
};
use quinn::{RecvStream, SendStream};
use rt_core::rc::Client;
use rt_core::{
    daemon::{DaemonState, secret},
    link::{Book, Caller, Link, LinkError, Nearby, Peer, hear_as, say_as},
    location::Location,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    net::Ipv4Addr,
    sync::{Arc, Mutex, mpsc::Sender},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{oneshot, watch},
    task::JoinSet,
};

/// Who may use the drives of this computer: a key, and the password for it.
const LENT_KEY: &str = "lent_drives";
/// Whose drives are remotes here.
const GUESTS_KEY: &str = "guest_drives";
const USER: &str = "remotarium";

/// What this computer gives to others.
#[derive(Default)]
pub struct Lent {
    passwords: Option<BTreeMap<String, String>>,
    work: Vec<Work>,
}

/// Ends when dropped.
struct Work {
    key: String,
    engine: u64,
    drives: String,
    _on: oneshot::Sender<()>,
}

impl State {
    fn lent(&mut self) -> &mut BTreeMap<String, String> {
        let store = &self.store;
        self.links.lent.passwords.get_or_insert_with(|| {
            let saved = store.setting(LENT_KEY).ok().flatten();
            saved
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        })
    }
    fn save_lent(&mut self) {
        let text = serde_json::to_string(self.lent()).expect("only plain values");
        if let Err(e) = self.store.set_setting(LENT_KEY, Some(&text)) {
            self.complain(e.to_string());
        }
    }

    /// Those that may use the drives of this computer.
    pub fn lends_to(&mut self) -> Vec<String> {
        self.lent().keys().cloned().collect()
    }

    /// The other computer would like to use the drives of this one. Only the person here decides.
    pub(super) fn ask_to_lend(&mut self, key: String, name: String) {
        if self.lent().contains_key(&key) {
            // Allowed before, so it is only late. This tries again at once.
            return self.links.lent.work.retain(|w| w.key != key);
        }
        self.show(Dialog::Lend { key, name });
    }

    pub fn lend(&mut self, key: String) {
        match secret() {
            Ok(password) => {
                self.lent().insert(key, password);
                self.save_lent();
            }
            Err(e) => self.complain(e.to_string()),
        }
    }

    pub fn stop_lending(&mut self, key: &str) {
        if self.lent().remove(key).is_some() {
            self.save_lent();
        }
        self.links.lent.work.retain(|w| w.key != key);
    }

    /// Keeps up what was allowed. Called on every frame.
    pub(super) fn tick_drives(&mut self) {
        if self.is_headless() || self.lent().is_empty() && self.links.lent.work.is_empty() {
            return;
        }
        let ready = matches!(self.daemon_state(), Some(DaemonState::Ready { .. }));
        let drives = whole(&self.places.local).filter(|_| ready && self.places.loaded);
        let (Some(drives), Some(core)) = (drives, self.core()) else {
            return self.links.lent.work.clear();
        };
        let client = core.client.clone();
        let engine = self.engine;
        let work = &mut self.links.lent.work;
        work.retain(|w| w.engine == engine && w.drives == drives);
        let mut new = self.lent().clone();
        new.retain(|key, _| !self.links.lent.work.iter().any(|w| w.key == *key));
        for (key, password) in new {
            let Ok((book, caller)) = self.prepare_links() else {
                return;
            };
            let Some(peer) = book.list().into_iter().find(|p| p.key == key) else {
                // No longer paired.
                self.stop_lending(&key);
                continue;
            };
            let (on, off) = oneshot::channel::<()>();
            let loan = Loan {
                client: client.clone(),
                drives: drives.clone(),
                password,
                served: Mutex::default(),
            };
            self.links.lent.work.push(Work {
                key,
                engine,
                drives: drives.clone(),
                _on: on,
            });
            let tasks = self.tasks.clone();
            self.tasks.run(async move {
                let name = peer.name.clone();
                let complain = move |e: LinkError| {
                    let text = format!("{name} can't use the drives of this computer: {e}");
                    tasks.send(move |s: &mut State| s.complain(sentence(&text)));
                };
                tokio::select! {
                    () = loan.keep(peer, &book, &caller, complain) => {}
                    _ = off => {}
                }
                loan.end().await;
                |_: &mut State| {}
            });
        }
    }
}

/// Everything of this computer, for rclone. Windows has no place that holds all drives.
fn whole(local: &[Location]) -> Option<String> {
    if !cfg!(windows) {
        return Some("/".into());
    }
    let mut all: Vec<_> = local
        .iter()
        .filter_map(|l| l.fs.strip_suffix(":/"))
        .filter(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_alphabetic())
        .map(|d| format!("{d}={d}:/"))
        .collect();
    all.sort();
    all.dedup();
    (!all.is_empty()).then(|| format!(":combine,upstreams=\"{}\":", all.join(" ")))
}

struct Loan {
    client: Client,
    drives: String,
    password: String,
    /// What rclone calls its server.
    served: Mutex<Option<String>>,
}

impl Loan {
    /// Stays connected, and comes back after every break.
    async fn keep(&self, peer: Peer, book: &Book, caller: &Caller, complain: impl Fn(LinkError)) {
        let nearby = Nearby::look().ok();
        let mut found = match &nearby {
            Some(n) => n.found(),
            None => watch::channel(vec![]).1,
        };
        // It may only be starting, so the first tries are not worth a word.
        let (mut pause, mut failed) = (1, 0);
        loop {
            // The window may have found it somewhere else meanwhile.
            let known = book.list().into_iter().find(|p| p.key == peer.key);
            let address = known.and_then(|p| p.address);
            let near = found.borrow_and_update().clone();
            match reach(&address, &near, caller, &peer.key).await {
                Ok(link) => {
                    let mut worked = false;
                    let r = self.give(&link, &mut worked).await;
                    link.close();
                    self.end().await;
                    if worked {
                        (pause, failed) = (1, 0);
                    } else if let Err(e @ LinkError::There(_)) = r {
                        failed += 1;
                        if failed == 4 {
                            complain(e);
                        }
                    }
                }
                Err(LinkError::Unpaired) => return,
                Err(_) => {}
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(pause)) => {}
                Ok(()) = found.changed() => {}
            }
            pause = (pause * 2).min(30);
        }
    }

    /// Until the connection or our rclone ends.
    async fn give(&self, link: &Link, worked: &mut bool) -> Result<(), LinkError> {
        // Nobody else can sign in: without an empty list it would also take the keys for SSH.
        let body = json!({ "type": "sftp", "fs": self.drives, "addr": "127.0.0.1:0",
                           "user": USER, "pass": self.password, "authorized_keys": "",
                           "dir_cache_time": "1s" });
        let here = |e: &str| LinkError::There(format!("rclone: {e}"));
        let reply = self.client.raw("serve/start", body).await;
        let reply = reply.map_err(|e| here(&e.to_string()))?;
        *self.served.lock().unwrap_or_else(|e| e.into_inner()) =
            reply["id"].as_str().map(str::to_owned);
        let at = reply["addr"].as_str().ok_or_else(|| here("no address"))?;

        let password = self.password.clone();
        let (_send, mut recv) = link.open(&There::Drives { password }, 0).await?;
        hear_as::<Result<(), String>>(&mut recv)
            .await?
            .map_err(LinkError::There)?;
        *worked = true;
        let mut all = JoinSet::new();
        loop {
            match link.accept::<Here>().await {
                Ok((Here::Drives, send, recv)) => {
                    let stream = TcpStream::connect(at).await;
                    let stream = stream.map_err(|e| here(&e.to_string()))?;
                    all.spawn(join(stream, send, recv));
                }
                // Nothing else belongs in this connection.
                Ok(_) => {}
                Err(e) if link.connection.close_reason().is_some() => return Err(e),
                Err(_) => {}
            }
            while all.try_join_next().is_some() {}
        }
    }

    async fn end(&self) {
        let id = self.served.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(id) = id {
            let _ = self.client.raw("serve/stop", json!({ "id": id })).await;
        }
    }
}

/// A computer whose drives are a remote here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Guest {
    pub remote: String,
    port: u16,
    password: String,
}

/// The drives of others.
#[derive(Default)]
pub struct Guests {
    all: BTreeMap<String, Guest>,
    /// Those that are connected now.
    here: Vec<String>,
    /// Where to open them once they are.
    wants: Option<Side>,
}

impl Guests {
    pub(super) fn open(store: &rt_core::store::Store) -> Self {
        let saved = store.setting(GUESTS_KEY).ok().flatten();
        let all = saved.and_then(|s| serde_json::from_str(&s).ok());
        Self {
            all: all.unwrap_or_default(),
            ..Self::default()
        }
    }
}

/// The ports that lead to the drives of each device.
#[derive(Clone, Default)]
pub(super) struct Doors(Arc<Mutex<HashMap<String, Way>>>);

impl State {
    /// Whether this remote is the computer of somebody who is paired.
    pub fn is_guest(&self, remote: &str) -> bool {
        let far = self.far.as_ref();
        far.is_some_and(|f| f.guests.all.values().any(|g| g.remote == remote))
    }

    /// What to say about a folder of a computer that is not connected now.
    pub(crate) fn guest_is_away(&self, at: &Location) -> Option<String> {
        let guests = &self.far.as_ref()?.guests;
        let name = at.root_name();
        let mut all = guests.all.iter();
        let (key, _) = all.find(|(_, g)| !at.is_local() && g.remote == name)?;
        (!guests.here.contains(key)).then(|| {
            format!(
                "{name} isn't connected. Start Remotarium there, then this folder opens by itself."
            )
        })
    }

    /// The computer with the window, if its drives are not here yet.
    pub fn drives_to_ask_for(&self) -> Option<&str> {
        let peer = &self.visitor()?.link.peer;
        let here = &self.far.as_ref()?.guests.here;
        (!here.contains(&peer.key)).then_some(peer.name.as_str())
    }

    /// Asks the person with the window for the drives of that computer, to open them on `side`.
    pub fn ask_for_drives(&mut self, side: Side) {
        if let Some(far) = &mut self.far
            && let Some(v) = &far.visitor
        {
            far.guests.wants = Some(side);
            v.say(&Say::Drives);
        }
    }

    fn guest_came(&mut self, key: String, guest: Guest) {
        let Some(far) = &mut self.far else { return };
        far.guests.here.push(key.clone());
        let wants = far.guests.wants.take();
        let at = Location::remote(&guest.remote);
        let remote = guest.remote.clone();
        if far.guests.all.get(&key) != Some(&guest) {
            far.guests.all.insert(key, guest);
            let text = serde_json::to_string(&far.guests.all).expect("only plain values");
            if let Err(e) = self.store.set_setting(GUESTS_KEY, Some(&text)) {
                self.complain(e.to_string());
            }
        }
        self.load_places();
        let tabs = self.panes.iter_mut().flat_map(|p| &mut p.tabs);
        let failed = tabs.filter(|t| {
            let here = t.at.as_ref().is_some_and(|a| a.root_name() == remote);
            here && matches!(t.listing, Listing::Failed(_))
        });
        for load in failed.map(|t| t.refresh()).collect::<Vec<_>>() {
            self.load(load);
        }
        if let Some(side) = wants {
            self.screen = Screen::Files;
            self.open(side, Some(at));
        }
    }

    fn guest_left(&mut self, key: &str) {
        if let Some(far) = &mut self.far {
            let here = &mut far.guests.here;
            here.iter()
                .position(|k| k == key)
                .map(|at| here.swap_remove(at));
        }
    }
}

/// Answers a [`There::Drives`].
pub(super) async fn host(
    link: Link,
    password: String,
    mut send: SendStream,
    _recv: RecvStream,
    tx: Sender<Event>,
    doors: Doors,
) -> Result<(), LinkError> {
    let key = link.peer.key.clone();
    let r = arrive(&link, password, &tx, &doors).await;
    let came = match r {
        Ok(guest) => {
            let key = key.clone();
            ask(&tx, move |s| s.guest_came(key, guest)).await;
            true
        }
        Err(ref e) => {
            say_as(&mut send, &Err::<(), _>(e)).await?;
            false
        }
    };
    if came {
        say_as(&mut send, &Ok::<(), String>(())).await?;
        link.connection.closed().await;
        ask(&tx, move |s| s.guest_left(&key)).await;
    } else {
        let _ = send.finish();
        let _ = send.stopped().await;
    }
    Ok(())
}

async fn arrive(
    link: &Link,
    password: String,
    tx: &Sender<Event>,
    doors: &Doors,
) -> Result<Guest, String> {
    let key = link.peer.key.clone();
    let about = ask(tx, move |s| {
        let guests = s.far.as_ref().map(|f| f.guests.all.clone());
        (s.core().cloned(), guests.unwrap_or_default())
    });
    let (core, guests) = about.await.ok_or("it is ending")?;
    let core = core.ok_or("rclone is not ready there")?;
    let old = guests.get(&key).cloned();

    let lock = || doors.0.lock().unwrap_or_else(|e| e.into_inner());
    // The same device, before its connection broke.
    drop(lock().remove(&key));
    let mut wish = old.as_ref().map_or(0, |g| g.port);
    let mut tries = 10;
    let listener = loop {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, wish)).await {
            Ok(l) => break l,
            Err(e) if wish == 0 => return Err(e.to_string()),
            // The one before needs a moment to let go of it.
            Err(_) if tries > 0 => tokio::time::sleep(Duration::from_millis(100)).await,
            Err(_) => wish = 0,
        }
        tries -= 1;
    };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();

    let text = |t: &str| t.to_owned();
    let settings = [
        ("type", text("sftp")),
        ("host", text("127.0.0.1")),
        ("port", port.to_string()),
        ("user", text(USER)),
        // Otherwise rclone would try this out, and write it down by itself.
        ("shell_type", text("unix")),
        ("md5sum_command", text("md5sum")),
        ("sha1sum_command", text("sha1sum")),
    ];
    let settings = settings.map(|(k, v)| (text(k), v)).into();
    let known = old.filter(|g| g.password == password);
    let remote = core
        .remotes
        .take_guest(
            guests.get(&key).map(|g| g.remote.as_str()),
            &link.peer.name,
            settings,
            &password,
            known.is_some(),
        )
        .await
        .map_err(|e| e.to_string())?;

    let to = link.clone();
    let task = tokio::spawn(async move {
        // They end with this.
        let mut all = JoinSet::new();
        loop {
            let stream = tokio::select! {
                got = listener.accept() => match got {
                    Ok((stream, _)) => stream,
                    Err(_) => break,
                },
                _ = to.connection.closed() => break,
            };
            while all.try_join_next().is_some() {}
            let to = to.clone();
            all.spawn(async move {
                if let Ok((send, recv)) = to.open(&Here::Drives, 0).await {
                    join(stream, send, recv).await;
                }
            });
        }
    });
    lock().insert(key, Way::new(task.abort_handle()));
    Ok(Guest {
        remote,
        port,
        password,
    })
}
