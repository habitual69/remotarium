//! Remotes that are made of others: which ones, and how rclone writes several in one line.

/// One of the folders that a remote is made of.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    /// What it is called in there. Only where each has a name.
    pub name: String,
    pub place: String,
    /// `ro`, `nc`, `writeback` or nothing. Only where they have none.
    pub mode: String,
}

const MODES: [&str; 3] = ["ro", "nc", "writeback"];

impl Part {
    /// The name that is used: that of the folder, unless there is one.
    pub fn called(&self) -> &str {
        if !self.name.is_empty() {
            return &self.name;
        }
        let ends = ['/', '\\', ':'];
        let place = self.place.trim_end_matches(ends);
        place.rsplit(ends).next().unwrap_or_default()
    }
}

/// Reads a list as rclone does: spaces between, and quotes around what has some in it.
pub fn parts_of(text: &str, named: bool) -> Vec<Part> {
    let mut words = vec![];
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let mut word = String::new();
        if let Some(inside) = rest.strip_prefix('"') {
            let mut all = inside.char_indices().peekable();
            let mut end = inside.len();
            while let Some((i, c)) = all.next() {
                if c != '"' {
                    word.push(c);
                } else if all.next_if(|(_, c)| *c == '"').is_some() {
                    word.push('"');
                } else {
                    end = i + 1;
                    break;
                }
            }
            rest = &inside[end..];
        } else {
            let end = rest.find(' ').unwrap_or(rest.len());
            word.push_str(&rest[..end]);
            rest = &rest[end..];
        }
        words.push(word);
        rest = rest.trim_start();
    }
    let part = |word: String| {
        if named {
            let (name, place) = word.split_once('=').unwrap_or(("", &word));
            return Part {
                name: name.into(),
                place: place.into(),
                mode: String::new(),
            };
        }
        // `a:ro` is a folder with this name.
        let is_mode =
            |(place, m): &(&str, &str)| MODES.contains(m) && place.contains([':', '/', '\\']);
        let mode = word.rsplit_once(':').filter(is_mode);
        let (place, mode) = mode.unwrap_or((&word, ""));
        Part {
            name: String::new(),
            place: place.into(),
            mode: mode.into(),
        }
    };
    words.into_iter().map(part).collect()
}

/// The line for rclone. Leaves out what is still empty.
pub fn write_parts(parts: &[Part], named: bool) -> String {
    let filled = parts.iter().filter(|p| **p != Part::default());
    let word = |p: &Part| {
        let word = match (named, p.mode.as_str()) {
            (true, _) => format!("{}={}", p.called(), p.place),
            (false, "") => p.place.clone(),
            (false, mode) => format!("{}:{mode}", p.place),
        };
        match word.contains([' ', '"']) {
            true => format!("\"{}\"", word.replace('"', "\"\"")),
            false => word,
        }
    };
    let filled = filled.filter(|p| !p.place.is_empty() || !p.name.is_empty());
    filled.map(word).collect::<Vec<_>>().join(" ")
}

/// Without a colon, rclone takes the name of a remote for a folder next to itself.
pub(crate) fn place_problem(place: &str) -> Option<String> {
    let place = place.trim();
    let clear = place.contains([':', '/', '\\']);
    (!clear).then(|| format!("Choose from the list, or type a remote with a colon: “{place}:”"))
}

pub(crate) fn parts_problem(text: &str, named: bool) -> Option<String> {
    let parts = parts_of(text, named);
    for (i, p) in parts.iter().enumerate() {
        if p.place.is_empty() {
            return Some(match p.name.is_empty() {
                true => "Choose a folder".into(),
                false => format!("Choose a folder for “{}”", p.name),
            });
        }
        if let Some(problem) = place_problem(&p.place) {
            return Some(problem);
        }
        if named && parts[..i].iter().any(|o| o.called() == p.called()) {
            return Some(format!("There are two folders called “{}”", p.called()));
        }
    }
    None
}
