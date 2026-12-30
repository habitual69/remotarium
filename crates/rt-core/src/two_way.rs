//! Keeps two folders the same, with changes on either side.
//!
//! This runs `rclone bisync` as a process. Through the API, 1.72 can report a first run that
//! copied nothing as done.
//!
//! rclone remembers both sides in a folder. It would take a change of filters for deleted
//! files, so each combination of places and filters gets a folder of its own, and starts
//! with a new first run, which never deletes anything.
use crate::{
    cli::Rclone,
    jobs::JobSpec,
    preview::{LOG, LogLine, Preview, PreviewError, Rules, is_harmless, list, replaced},
    runner::Run,
};
use rt_rc::{Client, types::Stats};
use serde::{Deserialize, Serialize};
use serde_json::Map;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::PathBuf};

/// Which version keeps its name if both sides changed a file. The other one is kept too,
/// under a new name, except in the first run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Prefer {
    #[default]
    Newer,
    From,
    To,
}

impl Prefer {
    fn flag(self) -> &'static str {
        match self {
            Self::Newer => "newer",
            Self::From => "path1",
            Self::To => "path2",
        }
    }
}

/// Options that mean something else here, or whose changes rclone would not notice.
pub(crate) const REFUSED: [(&str, &str); 18] = [
    ("exclude-from", FILE),
    ("include-from", FILE),
    ("filter-from", FILE),
    ("files-from", FILE),
    ("files-from-raw", FILE),
    ("files-from0", FILE),
    ("metadata-exclude-from", FILE),
    ("metadata-include-from", FILE),
    ("metadata-filter-from", FILE),
    // A folder with the marker file looks as if it was deleted.
    (
        "exclude-if-present",
        "a new marker file would delete the folder on the other side",
    ),
    ("metadata-exclude", DETAILS),
    ("metadata-include", DETAILS),
    ("metadata-filter", DETAILS),
    ("delete-excluded", "it would delete files that you left out"),
    ("max-delete", "you are asked before anything is deleted"),
    ("backup-dir", "both sides would share it"),
    ("max-age", "files would drop out as they get older"),
    ("min-age", "files would appear as they get older"),
];
const DETAILS: &str = "files would drop out when their details change";
const FILE: &str = "rules in a file can change without being noticed. Enter them here instead";

/// Belongs to these two places with these filters, and to nothing else.
fn folder(rclone: &Rclone, spec: &JobSpec) -> PathBuf {
    let mut hash = Sha256::new();
    let filters = spec.options.only_filters().args();
    let ends = [spec.from.full(), spec.to.full(), spec.places.clone()];
    for part in ends.iter().chain(&filters) {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    let name = hash
        .finalize()
        .iter()
        .take(12)
        .fold(String::new(), |s, b| s + &format!("{b:02x}"));
    rclone.memory.join(name)
}

/// Whether nothing is known about these two folders yet. The job must come from
/// [`narrowed`](crate::preview::narrowed), which finds out what its remotes stand for.
pub fn is_first(rclone: &Rclone, spec: &JobSpec) -> bool {
    let Ok(files) = std::fs::read_dir(folder(rclone, spec)) else {
        return true;
    };
    let names: Vec<_> = files
        .flatten()
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .collect();
    let has = |end: &str| names.iter().any(|n| n.ends_with(end));
    !(has(".path1.lst") && has(".path2.lst"))
}

/// Removes what a run that was cut off left behind. Only for folders that no run uses now.
fn unlock(dir: PathBuf) {
    for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if file.path().extension().is_some_and(|e| e == "lck") {
            let _ = std::fs::remove_file(file.path());
        }
    }
}
/// For the start of the app, when nothing runs yet.
pub(crate) fn unlock_all(rclone: &Rclone) {
    for dir in std::fs::read_dir(&rclone.memory)
        .into_iter()
        .flatten()
        .flatten()
    {
        unlock(dir.path());
    }
}

