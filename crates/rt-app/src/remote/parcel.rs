//! Files and folders on their way to the other computer.
use quinn::{RecvStream, SendStream};
use rt_core::link::{LinkError, hear_as, say_as};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt},
};

#[derive(Debug, Serialize, Deserialize)]
struct Item {
    /// Its folders and its name, from where the parcel is opened.
    path: Vec<String>,
    /// `None` is a folder.
    size: Option<u64>,
    /// In seconds.
    modified: Option<u64>,
}

/// In front of all files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Total {
    pub files: usize,
    pub bytes: u64,
}

struct Packed {
    from: PathBuf,
    item: Item,
}

/// Lists everything in these files and folders. Links are left out, as they may lead anywhere.
fn list(paths: &[PathBuf]) -> io::Result<Vec<Packed>> {
    let mut all = vec![];
    let mut open: Vec<(PathBuf, Vec<String>)> = vec![];
    for p in paths {
        let name = p.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        open.push((p.clone(), vec![name.to_string_lossy().into_owned()]));
    }
    while let Some((from, path)) = open.pop() {
        let about = std::fs::symlink_metadata(&from)?;
        if about.is_symlink() {
            continue;
        }
        if about.is_dir() {
            for e in std::fs::read_dir(&from)? {
                let e = e?;
                let mut path = path.clone();
                path.push(e.file_name().to_string_lossy().into_owned());
                open.push((e.path(), path));
            }
        }
        let since = |t: SystemTime| t.duration_since(UNIX_EPOCH).ok();
        let item = Item {
            path,
            size: about.is_file().then_some(about.len()),
            modified: about.modified().ok().and_then(since).map(|t| t.as_secs()),
        };
        all.push(Packed { from, item });
    }
    Ok(all)
}

/// Sends files and folders. `tell` gets how many bytes went, and of how many.
pub async fn send(
    to: &mut SendStream,
    paths: Vec<PathBuf>,
    tell: impl Fn(u64, u64),
) -> Result<(), LinkError> {
    let bad = |e: &dyn std::fmt::Display| LinkError::Broken(e.to_string());
    let all = tokio::task::spawn_blocking(move || list(&paths)).await;
    let all = all.map_err(|e| bad(&e))?.map_err(|e| bad(&e))?;
    let total = Total {
        files: all.iter().filter(|p| p.item.size.is_some()).count(),
        bytes: all.iter().filter_map(|p| p.item.size).sum(),
    };
    say_as(to, &total).await?;
    let mut sent = 0;
    let mut buffer = vec![0; 128 << 10];
    for p in all {
        say_as(to, &Some(&p.item)).await?;
        let Some(size) = p.item.size else { continue };
        let mut file = File::open(&p.from).await.map_err(|e| bad(&e))?.take(size);
        let mut left = size;
        while left > 0 {
            let n = file.read(&mut buffer).await.map_err(|e| bad(&e))?;
            if n == 0 {
                let name = p.from.display();
                return Err(bad(&format!("{name} became shorter while it was read")));
            }
            to.write_all(&buffer[..n]).await.map_err(|e| bad(&e))?;
            left -= n as u64;
            sent += n as u64;
            tell(sent, total.bytes);
        }
    }
    say_as(to, &None::<Item>).await
}

/// Whether this can only be the name of something right in a folder.
fn is_plain(name: &str) -> bool {
    let bad =
        |c: char| c.is_control() || "/\\".contains(c) || cfg!(windows) && "<>:\"|?*".contains(c);
    let dots = name.bytes().all(|b| b == b'.');
    // Windows drops these at the end, so another file would be meant.
    let end = cfg!(windows) && name.ends_with(['.', ' ']);
    !dots && !end && !name.contains(bad)
}

/// Puts what [`send`] sent into `folder`. Returns what lies right in it.
pub async fn receive(from: &mut RecvStream, folder: &Path) -> Result<Vec<PathBuf>, LinkError> {
    let bad = |e: &dyn std::fmt::Display| LinkError::Broken(e.to_string());
    let _: Total = hear_as(from).await?;
    tokio::fs::create_dir_all(folder)
        .await
        .map_err(|e| bad(&e))?;
    let mut top = vec![];
    let mut buffer = vec![0; 128 << 10];
    while let Some(item) = hear_as::<Option<Item>>(from).await? {
        if item.path.is_empty() || !item.path.iter().all(|n| is_plain(n)) {
            return Err(bad(&format!(
                "{:?} can't be the name of a file here",
                item.path
            )));
        }
        let mut to = folder.to_path_buf();
        to.extend(&item.path);
        if item.path.len() == 1 {
            top.push(to.clone());
        }
        let Some(mut left) = item.size else {
            tokio::fs::create_dir_all(&to).await.map_err(|e| bad(&e))?;
            continue;
        };
        if let Some(p) = to.parent() {
            tokio::fs::create_dir_all(p).await.map_err(|e| bad(&e))?;
        }
        let mut file = File::create_new(&to).await.map_err(|e| bad(&e))?;
        while left > 0 {
            let most = buffer
                .len()
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            let n = from.read(&mut buffer[..most]).await.map_err(|e| bad(&e))?;
            let n = n.ok_or_else(|| bad(&"the file is not complete"))?;
            file.write_all(&buffer[..n]).await.map_err(|e| bad(&e))?;
            left -= n as u64;
        }
        file.flush().await.map_err(|e| bad(&e))?;
        let file = file.into_std().await;
        if let Some(t) = item.modified {
            // Without it the file only looks new.
            let _ = file.set_modified(UNIX_EPOCH + Duration::from_secs(t));
        }
    }
    Ok(top)
}

#[cfg(test)]
mod tests {
    use super::is_plain;

    #[test]
    fn a_name_can_not_lead_out_of_the_folder() {
        for name in ["", ".", "..", "a/b", "a\\b", "a\0", "..."] {
            assert!(!is_plain(name), "{name:?}");
        }
        for name in ["a", ".hidden", "film.mkv", "Ü ber.txt"] {
            assert!(is_plain(name), "{name:?}");
        }
        assert_eq!(is_plain("C:"), !cfg!(windows));
    }
}
