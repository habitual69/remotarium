//! Finds rclone, or downloads the official build.
use crate::cli::Rclone;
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
    for path in [PathBuf::from("rclone"), managed.join(EXE)] {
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

/// Downloads into `managed`. An existing copy stays until the new one is verified.
/// `progress` gets the bytes so far and, if known, the total.
pub async fn install(
    base: &str,
    managed: &Path,
    progress: impl Fn(u64, Option<u64>),
) -> Result<RcloneBinary, InstallError> {
    let (os, arch) = platform().ok_or(InstallError::Unsupported)?;
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(30))
        .https_only(base.starts_with("https:"))
        .build()
        .map_err(failed)?;
    let text = get(&http, &format!("{base}/version.txt"))
        .await?
        .text()
        .await
        .map_err(failed)?;
    let version = text.trim().strip_prefix("rclone ").unwrap_or_default();
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '.';
    if number(version).is_none() || !version.chars().all(plain) {
        return Err(InstallError::Download("unexpected version".into()));
    }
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
    let path = managed.join(EXE);
    new.persist(&path).map_err(|e| e.error)?;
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
}
