//! Who is paired with this computer.
use crate::secrets::write_private;
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Peer {
    pub name: String,
    /// The key that it proves to have.
    pub key: String,
    /// Where it was the last time.
    pub address: Option<String>,
    pub since: jiff::Timestamp,
}

/// A file with everybody who is known.
pub struct Book {
    path: PathBuf,
    all: Mutex<Vec<Peer>>,
}

impl Book {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let all = match std::fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(e),
        };
        let all = Mutex::new(all);
        Ok(Self { path, all })
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Peer>> {
        self.all.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn list(&self) -> Vec<Peer> {
        self.lock().clone()
    }

    pub fn knows(&self, key: &str) -> bool {
        self.lock().iter().any(|p| p.key == key)
    }

    /// Adds somebody, or replaces what is known about them.
    pub fn add(&self, peer: Peer) -> io::Result<()> {
        self.change(|all| match all.iter_mut().find(|p| p.key == peer.key) {
            Some(p) => *p = peer,
            None => all.push(peer),
        })
    }

    pub fn keep(&self, only: impl Fn(&Peer) -> bool) -> io::Result<()> {
        self.change(|all| all.retain(only))
    }

    /// Nothing changes if it can't be saved.
    fn change(&self, how: impl FnOnce(&mut Vec<Peer>)) -> io::Result<()> {
        let mut all = self.lock();
        let mut new = all.clone();
        how(&mut new);
        if new != *all {
            write_private(&self.path, &serde_json::to_vec_pretty(&new)?)?;
            *all = new;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_is_still_known_the_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.json");
        let peer = |key: &str, name: &str| Peer {
            name: name.into(),
            key: key.into(),
            address: None,
            since: jiff::Timestamp::UNIX_EPOCH,
        };
        let book = Book::open(path.clone()).unwrap();
        book.add(peer("1", "Desk")).unwrap();
        book.add(peer("2", "Laptop")).unwrap();
        book.add(peer("1", "New name")).unwrap();
        let again = Book::open(path.clone()).unwrap();
        assert_eq!(again.list(), [peer("1", "New name"), peer("2", "Laptop")]);
        again.keep(|p| p.key != "2").unwrap();
        assert!(!Book::open(path.clone()).unwrap().knows("2"));
        // A broken file must not look as if nobody was paired.
        std::fs::write(&path, "nonsense").unwrap();
        assert!(Book::open(path).is_err());
    }
}
