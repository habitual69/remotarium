//! What is in a .torrent file.

#[derive(Debug, Clone, PartialEq)]
pub struct Torrent {
    /// The file, or the folder with all files.
    pub name: String,
    /// In the order that aria2 counts them from 1: the path below `name`, and the size.
    pub files: Vec<(String, i64)>,
}

/// Larger ones are not sent to aria2.
pub const LARGEST: usize = 10 << 20;

pub fn read(bytes: &[u8]) -> Result<Torrent, String> {
    let bad = || "This is not a torrent file, or it is damaged.".to_owned();
    if bytes.len() > LARGEST {
        return Err("This torrent file is too large.".into());
    }
    let (all, _) = value(bytes, 0).ok_or_else(bad)?;
    let info = all.get("info").ok_or_else(bad)?;
    if info.get("pieces").is_none() {
        return Err("This torrent uses only the newer version 2, which aria2 can't read.".into());
    }
    let text = |v: &Value| match v {
        Value::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
        _ => None,
    };
    // Some programs repeat names in UTF-8, because the usual ones may be in any encoding.
    let either = |v: &Value, name: &str| {
        let better = v.get(&format!("{name}.utf-8")).cloned();
        better.or_else(|| v.get(name).cloned())
    };
    let name = either(info, "name")
        .and_then(|n| text(&n))
        .ok_or_else(bad)?;
    let safe = |part: &str| !part.is_empty() && part != ".." && !part.contains(['/', '\\']);
    if !safe(&name) {
        return Err(bad());
    }
    let size = |v: &Value| match v.get("length") {
        Some(Value::Number(n)) if *n >= 0 => Some(*n),
        _ => None,
    };
    let mut files = vec![];
    match info.get("files") {
        Some(Value::List(all)) => {
            for file in all {
                let Some(Value::List(parts)) = either(file, "path") else {
                    return Err(bad());
                };
                let parts: Option<Vec<_>> = parts.iter().map(text).collect();
                let parts = parts.filter(|p| !p.is_empty() && p.iter().all(|p| safe(p)));
                let path = parts.ok_or_else(bad)?.join("/");
                files.push((path, size(file).ok_or_else(bad)?));
            }
        }
        _ => files.push((name.clone(), size(info).ok_or_else(bad)?)),
    }
    if files.is_empty() {
        return Err(bad());
    }
    Ok(Torrent { name, files })
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Number(i64),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Dict(Vec<(Vec<u8>, Value)>),
}

impl Value {
    fn get(&self, key: &str) -> Option<&Value> {
        let Self::Dict(all) = self else { return None };
        all.iter()
            .find(|(k, _)| k == key.as_bytes())
            .map(|(_, v)| v)
    }
}

/// One value, and what comes after it.
fn value(bytes: &[u8], depth: u8) -> Option<(Value, &[u8])> {
    if depth > 20 {
        return None;
    }
    let (first, mut rest) = bytes.split_first()?;
    match first {
        b'i' => {
            let end = rest.iter().position(|b| *b == b'e')?;
            let n = std::str::from_utf8(&rest[..end]).ok()?.parse().ok()?;
            Some((Value::Number(n), &rest[end + 1..]))
        }
        b'l' => {
            let mut all = vec![];
            while *rest.first()? != b'e' {
                let (v, after) = value(rest, depth + 1)?;
                all.push(v);
                rest = after;
            }
            Some((Value::List(all), &rest[1..]))
        }
        b'd' => {
            let mut all = vec![];
            while *rest.first()? != b'e' {
                let (Value::Bytes(k), after) = value(rest, depth + 1)? else {
                    return None;
                };
                let (v, after) = value(after, depth + 1)?;
                all.push((k, v));
                rest = after;
            }
            Some((Value::Dict(all), &rest[1..]))
        }
        b'0'..=b'9' => {
            let colon = bytes.iter().position(|b| *b == b':')?;
            let n: usize = std::str::from_utf8(&bytes[..colon]).ok()?.parse().ok()?;
            let rest = &bytes[colon + 1..];
            Some((Value::Bytes(rest.get(..n)?.to_vec()), rest.get(n..)?))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_files() {
        let one = b"d8:announce3:x:/4:infod6:lengthi5e4:name5:a.txt12:piece lengthi1e6:pieces0:ee";
        let t = read(one).unwrap();
        assert_eq!(
            (t.name.as_str(), &t.files[..]),
            ("a.txt", &[("a.txt".into(), 5)][..])
        );
        let many = b"d4:infod5:filesld6:lengthi5e4:pathl3:sub5:a.txteed6:lengthi7e4:pathl1:beee\
                     4:name3:Set6:pieces0:ee";
        let t = read(many).unwrap();
        assert_eq!(t.name, "Set");
        assert_eq!(t.files, [("sub/a.txt".into(), 5), ("b".into(), 7)]);
    }

    #[test]
    fn refuses_odd_files() {
        for bad in [
            &b""[..],
            b"<html>",
            b"d4:infod6:lengthi5e4:name",
            b"d4:infoi5ee",
            b"d4:infod6:lengthi5e4:name2:..6:pieces0:ee",
            b"d4:infod6:lengthi-5e4:name1:a6:pieces0:ee",
            b"d4:infod5:filesld6:lengthi5e4:pathl2:..1:aeee4:name3:Set6:pieces0:ee",
            b"d4:infod5:filesle4:name3:Set6:pieces0:ee",
            b"d4:infod9999999999999999999:x",
            b"99999999:a",
        ] {
            assert!(read(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        assert!(read(&b"l".repeat(100_000)).is_err());
        let v2 = read(b"d4:infod9:file treede4:name1:aee").unwrap_err();
        assert!(v2.contains("version 2"));
    }
}
