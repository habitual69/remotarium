//! Finds computers with Remotarium in the same network, with mDNS. Everybody there can read this
//! and could say something false, so it only tells where to try. Who answers is known by its key.
use super::{LinkError, broken, tame};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
};
use tokio::sync::watch;

const SERVICE: &str = "_remotarium._udp.local.";
/// So many letters of a key are enough to tell computers apart.
const LETTERS: usize = 16;

/// Told to the network until this is dropped.
pub struct Announcement {
    daemon: ServiceDaemon,
    name: String,
}

impl Announcement {
    pub fn new(name: &str, key: &str, port: u16, version: u32) -> Result<Self, LinkError> {
        let short = &key[..LETTERS.min(key.len())];
        let version = version.to_string();
        let more = [("name", name), ("version", version.as_str())];
        let host = format!("remotarium-{short}.local.");
        // It follows when the network gives this computer another address.
        let info = ServiceInfo::new(SERVICE, short, &host, "", port, &more[..])
            .map_err(broken)?
            .enable_addr_auto();
        let name = info.get_fullname().to_owned();
        let daemon = ServiceDaemon::new().map_err(broken)?;
        daemon.register(info).map_err(broken)?;
        Ok(Self { daemon, name })
    }

    /// Tells the others that this computer goes.
    pub fn end(&self) {
        let _ = self.daemon.unregister(&self.name);
        let _ = self.daemon.shutdown();
    }
}

impl Drop for Announcement {
    fn drop(&mut self) {
        self.end();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    /// The start of its key.
    pub key: String,
    pub addresses: Vec<SocketAddr>,
}

impl Found {
    pub fn is(&self, key: &str) -> bool {
        self.key.len() == LETTERS && key.starts_with(&self.key)
    }
}

/// Looks around until this is dropped.
pub struct Nearby {
    daemon: ServiceDaemon,
    found: watch::Receiver<Vec<Found>>,
}

impl Nearby {
    /// Needs tokio around it.
    pub fn look() -> Result<Self, LinkError> {
        let daemon = ServiceDaemon::new().map_err(broken)?;
        let events = daemon.browse(SERVICE).map_err(broken)?;
        let (tx, found) = watch::channel(vec![]);
        tokio::spawn(async move {
            let mut all = BTreeMap::new();
            while let Ok(event) = events.recv_async().await {
                match event {
                    ServiceEvent::ServiceResolved(s) => {
                        let port = s.get_port();
                        let mut ips: Vec<_> = s.get_addresses_v4().into_iter().collect();
                        ips.sort();
                        let ips = ips.into_iter().map(IpAddr::V4);
                        let ips = ips.filter(|ip| super::is_near(*ip));
                        let name = s.get_property_val_str("name").unwrap_or("Computer");
                        let full = s.get_fullname();
                        let new = Found {
                            name: tame(name),
                            key: full.split('.').next().unwrap_or_default().into(),
                            addresses: ips.map(|ip| (ip, port).into()).collect(),
                        };
                        all.insert(full.to_owned(), new);
                    }
                    ServiceEvent::ServiceRemoved(_, full) => {
                        all.remove(&full);
                    }
                    _ => continue,
                }
                let now = all.values().filter(|f| !f.addresses.is_empty());
                if tx.send(now.cloned().collect()).is_err() {
                    break;
                }
            }
        });
        Ok(Self { daemon, found })
    }

    pub fn found(&self) -> watch::Receiver<Vec<Found>> {
        self.found.clone()
    }
}

impl Drop for Nearby {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}
