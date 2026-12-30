//! What a transfer would do, before it does it.
use crate::{
    cli::Rclone,
    command_line,
    jobs::{JobKind, JobSpec},
    location::Location,
    options::{Catalog, OptionError, Options, Request},
    places,
    runner::Run,
    two_way,
};
use icu_normalizer::ComposingNormalizer;
use jiff::Timestamp;
use rt_rc::{Client, RcError, types::Entry};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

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
pub(crate) struct Rules {
    ignore_case: bool,
    precision: i128,
    /// Count files as different if only their size could be compared. rclone would call
    /// them the same, and a move then deletes the source without copying it.
    careful: bool,
}

/// rclone gives a hundred years for services that keep no times.
const NO_TIMES: i128 = 365 * 86_400 * 1_000_000_000;

impl Rules {
    /// For files that are written into `to`.
    pub(crate) async fn of(
        client: &Client,
        from: &Location,
        to: &Location,
        options: &Options,
    ) -> Result<Self, RcError> {
        let (a, b) = tokio::try_join!(client.info(&from.fs), client.info(&to.fs))?;
        Ok(Self {
            ignore_case: b.features.get("CaseInsensitive") == Some(&true)
                || options.get("ignore-case-sync").is_some(),
            precision: a.precision.max(b.precision).max(1).into(),
            careful: false,
        })
    }
    /// The same for names that rclone takes for one file. An accent may be a sign of its own,
    /// as on a Mac, or part of the letter.
    fn key(&self, name: &str) -> String {
        let name = ComposingNormalizer::new_nfc().normalize(name);
        if self.ignore_case {
            name.to_lowercase()
        } else {
            name.into_owned()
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

/// Which of these files take the place of another one, given what is in both places now.
pub(crate) fn replaced(
    paths: &[String],
    new: &[(String, Entry)],
    old: Vec<(String, Entry)>,
    rules: &Rules,
    sizes: &HashMap<String, i64>,
) -> Vec<Conflict> {
    let new: HashMap<_, _> = new.iter().map(|(p, e)| (p.as_str(), e)).collect();
    let old = rules.index(old);
    let replaced = paths.iter().filter_map(|path| {
        let old = old.get(&rules.key(path)).filter(|e| !e.is_dir)?;
        let new = match new.get(path.as_str()) {
            Some(new) => conflict(path.clone(), new, old),
            // It may have another name there. Something is replaced all the same.
            None => Conflict {
                path: path.clone(),
                new_size: sizes.get(path).copied().unwrap_or_default(),
                old_size: old.size,
                new_time: String::new(),
                old_time: old.mod_time.clone(),
            },
        };
        Some(new)
    });
    replaced.collect()
}

fn nanos(time: &str) -> Option<i128> {
    Some(time.parse::<Timestamp>().ok()?.as_nanosecond())
}

pub async fn existing(client: &Client, spec: &JobSpec) -> Result<Existing, RcError> {
    let mut found = Existing::default();
    if matches!(spec.kind, JobKind::Sync | JobKind::TwoWay) {
        return Ok(found);
    }
    let there = list(client, &spec.to, spec.whole, &Map::new()).await?;
    if there.is_empty() {
        return Ok(found);
    }
    let mut rules = Rules::of(client, &spec.from, &spec.to, &spec.options).await?;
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

pub(crate) fn conflict(path: String, new: &Entry, old: &Entry) -> Conflict {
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
    let request = (Map::new(), filter.clone());
    match list_there(client, at, recurse, &request).await {
        Err(RcError::NotFound(_)) => Ok(vec![]),
        r => r,
    }
}

/// As [`list`], but it is an error if the folder is not there.
pub(crate) async fn list_there(
    client: &Client,
    at: &Location,
    recurse: bool,
    (config, filter): &Request,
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
                       "_config": config, "_filter": filter });
    let mut reply = client.raw("operations/list", body).await?;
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
    /// Only for two-way syncs: files that go the other way, and files deleted there.
    pub back: Vec<String>,
    pub back_deletes: Vec<String>,
    /// Changed on both sides. Both versions are kept, one under a new name.
    pub both: Vec<String>,
    /// Nothing is known about the two sides yet, so nothing is deleted either.
    pub first: bool,
    /// More than rclone does without being told twice.
    pub drastic: bool,
    /// Of the files named here, as far as rclone told.
    pub sizes: HashMap<String, i64>,
    /// When the files in `deletes` were changed. Not for two-way syncs, which keep a file that
    /// changed after it was deleted on the other side.
    pub deleted_times: HashMap<String, String>,
    /// Some files only get the right time.
    pub retimes: bool,
}

/// What happens to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum What {
    New,
    Updated,
    Deleted,
    /// It changed on both sides, and both versions are kept.
    Both,
}

/// One file of a [`Preview`].
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub path: String,
    pub what: What,
    /// Happens in `from`, and not in `to` as usual.
    pub back: bool,
    pub size: Option<i64>,
    /// Both versions of a file that is replaced.
    pub old: Option<Conflict>,
}

