//! Where Remotarium keeps its own files.
use std::{
    io::{Error, Result},
    path::{Path, PathBuf},
};

/// A folder with this name beside the program makes it portable: everything stays in there.
pub const PORTABLE: &str = "remotarium-data";

#[derive(Debug, Clone, PartialEq)]
pub struct Paths {
    pub data: PathBuf,
    pub portable: bool,
}

/// `REMOTARIUM_DATA` overrides the place, for tests.
pub fn find() -> Result<Paths> {
    let paths = match std::env::var_os("REMOTARIUM_DATA") {
        Some(d) => Paths {
            data: d.into(),
            portable: false,
        },
        None => choose(&std::env::current_exe()?, dirs::data_local_dir())
            .ok_or_else(|| Error::other("this user has no data folder"))?,
    };
    std::fs::create_dir_all(&paths.data)?;
    Ok(paths)
}

pub fn choose(program: &Path, user: Option<PathBuf>) -> Option<Paths> {
    // On a Mac the program sits in `Remotarium.app/Contents/MacOS`, and people see the bundle.
    let bundle = program
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"));
    let beside = bundle.unwrap_or(program).with_file_name(PORTABLE);
    if beside.is_dir() {
        return Some(Paths {
            data: beside,
            portable: true,
        });
    }
    Some(Paths {
        data: user?.join("Remotarium"),
        portable: false,
    })
}

/// Of the app with a window.
pub fn app() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("Remotarium"))
}

/// Of the program without a window, when a person starts it. Beside the app's own folder, so both
/// can run.
pub fn server() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join("Remotarium server"))
}

/// Of the same program as a service.
pub fn service() -> PathBuf {
    if cfg!(windows) {
        let base = std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
        PathBuf::from(base).join("Remotarium")
    } else if cfg!(target_os = "macos") {
        "/Library/Application Support/Remotarium".into()
    } else {
        "/var/lib/remotarium".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_portable_folder_wins() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("user");
        for program in ["remotarium.exe", "Remotarium.app/Contents/MacOS/remotarium"] {
            let program = dir.path().join(program);
            let _ = std::fs::remove_dir(dir.path().join(PORTABLE));
            let normal = choose(&program, Some(user.clone())).unwrap();
            assert_eq!(
                (normal.data, normal.portable),
                (user.join("Remotarium"), false)
            );
            std::fs::create_dir(dir.path().join(PORTABLE)).unwrap();
            let portable = choose(&program, None).unwrap();
            let beside = dir.path().join(PORTABLE);
            assert_eq!((portable.data, portable.portable), (beside, true));
        }
    }
}