/// The arguments of the command. They leave out half-written files of a run that was cut off,
/// which would otherwise be copied to the other side as new ones. `force` allows what rclone thinks is too drastic.
pub(crate) fn args(
    rclone: &Rclone,
    spec: &JobSpec,
    first: bool,
    force: bool,
    dry: bool,
) -> Vec<String> {
    let prefer = spec.prefer.flag();
    let mut all = vec![
        "bisync".to_owned(),
        format!("--workdir={}", folder(rclone, spec).display()),
        "--resilient".into(),
        "--recover".into(),
        "--create-empty-src-dirs".into(),
        "--conflict-loser=num".into(),
        format!("--conflict-resolve={prefer}"),
    ];
    if first {
        all.push(format!("--resync-mode={prefer}"));
    }
    if force {
        all.push("--force".into());
    }
    if dry {
        all.push("--dry-run".into());
    }
    if let Some(rate) = &spec.per_file_limit {
        all.push(format!("--bwlimit-file={rate}"));
    }
    // Before the person's own rules, because the first match counts.
    all.push(format!("--filter=- *.{}.partial", "[0-9a-f]".repeat(8)));
    all.extend(spec.options.args());
    all.extend(["--".into(), spec.from.full(), spec.to.full()]);
    all
}

fn logged(mut args: Vec<String>, stats: &str) -> Vec<String> {
    args.splice(1..1, LOG.map(String::from));
    if !stats.is_empty() {
        args.splice(1..1, [stats.to_owned(), "--stats-log-level=NOTICE".into()]);
        args.retain(|a| a != "--stats=0");
    }
    args
}

/// What the next run would do. Changes nothing.
pub(crate) async fn preview(
    rclone: &Rclone,
    client: &Client,
    spec: &JobSpec,
) -> Result<Preview, PreviewError> {
    let mut first = is_first(rclone, spec);
    let mut found = look(rclone, spec, first, false).await;
    if !first && found.as_ref().is_err_and(|e| has_forgotten(e)) {
        // Of no use any more, and it would hide that this is a first run.
        let _ = std::fs::remove_dir_all(folder(rclone, spec));
        first = true;
        found = look(rclone, spec, first, false).await;
    }
    let found = match found {
        Err(e) if !first && is_drastic(&e) => {
            let mut p = look(rclone, spec, first, true)
                .await
                .map_err(PreviewError::Failed)?;
            p.drastic = true;
            Ok(p)
        }
        r => r.map_err(PreviewError::Failed),
    };
    let mut found = found?;
    found.first = first;
    if !(found.copies.is_empty() && found.back.is_empty()) {
        // Of these, both versions are kept.
        let both: HashSet<_> = found.both.iter().collect();
        let (from, to) = (&spec.from, &spec.to);
        let here = list(client, from, true, &Map::new()).await?;
        let there = list(client, to, true, &Map::new()).await?;
        // Each side has its own idea of which names are the same.
        let rules = Rules::of(client, from, to, &spec.options).await?;
        let back_rules = Rules::of(client, to, from, &spec.options).await?;
        for (paths, new, old, rules) in [
            (&found.copies, &here, &there, rules),
            (&found.back, &there, &here, back_rules),
        ] {
            let paths = paths.iter().filter(|p| !both.contains(p)).cloned();
            let paths: Vec<_> = paths.collect();
            let more = replaced(&paths, new, old.clone(), &rules, &found.sizes);
            found.replaces.extend(more);
        }
    }
    Ok(found)
}

/// What it remembers is damaged or for other folders. Only a new first run helps.
fn has_forgotten(error: &str) -> bool {
    error.contains("cannot find prior")
}

pub(crate) fn is_drastic(error: &str) -> bool {
    ["too many deletes", "all files were changed"]
        .iter()
        .any(|t| error.contains(t))
}

