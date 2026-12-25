//! What a transfer would do, before it does it.
use crate::{
    cli::{Leash, Rclone},
    command_line,
    jobs::{JobKind, JobSpec},
    location::Location,
    options::{Catalog, OptionError},
};
use jiff::Timestamp;
use rt_rc::{Client, RcError, types::Entry};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    process::Stdio,
};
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

impl Conflict {
    /// Whether a newer file would be replaced by an older one.
    pub fn loses_newer(&self) -> bool {
        match (nanos(&self.old_time), nanos(&self.new_time)) {
            (Some(old), Some(new)) => old > new,
            _ => false,
        }
    }
}

/// Files already at the destination, compared with the ones about to be put there.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Existing {
    pub conflicts: Vec<Conflict>,
    /// How many are the same already. rclone leaves those alone.
    pub identical: usize,
    /// One of the places keeps no times, so files of the same size may still differ.
    pub unsure: bool,
}

/// How two places name files and keep times.
struct Rules {
    ignore_case: bool,
    precision: i128,
    /// Count files as different if only their size could be compared. rclone would call
    /// them the same, and a move then deletes the source without copying it.
    careful: bool,
}

/// rclone gives a hundred years for services that keep no times.
const NO_TIMES: i128 = 365 * 86_400 * 1_000_000_000;

impl Rules {
    async fn of(client: &Client, from: &Location, to: &Location) -> Result<Self, RcError> {
        let (a, b) = tokio::try_join!(client.info(&from.fs), client.info(&to.fs))?;
        Ok(Self {
            ignore_case: b.features.get("CaseInsensitive") == Some(&true),
            precision: a.precision.max(b.precision).max(1).into(),
            careful: false,
        })
    }
    fn key(&self, name: &str) -> String {
        if self.ignore_case {
            name.to_lowercase()
        } else {
            name.to_owned()
        }
    }
    /// The same test as rclone's own.
    fn same(&self, a: &Entry, b: &Entry) -> bool {
        a.size == b.size
            && !(self.careful && self.precision >= NO_TIMES)
            && match (nanos(&a.mod_time), nanos(&b.mod_time)) {
                (Some(a), Some(b)) => (a - b).abs() < self.precision,
                _ => false,
            }
    }
    fn index(&self, all: Vec<(String, Entry)>) -> HashMap<String, Entry> {
        all.into_iter().map(|(p, e)| (self.key(&p), e)).collect()
    }
}

fn nanos(time: &str) -> Option<i128> {
    Some(time.parse::<Timestamp>().ok()?.as_nanosecond())
}

pub async fn existing(client: &Client, spec: &JobSpec) -> Result<Existing, RcError> {
    let mut found = Existing::default();
    if spec.kind == JobKind::Sync {
        return Ok(found);
    }
    let there = list(client, &spec.to, spec.whole, &Map::new()).await?;
    if there.is_empty() {
        return Ok(found);
    }
    let mut rules = Rules::of(client, &spec.from, &spec.to).await?;
    rules.careful = spec.kind == JobKind::Move;
    found.unsure = rules.precision >= NO_TIMES;
    let there = rules.index(there);
    let mut note = |path: String, new: &Entry, old: &Entry| {
        if new.is_dir || old.is_dir {
        } else if rules.same(new, old) {
            found.identical += 1;
        } else {
            found.conflicts.push(conflict(path, new, old));
        }
    };
    if spec.whole {
        for (path, new) in list(client, &spec.from, true, &Map::new()).await? {
            if let Some(old) = there.get(&rules.key(&path)) {
                note(path, &new, old);
            }
        }
        return Ok(found);
    }
    let mut sources = None;
    for item in &spec.items {
        let Some(old) = there.get(&rules.key(&item.name)) else {
            continue;
        };
        if !item.is_dir {
            if sources.is_none() {
                sources = Some(list(client, &spec.from, false, &Map::new()).await?);
            }
            let new = sources.iter().flatten().find(|(p, _)| *p == item.name);
            if let Some((_, new)) = new {
                note(item.name.clone(), new, old);
            }
        } else if old.is_dir {
            let old =
                rules.index(list(client, &spec.to.join(&item.name), true, &Map::new()).await?);
            for (path, new) in list(client, &spec.from.join(&item.name), true, &Map::new()).await? {
                if let Some(old) = old.get(&rules.key(&path)) {
                    note(format!("{}/{path}", item.name), &new, old);
                }
            }
        }
    }
    Ok(found)
}

