//! The aria2 program: finding it, and keeping one private copy of it at work.
use super::{base64, browser::Browser};
use crate::{
    cli::Leash,
    installer::{self, InstallError},
    proxy::Proxy,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    time::{sleep, timeout},
};

const DOWNLOADS: &str = "https://github.com/aria2/aria2/releases/download/release-1.37.0";
/// The official builds, and what they must look like. There are none for other systems.
const BUILD: Option<(&str, &str)> = if cfg!(windows) {
    Some((
        "aria2-1.37.0-win-64bit-build1",
        "67d015301eef0b612191212d564c5bb0a14b5b9c4796b76454276a4d28d9b288",
    ))
} else {
    None
};
/// Older ones lack options that are used here.
const MINIMUM: (u32, u32) = (1, 30);
const EXE: &str = if cfg!(windows) {
    "aria2c.exe"
} else {
    "aria2c"
};

pub const CAN_INSTALL: bool = BUILD.is_some();

/// Looks at the chosen path only, or else at PATH and at our own copy in `managed`. Gives the
/// path and the version.
pub async fn locate(setting: Option<PathBuf>, managed: &Path) -> Option<(PathBuf, String)> {
    let places = match setting {
        Some(chosen) => vec![chosen],
        None => {
            let mut all = vec![PathBuf::from("aria2c")];
            if cfg!(target_os = "macos") {
                all.extend(["/opt/homebrew/bin/aria2c", "/usr/local/bin/aria2c"].map(Into::into));
            }
            all.push(managed.join(EXE));
            all
        }
    };
    for path in places {
        if let Some(v) = version(&path).await {
            return Some((path, v));
        }
    }
    None
}

async fn version(path: &Path) -> Option<String> {
    let run = command(path).arg("--version").output();
    let out = timeout(Duration::from_secs(10), run).await.ok()?.ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let version = text.lines().next()?.strip_prefix("aria2 version ")?.trim();
    let mut parts = version.split('.').map(|p| p.parse::<u32>().ok());
    let number = (parts.next()??, parts.next()??);
    (number >= MINIMUM).then(|| version.to_owned())
}

/// Downloads the official build into `managed`.
pub async fn install(
    managed: &Path,
    proxy: &Proxy,
    progress: impl Fn(u64, Option<u64>),
) -> Result<PathBuf, InstallError> {
    let (name, sum) = BUILD.ok_or(InstallError::Unsupported)?;
    let url = format!("{DOWNLOADS}/{name}.zip");
    install_from(&url, name, sum, managed, proxy, progress).await
}

async fn install_from(
    url: &str,
    name: &str,
    sum: &str,
    managed: &Path,
    proxy: &Proxy,
    progress: impl Fn(u64, Option<u64>),
) -> Result<PathBuf, InstallError> {
    let http = installer::client(url, proxy)?;
    std::fs::create_dir_all(managed)?;
    let archive = installer::fetch(&http, url, sum, managed, progress).await?;
    let new = installer::unpack(archive, &format!("{name}/{EXE}"), managed, EXE)?;
    version(&new).await.ok_or(InstallError::DoesNotRun)?;
    let path = managed.join(EXE);
    installer::replace(new, &path)?;
    Ok(path)
}

fn command(binary: &Path) -> Command {
    let mut c = Command::new(binary);
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}

#[derive(Clone)]
pub struct Program {
    pub binary: PathBuf,
    pub proxy: Proxy,
    /// A folder of ours that others can't read.
    pub private: PathBuf,
}

impl Program {
    /// Why aria2 can't be used with this proxy. Going around it could give people away.
    pub fn proxy_problem(proxy: &Proxy) -> Option<&'static str> {
        let address = proxy.address.trim();
        let plain = address.is_empty() || address.starts_with("http://");
        (!plain).then_some("aria2 can only use a proxy that starts with http://.")
    }

    fn config(&self, port: u16, secret: &str) -> String {
        let private = self.private.display();
        let mut all = format!(
            "enable-rpc=true\nrpc-listen-all=false\nrpc-listen-port={port}\nrpc-secret={secret}\n\
             stop-with-process={}\nno-netrc=true\nmax-concurrent-downloads=1000\n\
             max-download-result=1000\nauto-save-interval=5\nfile-allocation=none\n\
             summary-interval=0\nquiet=true\ndht-file-path={private}/dht.dat\n\
             dht-file-path6={private}/dht6.dat\n",
            std::process::id(),
        );
        let p = &self.proxy;
        if !p.address.trim().is_empty() {
            let line = |t: &str| t.replace(['\n', '\r'], "");
            all += &format!("all-proxy={}\n", line(p.address.trim()));
            all += &format!("no-proxy={}\n", line(&p.except.replace(' ', "")));
            if !p.user.is_empty() {
                all += &format!("all-proxy-user={}\n", line(&p.user));
                all += &format!("all-proxy-passwd={}\n", line(&p.password));
            }
        }
        all
    }
}