async fn look(
    rclone: &Rclone,
    spec: &JobSpec,
    first: bool,
    force: bool,
) -> Result<Preview, String> {
    let args = logged(args(rclone, spec, first, force, true), "");
    let mut run = Run::start(rclone, &args, None).map_err(|e| e.to_string())?;
    let mut found = Preview::default();
    let mut error = String::new();
    // Whether the lines that follow are about changes in `from`.
    let mut back = false;
    while let Some(line) = run.next().await {
        if !line.err {
            continue;
        }
        let Ok(l) = serde_json::from_str::<LogLine>(&line.text) else {
            return Err(format!(
                "rclone answered something unexpected: {}",
                line.text
            ));
        };
        let msg = crate::runner::plain(&l.msg);
        if msg.contains("Resync is copying files to") || msg.contains("Do queued copies to") {
            back = msg.trim_end().ends_with("Path1");
        }
        if let Some((_, path)) = msg.split_once("New or changed in both paths") {
            found
                .both
                .push(path.trim_start_matches([' ', '-']).trim_end().to_owned());
        }
        if l.size >= 0 && !l.skipped.is_empty() {
            found.sizes.insert(l.object.clone(), l.size);
        }
        match l.skipped.as_str() {
            "copy" | "move" => {
                let into = if back {
                    &mut found.back
                } else {
                    &mut found.copies
                };
                into.push(l.object);
                found.copy_bytes += l.size.max(0);
            }
            "delete" | "remove directory" => {
                let into = if back {
                    &mut found.back_deletes
                } else {
                    &mut found.deletes
                };
                into.push(l.object);
            }
            _ if l.is_error() => note(&mut error, &l),
            // A new name for one of two versions that are both kept.
            step if step == "rename" || step.starts_with("move to ") || is_harmless(step) => {}
            step => {
                return Err(format!(
                    "Remotarium does not know what rclone means by “{step}”"
                ));
            }
        }
    }
    match run.wait().await {
        Ok(()) => Ok(found),
        Err(_) if !error.is_empty() => Err(error),
        Err(e) => Err(e),
    }
}

/// Keeps the first error, which has the reason. The later ones only say that it stopped.
fn note(error: &mut String, l: &LogLine) {
    if error.is_empty() {
        let text = crate::runner::plain(&l.msg);
        let text = text.trim_start_matches("Bisync critical error: ");
        *error = text.lines().next().unwrap_or_default().trim().to_owned();
    }
}

/// Runs it. Returns `false` if it was stopped. With `keep`, it ends with an error that
/// [`is_drastic`] instead of deleting even one file.
pub(crate) async fn run(
    rclone: &Rclone,
    spec: &JobSpec,
    (first, force, keep): (bool, bool, bool),
    mut stop: tokio::sync::watch::Receiver<bool>,
    mut progress: impl FnMut(Stats),
) -> Result<bool, String> {
    let mut args = args(rclone, spec, first, force, spec.dry_run);
    if keep {
        args.insert(1, "--max-delete=0".into());
    }
    let args = logged(args, "--stats=500ms");
    let mut run = Run::start(rclone, &args, None).map_err(|e| e.to_string())?;
    let mut error = String::new();
    loop {
        let line = tokio::select! {
            l = run.next() => l,
            true = async { stop.wait_for(|s| *s).await.is_ok() } => {
                run.stop().await;
                unlock(folder(rclone, spec));
                return Ok(false);
            }
        };
        let Some(line) = line else { break };
        let Ok(mut l) = serde_json::from_str::<LogLine>(&line.text) else {
            continue;
        };
        if let Some(stats) = l.stats.take().and_then(|s| serde_json::from_value(s).ok()) {
            progress(stats);
        } else if l.is_error() {
            note(&mut error, &l);
        }
    }
    let ended = run.wait().await;
    unlock(folder(rclone, spec));
    match ended {
        Ok(()) => Ok(true),
        Err(_) if !error.is_empty() => Err(error),
        Err(e) => Err(e),
    }
}
