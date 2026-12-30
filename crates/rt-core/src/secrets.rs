//! Passwords that are kept between starts, in the system's own store.
use std::{
    collections::HashMap,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

/// May ask the person to unlock the store, so never call this from the interface.
pub trait Secrets: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    /// `None` forgets it.
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String>;
}

#[cfg(not(target_os = "android"))]
/// Windows Credential Manager, macOS Keychain or the Linux Secret Service.
pub struct System;

#[cfg(not(target_os = "android"))]
impl Secrets for System {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        let entry = keyring::Entry::new("Remotarium", name).map_err(|e| e.to_string())?;
        match entry.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        let entry = keyring::Entry::new("Remotarium", name).map_err(|e| e.to_string())?;
        let done = match value {
            Some(v) => entry.set_password(v),
            None => entry.delete_credential(),
        };
        match done {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Forgets everything at the end. For portable use, which leaves nothing on the computer.
#[derive(Default)]
pub struct Session(Mutex<HashMap<String, String>>);

impl Secrets for Session {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(all.get(name).cloned())
    }
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match value {
            Some(v) => all.insert(name.into(), v.into()),
            None => all.remove(name),
        };
        Ok(())
    }
}

/// Writes a file that nobody but this user can read, and never half of it.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    // Closed to others from the start.
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map(drop).map_err(|e| e.error)
}

/// For servers, which have no store of passwords. Only the user that the service runs as can
/// read the file, and that user can use all remotes anyway.
pub struct File {
    path: PathBuf,
    /// One change at a time.
    lock: Mutex<()>,
}

impl File {
    pub fn new(path: PathBuf) -> Self {
        let lock = Mutex::default();
        Self { path, lock }
    }

    fn read(&self) -> Result<HashMap<String, String>, String> {
        match std::fs::read(&self.path) {
            Ok(text) => serde_json::from_slice(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(HashMap::new()),
            Err(e) => Err(e.to_string()),
        }
    }
}

impl Secrets for File {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.read()?.remove(name))
    }
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        let _one = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = self.read()?;
        match value {
            Some(v) => all.insert(name.into(), v.into()),
            None => all.remove(name),
        };
        let text = serde_json::to_vec(&all).map_err(|e| e.to_string())?;
        write_private(&self.path, &text).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_secrets_for_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.json");
        let one = File::new(path.clone());
        assert_eq!(one.get("a"), Ok(None));
        one.set("a", Some("1")).unwrap();
        one.set("b", Some("2")).unwrap();
        one.set("a", None).unwrap();
        let again = File::new(path.clone());
        assert_eq!(again.get("a"), Ok(None));
        assert_eq!(again.get("b"), Ok(Some("2".into())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Never overwritten if it can't be understood.
        std::fs::write(&path, "broken").unwrap();
        assert!(again.set("c", Some("3")).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"broken");
    }
}