/// A running aria2, which ends with the app and when dropped.
pub struct Engine {
    child: Child,
    _leash: Leash,
    rpc: Rpc,
}

impl Engine {
    pub async fn start(program: &Program) -> Result<Self, String> {
        let odd = |e: std::io::Error| format!("aria2 could not start: {e}");
        std::fs::create_dir_all(&program.private).map_err(odd)?;
        let mut last = String::new();
        // Another program may take the port before aria2 does.
        for _ in 0..3 {
            let port = std::net::TcpListener::bind("127.0.0.1:0");
            let port = port.and_then(|l| l.local_addr()).map_err(odd)?.port();
            let mut secret = [0; 24];
            getrandom::fill(&mut secret).map_err(|e| e.to_string())?;
            let secret: String = secret.iter().map(|b| format!("{b:02x}")).collect();
            // Arguments are visible to every program, a file in our own folder is not.
            let mut file = tempfile::Builder::new()
                .prefix("aria2-")
                .suffix(".conf")
                .tempfile_in(&program.private)
                .map_err(odd)?;
            let text = program.config(port, &secret);
            file.write_all(text.as_bytes()).map_err(odd)?;
            // Closed now, and deleted at the end of this block.
            let file = file.into_temp_path();
            let mut command = command(&program.binary);
            command.arg(format!("--conf-path={}", file.display()));
            command.stdout(Stdio::null());
            if !program.proxy.address.trim().is_empty() {
                for (key, _) in std::env::vars_os() {
                    if key.to_string_lossy().to_lowercase().ends_with("_proxy") {
                        command.env_remove(&key);
                    }
                }
            }
            let mut child = command.spawn().map_err(odd)?;
            let leash = Leash::attach(&child).map_err(odd)?;
            let rpc = Rpc::new(port, secret);
            let answers = async {
                loop {
                    if let Ok(Some(end)) = child.try_wait() {
                        return Err(format!("aria2 could not start ({end})"));
                    }
                    if rpc.once("getVersion", &[]).await.is_ok() {
                        return Ok(());
                    }
                    sleep(Duration::from_millis(50)).await;
                }
            };
            match timeout(Duration::from_secs(15), answers).await {
                Ok(Ok(())) => {
                    return Ok(Self {
                        child,
                        _leash: leash,
                        rpc,
                    });
                }
                Ok(Err(e)) => last = e,
                Err(_) => last = "aria2 does not answer".into(),
            }
        }
        Err(last)
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Lets it save how far it got.
    pub async fn stop(mut self) {
        let _ = self.rpc.once("shutdown", &[]).await;
        let _ = timeout(Duration::from_secs(6), self.child.wait()).await;
    }

    /// `gid` is chosen here, so that asking twice after a lost answer adds nothing twice.
    pub async fn add(
        &self,
        gid: &str,
        what: What<'_>,
        mut o: Map<String, Value>,
    ) -> Result<(), String> {
        o.insert("gid".into(), gid.into());
        let (method, args) = match what {
            What::Address(url) => ("addUri", vec![json!([url]), Value::Object(o)]),
            What::Torrent(file) => {
                let args = vec![json!(base64(file)), json!([]), Value::Object(o)];
                ("addTorrent", args)
            }
        };
        match self.rpc.call(method, &args).await {
            Ok(_) => Ok(()),
            Err(_) if self.status(gid).await.is_ok() => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub async fn status(&self, gid: &str) -> Result<Status, String> {
        let v = self.rpc.call("tellStatus", &[json!(gid)]).await?;
        serde_json::from_value(v).map_err(|e| e.to_string())
    }

    /// Stops working on it. What is on the disk stays there.
    pub async fn remove(&self, gid: &str) {
        let _ = self.rpc.call("forceRemove", &[json!(gid)]).await;
        // It closes its files only a moment later.
        for _ in 0..40 {
            match self.status(gid).await {
                Ok(s) if matches!(s.status.as_str(), "active" | "waiting" | "paused") => {
                    sleep(Duration::from_millis(100)).await;
                }
                _ => break,
            }
        }
        let _ = self.rpc.call("removeDownloadResult", &[json!(gid)]).await;
    }

    /// Bytes a second for all downloads together. 0 means no limit.
    pub async fn limit(&self, down: u64) {
        let o = json!({ "max-overall-download-limit": down.to_string() });
        let _ = self.rpc.call("changeGlobalOption", &[o]).await;
    }
}

pub enum What<'a> {
    /// A web address or a magnet link.
    Address(&'a str),
    Torrent(&'a [u8]),
}

/// aria2 writes numbers as text.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Status {
    pub status: String,
    #[serde(deserialize_with = "number")]
    pub total_length: i64,
    #[serde(deserialize_with = "number")]
    pub completed_length: i64,
    #[serde(deserialize_with = "number")]
    pub download_speed: i64,
    #[serde(deserialize_with = "number")]
    pub upload_speed: i64,
    pub error_code: String,
    pub error_message: String,
    pub followed_by: Vec<String>,
    /// "true" while it only gives to others.
    pub seeder: String,
    pub info_hash: String,
}

fn number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    Ok(String::deserialize(d)?.parse().unwrap_or(0))
}

impl Status {
    /// For people.
    pub fn error(&self) -> String {
        let text = match self.error_code.as_str() {
            "2" | "6" | "19" => "the server could not be reached",
            "3" | "4" => "the server has no such file",
            "9" => "there is not enough space on the disk",
            "24" => "the server refused the user name or password",
            _ if self.error_message.is_empty() => "aria2 could not download it",
            _ => &self.error_message,
        };
        text.to_owned()
    }
}

/// What every download from `url` is told.
pub fn web_options(
    url: &str,
    b: &Browser,
    dir: &Path,
    name: &str,
    connections: u8,
) -> Map<String, Value> {
    let n = connections.clamp(1, 16).to_string();
    let headers = b.all_headers();
    let headers: Vec<_> = headers.iter().map(|(n, v)| format!("{n}: {v}")).collect();
    let mut all = object(json!({
        "dir": dir.to_string_lossy(), "out": name, "continue": "true",
        "auto-file-renaming": "false", "split": n, "max-connection-per-server": n,
        "min-split-size": "1M", "timeout": "30", "connect-timeout": "20", "max-tries": "5", "retry-wait": "5",
        "user-agent": b.agent(), "header": headers,
        // Neither may turn into other downloads behind the person's back.
        "follow-torrent": "false", "follow-metalink": "false",
    }));
    if !url.starts_with("http") {
        // FTP and SFTP know nothing of headers.
        all.remove("header");
        if b.has_login() {
            all.insert("ftp-user".into(), b.user.as_str().into());
            all.insert("ftp-passwd".into(), b.password.as_str().into());
        }
    }
    all
}

/// What every torrent is told. `take` counts from 1, and is empty for all files.
pub fn torrent_options(dir: &Path, take: &[usize], ratio: Option<f32>) -> Map<String, Value> {
    let mut all = object(json!({
        "dir": dir.to_string_lossy(), "continue": "true", "bt-remove-unselected-file": "true",
        // Finds what is there already, also after a crash.
        "check-integrity": "true", "bt-save-metadata": "false", "rpc-save-upload-metadata": "false",
    }));
    if !take.is_empty() {
        let take: Vec<_> = take.iter().map(usize::to_string).collect();
        all.insert("select-file".into(), take.join(",").into());
    }
    match ratio.filter(|r| *r > 0.0) {
        Some(r) => {
            // Nobody may want it, and it waits here for its remote.
            all.insert("seed-time".into(), (24 * 60).to_string().into());
            all.insert("seed-ratio".into(), format!("{r:.1}").into())
        }
        None => all.insert("seed-time".into(), "0".into()),
    };
    all
}

/// Only fetches the .torrent file behind a magnet link, into `dir`.
pub fn magnet_options(dir: &Path) -> Map<String, Value> {
    object(json!({
        "dir": dir.to_string_lossy(), "bt-metadata-only": "true", "bt-save-metadata": "true",
    }))
}

fn object(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(o) => o,
        _ => Map::new(),
    }
}

struct Rpc {
    http: Result<reqwest::Client, String>,
    url: String,
    secret: String,
    /// It answers one call after the other.
    turn: Mutex<u64>,
}

impl Rpc {
    fn new(port: u16, secret: String) -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10));
        Self {
            http: http.build().map_err(|e| e.to_string()),
            url: format!("http://127.0.0.1:{port}/jsonrpc"),
            secret,
            turn: Mutex::new(0),
        }
    }

    /// aria2 sometimes closes a connection without an answer, so ask again. Every call here
    /// may be repeated.
    async fn call(&self, method: &str, args: &[Value]) -> Result<Value, String> {
        let mut last = String::new();
        for i in 0..4 {
            match self.once(method, args).await {
                Ok(v) => return v,
                Err(e) => last = e,
            }
            sleep(Duration::from_millis(50 << i)).await;
        }
        Err(last)
    }

    /// The outer error means that there was no answer.
    async fn once(&self, method: &str, args: &[Value]) -> Result<Result<Value, String>, String> {
        let id = {
            let mut n = self.turn.lock().unwrap_or_else(|e| e.into_inner());
            *n += 1;
            *n
        };
        let mut params = vec![json!(format!("token:{}", self.secret))];
        params.extend_from_slice(args);
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": format!("aria2.{method}"),
                           "params": params });
        let http = self.http.as_ref().map_err(Clone::clone)?;
        let reply = http
            .post(&self.url)
            .header("content-type", "application/json")
            .body(body.to_string());
        let reply = reply.send().await.map_err(|e| installer::cause(&e))?;
        let bytes = reply.bytes().await.map_err(|e| installer::cause(&e))?;
        let mut v: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if let Some(e) = v["error"]["message"].as_str() {
            return Ok(Err(e.to_owned()));
        }
        Ok(Ok(v["result"].take()))
    }
}
