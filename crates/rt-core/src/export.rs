//! Lists of files, to open in other programs.
use crate::{
    location::Location,
    preview,
    rc::{Client, RcError, types::Entry},
};
use serde_json::Map;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// For spreadsheets, with size and date.
    Csv,
    /// One path per line.
    Text,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Text => "txt",
        }
    }
}

/// What is in a folder, as a finished file. Also returns how many entries it has.
pub async fn list(
    client: &Client,
    at: &Location,
    subfolders: bool,
    format: Format,
) -> Result<(String, usize), RcError> {
    let mut all = preview::list(client, at, subfolders, &Map::new()).await?;
    all.sort_by(|a, b| a.0.cmp(&b.0));
    Ok((write(&all, format), all.len()))
}

fn write(all: &[(String, Entry)], format: Format) -> String {
    if format == Format::Text {
        return all.iter().map(|(path, _)| format!("{path}\n")).collect();
    }
    // The mark tells Excel that this is not in the system's old encoding.
    let mut out = String::from("\u{feff}Path,Type,Size,Modified\r\n");
    for (path, e) in all {
        let (kind, size) = match e.is_dir {
            true => ("folder", String::new()),
            false => ("file", e.size.to_string()),
        };
        out.push_str(&format!(
            "{},{kind},{size},{}\r\n",
            cell(path),
            cell(&e.mod_time)
        ));
    }
    out
}

/// A file may be named like a formula, which a spreadsheet would run.
fn cell(text: &str) -> String {
    let formula = text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let mark = if formula { "'" } else { "" };
    if formula || text.contains([',', '"', '\n', '\r', ';']) {
        return format!("\"{mark}{}\"", text.replace('"', "\"\""));
    }
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_quotes_and_neutralises_cells() {
        for (name, want) in [
            ("a b.txt", "a b.txt"),
            ("a,b", "\"a,b\""),
            ("say \"hi\"", "\"say \"\"hi\"\"\""),
            ("=1+1", "\"'=1+1\""),
            ("@x,\"", "\"'@x,\"\"\""),
            ("-5", "\"'-5\""),
            ("two\nlines", "\"two\nlines\""),
        ] {
            assert_eq!(cell(name), want);
        }
    }

    #[test]
    fn folders_have_no_size() {
        let entry = |is_dir| Entry {
            is_dir,
            size: if is_dir { -1 } else { 5 },
            mod_time: "2026-01-02T03:04:05Z".into(),
            ..Default::default()
        };
        let all = [("d".into(), entry(true)), ("d/f".into(), entry(false))];
        assert_eq!(
            write(&all, Format::Csv),
            "\u{feff}Path,Type,Size,Modified\r\nd,folder,,2026-01-02T03:04:05Z\r\n\
             d/f,file,5,2026-01-02T03:04:05Z\r\n"
        );
        assert_eq!(write(&all, Format::Text), "d\nd/f\n");
    }
}
