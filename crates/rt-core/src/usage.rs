//! What takes up space in a place, folder by folder.
use crate::{cli::Rclone, live::Live, runner::Run};
use serde::Deserialize;
use std::collections::HashMap;

/// Only the largest files of each folder are kept by name, so that millions fit.
const NAMED: usize = 200;

#[derive(Debug, Default)]
struct Dir {
    size: u64,
    files: u64,
    dirs: Vec<String>,
    /// Largest first, once there are too many.
    named: Vec<(u64, String)>,
}

#[derive(Debug)]
pub struct Tree {
    /// By path from the top, which is empty.
    dirs: HashMap<String, Dir>,
    /// Files whose size the storage does not know.
    pub unknown: u64,
    pub done: bool,
    /// Why the sizes are not complete.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// How many files. More than one only for folders and for the small files at the end.
    pub files: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct File {
    path: String,
    size: i64,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            dirs: HashMap::from([(String::new(), Dir::default())]),
            unknown: 0,
            done: false,
            error: None,
        }
    }
}

impl Tree {
    fn add(&mut self, file: &File) {
        if file.size < 0 {
            self.unknown += 1;
        }
        let size = u64::try_from(file.size).unwrap_or(0);
        let (mut at, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
        let home = self.dir(at);
        home.named.push((size, name.into()));
        if home.named.len() > 2 * NAMED {
            home.named.sort_unstable_by(|a, b| b.cmp(a));
            home.named.truncate(NAMED);
        }
        loop {
            let dir = self.dir(at);
            dir.size += size;
            dir.files += 1;
            if at.is_empty() {
                break;
            }
            at = at.rsplit_once('/').map_or("", |(up, _)| up);
        }
    }

    /// Makes the folder, and those above it, if they are new.
    fn dir(&mut self, path: &str) -> &mut Dir {
        let (mut below, mut new) = (path, !self.dirs.contains_key(path));
        while new {
            self.dirs.entry(below.into()).or_default();
            let (up, name) = below.rsplit_once('/').unwrap_or(("", below));
            new = !self.dirs.contains_key(up);
            self.dirs
                .entry(up.into())
                .or_default()
                .dirs
                .push(name.into());
            below = up;
        }
        self.dirs.entry(path.into()).or_default()
    }

    /// Size and number of files of a folder and all below it.
    pub fn total(&self, path: &str) -> (u64, u64) {
        self.dirs.get(path).map_or((0, 0), |d| (d.size, d.files))
    }

    /// What is in a folder, largest first. The last part stands for files without a name.
    pub fn parts(&self, path: &str) -> Vec<Part> {
        let Some(dir) = self.dirs.get(path) else {
            return vec![];
        };
        let below = dir.dirs.iter().map(|name| {
            let (size, files) = self.total(&join(path, name));
            Part {
                name: name.clone(),
                is_dir: true,
                size,
                files,
            }
        });
        let mut named = dir.named.clone();
        named.sort_unstable_by(|a, b| b.cmp(a));
        named.truncate(NAMED);
        let named = named.into_iter().map(|(size, name)| Part {
            name,
            is_dir: false,
            size,
            files: 1,
        });
        let mut all: Vec<_> = below.chain(named).collect();
        all.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        let sum = |f: fn(&Part) -> u64| all.iter().map(f).sum::<u64>();
        let rest = dir.files - sum(|p| p.files);
        if rest > 0 {
            all.push(Part {
                name: String::new(),
                is_dir: false,
                size: dir.size - sum(|p| p.size),
                files: rest,
            });
        }
        all
    }
}

pub fn join(path: &str, name: &str) -> String {
    match path {
        "" => name.into(),
        _ => format!("{path}/{name}"),
    }
}

/// Lists everything below a place. Must run inside tokio.
pub fn scan(rclone: Rclone, place: String) -> Live<Tree> {
    Live::start(Tree::default(), move |tree| async move {
        let args = [
            "lsjson",
            "--recursive",
            "--files-only",
            "--no-modtime",
            "--no-mimetype",
            "--",
            &place,
        ];
        let args = args.map(str::to_owned);
        let work = async {
            let mut run = Run::start(&rclone, &args, None).map_err(|e| e.to_string())?;
            while let Some(line) = run.next().await {
                let text = line.text.trim_end_matches(',');
                if let (false, Ok(file)) = (line.err, serde_json::from_str::<File>(text)) {
                    tree.update(|t| t.add(&file));
                }
            }
            run.wait().await
        };
        let end = work.await;
        tree.update(|t| {
            t.done = true;
            t.error = end.err();
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, i64)]) -> Tree {
        let mut t = Tree::default();
        for (path, size) in files {
            t.add(&File {
                path: (*path).into(),
                size: *size,
            });
        }
        t
    }

    #[test]
    fn sizes_add_up() {
        let t = tree(&[
            ("a/b/c.bin", 100),
            ("a/d.txt", 5),
            ("e.txt", 7),
            ("a/doc", -1),
        ]);
        assert_eq!(
            (t.total(""), t.total("a"), t.total("a/b")),
            ((112, 4), (105, 3), (100, 1))
        );
        assert_eq!(t.unknown, 1);
        let names = |p: &str| -> Vec<_> {
            let all = t.parts(p).into_iter();
            all.map(|p| (p.name, p.is_dir, p.size)).collect()
        };
        assert_eq!(
            names(""),
            [("a".into(), true, 105), ("e.txt".into(), false, 7)]
        );
        assert_eq!(names("a")[0], ("b".into(), true, 100));
        assert_eq!(names("nowhere"), []);
    }

    #[test]
    fn many_small_files_are_summed_up() {
        let mut t = Tree::default();
        for i in 0..1000 {
            let path = format!("d/{i}");
            t.add(&File { path, size: i });
        }
        let parts = t.parts("d");
        assert_eq!(parts.len(), NAMED + 1);
        assert_eq!((parts[0].size, parts[0].name.as_str()), (999, "999"));
        assert_eq!(parts.iter().map(|p| p.size).sum::<u64>(), t.total("d").0);
        assert_eq!(parts.last().unwrap().files, 800);
    }
}
