//! Passwords that are kept between starts, in the system's own store.
use std::{
    collections::HashMap,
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
