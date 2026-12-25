//! Transfers written as rclone commands, for previews and for copying to a terminal.
use crate::{
    cli::Rclone,
    jobs::{Existing, JobKind, JobSpec},
    two_way,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    PowerShell,
    Posix,
}

impl Shell {
    /// What people most likely paste into on this computer.
    pub const HERE: Self = if cfg!(windows) {
        Self::PowerShell
    } else {
        Self::Posix
    };

    pub fn quote(self, text: &str) -> String {
        let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=\\".contains(c);
        let safe = |c: char| plain(c) && !(c == '\\' && self == Self::Posix);
        if !text.is_empty() && text.chars().all(safe) {
            return text.to_owned();
        }
        match self {
            Self::Posix => format!("'{}'", text.replace('\'', r"'\''")),
            Self::PowerShell => {
                let mut out = String::from("'");
                for c in text.chars() {
                    out.push(c);
                    // PowerShell also ends a string at typographic quotes.
                    if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
                        out.push(c);
                    }
                }
                out + "'"
            }
        }
    }
}

/// The arguments of each rclone command that together do this transfer. Expects a job
/// that is already [`narrowed`](crate::preview::narrowed), because a command for a single
/// file can't have filters.
pub fn args(spec: &JobSpec) -> Vec<Vec<String>> {
    let mut shared = vec![];
    match spec.existing {
        Existing::Overwrite => {}
        Existing::Skip => shared.push("--ignore-existing".into()),
        Existing::ReplaceOlder => shared.push("--update".into()),
    }
    if let Some(rate) = &spec.per_file_limit {
        shared.push(format!("--bwlimit-file={rate}"));
    }
    if spec.dry_run {
        shared.push("--dry-run".into());
    }
    let moving = spec.kind == JobKind::Move;
    let one = |verb: &str, dir: bool, from: String, to: String| {
        let mut all = vec![verb.to_owned()];
        if dir {
            all.push("--create-empty-src-dirs".into());
        }
        if dir && moving {
            all.push("--delete-empty-src-dirs".into());
        }
        all.extend(shared.iter().cloned());
        all.extend(if dir {
            spec.options.args()
        } else {
            spec.options.without_filters().args()
        });
        // Names may start with a dash.
        all.extend(["--".into(), from, to]);
        all
    };
    let verb = match spec.kind {
        JobKind::Copy => "copy",
        JobKind::Move => "move",
        JobKind::Sync => "sync",
        JobKind::TwoWay => "bisync",
    };
    if spec.is_whole() {
        return vec![one(verb, true, spec.from.full(), spec.to.full())];
    }
    let each = spec.items.iter().map(|i| {
        let (from, to) = (spec.from.join(&i.name).full(), spec.to.join(&i.name).full());
        if i.is_dir {
            one(verb, true, from, to)
        } else {
            one(&format!("{verb}to"), false, from, to)
        }
    });
    each.collect()
}

/// Text to paste into a terminal, one command per line.
pub fn text(spec: &JobSpec, rclone: &Rclone, shell: Shell) -> String {
    let program = rclone.binary.to_string_lossy();
    let mut start = shell.quote(&program);
    if start.starts_with('\'') && shell == Shell::PowerShell {
        start.insert_str(0, "& ");
    }
    if let Some(config) = &rclone.config {
        let flag = format!("--config={}", config.display());
        start = format!("{start} {}", shell.quote(&flag));
    }
    let all = match spec.kind {
        JobKind::TwoWay => {
            let first = two_way::is_first(rclone, spec);
            vec![two_way::args(rclone, spec, first, false, spec.dry_run)]
        }
        _ => args(spec),
    };
    let lines = all.into_iter().map(|line| {
        let words = line.iter().map(|w| shell.quote(w));
        std::iter::once(start.clone())
            .chain(words)
            .collect::<Vec<_>>()
            .join(" ")
    });
    lines.collect::<Vec<_>>().join("\n")
}
