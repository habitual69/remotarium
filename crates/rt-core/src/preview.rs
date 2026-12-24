//! What a transfer would do, before it does it.
use crate::{
    cli::{Leash, Rclone},
    jobs::{JobKind, JobSpec},
    location::Location,
};
use jiff::Timestamp;
use rt_rc::{Client, RcError, types::Entry};
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashMap, process::Stdio};
use tokio::io::{AsyncBufReadExt, BufReader};

#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// Path inside the destination folder.
    pub path: String,
    pub new_size: i64,
    pub old_size: i64,
    pub new_time: String,
    pub old_time: String,
}

/// Files at the destination that differ from the ones about to be copied over them.
/// Files that are already identical are left out, because rclone leaves them alone.
pub async fn conflicts(client: &Client, spec: &JobSpec) -> Result<Vec<Conflict>, RcError> {
    if spec.kind == JobKind::Sync {
        return Ok(vec![]);
    }
    let fold = |s: &str| {
        if spec.to.is_local() && cfg!(any(windows, target_os = "macos")) {
            s.to_lowercase()
        } else {
            s.to_owned()
        }
    };
    let there = list(client, &spec.to, false).await?;
    let there: HashMap<_, _> = there.into_iter().map(|(p, e)| (fold(&p), e)).collect();
    let mut found = vec![];
    let mut sources = None;
    for item in &spec.items {
        let Some(old) = there.get(&fold(&item.name)) else {
            continue;
        };
        if !item.is_dir {
            if sources.is_none() {
                sources = Some(list(client, &spec.from, false).await?);
            }
            let new = sources.iter().flatten().find(|(p, _)| *p == item.name);
            if let Some((_, new)) = new {
                found.extend(compare(item.name.clone(), new, old));
            }
        } else if old.is_dir {
            let old = list(client, &spec.to.join(&item.name), true).await?;
            let old: HashMap<_, _> = old.into_iter().map(|(p, e)| (fold(&p), e)).collect();
            for (path, new) in list(client, &spec.from.join(&item.name), true).await? {
                if let Some(old) = old.get(&fold(&path)) {
                    found.extend(compare(format!("{}/{path}", item.name), &new, old));
                }
            }
        }
    }
    Ok(found)
}

fn compare(path: String, new: &Entry, old: &Entry) -> Option<Conflict> {
    let time = |e: &Entry| e.mod_time.parse::<Timestamp>().ok().map(|t| t.as_second());
    let same_time = match (time(new), time(old)) {
        (Some(a), Some(b)) => (a - b).abs() <= 1,
        _ => false,
    };
    if new.is_dir || old.is_dir || (new.size == old.size && same_time) {
        return None;
    }
    Some(Conflict {
        path,
        new_size: new.size,
        old_size: old.size,
        new_time: new.mod_time.clone(),
        old_time: old.mod_time.clone(),
    })
}

async fn list(
    client: &Client,
    at: &Location,
    recurse: bool,
) -> Result<Vec<(String, Entry)>, RcError> {
    #[derive(Deserialize)]
    struct Item {
        #[serde(rename = "Path")]
        path: String,
        #[serde(flatten)]
        entry: Entry,
    }
    // Listing the folder as its own root makes the paths relative to it.
    let body = json!({ "fs": at.full(), "remote": "",
                       "opt": { "recurse": recurse, "noMimeType": true } });
    let mut reply = match client.raw("operations/list", body).await {
        Err(RcError::NotFound(_)) => return Ok(vec![]),
        r => r?,
    };
    let items: Option<Vec<Item>> =
        serde_json::from_value(reply["list"].take()).map_err(|e| RcError::Decode(e.to_string()))?;
    let items = items.unwrap_or_default();
    Ok(items.into_iter().map(|i| (i.path, i.entry)).collect())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncPreview {
    pub copies: Vec<String>,
    pub copy_bytes: i64,
    pub deletes: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct PreviewError(String);

/// Asks rclone itself what a sync would copy and delete. Changes nothing.
/// Uses a separate process, because the API reports only the last 100 files.
pub async fn sync(
    rclone: &Rclone,
    from: &Location,
    to: &Location,
) -> Result<SyncPreview, PreviewError> {
    #[derive(Deserialize)]
    struct Line {
        #[serde(default)]
        level: String,
        #[serde(default)]
        msg: String,
        #[serde(default)]
        skipped: String,
        #[serde(default)]
        object: String,
        #[serde(default)]
        size: i64,
    }
    let fail = |e: std::io::Error| PreviewError(e.to_string());
    let mut child = rclone
        .command()
        .args(["sync", "--dry-run", "--use-json-log", "-v", "--stats", "0"])
        .args(["--create-empty-src-dirs", "--retries", "1", "--"])
        .args([from.full(), to.full()])
        .stdout(Stdio::null())
        .spawn()
        .map_err(fail)?;
    let _leash = Leash::attach(&child).map_err(fail)?;
    let mut lines = BufReader::new(child.stderr.take().expect("stderr is piped")).lines();
    let mut preview = SyncPreview::default();
    let mut error = String::new();
    while let Some(line) = lines.next_line().await.map_err(fail)? {
        let Ok(l) = serde_json::from_str::<Line>(&line) else {
            continue;
        };
        match l.skipped.as_str() {
            "copy" => {
                preview.copies.push(l.object);
                preview.copy_bytes += l.size.max(0);
            }
            "delete" | "remove directory" => preview.deletes.push(l.object),
            _ if matches!(l.level.as_str(), "error" | "critical") => error = l.msg,
            _ => {}
        }
    }
    let status = child.wait().await.map_err(fail)?;
    if !status.success() {
        if error.is_empty() {
            error = format!("rclone could not check this sync ({status})");
        }
        return Err(PreviewError(error));
    }
    Ok(preview)
}
