//! Reads the saved tasks of RcloneBrowser: a file of Qt data, big-endian, one record per task.
use crate::{
    jobs::{Existing, JobKind, JobSpec},
    location::Location,
    options::{Options, is_display},
    safety::Item,
    tasks::Task,
};
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct Imported {
    pub tasks: Vec<ImportedTask>,
    /// Tasks that can't work here, and why.
    pub skipped: Vec<(String, String)>,
    /// Set if the file is damaged. Tasks before the damage are still imported.
    pub problem: Option<String>,
}

#[derive(Debug)]
pub struct ImportedTask {
    pub task: Task,
    /// What works differently than in RcloneBrowser.
    pub notes: Vec<String>,
}

/// Where an installed RcloneBrowser keeps its tasks. A portable one keeps them beside itself.
pub fn default_path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        dirs::data_local_dir()
    } else {
        dirs::data_dir()
    };
    Some(base?.join("rclone-browser/rclone-browser/tasks.bin"))
}

pub fn read(bytes: &[u8]) -> Imported {
    let mut all = Imported::default();
    let mut input = Reader(bytes);
    while !input.0.is_empty() {
        match Record::read(&mut input) {
            Ok(r) => match r.convert() {
                Ok(task) => all.tasks.push(task),
                Err(why) => all.skipped.push((r.description.clone(), why)),
            },
            // Without a readable record, there is no telling where the next one starts.
            Err(why) => {
                let n = all.tasks.len() + all.skipped.len();
                all.problem = Some(format!("{why}, after task {n}"));
                break;
            }
        }
    }
    all
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], &'static str> {
        let (head, rest) = self.0.split_at_checked(n).ok_or("the file is cut off")?;
        self.0 = rest;
        Ok(head)
    }
    fn u32(&mut self) -> Result<u32, &'static str> {
        let bytes = self.take(4)?.try_into().expect("four bytes");
        Ok(u32::from_be_bytes(bytes))
    }
    fn bool(&mut self) -> Result<bool, &'static str> {
        Ok(self.take(1)?[0] != 0)
    }
    fn text(&mut self) -> Result<String, &'static str> {
        let len = self.u32()?;
        if len == u32::MAX {
            return Ok(String::new());
        }
        let (units, _) = self.take(len as usize)?.as_chunks();
        let units: Vec<_> = units.iter().map(|b| u16::from_be_bytes(*b)).collect();
        Ok(String::from_utf16_lossy(&units))
    }
}

struct Record {
    description: String,
    job_type: u32,
    operation: u32,
    /// Deletes during, after or before copying.
    timing: Option<u32>,
    skip_newer: bool,
    skip_existing: bool,
    compare: Option<u32>,
    same_filesystem: bool,
    keep_times: bool,
    transfers: String,
    checkers: String,
    bandwidth: String,
    min_size: String,
    min_age: String,
    max_age: String,
    max_depth: u32,
    connect_timeout: String,
    idle_timeout: String,
    retries: String,
    low_level_retries: String,
    delete_excluded: bool,
    excluded: String,
    extra: String,
    shared_with_me: bool,
    source: String,
    dest: String,
    is_folder: Option<bool>,
}

