//! Remotes that come from another device or a file.
use crate::{Engine, Fault, Result, away, names::Settings};
use rt_core::{
    cli::{Password, Rclone},
    handover::{Receiver, Remotes, is_local, merge},
};
use std::{io::Write, path::Path, sync::Arc};

/// Remotes that are not added yet.
#[derive(uniffi::Object)]
pub struct Parcel {
    remotes: Remotes,
    /// Folders of the computer they come from.
    useless: Vec<String>,
    /// Names that this device has already.
    taken: Vec<String>,
}

#[uniffi::export]
impl Parcel {
    pub fn names(&self) -> Vec<String> {
        self.remotes.keys().cloned().collect()
    }
    pub fn useless(&self) -> Vec<String> {
        self.useless.clone()
    }
    pub fn taken(&self) -> Vec<String> {
        self.taken.clone()
    }
}

/// Listens until it is dropped.
#[derive(uniffi::Object)]
pub struct Mailbox {
    receiver: Arc<Receiver>,
    engine: Arc<Engine>,
}

#[uniffi::export]
impl Mailbox {
    pub fn code(&self) -> String {
        self.receiver.code()
    }
    /// `None` without a network.
    pub fn address(&self) -> Option<String> {
        self.receiver.address()
    }
    /// Waits for someone with the code.
    pub async fn receive(&self) -> Result<Arc<Parcel>> {
        let receiver = self.receiver.clone();
        let remotes = away(async move { receiver.receive().await.map_err(Fault::new) }).await?;
        self.engine.parcel(remotes).await
    }
}

#[uniffi::export]
impl Engine {
    /// Opens the door for one delivery.
    pub async fn receiver(self: Arc<Self>) -> Result<Arc<Mailbox>> {
        let receiver = away(async { Receiver::open().await.map_err(Fault::new) }).await?;
        Ok(Arc::new(Mailbox {
            receiver: Arc::new(receiver),
            engine: self,
        }))
    }

    /// Reads an `rclone.conf`. Says [`Fault::Locked`] if it needs a password.
    pub async fn open_config(&self, path: String, password: Option<String>) -> Result<Arc<Parcel>> {
        let rclone = self.rclone.clone();
        let remotes = away(async move { read(&rclone, Path::new(&path), password).await }).await?;
        if remotes.is_empty() {
            return Err(Fault::new("there are no remotes in this file"));
        }
        self.parcel(remotes).await
    }

    /// Adds the remotes. Those with a name that is taken only if `replace` is set.
    pub async fn accept(&self, parcel: Arc<Parcel>, replace: bool) -> Result<()> {
        let rclone = self.rclone.clone();
        let (client, streams) = (self.client(), self.streams());
        away(async move {
            let old = client.dump_config().await?;
            let mut new = parcel.remotes.clone();
            if !replace {
                new.retain(|name, _| !old.contains_key(name));
            }
            let file = rclone.config.clone();
            let file = file.ok_or_else(|| Fault::new("there is no place for remotes"))?;
            // Never half a file, not even if the power goes.
            let half = file.with_extension("new");
            let write = || {
                let mut f = std::fs::File::create(&half)?;
                f.write_all(merge(old, new).as_bytes())?;
                f.sync_all()?;
                drop(f);
                std::fs::rename(&half, &file)
            };
            write().map_err(Fault::new)?;
            let _ = client.raw("fscache/clear", Default::default()).await;
            streams.renew().await;
            Ok(())
        })
        .await
    }
}

impl Engine {
    async fn parcel(&self, mut remotes: Remotes) -> Result<Arc<Parcel>> {
        let mut useless = vec![];
        remotes.retain(|name, settings: &mut Settings| {
            let of_use = !is_local(settings);
            if !of_use {
                useless.push(name.clone());
            }
            of_use
        });
        let have = self.remotes().await?;
        let is_taken = |n: &&String| have.iter().any(|r| r.name == **n);
        Ok(Arc::new(Parcel {
            taken: remotes.keys().filter(is_taken).cloned().collect(),
            remotes,
            useless,
        }))
    }
}

async fn read(rclone: &Rclone, path: &Path, password: Option<String>) -> Result<Remotes> {
    let text = tokio::fs::read(path).await.map_err(Fault::new)?;
    let text = String::from_utf8_lossy(&text);
    let locked = text.lines().any(|l| l.starts_with("RCLONE_ENCRYPT_V"));
    if locked && password.is_none() {
        return Err(Fault::Locked { wrong: false });
    }
    let config_password = Password::default();
    config_password.set(password);
    let rclone = Rclone {
        config: Some(path.to_owned()),
        config_password,
        ..rclone.clone()
    };
    let mut command = rclone.command();
    let out = command.args(["config", "dump"]).output().await;
    let out = out.map_err(Fault::new)?;
    if !out.status.success() {
        return Err(match locked {
            true => Fault::Locked { wrong: true },
            false => Fault::new("this is not a file of rclone"),
        });
    }
    serde_json::from_slice(&out.stdout).map_err(|_| Fault::new("this is not a file of rclone"))
}