fn conflict(path: String, new: &Entry, old: &Entry) -> Conflict {
    Conflict {
        path,
        new_size: new.size,
        old_size: old.size,
        new_time: new.mod_time.clone(),
        old_time: old.mod_time.clone(),
    }
}

pub(crate) async fn list(
    client: &Client,
    at: &Location,
    recurse: bool,
    filter: &Map<String, Value>,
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
                       "opt": { "recurse": recurse, "noMimeType": true },
                       "_filter": filter });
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
pub struct Preview {
    /// Every file to copy, including those in `replaces`.
    pub copies: Vec<String>,
    pub replaces: Vec<Conflict>,
    pub copy_bytes: i64,
    pub deletes: Vec<String>,
    /// Moved within the destination. Empty in a finished preview.
    pub moved: Vec<String>,
}

impl Preview {
    /// Whether everything `now` destroys was already in this preview.
    pub fn covers(&self, now: &Self) -> bool {
        let deletes: HashSet<_> = self.deletes.iter().collect();
        now.deletes.iter().all(|d| deletes.contains(d)) && agreed(&self.replaces, &now.replaces)
    }
}

/// Whether each file about to be replaced was agreed to, and is still the same file.
pub fn agreed(shown: &[Conflict], now: &[Conflict]) -> bool {
    unexpected(shown, now).is_none()
}

/// The first file that nobody agreed to replace.
pub fn unexpected<'a>(shown: &[Conflict], now: &'a [Conflict]) -> Option<&'a Conflict> {
    let key = |c: &Conflict| (c.path.clone(), c.old_size, c.old_time.clone());
    let shown: HashSet<_> = shown.iter().map(key).collect();
    now.iter().find(|c| !shown.contains(&key(c)))
}

