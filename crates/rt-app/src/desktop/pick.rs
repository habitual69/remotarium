//! Asks the person for a file, on the computer that it belongs to.
//!
//! With a window of our own all of it is this computer. Without one, files that the person has
//! come over the network, and programs and folders for the engine are chosen inside the app.
use crate::{
    remote::{parcel, server::Incoming, talk::Here},
    state::State,
};
use quinn::{RecvStream, SendStream};
use rt_core::link::{hear_as, say};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// What the person reads in the system's own dialog.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Want {
    pub title: String,
    /// Suggested for a new file.
    pub name: Option<String>,
    /// Only files with one ending: what they are, and the ending.
    pub kind: Option<(String, String)>,
}

impl Want {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
    pub fn only(mut self, what: &str, ending: &str) -> Self {
        self.kind = Some((what.into(), ending.into()));
        self
    }

    fn dialog(self) -> rfd::AsyncFileDialog {
        let mut d = rfd::AsyncFileDialog::new().set_title(self.title);
        if let Some(name) = self.name {
            d = d.set_file_name(name);
        }
        if let Some((what, ending)) = self.kind {
            d = d.add_filter(what, &[ending]);
        }
        d
    }

    /// With the system's dialog of this computer.
    pub async fn open(self, many: bool) -> Vec<PathBuf> {
        let d = self.dialog();
        let files = match many {
            true => d.pick_files().await.unwrap_or_default(),
            false => d.pick_file().await.into_iter().collect(),
        };
        files.iter().map(|f| f.path().to_path_buf()).collect()
    }
    pub async fn save(self) -> Option<PathBuf> {
        let file = self.dialog().save_file().await;
        file.map(|f| f.path().to_path_buf())
    }
}

/// Where the person wants a new file.
pub enum Place {
    Here(PathBuf),
    /// The file with this name, on the computer with the window.
    There(String, SendStream, RecvStream),
}

impl Place {
    /// Writes the file. Returns what to call it.
    pub async fn write(self, text: &[u8]) -> Result<String, String> {
        match self {
            Self::Here(path) => {
                let written = tokio::fs::write(&path, text).await;
                written.map_err(|e| e.to_string())?;
                Ok(path.display().to_string())
            }
            Self::There(name, mut send, mut recv) => {
                say(&mut send, text).await.map_err(|e| e.to_string())?;
                let error: Option<String> = hear_as(&mut recv).await.map_err(|e| e.to_string())?;
                error.map_or(Ok(name), Err)
            }
        }
    }
}

/// What to do with the choice.
pub type Then = Box<dyn FnOnce(&mut State, PathBuf) + Send>;

impl State {
    /// Asks for files of the person. Nothing happens if there are none.
    pub fn ask_files(
        &self,
        want: Want,
        many: bool,
        then: impl FnOnce(&mut Self, Vec<PathBuf>) + Send + 'static,
    ) {
        let link = self.visitor().map(|v| v.link.clone());
        let headless = self.is_headless();
        let folder = headless.then(|| Incoming::new(&self.data));
        self.tasks.run(async move {
            let got = match (link, &folder) {
                (None, None) => Ok(want.open(many).await),
                (None, Some(_)) => Ok(vec![]),
                (Some(_), None) => Ok(vec![]),
                (Some(link), Some(folder)) => {
                    let got = async {
                        let ask = Here::Pick { want, many };
                        let (_send, mut recv) = link.open(&ask, 0).await?;
                        parcel::receive(&mut recv, &folder.0).await
                    };
                    got.await
                }
            };
            move |s: &mut Self| {
                match got {
                    Ok(files) if files.is_empty() => {}
                    Ok(files) => then(s, files),
                    Err(e) => s.complain(format!("The files did not arrive: {e}")),
                }
                drop(folder);
            }
        });
    }

    /// Asks where the person wants to save something.
    pub fn ask_place(&self, want: Want, then: impl FnOnce(&mut Self, Place) + Send + 'static) {
        let link = self.visitor().map(|v| v.link.clone());
        let headless = self.is_headless();
        self.tasks.run(async move {
            let place = match link {
                None if headless => None,
                None => want.save().await.map(Place::Here),
                Some(link) => {
                    let asked = async {
                        let (send, mut recv) = link.open(&Here::Save(want), 0).await.ok()?;
                        let name: Option<String> = hear_as(&mut recv).await.ok()?;
                        Some(Place::There(name?, send, recv))
                    };
                    asked.await
                }
            };
            move |s: &mut Self| {
                if let Some(p) = place {
                    then(s, p);
                }
            }
        });
    }

    /// Asks for a program, a file or a folder on the computer that does the work.
    pub fn ask_path(
        &mut self,
        title: &str,
        folder: bool,
        then: impl FnOnce(&mut Self, PathBuf) + Send + 'static,
    ) {
        if self.is_headless() {
            let then: Then = Box::new(then);
            return self.open_chooser(title, folder, then);
        }
        let dialog = Want::new(title).dialog();
        self.tasks.run(async move {
            let picked = match folder {
                true => dialog.pick_folder().await,
                false => dialog.pick_file().await,
            };
            move |s: &mut Self| {
                if let Some(p) = picked {
                    then(s, p.path().to_path_buf());
                }
            }
        });
    }
}
