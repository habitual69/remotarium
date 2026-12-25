//! rclone options for one transfer, written as its command-line flags.
//!
//! rclone ignores names it does not know in an API call. For an exclude rule in a sync that
//! would mean deleted files, so every option is looked up, converted and then confirmed.
use crate::{cli::Rclone, runner::Run};
use rt_rc::{Client, RcError, types::ProviderOption};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Flag names without dashes, and their values. Order and repeats are kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Options(Vec<(String, String)>);

#[derive(Debug, Clone, thiserror::Error)]
pub enum OptionError {
    #[error("a quotation mark in the options is not closed")]
    Quote,
    #[error("{0} is not an option. Options start with --")]
    NotAnOption(String),
    #[error("rclone has no option --{0} for a single transfer")]
    Unknown(String),
    #[error("--{0} can't be used here: {1}")]
    Refused(String, &'static str),
    #[error("{1} is not a valid value for --{0}")]
    Value(String, String),
    #[error("rclone did not accept these options: {0}")]
    Rejected(String),
    #[error("rclone would ignore --{0}, so nothing was started")]
    Ignored(String),
    #[error(transparent)]
    Rclone(#[from] RcError),
}

/// Options that would do nothing, or something else than on the command line.
const REFUSED: [(&str, &str); 9] = [
    ("dry-run", "use Preview instead"),
    ("interactive", "nobody could answer its questions"),
    ("bwlimit", "use the speed limit instead"),
    ("bwlimit-file", "use the speed limit instead"),
    (
        "retries",
        "only the rclone command line repeats a whole transfer",
    ),
    (
        "retries-sleep",
        "only the rclone command line repeats a whole transfer",
    ),
    (
        "ignore-existing",
        "choose what happens to existing files instead",
    ),
    ("update", "choose what happens to existing files instead"),
    ("config", "choose the config file in Settings"),
];

/// Options that rclone reads only when it starts. It accepts them for one transfer and then
/// ignores them.
const ONLY_AT_START: [&str; 23] = [
    "allow-https-downgrade",
    "ca-cert",
    "client-cert",
    "client-key",
    "client-pass",
    "contimeout",
    "disable-http-keep-alives",
    "disable-http2",
    "expect-continue-timeout",
    "fs-cache-expire-duration",
    "fs-cache-expire-interval",
    "http-proxy",
    "kv-lock-time",
    "max-buffer-memory",
    "max-connections",
    "no-check-certificate",
    "no-gzip-encoding",
    "timeout",
    "tpslimit",
    "tpslimit-burst",
    "use-cookies",
    "use-mmap",
    "user-agent",
];

/// Options for every rclone that this app starts, as they go into its environment. rclone
/// skips unknown names there, so [`accepted`] must be asked first.
pub fn everywhere(options: &Options) -> Result<Vec<(String, String)>, OptionError> {
    let mut all = vec![];
    for (name, value) in options.iter() {
        let refused = REFUSED
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, why)| *why);
        let why = match name {
            n if n == "rc" || n.starts_with("rc-") => Some("this app uses it itself"),
            n if FILTERS.contains(&n) => Some("set it for each transfer instead"),
            n if is_display(n) => Some("this app reads what rclone prints"),
            n if crate::commands::is_secret(n) => Some("it would be saved without protection"),
            "max-delete" => Some("schedules have their own limit"),
            _ if options.all(name).len() > 1 => Some("it is there twice"),
            _ => refused,
        };
        if let Some(why) = why {
            return Err(OptionError::Refused(name.into(), why));
        }
        let name = name.replace('-', "_").to_uppercase();
        all.push((format!("RCLONE_{name}"), value.to_owned()));
    }
    Ok(all)
}

/// Whether this rclone knows the options and can use their values.
pub async fn accepted(rclone: &Rclone, options: &Options) -> Result<(), OptionError> {
    let mut args = vec!["version".to_owned()];
    args.extend(options.args());
    let start = |e: std::io::Error| OptionError::Rejected(e.to_string());
    let run = Run::start(rclone, &args, None).map_err(start)?;
    run.wait().await.map_err(OptionError::Rejected)
}

/// Whether an option only changes what rclone itself prints. Remotarium reads that.
pub fn is_display(name: &str) -> bool {
    const NAMES: [&str; 13] = [
        "ask-password",
        "auto-confirm",
        "color",
        "error-on-no-transfer",
        "human-readable",
        "no-console",
        "password-command",
        "quiet",
        "refresh-times",
        "use-json-log",
        "verbose",
        "max-stats-groups",
        "syslog",
    ];
    let starts = ["progress", "stats", "log-", "dump", "syslog-"];
    NAMES.contains(&name) || starts.iter().any(|s| name.starts_with(s))
}

/// Options that choose files. rclone's commands for single files refuse them, and its API
/// ignores them there.
pub const FILTERS: [&str; 23] = [
    "delete-excluded",
    "exclude",
    "exclude-from",
    "exclude-if-present",
    "files-from",
    "files-from-raw",
    // Since rclone 1.76.
    "files-from0",
    "filter",
    "filter-from",
    "hash-filter",
    "ignore-case",
    "include",
    "include-from",
    "max-age",
    "max-size",
    "metadata-exclude",
    "metadata-exclude-from",
    "metadata-filter",
    "metadata-filter-from",
    "metadata-include",
    "metadata-include-from",
    "min-age",
    "min-size",
];