/// How many files a job is about to change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub new: usize,
    pub updated: usize,
    pub deleted: usize,
    /// How many of all these happen in `from`.
    pub back: usize,
}

impl Tally {
    pub fn total(&self) -> usize {
        self.new + self.updated + self.deleted
    }
}

/// Without the folders that go together with what is in them.
fn deleted(paths: &[String]) -> impl Iterator<Item = &String> {
    let mut around = HashSet::new();
    for p in paths {
        // Whoever has the outer ones already has them for this folder too.
        let outer = p.match_indices('/').rev().map(|(i, _)| &p[..i]);
        outer.take_while(|f| around.insert(*f)).for_each(drop);
    }
    paths.iter().filter(move |p| !around.contains(p.as_str()))
}

impl Preview {
    /// Every change, first what can't be undone.
    pub fn changes(&self) -> Vec<Change> {
        let old: HashMap<_, _> = self.replaces.iter().map(|c| (&c.path, c)).collect();
        let both: HashSet<_> = self.both.iter().collect();
        let mut all = vec![];
        for (paths, back) in [(&self.deletes, false), (&self.back_deletes, true)] {
            all.extend(deleted(paths).map(|path| Change {
                path: path.clone(),
                what: What::Deleted,
                back,
                size: self.sizes.get(path).copied(),
                old: None,
            }));
        }
        for (paths, back) in [(&self.copies, false), (&self.back, true)] {
            all.extend(paths.iter().map(|path| {
                let old = old.get(path).map(|c| (*c).clone());
                let what = match &old {
                    _ if both.contains(path) => What::Both,
                    Some(_) => What::Updated,
                    None => What::New,
                };
                let size = self.sizes.get(path).copied();
                Change {
                    path: path.clone(),
                    what,
                    back,
                    size: size.or(old.as_ref().map(|c| c.new_size)),
                    old,
                }
            }));
        }
        let order = |w| match w {
            What::Deleted => 0,
            What::Updated => 1,
            What::Both => 2,
            What::New => 3,
        };
        all.sort_by(|a, b| (order(a.what), &a.path).cmp(&(order(b.what), &b.path)));
        all
    }

    pub fn tally(&self) -> Tally {
        let copies = self.copies.len() + self.back.len();
        let back_deletes = deleted(&self.back_deletes).count();
        let deleted = deleted(&self.deletes).count() + back_deletes;
        let kept: HashSet<_> = self.both.iter().collect();
        let both = self.copies.iter().chain(&self.back);
        let both = both.filter(|p| kept.contains(p)).count();
        let updated = (self.replaces.len() + both).min(copies);
        Tally {
            new: copies - updated,
            updated,
            deleted,
            back: self.back.len() + back_deletes,
        }
    }

    /// Whether a file would be lost.
    pub fn is_risky(&self) -> bool {
        let lost = [&self.deletes, &self.back_deletes];
        self.drastic || !self.replaces.is_empty() || lost.iter().any(|l| !l.is_empty())
    }

