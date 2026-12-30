//! The side that others connect to.
use super::{
    Announcement, Answer, Book, Hello, Identity, Link, LinkError, PATIENCE, PORT, PROOF_PATIENCE,
    Peer, SHORT, broken, hear, is_near, key_at, own_name, proofs, same, say_as, server_config,
    tame, trust,
};
use crate::{handover, shares::own_address};
use quinn::{Connection, Endpoint, Incoming};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Semaphore, mpsc},
    time::timeout,
};

/// How long a code counts.
pub const OPEN: Duration = Duration::from_secs(10 * 60);
const TRIES: u8 = 5;
/// Who are not known yet, at the same time.
const STRANGERS: usize = 16;
/// Of those, from one address. So one computer alone can't keep everybody else out.
const FROM_ONE: usize = 4;
/// For the first words, which need no work.
const HELLO: Duration = Duration::from_secs(5);

/// Somebody who may use everything here.
pub type Guest = Link;

pub struct How {
    pub port: u16,
    /// Tells the network that this computer is here.
    pub announce: bool,
    pub version: u32,
}

/// A code that lets one new device in.
struct Door {
    code: String,
    until: Instant,
    tries: u8,
}

pub struct Host {
    endpoint: Endpoint,
    version: u32,
    name: String,
    key: String,
    devices: Book,
    door: Mutex<Option<Door>>,
    /// Each proof takes a lot of memory, so there is one at a time.
    proving: Semaphore,
    here: Mutex<Vec<(String, Connection)>>,
    announcement: Option<Announcement>,
}