impl Options {
    /// Reads flags as typed in a shell: `--max-depth 3 --exclude "a b"`.
    pub fn parse(text: &str) -> Result<Self, OptionError> {
        let mut words = split(text)?.into_iter().peekable();
        let mut all = vec![];
        while let Some(word) = words.next() {
            let Some(flag) = word.strip_prefix("--").filter(|f| !f.is_empty()) else {
                return Err(OptionError::NotAnOption(word));
            };
            let (name, value) = match flag.split_once('=') {
                Some((n, v)) => (n, v.to_owned()),
                None => match words.next_if(|w| !starts_flag(w)) {
                    Some(v) => (flag, v),
                    None => (flag, "true".into()),
                },
            };
            all.push((name.replace('_', "-"), value));
        }
        Ok(Self(all))
    }

    /// Text that could not be read. No job with it starts, so nothing is dropped silently.
    pub fn unreadable(text: &str) -> Self {
        Self(vec![(text.to_owned(), "true".into())])
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(n, v)| (n.as_str(), v.as_str()))
    }
    pub fn get(&self, name: &str) -> Option<&str> {
        self.iter().filter(|(n, _)| *n == name).last().map(|o| o.1)
    }
    pub fn all(&self, name: &str) -> Vec<&str> {
        let same = self.iter().filter(|(n, _)| *n == name);
        same.map(|o| o.1).collect()
    }
    /// Replaces every use of `name`. No values removes it.
    pub fn set(&mut self, name: &str, values: impl IntoIterator<Item = String>) {
        self.0.retain(|(n, _)| n != name);
        let new = values.into_iter().map(|v| (name.to_owned(), v));
        self.0.extend(new);
    }
    pub fn has_filters(&self) -> bool {
        self.iter().any(|(n, _)| FILTERS.contains(&n))
    }
    pub fn only_filters(&self) -> Self {
        let mut kept = self.clone();
        kept.0.retain(|(n, _)| FILTERS.contains(&n.as_str()));
        kept
    }
    pub fn without_filters(&self) -> Self {
        let kept = self
            .0
            .iter()
            .filter(|(n, _)| !FILTERS.contains(&n.as_str()));
        Self(kept.cloned().collect())
    }
    pub fn args(&self) -> Vec<String> {
        self.iter().map(|(n, v)| format!("--{n}={v}")).collect()
    }
}

/// The form [`Options::parse`] reads.
impl std::fmt::Display for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for (i, (name, value)) in self.iter().enumerate() {
            let space = if i == 0 { "" } else { " " };
            let quote = match value {
                v if v.contains('"') => "'",
                v if v.is_empty() || v.contains(|c: char| c.is_whitespace() || c == '\'') => "\"",
                _ => "",
            };
            write!(f, "{space}--{name}={quote}{value}{quote}")?;
        }
        Ok(())
    }
}

/// `-1` is a value; `-v` and `--x` are not.
fn starts_flag(word: &str) -> bool {
    word.strip_prefix('-')
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// Splits at spaces outside quotes. Backslashes are kept, because Windows paths have them.
pub(crate) fn split(text: &str) -> Result<Vec<String>, OptionError> {
    let (mut words, mut word, mut quote) = (vec![], None::<String>, None);
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                word.get_or_insert_default();
                quote = Some(c);
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return Err(OptionError::Quote);
    }
    words.extend(word);
    Ok(words)
}

struct Known {
    filter: bool,
    /// Where the value goes in the request.
    path: Vec<String>,
    kind: String,
}

/// Every option the running rclone accepts for one transfer.
pub struct Catalog(HashMap<String, Known>);

/// `_config` and `_filter` for a call.
pub type Request = (Map<String, Value>, Map<String, Value>);

impl Catalog {
    pub async fn load(client: &Client) -> Result<Self, RcError> {
        #[derive(Deserialize)]
        struct Info {
            #[serde(flatten)]
            option: ProviderOption,
            #[serde(rename = "FieldName", default)]
            field: String,
        }
        let mut info = client.raw("options/info", json!({})).await?;
        let mut known = HashMap::new();
        for (block, filter) in [("main", false), ("filter", true)] {
            let list: Vec<Info> = serde_json::from_value(info[block].take())
                .map_err(|e| RcError::Decode(format!("options/info: {e}")))?;
            for i in list.into_iter().filter(|i| !i.field.is_empty()) {
                // The rules sit directly in the filter, whatever their field name says.
                let field = i.field.strip_prefix("RulesOpt.").unwrap_or(&i.field);
                known.insert(
                    i.option.name.replace('_', "-"),
                    Known {
                        filter,
                        path: field.split('.').map(str::to_owned).collect(),
                        kind: i.option.kind,
                    },
                );
            }
        }
        Ok(Self(known))
    }

