//! A folder or file on any remote or on this computer.
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Location {
    /// `gdrive:` for a remote, `C:/`, `//server/share/` or `/` for this computer.
    pub fs: String,
    /// Path inside `fs`, with `/` between parts and none at the ends.
    pub path: String,
}

/// A setting inside a remote's name, understood by rclone.
const SHARED: &str = ",shared_with_me=true";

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

    /// Reads what [`display`](Self::display) or [`full`](Self::full) wrote, or a person typed.
    /// Keeps spaces at the end: `Trip ` is another folder than `Trip`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim_start();
        let drive = |t: &str| {
            let b = t.as_bytes();
            cfg!(windows) && b.len() > 1 && b[0].is_ascii_alphabetic() && b[1] == b':'
        };
        if text.starts_with(['/', '\\']) || drive(text) {
            return Some(Self::local(Path::new(text)));
        }
        // Settings in a remote's name may hold colons inside quotes: `x,url="http://a":path`.
        let mut quoted = false;
        let end = text.char_indices().find(|(_, c)| {
            quoted ^= *c == '"';
            *c == ':' && !quoted
        })?;
        let (fs, path) = text.split_at(end.0 + 1);
        (fs.len() > 1).then(|| Self {
            fs: fs.to_owned(),
            path: path.trim_matches('/').to_owned(),
        })
    }

    /// Whether this shows what other people shared, in Google Drive.
    pub fn is_shared_with_me(&self) -> bool {
        self.fs.contains(SHARED)
    }
    /// The top of the same drive, showing either what others shared or one's own files.
    pub fn shared_with_me(&self, on: bool) -> Self {
        let mut fs = self.fs.replace(SHARED, "");
        if on && !self.is_local() {
            fs.insert_str(self.root_name().len(), SHARED);
        }
        Self {
            fs,
            path: String::new(),
        }
    }

    /// Last path part, or the remote or drive name at the top.
    pub fn name(&self) -> &str {
        match self.path.rsplit('/').next() {
            Some(n) if !n.is_empty() => n,
            _ => self.root_name(),
        }
    }

    pub fn root_name(&self) -> &str {
        if self.is_local() {
            return match self.fs.trim_end_matches('/') {
                "" => "/",
                drive => drive,
            };
        }
        // Without settings, as in `gdrive,shared_with_me=true:`.
        let end = self.fs.find([',', ':']).unwrap_or(self.fs.len());
        &self.fs[..end]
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

    /// For places where others may read it: without settings that somebody wrote into the
    /// remote's name, as they may hold a password.
    pub fn without_settings(&self) -> String {
        let shown = Self {
            fs: self.fs.replace(SHARED, ""),
            path: self.path.clone(),
        };
        if self.is_local() || !shown.fs.contains([',', '=']) {
            return shown.display();
        }
        let name = shown.fs.trim_start_matches(':');
        let end = name.find([',', ':']).unwrap_or(name.len());
        format!("{}:{}", &name[..end], self.path)
    }

    /// Whether both are on one drive or remote, so that a move need not send anything.
    pub fn same_drive(&self, other: &Self) -> bool {
        let top = Self {
            fs: self.fs.clone(),
            path: String::new(),
        };
        top.contains(other)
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
    fn a_password_in_a_name_is_not_shown() {
        let shown = |fs| at(fs, "Work").without_settings();
        assert_eq!(shown("gdrive:"), "gdrive:Work");
        assert_eq!(shown("gdrive,shared_with_me=true:"), "gdrive:Work");
        assert_eq!(shown(":sftp,host=h,user=u,pass=\"a:b\":"), "sftp:Work");
        assert_eq!(shown("box,token=x:"), "box:Work");
        let disk = at("D:/", "a, b=c").without_settings();
        assert_eq!(disk.replace('\\', "/"), "D:/a, b=c");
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
    fn parses_places() {
        for (text, fs, path) in [
            ("gd:a/b", "gd:", "a/b"),
            ("gd:/a b/", "gd:", "a b"),
            ("gd:", "gd:", ""),
            // Another folder than `Trip`.
            (" gd:a/Trip ", "gd:", "a/Trip "),
            ("g,shared_with_me=true:x", "g,shared_with_me=true:", "x"),
            ("w,url=\"http://h:1/\":d/e", "w,url=\"http://h:1/\":", "d/e"),
        ] {
            let l = Location::parse(text).unwrap();
            assert_eq!(l, at(fs, path), "{text}");
            assert_eq!(Location::parse(&l.full()), Some(l));
        }
        assert_eq!(Location::parse("g,x=1:").unwrap().root_name(), "g");
        for text in ["", "folder", ":", "a/b"] {
            assert_eq!(Location::parse(text), None, "{text}");
        }
        #[cfg(windows)]
        for text in [r"C:\a\b", "C:/a/b", r"\\nas\share\x", "D:"] {
            let l = Location::parse(text).unwrap();
            assert!(l.is_local(), "{text}");
            assert_eq!(Location::parse(&l.display()), Some(l));
        }
        #[cfg(not(windows))]
        assert_eq!(Location::parse("/a/b").unwrap(), at("/", "a/b"));
    }

    #[test]
    fn shared_files_have_their_own_root() {
        let mine = at("g,team=1:", "a/b");
        let shared = mine.shared_with_me(true);
        assert_eq!(shared, at("g,shared_with_me=true,team=1:", ""));
        assert!(shared.is_shared_with_me() && !mine.is_shared_with_me());
        assert_eq!(shared.shared_with_me(true), shared);
        assert_eq!(shared.shared_with_me(false), at("g,team=1:", ""));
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
