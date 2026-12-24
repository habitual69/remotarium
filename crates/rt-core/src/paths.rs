//! Where Remotarium keeps its own files.
use std::path::PathBuf;

/// Per-user data folder. `REMOTARIUM_DATA` overrides it, for tests and portable use.
pub fn data_dir() -> std::io::Result<PathBuf> {
    let dir = match std::env::var_os("REMOTARIUM_DATA") {
        Some(d) => PathBuf::from(d),
        None => dirs::data_local_dir()
            .ok_or_else(|| std::io::Error::other("this user has no data folder"))?
            .join("Remotarium"),
    };
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}