    /// Whether everything `now` destroys was already in this preview.
    pub fn covers(&self, now: &Self) -> bool {
        let within = |shown: &[String], now: &[String]| {
            let shown: HashSet<_> = shown.iter().collect();
            now.iter().all(|d| shown.contains(d))
        };
        // The same name may stand for another file by now.
        let same = |d: &String| {
            self.sizes.get(d) == now.sizes.get(d)
                && self.deleted_times.get(d) == now.deleted_times.get(d)
        };
        within(&self.deletes, &now.deletes)
            && within(&self.back_deletes, &now.back_deletes)
            && now.deletes.iter().chain(&now.back_deletes).all(same)
            && agreed(&self.replaces, &now.replaces)
            && self.first == now.first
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
/// only inside folders, and would transfer such a file anyway. Also notes what its remotes
/// stand for, if that matters.
pub async fn narrowed(client: &Client, spec: &JobSpec) -> Result<JobSpec, PreviewError> {
    let mut spec = spec.clone();
    if spec.scheduled || spec.kind == JobKind::TwoWay {
        spec.places = places::of_job(client, &spec).await?;
    }
    if spec.options.is_empty() {
        return Ok(spec);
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
        return Ok(spec);
    }
    let kept = list(client, &spec.from, false, &filter).await?;
    let kept: HashSet<_> = kept.into_iter().map(|(name, _)| name).collect();
    spec.items.retain(|i| i.is_dir || kept.contains(&i.name));
    if spec.items.is_empty() {
        let text = "the filters of this transfer exclude every chosen file";
        return Err(PreviewError::Failed(text.into()));
    }
    Ok(spec)
}

/// The files of a transfer's source, by what its filters do with them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Matches {
    pub taken: Vec<String>,
    pub skipped: Vec<String>,
}

/// What the filters of a transfer take and skip, whatever the destination has.
pub async fn matches(client: &Client, spec: &JobSpec) -> Result<Matches, PreviewError> {
    let fail = |e: OptionError| match e {
        OptionError::Rclone(e) => PreviewError::Rclone(e),
        e => PreviewError::Failed(e.to_string()),
    };
    let catalog = Catalog::load(client).await?;
    let request = catalog.confirmed(client, &spec.options).await;
    let (_, filter) = request.map_err(fail)?;
    let mut found = Matches::default();
    let mut add = |inside: &str, all: Vec<(String, Entry)>, taken: Vec<(String, Entry)>| {
        let taken: HashSet<_> = taken.into_iter().map(|(p, _)| p).collect();
        for (path, _) in all.into_iter().filter(|(_, e)| !e.is_dir) {
            let into = match taken.contains(&path) {
                true => &mut found.taken,
                false => &mut found.skipped,
            };
            into.push(format!("{inside}{path}"));
        }
    };
    let none = Map::new();
    if spec.is_whole() {
        let all = list(client, &spec.from, true, &none).await?;
        add("", all, list(client, &spec.from, true, &filter).await?);
    }
    // rclone looks at each chosen folder on its own.
    for dir in spec.items.iter().filter(|i| i.is_dir) {
        let at = spec.from.join(&dir.name);
        let all = list(client, &at, true, &none).await?;
        let taken = list(client, &at, true, &filter).await?;
        add(&format!("{}/", dir.name), all, taken);
    }
    if spec.items.iter().any(|i| !i.is_dir) {
        let chosen = |p: &str| spec.items.iter().any(|i| !i.is_dir && i.name == p);
        let mut all = list(client, &spec.from, false, &none).await?;
        all.retain(|(p, _)| chosen(p));
        add("", all, list(client, &spec.from, false, &filter).await?);
    }
    Ok(found)
}

/// Asks rclone itself what a transfer would copy, replace and delete. Changes nothing.
/// Uses separate processes, because the API reports only the last 100 files.
pub async fn dry_run(
    rclone: &Rclone,
    client: &Client,
    spec: &JobSpec,
) -> Result<Preview, PreviewError> {
    let spec = &narrowed(client, spec).await?;
    if spec.kind == JobKind::TwoWay {
        return two_way::preview(rclone, client, spec).await;
    }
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
    if preview.copies.is_empty() && preview.deletes.is_empty() {
        return Ok(preview);
    }
    let there = list(client, &spec.to, true, &Map::new()).await?;
    let gone: HashSet<_> = preview.deletes.iter().collect();
    let times = there.iter().filter(|(p, e)| !e.is_dir && gone.contains(p));
    preview.deleted_times = times
        .map(|(p, e)| (p.clone(), e.mod_time.clone()))
        .collect();
    if !(preview.copies.is_empty() || there.is_empty()) {
        let rules = Rules::of(client, &spec.from, &spec.to, &spec.options).await?;
        let here = list(client, &spec.from, true, &Map::new()).await?;
        preview.replaces = replaced(&preview.copies, &here, there, &rules, &preview.sizes);
    }
    Ok(preview)
}

/// One line of rclone's JSON log.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct LogLine {
    pub level: String,
    pub msg: String,
    pub skipped: String,
    pub object: String,
    pub size: i64,
    pub stats: Option<Value>,
}

impl LogLine {
    pub fn is_error(&self) -> bool {
        matches!(self.level.as_str(), "error" | "critical")
    }
}

pub(crate) const LOG: [&str; 4] = ["--use-json-log", "-v", "--stats=0", "--retries=1"];

