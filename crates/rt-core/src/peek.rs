//! What a quick preview needs: which kind of file it is, and its content without a copy.
use crate::{
    location::Location,
    streams::{StreamError, Streams},
};
use std::{io::SeekFrom, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    time::timeout,
};

/// Photos and documents above this are not loaded.
pub const LIMIT: u64 = 100 << 20;
/// How much of a text is shown.
pub const TEXT: u64 = 256 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Read by us.
    Picture,
    /// Read by mpv, which knows newer kinds of photos.
    Photo,
    Film,
    Song,
    Pdf,
    Text,
    /// Only its content can tell whether it is a text.
    Unknown,
    /// Known, and nothing that can be shown.
    Other,
}

impl Kind {
    pub fn needs_mpv(self) -> bool {
        matches!(self, Self::Photo | Self::Film | Self::Song)
    }
    pub fn plays(self) -> bool {
        matches!(self, Self::Film | Self::Song)
    }
}

pub fn kind(name: &str) -> Kind {
    let Some((start, end)) = name.rsplit_once('.') else {
        return Kind::Unknown;
    };
    let end = end.to_ascii_lowercase();
    match end.as_str() {
        // A name such as `.profile` has no ending.
        _ if start.is_empty() => Kind::Unknown,
        "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "apng" | "gif" | "webp" | "bmp" | "tif"
        | "tiff" | "ico" => Kind::Picture,
        "heic" | "heif" | "hif" | "avif" | "jxl" => Kind::Photo,
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "m4v" | "mpg" | "mpeg" | "ts" | "m2ts" | "wmv"
        | "flv" | "3gp" | "ogv" | "vob" | "mts" => Kind::Film,
        "mp3" | "flac" | "m4a" | "ogg" | "opus" | "wav" | "aac" | "wma" | "aiff" | "aif"
        | "alac" | "ape" | "mka" | "m4b" | "oga" => Kind::Song,
        "pdf" => Kind::Pdf,
        "txt" | "text" | "md" | "markdown" | "csv" | "tsv" | "log" | "json" | "xml" | "yaml"
        | "yml" | "toml" | "ini" | "conf" | "cfg" | "srt" | "vtt" | "sub" | "html" | "htm"
        | "css" | "js" | "py" | "rs" | "c" | "h" | "cpp" | "java" | "kt" | "go" | "sh" | "bat"
        | "ps1" | "sql" | "svg" | "tex" => Kind::Text,
        "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "pages"
        | "numbers" | "key" | "epub" | "zip" | "rar" | "7z" | "gz" | "bz2" | "xz" | "zst"
        | "tar" | "tgz" | "iso" | "img" | "dmg" | "exe" | "msi" | "dll" | "so" | "apk" | "jar"
        | "bin" | "db" | "sqlite" | "psd" | "ttf" | "otf" | "woff" | "woff2" => Kind::Other,
        _ => Kind::Unknown,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PeekError {
    #[error("it is larger than {} MB", LIMIT >> 20)]
    TooLarge,
    #[error("the file changed while it was read")]
    Changed,
    #[error("could not read the file: {0}")]
    Read(String),
    #[error(transparent)]
    Stream(#[from] StreamError),
}

/// How much of a file to read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Much {
    /// Everything, if that is not more than this.
    All(u64),
    /// The first bytes.
    Start(u64),
}

impl Much {
    fn most(self) -> u64 {
        match self {
            Self::All(n) | Self::Start(n) => n,
        }
    }
    /// How many bytes to read of a file that is this large.
    fn of(self, size: u64) -> Result<u64, PeekError> {
        match self {
            Self::All(n) if size > n => Err(PeekError::TooLarge),
            _ => Ok(size.min(self.most())),
        }
    }
}

pub async fn read(
    streams: &Streams,
    folder: &Location,
    name: &str,
    much: Much,
) -> Result<Vec<u8>, PeekError> {
    if folder.is_local() {
        return read_here(&folder.join(name).display(), much).await;
    }
    from_address(&streams.url(folder, name).await?, much).await
}

async fn read_here(path: &str, much: Much) -> Result<Vec<u8>, PeekError> {
    let bad = |e: std::io::Error| PeekError::Read(e.to_string());
    let mut file = tokio::fs::File::open(path).await.map_err(bad)?;
    let size = file.seek(SeekFrom::End(0)).await.map_err(bad)?;
    let want = much.of(size)?;
    file.rewind().await.map_err(bad)?;
    let mut all = vec![];
    file.take(want).read_to_end(&mut all).await.map_err(bad)?;
    Ok(all)
}

/// Asks again for what is missing when a connection breaks off.
pub async fn from_address(url: &str, much: Much) -> Result<Vec<u8>, PeekError> {
    const TRIES: usize = 5;
    let bad = |e: reqwest::Error| PeekError::Read(crate::installer::cause(&e));
    // Our own rclone answers, and no proxy knows it.
    let http = reqwest::Client::builder().no_proxy().build().map_err(bad)?;
    let (mut all, mut size) = (vec![], None);
    let mut last = PeekError::Read("the connection ended".into());
    let mut idle = 0;
    while idle < TRIES {
        // Asking again helps where data gets lost, and not where a service is slow.
        let patience = Duration::from_secs(5 << idle);
        let late = |_| PeekError::Read("rclone did not answer in time".into());
        idle += 1;
        let range = format!("bytes={}-{}", all.len(), much.most().max(1) - 1);
        let ask = http.get(url).header("Range", range).send();
        let mut r = match timeout(patience, ask).await.map_err(late) {
            Ok(Ok(r)) => r,
            Err(e) => {
                last = e;
                continue;
            }
            Ok(Err(e)) => {
                last = bad(e);
                continue;
            }
        };
        match r.status().as_u16() {
            206 => {
                let total = r.headers().get("content-range");
                let total = total.and_then(|v| v.to_str().ok()?.rsplit_once('/')?.1.parse().ok());
                if size.is_some() && size != total {
                    return Err(PeekError::Changed);
                }
                size = total;
            }
            // Everything, whatever was asked for.
            200 => {
                all.clear();
                size = r.content_length();
            }
            // Nothing is in it.
            416 if all.is_empty() => return Ok(all),
            n => return Err(PeekError::Read(format!("rclone answered with {n}"))),
        }
        let want = size.map(|n| much.of(n)).transpose()?;
        let most = want.unwrap_or(much.most() + 1) as usize;
        let ended = loop {
            if all.len() == most {
                break true;
            }
            let next = timeout(patience, r.chunk()).await.map_err(late);
            match next.and_then(|r| r.map_err(bad)) {
                Ok(Some(part)) => {
                    idle = 0;
                    let room = most - all.len();
                    all.extend_from_slice(&part[..part.len().min(room)]);
                }
                Ok(None) => break want.is_none(),
                Err(e) => {
                    last = e;
                    break false;
                }
            }
        };
        if ended {
            // Without a size, more than allowed was asked for to find out.
            if want.is_none() && all.len() as u64 > much.most() {
                much.of(all.len() as u64)?;
                all.truncate(much.most() as usize);
            }
            return Ok(all);
        }
    }
    Err(last)
}

/// The text in these bytes. `None` if this is something else.
pub fn text(bytes: &[u8]) -> Option<String> {
    let wide = |bytes: &[u8], read: fn([u8; 2]) -> u16| {
        let units = bytes.as_chunks::<2>().0.iter().map(|b| read(*b));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
    };
    let all = match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ if bytes.contains(&0) => return None,
        _ => {
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            match std::str::from_utf8(bytes) {
                Ok(t) => t.to_owned(),
                // Only the last letter was cut in two.
                Err(e) if e.error_len().is_none() => {
                    String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned()
                }
                Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
            }
        }
    };
    let shown = |c: &char| !c.is_control() || matches!(c, '\n' | '\t');
    Some(all.chars().filter(shown).collect())
}

/// How a picture must be turned to stand upright.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Turn {
    /// Quarters of a circle, clockwise.
    pub quarters: u8,
    /// Left and right change places, after turning.
    pub mirrored: bool,
}