#[derive(Debug, thiserror::Error)]
pub enum PreviewError {
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Rclone(#[from] RcError),
}

/// The job without the chosen files that its own filters exclude. rclone applies filters
/// only inside folders, and would transfer such a file anyway.
pub async fn narrowed(client: &Client, spec: &JobSpec) -> Result<JobSpec, PreviewError> {
    if spec.options.is_empty() {
        return Ok(spec.clone());
    }
    let fail = |e: OptionError| match e {
        OptionError::Rclone(e) => PreviewError::Rclone(e),
        e => PreviewError::Failed(e.to_string()),
    };
    let catalog = Catalog::load(client).await?;
    let (_, filter) = catalog
        .confirmed(client, &spec.options)
        .await
        .map_err(fail)?;
    let loose = spec.items.iter().any(|i| !i.is_dir);
    if spec.is_whole() || !loose || !spec.options.has_filters() {
        return Ok(spec.clone());
    }
    let kept = list(client, &spec.from, false, &filter).await?;
    let kept: HashSet<_> = kept.into_iter().map(|(name, _)| name).collect();
    let mut spec = spec.clone();
    spec.items.retain(|i| i.is_dir || kept.contains(&i.name));
    if spec.items.is_empty() {
        let text = "the filters of this transfer exclude every chosen file";
        return Err(PreviewError::Failed(text.into()));
    }
    Ok(spec)
}

/// Asks rclone itself what a transfer would copy, replace and delete. Changes nothing.
/// Uses separate processes, because the API reports only the last 100 files.
pub async fn dry_run(
    rclone: &Rclone,
    client: &Client,
    spec: &JobSpec,
) -> Result<Preview, PreviewError> {
    let spec = &narrowed(client, spec).await?;
    let mut preview = Preview::default();
    for (i, args) in command_line::args(spec).iter().enumerate() {
        let item = spec.items.get(i).filter(|i| i.is_dir);
        let inside = item.map_or(String::new(), |i| format!("{}/", i.name));
        one(rclone, args, &inside, spec.kind, &mut preview).await?;
    }
    if spec.kind == JobKind::Sync {
        // What is replaced was moved out of the way first. Everything else that moves is
        // gone from its place, as if deleted.
        let copies: HashSet<_> = preview.copies.iter().collect();
        let moved = std::mem::take(&mut preview.moved).into_iter();
        let gone: Vec<_> = moved.filter(|m| !copies.contains(m)).collect();
        preview.deletes.extend(gone);
    } else {
        // Whatever a move deletes at its source was copied first.
        preview.deletes.clear();
        preview.moved.clear();
        let copies: HashSet<_> = preview.copies.iter().collect();
        let mut replaces = existing(client, spec).await?.conflicts;
        replaces.retain(|c| copies.contains(&c.path));
        preview.replaces = replaces;
        return Ok(preview);
    }
    if !preview.copies.is_empty() {
        let there = list(client, &spec.to, true, &Map::new()).await?;
        if !there.is_empty() {
            let rules = Rules::of(client, &spec.from, &spec.to).await?;
            let there = rules.index(there);
            let here = list(client, &spec.from, true, &Map::new()).await?;
            let here: HashMap<_, _> = here.into_iter().collect();
            let replaced = preview.copies.iter().filter_map(|path| {
                let old = there.get(&rules.key(path)).filter(|e| !e.is_dir)?;
                Some(conflict(path.clone(), here.get(path)?, old))
            });
            preview.replaces = replaced.collect();
        }
    }
    Ok(preview)
}

async fn one(
    rclone: &Rclone,
    args: &[String],
    inside: &str,
    kind: JobKind,
    preview: &mut Preview,
) -> Result<(), PreviewError> {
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
    let fail = |e: std::io::Error| PreviewError::Failed(e.to_string());
    let (verb, rest) = args.split_first().expect("every command has a verb");
    let mut child = rclone
        .command()
        .arg(verb)
        .args([
            "--dry-run",
            "--use-json-log",
            "-v",
            "--stats=0",
            "--retries=1",
        ])
        .args(rest)
        .stdout(Stdio::null())
        .spawn()
        .map_err(fail)?;
    let _leash = Leash::attach(&child).map_err(fail)?;
    let mut lines = BufReader::new(child.stderr.take().expect("stderr is piped")).lines();
    let mut error = String::new();
    while let Some(line) = lines.next_line().await.map_err(fail)? {
        // Better no preview than one with something missing.
        let Ok(l) = serde_json::from_str::<Line>(&line) else {
            let text = format!("rclone answered something unexpected: {line}");
            return Err(PreviewError::Failed(text));
        };
        match l.skipped.as_str() {
            "move into backup dir" if kind == JobKind::Sync => preview.deletes.push(l.object),
            m if m.starts_with("move") && kind == JobKind::Sync => preview.moved.push(l.object),
            // Keeping what is replaced. The file itself follows.
            m if m.starts_with("move ") => {}
            "copy" | "move" => {
                preview.copies.push(format!("{inside}{}", l.object));
                preview.copy_bytes += l.size.max(0);
            }
            "delete" | "remove directory" => preview.deletes.push(l.object),
            _ if matches!(l.level.as_str(), "error" | "critical") => error = l.msg,
            other if is_harmless(other) => {}
            other => {
                let text = format!("Remotarium does not know what rclone means by “{other}”");
                return Err(PreviewError::Failed(text));
            }
        }
    }
    let status = child.wait().await.map_err(fail)?;
    if !status.success() {
        if error.is_empty() {
            error = format!("rclone could not check this transfer ({status})");
        }
        return Err(PreviewError::Failed(error));
    }
    Ok(())
}

/// Steps that neither replace nor delete a file.
fn is_harmless(step: &str) -> bool {
    let starts = ["make ", "set ", "update "];
    step.is_empty() || starts.iter().any(|s| step.starts_with(s))
}
