//! Plays files straight from a remote.
//!
//! Each folder gets a small read-only web server on this computer, behind an address nobody
//! can guess. Players get that address in a private file, since arguments can be read by
//! other programs. They never see the login of our main rclone.
use crate::{daemon::secret, location::Location};
use rt_rc::{Client, RcError};
use serde_json::json;
use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tempfile::TempDir;
use tokio::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("the system could not provide random numbers")]
    Random,
    #[error("could not write the playlist: {0}")]
    Playlist(std::io::Error),
    #[error("could not start the player: {0}")]
    Player(String),
    #[error(transparent)]
    Rclone(#[from] RcError),
}

struct Server {
    id: String,
    url: String,
    /// A player has it, and may go on after us. Otherwise only the preview looked.
    plays: bool,
}

struct Inner {
    client: Client,
    servers: Mutex<HashMap<Location, Server>>,
    /// The preview is open.
    looks: AtomicBool,
    /// They have the old settings of a remote. Something may be playing from them still.
    old: Mutex<Vec<Server>>,
    /// How often a remote changed. rclone lets servers share what they know of a remote, old
    /// settings included, if name and options are the same. So the options differ a little.
    changes: AtomicU64,
    /// Holds the playlists, and disappears with us.
    dir: std::sync::Mutex<Option<TempDir>>,
}

#[derive(Clone)]
pub struct Streams(Arc<Inner>);

impl Streams {
    pub fn new(client: Client) -> Self {
        Self(Arc::new(Inner {
            client,
            servers: Mutex::default(),
            looks: AtomicBool::default(),
            old: Mutex::default(),
            changes: AtomicU64::default(),
            dir: std::sync::Mutex::default(),
        }))
    }

    /// The address of `name` inside `folder`, for a player on this computer.
    pub async fn url(&self, folder: &Location, name: &str) -> Result<String, StreamError> {
        self.serve(folder, name, true).await
    }
    /// The same for our preview. [`Self::stop_glances`] ends it.
    pub async fn glance(&self, folder: &Location, name: &str) -> Result<String, StreamError> {
        self.serve(folder, name, false).await
    }

    async fn serve(
        &self,
        folder: &Location,
        name: &str,
        plays: bool,
    ) -> Result<String, StreamError> {
        let mut servers = self.0.servers.lock().await;
        // rclone forgets its servers when it restarts.
        let running = self.running().await?;
        servers.retain(|_, s| running.contains(&s.id));
        if !servers.contains_key(folder) {
            let path = secret().map_err(|_| StreamError::Random)?;
            let changes = self.0.changes.load(Ordering::Relaxed);
            let body = json!({ "type": "http", "fs": folder.full(), "addr": "127.0.0.1:0",
                               "baseurl": format!("/{path}"), "read_only": true,
                               "dir_cache_time": format!("{}ms", 10_000 + changes) });
            let reply = self.0.client.raw("serve/start", body).await?;
            let part = |key: &str| {
                let missing = || RcError::Decode(format!("serve/start: no {key}"));
                Ok::<_, RcError>(reply[key].as_str().ok_or_else(missing)?.to_owned())
            };
            let url = format!("http://{}/{path}", part("addr")?);
            servers.insert(
                folder.clone(),
                Server {
                    id: part("id")?,
                    url,
                    plays,
                },
            );
        }
        let server = servers.get_mut(folder).expect("made above");
        server.plays |= plays;
        Ok(format!("{}/{}", server.url, encode(name)))
    }

    async fn running(&self) -> Result<Vec<String>, RcError> {
        let reply = self.0.client.raw("serve/list", json!({})).await?;
        let list = reply["list"].as_array().into_iter().flatten();
        Ok(list
            .filter_map(|s| Some(s["id"].as_str()?.into()))
            .collect())
    }

    /// After a remote changed: a server keeps the settings that it started with. What plays goes on.
    pub async fn renew(&self) {
        let mut servers = self.0.servers.lock().await;
        self.0.changes.fetch_add(1, Ordering::Relaxed);
        let old = servers.drain().map(|(_, s)| s);
        self.0.old.lock().await.extend(old);
    }

    /// The folders that something plays from. `None` while that changes.
    pub fn folders(&self) -> Option<Vec<Location>> {
        let servers = self.0.servers.try_lock().ok()?;
        let plays = servers.iter().filter(|(_, s)| s.plays);
        Some(plays.map(|(at, _)| at.clone()).collect())
    }

