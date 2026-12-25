//! Actions on files and folders that finish quickly enough not to be queued.
use crate::{
    location::Location,
    safety::{Action, Approved, Item},
};
use rt_rc::{
    Client, RcError,
    types::{About, Entry, Size},
};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, thiserror::Error)]
pub enum FileError {
    #[error("{0}")]
    Name(&'static str),
    #[error("{0} already exists here")]
    Exists(String),
    #[error("this approval was for a different action")]
    WrongApproval,
    #[error(transparent)]
    Rclone(#[from] RcError),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    pub name: String,
    pub error: String,
}

/// What a remote can do, so the interface can hide the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Features {
    pub public_link: bool,
    pub empty_folders: bool,
}

#[derive(Clone)]
pub struct FileOps(pub Client);

impl FileOps {
    pub async fn list(&self, at: &Location) -> Result<Vec<Entry>, RcError> {
        self.0.list(&at.fs, &at.path).await
    }

    pub async fn mkdir(&self, parent: &Location, name: &str) -> Result<(), FileError> {
        check_name(parent, name)?;
        self.must_be_free(parent, name).await?;
        let new = parent.join(name);
        Ok(self.0.operate("mkdir", &new.fs, &new.path).await?)
    }

    pub async fn rename(&self, from: &Location, item: &Item, to: &str) -> Result<(), FileError> {
        check_name(from, to)?;
        if to == item.name {
            return Ok(());
        }
        // rclone would overwrite or merge without asking.
        let only_case = to.to_lowercase() == item.name.to_lowercase();
        if !only_case {
            self.must_be_free(from, to).await?;
        } else if self.list(from).await?.iter().any(|e| e.name == to) {
            // Looking it up by name would find the item itself where case is ignored.
            return Err(FileError::Exists(to.into()));
        }
        let (old, new) = (from.join(&item.name), from.join(to));
        if !item.is_dir {
            let body = json!({ "srcFs": old.fs, "srcRemote": old.path,
                               "dstFs": new.fs, "dstRemote": new.path });
            self.0.raw("operations/movefile", body).await?;
        } else if only_case {
            // rclone calls these two names overlapping, so go through a third.
            let step = from.join(&format!("{to}.renaming"));
            self.must_be_free(from, step.name()).await?;
            self.move_folder(&old, &step).await?;
            if let Err(e) = self.move_folder(&step, &new).await {
                let _ = self.move_folder(&step, &old).await;
                return Err(e.into());
            }
        } else {
            self.move_folder(&old, &new).await?;
        }
        Ok(())
    }

    async fn move_folder(&self, old: &Location, new: &Location) -> Result<(), RcError> {
        let body = json!({ "srcFs": old.full(), "dstFs": new.full(),
                           "createEmptySrcDirs": true, "deleteEmptySrcDirs": true });
        self.0.raw("sync/move", body).await?;
        // Services without a folder move leave the old, now empty folder. Never a full one.
        let _ = self.0.operate("rmdir", &old.fs, &old.path).await;
        Ok(())
    }

    /// Returns what could not be deleted. Stops early only if rclone itself is gone.
    pub async fn delete(&self, approved: Approved) -> Result<Vec<Failure>, FileError> {
        let Action::Delete { from, items, .. } = approved.action() else {
            return Err(FileError::WrongApproval);
        };
        let mut failures = vec![];
        for item in items {
            let at = if item.name.is_empty() {
                from.clone()
            } else {
                from.join(&item.name)
            };
            let op = if item.is_dir { "purge" } else { "deletefile" };
            match self.0.operate(op, &at.fs, &at.path).await {
                Ok(()) => {}
                Err(e @ (RcError::Connection(_) | RcError::Unauthorized)) => return Err(e.into()),
                Err(e) => failures.push(Failure {
                    name: item.name.clone(),
                    error: e.to_string(),
                }),
            }
        }
        Ok(failures)
    }

    pub async fn public_link(&self, at: &Location) -> Result<String, RcError> {
        self.0.public_link(&at.fs, &at.path).await
    }
    pub async fn size(&self, at: &Location) -> Result<Size, RcError> {
        self.0.size(&at.full()).await
    }
    pub async fn about(&self, at: &Location) -> Result<About, RcError> {
        self.0.about(&at.fs).await
    }
    pub async fn features(&self, at: &Location) -> Result<Features, RcError> {
        let f = self.0.info(&at.fs).await?.features;
        let has = |k: &str| f.get(k).copied().unwrap_or(false);
        Ok(Features {
            public_link: has("PublicLink"),
            empty_folders: has("CanHaveEmptyDirectories"),
        })
    }

    async fn must_be_free(&self, parent: &Location, name: &str) -> Result<(), FileError> {
        let at = parent.join(name);
        match self.0.stat(&at.fs, &at.path).await? {
            Some(_) => Err(FileError::Exists(name.into())),
            None => Ok(()),
        }
    }
}

fn check_name(at: &Location, name: &str) -> Result<(), FileError> {
    if name.trim().is_empty() {
        return Err(FileError::Name("Enter a name"));
    }
    if name == "." || name == ".." || name.contains('/') {
        return Err(FileError::Name("Names can't contain / or be . or .."));
    }
    if at.is_local() && cfg!(windows) && name.contains('\\') {
        return Err(FileError::Name("Names can't contain \\"));
    }
    Ok(())
}