impl Turn {
    /// As cameras note it in JPEG and TIFF files.
    pub fn noted(orientation: u8) -> Self {
        let (quarters, mirrored) = match orientation {
            2 => (0, true),
            3 => (2, false),
            4 => (2, true),
            5 => (1, true),
            6 => (1, false),
            7 => (3, true),
            8 => (3, false),
            _ => (0, false),
        };
        Self { quarters, mirrored }
    }
    pub fn swaps_sides(self) -> bool {
        self.quarters % 2 == 1
    }
    fn then_turn(&mut self, clockwise: u8) {
        // Seen in a mirror, a turn goes the other way.
        let by = if self.mirrored {
            4 - clockwise
        } else {
            clockwise
        };
        self.quarters = (self.quarters + by) % 4;
    }
}

/// Reads from the start of a HEIC or AVIF file how the photo must be turned. mpv does not tell
/// it for photos made of tiles, as those of phones are.
pub fn heif_turn(start: &[u8]) -> Turn {
    turn_in(start).unwrap_or_default()
}

/// The boxes in `all`: their kind and what is in them. Ends at the first broken one.
fn boxes(mut all: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = number(all, 0, 4)? as usize;
        let kind = all.get(4..8)?;
        let (head, size) = match size {
            0 => (8, all.len()),
            1 => (16, usize::try_from(number(all, 8, 8)?).ok()?),
            n => (8, n),
        };
        // The last one may go on after what was read.
        let body = all.get(head..size.min(all.len()))?;
        all = all.get(size..).unwrap_or_default();
        Some((kind, body))
    })
}