impl Host {
    /// Needs tokio around it. Whoever connects and is known comes out of the receiver.
    pub fn open(data: &Path, how: How) -> Result<(Arc<Self>, mpsc::Receiver<Guest>), LinkError> {
        let me = Identity::open(data).map_err(broken)?;
        let at = SocketAddr::from((Ipv4Addr::UNSPECIFIED, how.port));
        let endpoint = Endpoint::server(server_config(&me)?, at)
            .map_err(|e| LinkError::Port(how.port, e.to_string()))?;
        let port = endpoint.local_addr().map_err(broken)?.port();
        let (name, key) = (own_name(), me.name());
        // Without it the address still works.
        let announcement = how
            .announce
            .then(|| Announcement::new(&name, &key, port, how.version).ok())
            .flatten();
        let host = Arc::new(Self {
            endpoint,
            version: how.version,
            name,
            key,
            devices: Book::open(data.join("devices.json")).map_err(broken)?,
            door: Mutex::default(),
            proving: Semaphore::new(1),
            here: Mutex::default(),
            announcement,
        });
        let (tx, rx) = mpsc::channel(4);
        tokio::spawn(host.clone().serve(tx));
        Ok((host, rx))
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn port(&self) -> u16 {
        self.endpoint.local_addr().map_or(PORT, |a| a.port())
    }
    /// For typing it elsewhere. `None` without a network.
    pub fn address(&self) -> Option<String> {
        let ip = own_address()?;
        Some(match self.port() {
            PORT => ip.to_string(),
            port => format!("{ip}:{port}"),
        })
    }

    pub fn devices(&self) -> Vec<Peer> {
        self.devices.list()
    }

    /// Shuts out devices, also those that are connected now.
    pub fn forget(&self, which: impl Fn(&str) -> bool) -> io::Result<()> {
        let kept = self.devices.keep(|p| !which(&p.key));
        // Also if that could not be saved.
        for (_, c) in lock(&self.here).iter().filter(|(key, _)| which(key)) {
            c.close(0_u32.into(), b"");
        }
        kept
    }

    /// Lets one new device in, for some minutes. Returns the code for it, as `ABCD-EFGH-JKLM`.
    pub fn let_in(&self) -> Result<String, LinkError> {
        let code = handover::new_code().map_err(broken)?;
        let shown = handover::spelled(&code);
        *lock(&self.door) = Some(Door {
            code,
            until: Instant::now() + OPEN,
            tries: 0,
        });
        Ok(shown)
    }

    pub fn is_open(&self) -> bool {
        let door = lock(&self.door);
        door.as_ref().is_some_and(|d| d.until > Instant::now())
    }

    pub fn close(&self) {
        self.endpoint.close(0_u32.into(), b"");
        if let Some(a) = &self.announcement {
            a.end();
        }
    }

    async fn serve(self: Arc<Self>, tx: mpsc::Sender<Guest>) {
        let strangers = Arc::new(Semaphore::new(STRANGERS));
        let from: Arc<Mutex<Vec<IpAddr>>> = Arc::default();
        while let Some(incoming) = self.endpoint.accept().await {
            if !is_near(incoming.remote_address().ip()) {
                incoming.ignore();
                continue;
            }
            let ip = incoming.remote_address().ip();
            let many = lock(&from).iter().filter(|i| **i == ip).count() >= FROM_ONE;
            let place = strangers.clone().try_acquire_owned();
            let Some(place) = place.ok().filter(|_| !many) else {
                incoming.refuse();
                continue;
            };
            lock(&from).push(ip);
            let (host, tx, from) = (self.clone(), tx.clone(), from.clone());
            tokio::spawn(async move {
                let greeted = timeout(PROOF_PATIENCE, host.greet(incoming)).await;
                {
                    let mut from = lock(&from);
                    let at = from.iter().position(|i| *i == ip);
                    at.map(|at| from.swap_remove(at));
                }
                drop(place);
                if let Ok(Ok(guest)) = greeted {
                    host.remember(&guest);
                    let _ = tx.send(guest).await;
                }
            });
        }
    }

    fn remember(&self, guest: &Guest) {
        let mut here = lock(&self.here);
        here.retain(|(_, c)| c.close_reason().is_none());
        here.push((guest.peer.key.clone(), guest.connection.clone()));
        // Forgotten while it was being welcomed.
        if !self.devices.knows(&guest.peer.key) {
            guest.close();
        }
    }

    async fn greet(&self, incoming: Incoming) -> Result<Guest, LinkError> {
        let connecting = incoming.accept().map_err(broken)?;
        let connection = timeout(HELLO, connecting).await.map_err(broken)?;
        let connection = connection.map_err(broken)?;
        let key = key_at(&connection)?;
        // A caller with a code works on its proof first, which takes a moment on a slow computer.
        let first = async {
            let (send, mut recv) = connection.accept_bi().await.map_err(broken)?;
            let hello = hear(&mut recv, SHORT).await?;
            Ok::<_, LinkError>((send, hello))
        };
        let (mut send, hello) = timeout(PATIENCE, first).await.map_err(broken)??;
        let hello: Hello = serde_json::from_slice(&hello).map_err(broken)?;
        let peer = Peer {
            name: tame(&hello.name),
            key,
            address: Some(connection.remote_address().ip().to_string()),
            since: jiff::Timestamp::now(),
        };
        let answer = self.answer(&connection, &hello, &peer).await?;
        if matches!(answer, Answer::Welcome { .. }) {
            trust(&connection);
        }
        say_as(&mut send, &answer).await?;
        let _ = send.finish();
        if !matches!(answer, Answer::Welcome { .. }) {
            // Closing at once would cut off the answer.
            let _ = timeout(Duration::from_secs(2), connection.closed()).await;
            connection.close(0_u32.into(), b"");
            return Err(LinkError::Unpaired);
        }
        Ok(Link { connection, peer })
    }

    async fn answer(
        &self,
        connection: &Connection,
        hello: &Hello,
        peer: &Peer,
    ) -> Result<Answer, LinkError> {
        let name = self.name.clone();
        if hello.version != self.version {
            let version = self.version;
            return Ok(Answer::OtherVersion { version, name });
        }
        let Some(shown) = &hello.proof else {
            return Ok(match self.devices.knows(&peer.key) {
                true => Answer::Welcome { name, proof: None },
                false => Answer::Unpaired,
            });
        };
        let _one = self.proving.acquire().await.map_err(broken)?;
        // Counted before it is looked at, so nobody gets a try for free.
        let code = {
            let mut door = lock(&self.door);
            let open = door.as_mut().filter(|d| d.until > Instant::now());
            let Some(d) = open.filter(|d| d.tries < TRIES) else {
                return Ok(Answer::Closed);
            };
            d.tries += 1;
            d.code.clone()
        };
        let [theirs, mine] = proofs(connection, &code).await?;
        if !same(&theirs, shown) {
            return Ok(Answer::WrongCode);
        }
        // It works once.
        lock(&self.door).take_if(|d| d.code == code);
        self.devices.add(peer.clone()).map_err(broken)?;
        let proof = Some(mine);
        Ok(Answer::Welcome { name, proof })
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