    /// The names of all options that choose files, sorted.
    pub fn filters(&self) -> Vec<&str> {
        let filters = self.0.iter().filter(|(_, k)| k.filter);
        let mut names: Vec<_> = filters.map(|(n, _)| n.as_str()).collect();
        names.sort_unstable();
        names
    }

    /// The `_config` and `_filter` for these options.
    pub fn request(&self, options: &Options) -> Result<Request, OptionError> {
        let (mut config, mut filter) = (Map::new(), Map::new());
        for (name, value) in options.iter() {
            let known = self.known(name)?;
            let bad = || OptionError::Value(name.into(), value.into());
            let value = match known.kind.as_str() {
                "bool" => value.parse::<bool>().map_err(|_| bad())?.into(),
                "int" | "int64" => value.parse::<i64>().map_err(|_| bad())?.into(),
                "uint32" | "uint64" => value.parse::<u64>().map_err(|_| bad())?.into(),
                "float64" => value.parse::<f64>().map_err(|_| bad())?.into(),
                _ => Value::from(value),
            };
            let into = if known.filter {
                &mut filter
            } else {
                &mut config
            };
            place(into, &known.path, value, known.kind == "stringArray");
        }
        Ok((config, filter))
    }

    fn known(&self, name: &str) -> Result<&Known, OptionError> {
        if let Some((_, why)) = REFUSED.iter().find(|(n, _)| *n == name) {
            return Err(OptionError::Refused(name.into(), why));
        }
        if is_display(name) {
            let why = "it only changes what rclone prints, and Remotarium reads that";
            return Err(OptionError::Refused(name.into(), why));
        }
        if ONLY_AT_START.contains(&name) {
            let why = "rclone reads it only when it starts, not for one transfer";
            return Err(OptionError::Refused(name.into(), why));
        }
        let known = self.0.get(name);
        known.ok_or_else(|| OptionError::Unknown(name.into()))
    }

    /// Like [`request`](Self::request), then asks rclone whether each option is in force.
    pub async fn confirmed(
        &self,
        client: &Client,
        options: &Options,
    ) -> Result<Request, OptionError> {
        let (config, filter) = self.request(options)?;
        if options.is_empty() {
            return Ok((config, filter));
        }
        let body = json!({ "_config": config, "_filter": filter });
        let used = client
            .raw("options/local", body)
            .await
            .map_err(|e| match e {
                RcError::Api { message, .. } => OptionError::Rejected(reason(&message)),
                e => e.into(),
            })?;
        for (name, _) in options.iter() {
            let known = self.known(name)?;
            let block = &used[if known.filter { "filter" } else { "config" }];
            let found = known.path.iter().try_fold(block, |v, key| v.get(key));
            if found.is_none() {
                return Err(OptionError::Ignored(name.into()));
            }
        }
        Ok((config, filter))
    }
}

fn place(into: &mut Map<String, Value>, path: &[String], value: Value, list: bool) {
    let Some((key, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        if !list {
            into.insert(key.clone(), value);
        } else if let Value::Array(all) = into.entry(key).or_insert_with(|| json!([])) {
            all.push(value);
        }
    } else if let Value::Object(inner) = into.entry(key).or_insert_with(|| json!({})) {
        place(inner, rest, value, list);
    }
}

/// The part of rclone's message that is about the value.
fn reason(message: &str) -> String {
    let start = "Reshape failed to Unmarshal: ";
    let text = message.split_once(start).map_or(message, |(_, m)| m);
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(text: &str) -> Vec<(String, String)> {
        Options::parse(text).unwrap().0
    }

    #[test]
    fn reads_flags_like_a_shell() {
        let want = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|(a, b)| ((*a).into(), (*b).into()))
                .collect()
        };
        assert_eq!(
            pairs(r#"--max-depth 3 --fast-list --exclude="a b" --exclude 'c "d"' --max_age -1"#),
            want(&[
                ("max-depth", "3"),
                ("fast-list", "true"),
                ("exclude", "a b"),
                ("exclude", "c \"d\""),
                ("max-age", "-1")
            ])
        );
        assert_eq!(
            pairs(r"--backup-dir C:\old\x"),
            want(&[("backup-dir", r"C:\old\x")])
        );
        assert_eq!(pairs("  "), []);
        assert!(matches!(Options::parse("--a \"b"), Err(OptionError::Quote)));
        assert!(matches!(
            Options::parse("copy"),
            Err(OptionError::NotAnOption(_))
        ));
        assert!(matches!(
            Options::parse("-v"),
            Err(OptionError::NotAnOption(_))
        ));
    }

    #[test]
    fn text_form_reads_back() {
        let text = r#"--exclude="a b" --exclude='c "d"' --max-depth=3 --suffix="""#;
        let all = Options::parse(text).unwrap();
        assert_eq!(Options::parse(&all.to_string()).unwrap(), all);
    }

    #[test]
    fn set_replaces_every_use() {
        let mut o = Options::parse("--exclude a --max-depth 1 --exclude b").unwrap();
        assert_eq!(o.all("exclude"), ["a", "b"]);
        o.set("exclude", ["c".to_owned()]);
        o.set("max-depth", []);
        assert_eq!((o.all("exclude"), o.get("max-depth")), (vec!["c"], None));
    }
}