fn number(b: &[u8], at: usize, len: usize) -> Option<u64> {
    let part = b.get(at..at.checked_add(len)?)?;
    Some(part.iter().fold(0, |n, &b| n << 8 | u64::from(b)))
}

fn turn_in(file: &[u8]) -> Option<Turn> {
    let find = |all: &'_ [u8], kind: &[u8]| {
        let found = boxes(all).find(|(k, _)| *k == kind)?.1;
        // As a range, so that lifetimes stay simple.
        let start = found.as_ptr() as usize - all.as_ptr() as usize;
        Some(start..start + found.len())
    };
    // Version and flags come first in most of them.
    let meta = file.get(find(file, b"meta")?)?.get(4..)?;
    let main = meta.get(find(meta, b"pitm")?)?;
    let main = match main.first()? {
        0 => number(main, 4, 2)?,
        _ => number(main, 4, 4)?,
    };
    let props = meta.get(find(meta, b"iprp")?)?;
    let all = props.get(find(props, b"ipco")?)?;
    let all: Vec<_> = boxes(all).collect();
    let uses = props.get(find(props, b"ipma")?)?;
    let (item, wide) = (
        if *uses.first()? == 0 { 2 } else { 4 },
        uses.get(3)? & 1 == 1,
    );
    let mut at = 8;
    for _ in 0..number(uses, 4, 4)? {
        let id = number(uses, at, item)?;
        let n = usize::from(*uses.get(at + item)?);
        at += item + 1;
        let step = if wide { 2 } else { 1 };
        if id != main {
            at += n * step;
            continue;
        }
        let mut turn = Turn::default();
        for i in 0..n {
            let index = number(uses, at + i * step, step)? & if wide { 0x7FFF } else { 0x7F };
            let used = (index as usize).checked_sub(1).and_then(|i| all.get(i));
            match used {
                // Written against the clock.
                Some((b"irot", b)) => turn.then_turn((4 - (b.first()? & 3)) % 4),
                Some((b"imir", b)) => {
                    // Up and down changing places is the same with half a turn.
                    if b.first()? & 1 == 0 {
                        turn.quarters = (turn.quarters + 2) % 4;
                    }
                    turn.mirrored ^= true;
                }
                _ => {}
            }
        }
        return Some(turn);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_known_by_their_ending() {
        for (name, is) in [
            ("a.JPG", Kind::Picture),
            ("a.b.HEIC", Kind::Photo),
            ("a.mkv", Kind::Film),
            ("a.flac", Kind::Song),
            ("a.pdf", Kind::Pdf),
            ("read.me.txt", Kind::Text),
            ("Makefile", Kind::Unknown),
            (".profile", Kind::Unknown),
            ("a.xyz", Kind::Unknown),
            ("a.docx", Kind::Other),
        ] {
            assert_eq!(kind(name), is, "{name}");
        }
    }

    #[test]
    fn whatever_plays_in_a_player_plays_here() {
        for end in "mp4 mkv avi mov webm m4v mpg mpeg ts m2ts wmv flv 3gp ogv vob mts mp3 flac m4a \
                    ogg opus wav aac wma aiff alac ape mka m4b oga"
            .split_whitespace()
        {
            let name = format!("a.{end}");
            assert!(
                crate::streams::is_media(&name) && kind(&name).plays(),
                "{end}"
            );
        }
    }

    #[test]
    fn texts_are_read_in_their_encoding() {
        let is = |b: &[u8], t: &str| assert_eq!(text(b).as_deref(), Some(t));
        is("héllo\r\nडेटा".as_bytes(), "héllo\nडेटा");
        is(b"\xEF\xBB\xBFone", "one");
        is(b"\xFF\xFEh\0\xE9\0", "hé");
        is(b"\xFE\xFF\0h\0\xE9", "hé");
        is(b"caf\xE9 au lait", "café au lait");
        // Cut in the middle of a letter.
        is(&"abé".as_bytes()[..3], "ab");
        // Colors for a terminal.
        is(b"\x1b[31mred", "[31mred");
        assert_eq!(text(b"PK\x03\x04\0\0"), None);
        is(b"", "");
    }

    #[test]
    fn photos_tell_how_they_were_held() {
        let tiles = include_bytes!("../tests/media/tiles.heic");
        let single = include_bytes!("../tests/media/single.heic");
        let turned = |quarters| Turn {
            quarters,
            mirrored: false,
        };
        assert_eq!(heif_turn(tiles), turned(1));
        assert_eq!(heif_turn(single), turned(3));
        // Broken in every possible place, and only the start of it.
        for n in 0..tiles.len() {
            heif_turn(&tiles[..n]);
            let mut b = tiles.to_vec();
            for v in [0, 1, 0x7F, 0xFF] {
                b[n] = v;
                heif_turn(&b);
            }
        }
        assert_eq!(heif_turn(&tiles[..1200]), turned(1));
    }

    #[test]
    fn turns_add_up() {
        // Where the corner at the top left of a picture ends up.
        let corner = |t: Turn| {
            let at = [(0, 0), (1, 0), (1, 1), (0, 1)][usize::from(t.quarters)];
            if t.mirrored { (1 - at.0, at.1) } else { at }
        };
        let after = |mirrored, quarters, clockwise| {
            let mut t = Turn { quarters, mirrored };
            t.then_turn(clockwise);
            corner(t)
        };
        assert_eq!(after(false, 0, 1), (1, 0));
        // Mirrored it is at the top right, and a quarter clockwise takes it to the bottom.
        assert_eq!(after(true, 0, 1), (1, 1));
        let noted = [1, 2, 3, 4, 5, 6, 7, 8].map(|n| corner(Turn::noted(n)));
        let known = [
            (0, 0),
            (1, 0),
            (1, 1),
            (0, 1),
            (0, 0),
            (1, 0),
            (1, 1),
            (0, 1),
        ];
        assert_eq!(noted, known);
    }
}
