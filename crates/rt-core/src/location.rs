//! A folder or file on any remote or on this computer.
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Location {
    /// `gdrive:` for a remote, `C:/`, `//server/share/` or `/` for this computer.
    pub fs: String,
    /// Path inside `fs`, with `/` between parts and none at the ends.
    pub path: String,
}

impl Location {
    pub fn remote(name: &str) -> Self {
        Self {
            fs: format!("{name}:"),
            path: String::new(),
        }
    }

    pub fn local(path: &Path) -> Self {
        let text = path.to_string_lossy();
        if !cfg!(windows) {
            return Self {
                fs: "/".into(),
                path: text.trim_matches('/').to_owned(),
            };
        }
        let text = text.replace('\\', "/");
        let text = text.strip_prefix("//?/").unwrap_or(&text);
        // Keep `server/share` with the root: neither can be listed or removed on its own.
        let root = if let Some(unc) = text.strip_prefix("//") {
            2 + unc.match_indices('/').nth(1).map_or(unc.len(), |(i, _)| i)
        } else {
            text.find('/').unwrap_or(text.len())
        };
        Self {
            fs: format!("{}/", &text[..root]),
            path: text[root..].trim_matches('/').to_owned(),
        }
    }

    pub fn is_local(&self) -> bool {
        self.fs.ends_with('/')
    }
    pub fn is_root(&self) -> bool {
        self.path.is_empty()
    }

    pub fn join(&self, name: &str) -> Self {
        let path = if self.path.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.path)
        };
        Self {
            fs: self.fs.clone(),
            path,
        }
    }

    pub fn parent(&self) -> Option<Self> {
        (!self.is_root()).then(|| Self {
            fs: self.fs.clone(),
            path: self
                .path
                .rsplit_once('/')
                .map_or(String::new(), |(p, _)| p.to_owned()),
        })
    }

    /// Last path part, or the remote or drive name at the top.
    pub fn name(&self) -> &str {
        match self.path.rsplit('/').next() {
            Some(n) if !n.is_empty() => n,
            _ => self.root_name(),
        }
    }

    pub fn root_name(&self) -> &str {
        match self.fs.trim_end_matches([':', '/']) {
            "" => "/",
            _ if self.is_local() => self.fs.trim_end_matches('/'),
            name => name,
        }
    }

    /// The form rclone accepts as a whole, e.g. `gdrive:Photos/2026`.
    pub fn full(&self) -> String {
        format!("{}{}", self.fs, self.path)
    }

    /// The form shown to people.
    pub fn display(&self) -> String {
        if self.is_local() && cfg!(windows) {
            self.full().replace('/', "\\")
        } else {
            self.full()
        }
    }

    /// Whether `other` is this place or somewhere below it.
    pub fn contains(&self, other: &Self) -> bool {
        let fold = |s: &str| {
            if self.is_local() && cfg!(any(windows, target_os = "macos")) {
                s.to_lowercase()
            } else {
                s.to_owned()
            }
        };
        let (a, b) = (fold(&self.path), fold(&other.path));
        fold(&self.fs) == fold(&other.fs)
            && (a.is_empty() || a == b || b.starts_with(&format!("{a}/")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(fs: &str, path: &str) -> Location {
        Location {
            fs: fs.into(),
            path: path.into(),
        }
    }

    #[test]
    fn walks_up_and_down() {
        let l = Location::remote("gdrive").join("Photos").join("2026");
        assert_eq!(l.full(), "gdrive:Photos/2026");
        assert_eq!(l.name(), "2026");
        let top = l.parent().unwrap().parent().unwrap();
        assert_eq!((top.name(), top.parent()), ("gdrive", None));
    }

    #[test]
    fn contains_respects_part_borders() {
        let a = at("g:", "Photos");
        assert!(a.contains(&at("g:", "Photos/2026")) && a.contains(&a));
        assert!(!a.contains(&at("g:", "Photos2")) && !a.contains(&at("h:", "Photos")));
        assert!(at("g:", "").contains(&a));
    }

    #[cfg(windows)]
    #[test]
    fn splits_windows_paths() {
        for (path, fs, rest) in [
            (r"C:\Users\Me", "C:/", "Users/Me"),
            ("D:", "D:/", ""),
            (r"\\nas\share\a b", "//nas/share/", "a b"),
            (r"\\?\C:\x", "C:/", "x"),
        ] {
            assert_eq!(Location::local(Path::new(path)), at(fs, rest));
        }
        assert_eq!(at("C:/", "a/b").display(), r"C:\a\b");
        assert_eq!(at("C:/", "").root_name(), "C:");
    }
}
