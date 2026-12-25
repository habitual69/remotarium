//! Finds rclone, or downloads the official build.
use crate::{cli::Rclone, proxy::Proxy};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub const DOWNLOADS: &str = "https://downloads.rclone.org";
/// First version with every call we depend on (`job/batch`).
pub const MINIMUM: (u32, u32) = (1, 72);
const MAX_DOWNLOAD: u64 = 300 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct RcloneBinary {
    pub path: PathBuf,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Located {
    Found(RcloneBinary),
    TooOld(RcloneBinary),
    /// The path chosen in Settings does not run.
    Broken(PathBuf),
    Missing,
}

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("could not download rclone: {0}")]
    Download(String),
    #[error("the download was damaged or changed, so it was not installed")]
    Checksum,
    #[error("rclone has no download for this computer")]
    Unsupported,
    #[error("could not save rclone: {0}")]
    Io(#[from] std::io::Error),
    #[error("the downloaded rclone does not run")]
    DoesNotRun,
}

const EXE: &str = if cfg!(windows) {
    "rclone.exe"
} else {
    "rclone"
};

/// Looks at the chosen path, then PATH, then our own copy in `managed`.
pub async fn locate(setting: Option<PathBuf>, managed: &Path) -> Located {
    if let Some(path) = setting {
        return match version(&path).await {
            Some(v) => judge(path, v),
            None => Located::Broken(path),
        };
    }
    let mut old = None;
    let mut places = vec![PathBuf::from("rclone")];
    if cfg!(target_os = "macos") {
        // Programs started from the Finder don't get Homebrew's PATH.
        places.extend([
            "/opt/homebrew/bin/rclone".into(),
            "/usr/local/bin/rclone".into(),
        ]);
    }
    places.push(managed.join(EXE));
    for path in places {
        let Some(v) = version(&path).await else {
            continue;
        };
        match judge(path, v) {
            Located::TooOld(b) => old = old.or(Some(b)),
            found => return found,
        }
    }
    old.map_or(Located::Missing, Located::TooOld)
}

fn judge(path: PathBuf, version: String) -> Located {
    let new_enough = number(&version).is_some_and(|v| v >= MINIMUM);
    let binary = RcloneBinary { path, version };
    if new_enough {
        Located::Found(binary)
    } else {
        Located::TooOld(binary)
    }
}

async fn version(path: &Path) -> Option<String> {
    let rclone = Rclone {
        binary: path.into(),
        ..Default::default()
    };
    let run = rclone.command().arg("version").output();
    let out = tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .ok()?
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    Some(text.lines().next()?.strip_prefix("rclone ")?.trim().into())
}

fn number(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.strip_prefix('v')?.split(['.', '-']);
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn http(base: &str, proxy: &Proxy) -> Result<reqwest::Client, InstallError> {
    let mut http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(30))
        .https_only(base.starts_with("https:"));
    if let Some(url) = proxy.url() {
        let except = reqwest::NoProxy::from_string(&proxy.except);
        let proxy = reqwest::Proxy::all(url).map_err(failed)?;
        http = http.no_proxy().proxy(proxy.no_proxy(except));
    }
    http.build().map_err(failed)
}

/// The newest released version, such as `v1.76.1`.
pub async fn latest(base: &str, proxy: &Proxy) -> Result<String, InstallError> {
    newest(&http(base, proxy)?, base).await
}

async fn newest(http: &reqwest::Client, base: &str) -> Result<String, InstallError> {
    let reply = get(http, &format!("{base}/version.txt")).await?;
    let text = reply.text().await.map_err(failed)?;
    let version = text.trim().strip_prefix("rclone ").unwrap_or_default();
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '.';
    if number(version).is_none() || !version.chars().all(plain) {
        return Err(InstallError::Download("unexpected version".into()));
    }
    Ok(version.to_owned())
}

/// The newest release of this app: its version and its page. `repository` is `owner/name` on
/// the service at `base`.
pub async fn app_release(
    base: &str,
    repository: &str,
    proxy: &Proxy,
) -> Result<(String, String), InstallError> {
    #[derive(serde::Deserialize)]
    struct Release {
        tag_name: String,
        html_url: String,
    }
    let url = format!("{base}/repos/{repository}/releases/latest");
    let reply = get(&http(base, proxy)?, &url).await?;
    let text = reply.text().await.map_err(failed)?;
    let release: Release =
        serde_json::from_str(&text).map_err(|e| InstallError::Download(e.to_string()))?;
    // The page is opened in a browser, so it must be a web address.
    if !release.html_url.starts_with("https://") {
        return Err(InstallError::Download("unexpected address".into()));
    }
    Ok((release.tag_name, release.html_url))
}