impl Record {
    fn read(r: &mut Reader) -> Result<Self, &'static str> {
        if r.text()? != "JobOptions" {
            return Err("the file has something else than a task");
        }
        let version = r.u32()?;
        if !(1..=3).contains(&version) {
            return Err("a task was saved by an unknown version of RcloneBrowser");
        }
        // In the order they are stored.
        let description = r.text()?;
        let (job_type, operation) = (r.u32()?, r.u32()?);
        let (sync, timing) = (r.bool()?, r.u32()?);
        let (skip_newer, skip_existing) = (r.bool()?, r.bool()?);
        let (compare, compare_by) = (r.bool()?, r.u32()?);
        let _verbose = r.bool()?;
        let record = Self {
            description,
            job_type,
            operation,
            timing: sync.then_some(timing),
            skip_newer,
            skip_existing,
            compare: compare.then_some(compare_by),
            same_filesystem: r.bool()?,
            keep_times: r.bool()?,
            transfers: r.text()?,
            checkers: r.text()?,
            bandwidth: r.text()?,
            min_size: r.text()?,
            min_age: r.text()?,
            max_age: r.text()?,
            max_depth: r.u32()?,
            connect_timeout: r.text()?,
            idle_timeout: r.text()?,
            retries: r.text()?,
            low_level_retries: r.text()?,
            delete_excluded: r.bool()?,
            excluded: r.text()?,
            extra: r.text()?,
            shared_with_me: r.bool()?,
            source: r.text()?,
            dest: r.text()?,
            is_folder: if version >= 2 { Some(r.bool()?) } else { None },
        };
        if version >= 3 {
            let _id = r.take(16)?;
        }
        Ok(record)
    }

    fn convert(&self) -> Result<ImportedTask, String> {
        let mut notes = vec![];
        let place = |text: &str| {
            Location::parse(text).ok_or_else(|| format!("“{text}” is not a full path"))
        };
        let (mut from, to) = (place(&self.source)?, place(&self.dest)?);
        let mut kind = match self.operation {
            1 => JobKind::Copy,
            2 => JobKind::Move,
            3 => JobKind::Sync,
            _ => return Err("it does not say whether to copy, move or sync".into()),
        };
        if self.shared_with_me && self.job_type == 2 {
            let path = std::mem::take(&mut from.path);
            from = from.shared_with_me(true).join(&path);
        }

        // For an upload, RcloneBrowser stored whether the destination was a folder.
        let is_file = match self.job_type {
            2 => self.is_folder == Some(false),
            _ => Path::new(&self.source).is_file(),
        };
        let mut items = vec![];
        if is_file {
            let parent = from.parent().ok_or("its source is not a file")?;
            items.push(Item {
                name: from.name().to_owned(),
                is_dir: false,
                size: 0,
            });
            from = parent;
            if kind == JobKind::Sync {
                kind = JobKind::Copy;
                notes.push("Copies its file, because only folders can be synced.".into());
            }
        }

        let mut spec = JobSpec::new(kind, from, items, to);
        spec.whole = !is_file && kind != JobKind::Sync;
        spec.existing = match (self.skip_existing, self.skip_newer) {
            (true, _) => Existing::Skip,
            (_, true) if kind == JobKind::Move => {
                notes.push(
                    "Leaves files alone that the destination already has. Replacing only older \
                     ones could delete files that were not copied."
                        .into(),
                );
                Existing::Skip
            }
            (_, true) => Existing::ReplaceOlder,
            _ => Existing::Overwrite,
        };
        spec.options = self.options(kind, &mut notes);
        if !self.bandwidth.trim().is_empty() {
            let limit = self.bandwidth.trim();
            spec.per_file_limit = Some(limit.to_owned());
            notes.push(format!(
                "The limit of {limit} is for each file, not for all together."
            ));
        }
        if let (JobKind::Sync, Some(1 | 2)) = (kind, self.timing) {
            notes.push("Deletes while copying, not before or after it.".into());
        }
        let retries = self.retries.trim();
        if !matches!(retries, "" | "3") {
            notes.push(format!(
                "Does not start over {retries} times by itself. You can retry what failed."
            ));
        }
        let name = match self.description.trim() {
            "" => format!("{} to {}", self.source, self.dest),
            name => name.to_owned(),
        };
        let task = Task {
            id: 0,
            name,
            spec,
            last_run: None,
            schedule: None,
        };
        Ok(ImportedTask { task, notes })
    }

    fn options(&self, kind: JobKind, notes: &mut Vec<String>) -> Options {
        // First, so that the task's own fields don't replace them.
        let mut o = Options::parse(&self.extra).unwrap_or_else(|_| {
            notes.push(format!(
                "Can't run until you correct its extra options: {}",
                self.extra
            ));
            Options::unreadable(&self.extra)
        });
        let shown: Vec<_> = o
            .iter()
            .map(|(n, _)| n.to_owned())
            .filter(|n| is_display(n))
            .collect();
        for name in shown {
            o.set(&name, []);
            notes.push(format!(
                "Leaves out --{name}, which only changes what rclone prints."
            ));
        }
        let mut set = |name: &str, value: &str, default: &str| {
            let value = value.trim();
            if !value.is_empty() && value != default {
                o.set(name, [value.to_owned()]);
            }
        };
        let flag = |on: bool| if on { "true" } else { "" };
        let by = self.compare.unwrap_or(0);
        if kind == JobKind::Move && matches!(by, 1..=4) {
            notes.push(
                "Compares sizes and times, because other ways could make a move delete files \
                 that were not copied."
                    .into(),
            );
        } else {
            set("checksum", flag(matches!(by, 1 | 4)), "");
            set("ignore-size", flag(matches!(by, 2 | 4)), "");
            set("size-only", flag(by == 3), "");
        }
        set("one-file-system", flag(self.same_filesystem), "");
        set("no-update-modtime", flag(self.keep_times), "");
        // Left out if they are what rclone does anyway.
        set("transfers", &self.transfers, "4");
        set("checkers", &self.checkers, "8");
        set("min-size", &self.min_size, "");
        set("min-age", &self.min_age, "");
        set("max-age", &self.max_age, "");
        set("max-depth", &self.max_depth.to_string(), "0");
        set("low-level-retries", &self.low_level_retries, "10");
        set("delete-excluded", flag(self.delete_excluded), "");
        let times = [(&self.connect_timeout, "60"), (&self.idle_timeout, "300")];
        if times
            .iter()
            .any(|(t, usual)| !matches!(t.trim(), "") && t.trim() != *usual)
        {
            notes.push(
                "Uses rclone's usual time limits for connections, because they can't be set for \
                 one transfer."
                    .into(),
            );
        }
        let more = self.excluded.lines().filter(|l| !l.is_empty());
        let mut rules: Vec<String> = more.map(str::to_owned).collect();
        rules.extend(o.all("exclude").iter().map(|r| (*r).to_owned()));
        o.set("exclude", rules);
        o
    }
}