async fn one(
    rclone: &Rclone,
    args: &[String],
    inside: &str,
    kind: JobKind,
    preview: &mut Preview,
) -> Result<(), PreviewError> {
    let fail = |e: std::io::Error| PreviewError::Failed(e.to_string());
    let (verb, rest) = args.split_first().expect("every command has a verb");
    let mut all = vec![verb.clone(), "--dry-run".into()];
    all.extend(LOG.map(String::from));
    all.extend_from_slice(rest);
    let mut run = Run::start(rclone, &all, None).map_err(fail)?;
    let mut error = String::new();
    while let Some(line) = run.next().await {
        if !line.err {
            continue;
        }
        // Better no preview than one with something missing.
        let Ok(l) = serde_json::from_str::<LogLine>(&line.text) else {
            let text = format!("rclone answered something unexpected: {}", line.text);
            return Err(PreviewError::Failed(text));
        };
        if l.size >= 0 && !l.skipped.is_empty() {
            preview
                .sizes
                .insert(format!("{inside}{}", l.object), l.size);
        }
        match l.skipped.as_str() {
            "move into backup dir" if kind == JobKind::Sync => preview.deletes.push(l.object),
            m if m.starts_with("move") && kind == JobKind::Sync => preview.moved.push(l.object),
            // Keeping what is replaced. The file itself follows.
            m if m.starts_with("move ") => {}
            step if step.starts_with("update ") => preview.retimes = true,
            "copy" | "move" => {
                preview.copies.push(format!("{inside}{}", l.object));
                preview.copy_bytes += l.size.max(0);
            }
            "delete" | "remove directory" => preview.deletes.push(l.object),
            _ if l.is_error() => error = l.msg,
            other if is_harmless(other) => {}
            other => {
                let text = format!("Remotarium does not know what rclone means by “{other}”");
                return Err(PreviewError::Failed(text));
            }
        }
    }
    let ended = run.wait().await;
    ended.map_err(|e| PreviewError::Failed(if error.is_empty() { e } else { error }))
}

/// Steps that neither replace nor delete a file.
pub(crate) fn is_harmless(step: &str) -> bool {
    let starts = ["make ", "set ", "update "];
    step.is_empty() || starts.iter().any(|s| step.starts_with(s))
}

/// How many files are in this folder, and how many files and folders, under these filters.
pub(crate) async fn count(
    client: &Client,
    at: &Location,
    filter: &Map<String, Value>,
) -> Result<(usize, usize), RcError> {
    let all = list(client, at, true, filter).await?;
    let files = all.iter().filter(|(_, e)| !e.is_dir).count();
    Ok((files, all.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: i64) -> (String, Entry) {
        let entry = Entry {
            name: name.into(),
            size,
            mod_time: String::new(),
            is_dir: false,
        };
        (name.to_owned(), entry)
    }

    /// Google Drive may have two files whose names differ only in case, and Windows can't.
    #[test]
    fn upper_and_lower_case_are_one_file_where_it_is_written() {
        let rules = |ignore_case| Rules {
            ignore_case,
            precision: 1,
            careful: false,
        };
        let drive = [file("Budget.xlsx", 5), file("budget.xlsx", 3)];
        let disk = vec![file("budget.xlsx", 3)];
        let paths = ["Budget.xlsx".to_owned(), "new.txt".to_owned()];
        let none = HashMap::new();
        let found = replaced(&paths, &drive, disk.clone(), &rules(true), &none);
        assert_eq!(
            (found.len(), found[0].new_size, found[0].old_size),
            (1, 5, 3)
        );
        assert!(replaced(&paths, &drive, disk, &rules(false), &none).is_empty());
    }

    /// Such as with an option that gives files other names.
    #[test]
    fn a_file_that_can_not_be_found_still_replaces_another() {
        let rules = Rules {
            ignore_case: false,
            precision: 1,
            careful: false,
        };
        let sizes = [("a".to_owned(), 7)].into();
        let found = replaced(&["a".into()], &[], vec![file("a", 3)], &rules, &sizes);
        assert_eq!((found[0].new_size, found[0].old_size), (7, 3));
    }

    #[test]
    fn a_file_in_both_versions_counts_only_if_it_is_copied() {
        let p = Preview {
            copies: vec!["new".into()],
            both: vec!["the same on both sides".into()],
            ..Preview::default()
        };
        let n = p.tally();
        assert_eq!((n.new, n.updated), (1, 0));
    }
}