pub fn is_newer(new: &str, old: &str) -> bool {
    let all = |v: &str| {
        let patch = v
            .split(['.', '-'])
            .nth(2)
            .and_then(|p| p.parse::<u32>().ok());
        number(v).map(|n| (n, patch.unwrap_or(0)))
    };
    // Someone who runs a version we can't read chose it on purpose.
    all(new).zip(all(old)).is_some_and(|(n, o)| n > o)
}

/// Downloads into `managed`. An existing copy stays until the new one is verified.
/// `progress` gets the bytes so far and, if known, the total.
pub async fn install(
    base: &str,
    managed: &Path,
    proxy: &Proxy,
    progress: impl Fn(u64, Option<u64>),
) -> Result<RcloneBinary, InstallError> {
    let (os, arch) = platform().ok_or(InstallError::Unsupported)?;
    let http = http(base, proxy)?;
    let version = newest(&http, base).await?;
    let name = format!("rclone-{version}-{os}-{arch}");
    let sums = get(&http, &format!("{base}/{version}/SHA256SUMS"))
        .await?
        .text()
        .await
        .map_err(failed)?;
    let archive_name = format!("{name}.zip");
    let expected = sums
        .lines()
        .filter_map(|l| l.split_once("  "))
        .find(|(_, file)| *file == archive_name)
        .map(|(sum, _)| sum.to_ascii_lowercase())
        .ok_or(InstallError::Unsupported)?;

    std::fs::create_dir_all(managed)?;
    let mut archive = tempfile::tempfile_in(managed)?;
    let mut reply = get(&http, &format!("{base}/{version}/{archive_name}")).await?;
    let total = reply.content_length();
    let (mut hash, mut done) = (Sha256::new(), 0);
    while let Some(chunk) = reply.chunk().await.map_err(failed)? {
        done += chunk.len() as u64;
        if done > MAX_DOWNLOAD {
            return Err(InstallError::Download("the file is too large".into()));
        }
        hash.update(&chunk);
        archive.write_all(&chunk)?;
        progress(done, total);
    }
    let actual: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if actual != expected {
        return Err(InstallError::Checksum);
    }

    // Take one known file. Other names in the archive are never used as paths.
    let bad = |e: zip::result::ZipError| InstallError::Download(e.to_string());
    let mut zip = zip::ZipArchive::new(archive).map_err(bad)?;
    let entry = zip.by_name(&format!("{name}/{EXE}")).map_err(bad)?;
    let mut new = tempfile::Builder::new()
        .prefix("new-")
        .suffix(EXE)
        .tempfile_in(managed)?;
    std::io::copy(&mut entry.take(MAX_DOWNLOAD), new.as_file_mut())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o755);
        new.as_file().set_permissions(mode)?;
    }
    // Close it first: Windows and Linux both refuse to run a file open for writing.
    let new = new.into_temp_path();
    let version = self::version(&new).await.ok_or(InstallError::DoesNotRun)?;
    let (path, old) = (managed.join(EXE), managed.join("old"));
    // Windows does not replace a program that runs, but lets it be renamed.
    let _ = std::fs::remove_file(&old);
    let moved = cfg!(windows) && std::fs::rename(&path, &old).is_ok();
    if let Err(e) = new.persist(&path) {
        if moved {
            std::fs::rename(&old, &path)?;
        }
        return Err(e.error.into());
    }
    let _ = std::fs::remove_file(&old);
    Ok(RcloneBinary { path, version })
}

async fn get(http: &reqwest::Client, url: &str) -> Result<reqwest::Response, InstallError> {
    let reply = http.get(url).send().await.map_err(failed)?;
    reply.error_for_status().map_err(failed)
}

fn failed(e: reqwest::Error) -> InstallError {
    // The useful part ("dns error", "timed out") is in the innermost cause.
    let mut cause: &dyn std::error::Error = &e;
    while let Some(next) = cause.source() {
        cause = next;
    }
    InstallError::Download(cause.to_string())
}

fn platform() -> Option<(&'static str, &'static str)> {
    let os = match std::env::consts::OS {
        "macos" => "osx",
        os @ ("windows" | "linux" | "freebsd") => os,
        _ => return None,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        "arm" => "arm-v7",
        _ => return None,
    };
    Some((os, arch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_versions_are_rejected() {
        let is_found = |v: &str| matches!(judge("x".into(), v.into()), Located::Found(_));
        assert!(is_found("v1.72.0") && is_found("v1.76.1") && is_found("v2.0.0"));
        assert!(is_found("v1.77.0-beta.9.abc"));
        assert!(!is_found("v1.71.9") && !is_found("v1.9.0") && !is_found("DEV"));
    }

    #[test]
    fn newer_versions_are_noticed() {
        assert!(is_newer("v1.76.1", "v1.76.0") && is_newer("v1.100.0", "v1.99.9"));
        assert!(!is_newer("v1.76.1", "v1.76.1") && !is_newer("v1.76.1", "v1.77.0-beta.9"));
        assert!(!is_newer("v1.76.1", "DEV") && !is_newer("", "v1.0.0"));
    }
}