    /// Whether the preview is open. Gives what it was before.
    pub fn looks(&self, yes: bool) -> bool {
        self.0.looks.swap(yes, Ordering::Relaxed)
    }
    /// Stops what only the preview used, unless it is open again. Otherwise a mounted drive
    /// can't tell whether uploads wait.
    pub async fn stop_glances(&self) {
        let mut servers = self.0.servers.lock().await;
        if self.0.looks.load(Ordering::Relaxed) {
            return;
        }
        let (keep, stop) = servers.drain().partition(|(_, s)| s.plays);
        *servers = keep;
        let stop: HashMap<_, _> = stop;
        for s in stop.into_values() {
            let _ = self.0.client.raw("serve/stop", json!({ "id": s.id })).await;
        }
    }

    pub async fn is_empty(&self) -> bool {
        self.0.servers.lock().await.is_empty() && self.0.old.lock().await.is_empty()
    }
    pub async fn stop_all(&self) {
        self.renew().await;
        for s in self.0.old.lock().await.drain(..) {
            let body = json!({ "id": s.id });
            let _ = self.0.client.raw("serve/stop", body).await;
        }
        self.0.dir.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    /// Something a player can open: the file itself, or a playlist holding its address.
    pub async fn playable(&self, folder: &Location, name: &str) -> Result<PathBuf, StreamError> {
        if folder.is_local() {
            return Ok(folder.join(name).display().into());
        }
        let url = self.url(folder, name).await?;
        self.playlist(name, &url).map_err(StreamError::Playlist)
    }

    fn playlist(&self, name: &str, url: &str) -> std::io::Result<PathBuf> {
        let mut dir = self.0.dir.lock().unwrap_or_else(|e| e.into_inner());
        if dir.is_none() {
            let new = tempfile::Builder::new().prefix("remotarium-").tempdir()?;
            *dir = Some(new);
        }
        let dir = dir.as_ref().expect("made above");
        write_playlist(dir.path(), name, url)
    }
}

/// A file in `folder` that leads a player to an address. Only this user can read it.
pub fn write_playlist(folder: &Path, name: &str, url: &str) -> std::io::Result<PathBuf> {
    // A second line would be a second entry.
    if url.contains(char::is_control) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let title: String = name.chars().filter(|c| !c.is_control()).collect();
    let mut file = tempfile::Builder::new()
        .prefix("play-")
        .suffix(".m3u8")
        .tempfile_in(folder)?;
    write!(file, "#EXTM3U\n#EXTINF:-1,{title}\n{url}\n")?;
    let (_, path) = file.keep().map_err(|e| e.error)?;
    Ok(path)
}

fn encode(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Whether a player is the right thing to open this file with.
pub fn is_media(name: &str) -> bool {
    const KINDS: [&str; 31] = [
        "mp4", "mkv", "avi", "mov", "webm", "m4v", "mpg", "mpeg", "ts", "m2ts", "wmv", "flv",
        "3gp", "ogv", "vob", "mts", "mp3", "flac", "m4a", "ogg", "opus", "wav", "aac", "wma",
        "aiff", "aif", "alac", "ape", "mka", "m4b", "oga",
    ];
    let end = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    end.is_some_and(|e| KINDS.contains(&e.as_str()))
}

/// A player found in its usual place.
pub fn find_player() -> Option<PathBuf> {
    let mut places = vec![];
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(dir) = std::env::var_os(var).map(PathBuf::from) {
            places.push(dir.join("VideoLAN").join("VLC").join("vlc.exe"));
            places.push(dir.join("mpv").join("mpv.exe"));
        }
    }
    places.push("/Applications/VLC.app/Contents/MacOS/VLC".into());
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        for name in ["vlc", "mpv"] {
            places.push(dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)));
        }
    }
    places.into_iter().find(|p| p.is_file())
}

/// The player keeps running when Remotarium closes.
pub fn play(player: &Path, target: &Path) -> Result<(), StreamError> {
    let mut command = Command::new(player);
    command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|e| StreamError::Player(e.to_string()))?;
    // Collect its exit status, or it stays behind as a zombie on Unix.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_is_known_by_its_ending() {
        assert!(is_media("Film.MKV") && is_media("a.b.mp3"));
        assert!(!is_media("notes.txt") && !is_media("mp4"));
    }
}
