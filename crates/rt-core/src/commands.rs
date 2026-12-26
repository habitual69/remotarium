//! Every command of the installed rclone: what it takes, where it lives in the app, and
//! running it with its output as it appears.
//!
//! Forms are read from rclone's own help, so commands that a later rclone adds work too.
use crate::{
    cli::Rclone,
    command_line::Shell,
    location::Location,
    options::{OptionError, Options},
    remotes::Remotes,
    runner::{Line, Run},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::sync::watch;

// What the help says

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Flag {
    pub name: String,
    /// Such as `string`. Empty for something that is only on or off.
    pub kind: String,
    pub default: String,
    pub help: String,
}

impl Flag {
    pub fn is_switch(&self) -> bool {
        self.kind.is_empty()
    }
    /// Can be given more than once.
    pub fn is_list(&self) -> bool {
        self.kind == "stringArray"
    }
    /// The values it can have, if rclone lists them.
    pub fn choices(&self) -> Vec<&str> {
        let words = std::iter::once(self.kind.as_str()).chain(self.help.split_whitespace());
        let mut lists = words.filter(|w| w.split('|').filter(|p| !p.is_empty()).count() > 2);
        let mut all: Vec<_> = match lists.next() {
            Some(list) => list.split('|').collect(),
            None => vec![],
        };
        // It would ask its questions on a terminal, and does not mention the harmless one.
        if self.name == "dedupe-mode" {
            all.retain(|c| *c != "interactive");
            all.insert(0, "list");
        }
        all
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    /// Empty for flags that only this command has.
    pub name: String,
    pub flags: Vec<Flag>,
}

/// What a parameter stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A remote, without a folder in it.
    Remote,
    /// A folder, on a remote or on this computer.
    Folder,
    /// The same, or a file.
    Any,
    /// A file that does not have to be there yet.
    NewFile,
    Text,
}

/// Something that follows the command without a dash.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub optional: bool,
    /// Takes any number of words.
    pub many: bool,
    pub kind: Kind,
}

impl Param {
    pub fn is_place(&self) -> bool {
        self.kind != Kind::Text
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Help {
    /// Explains the command. Markdown.
    pub about: String,
    pub params: Vec<Param>,
    pub groups: Vec<Group>,
    /// Commands below this one, with a line about each.
    pub sub: Vec<(String, String)>,
}

impl Help {
    pub fn parse(text: &str) -> Self {
        let mut help = Self::default();
        let (about, rest) = match text.rfind("\nUsage:\n") {
            Some(i) => text.split_at(i),
            None if text.starts_with("Usage:\n") => ("", text),
            None => (text, ""),
        };
        help.about = about.trim().into();
        let mut in_commands = false;
        for line in rest.lines() {
            if line.is_empty() {
                in_commands = false;
            } else if let Some(usage) = line.strip_prefix("  rclone ") {
                if help.params.is_empty() {
                    help.params = params(usage);
                }
            } else if line == "Available commands:" {
                in_commands = true;
            } else if in_commands {
                if let Some((name, about)) = line.trim().split_once(' ') {
                    help.sub.push((name.into(), about.trim().into()));
                }
            } else if let Some(name) = group(line) {
                let (name, flags) = (name.into(), vec![]);
                help.groups.push(Group { name, flags });
            } else if let (Some(flag), Some(g)) = (flag(line), help.groups.last_mut()) {
                g.flags.push(flag);
            }
        }
        help
    }

    pub fn flag(&self, name: &str) -> Option<&Flag> {
        let mut all = self.groups.iter().flat_map(|g| &g.flags);
        all.find(|f| f.name == name)
    }
}

/// `Flags:` or `Flags for … (flag group Copy):`.
fn group(line: &str) -> Option<&str> {
    if line == "Flags:" {
        return Some("");
    }
    let (_, name) = line.strip_suffix("):")?.rsplit_once("(flag group ")?;
    Some(name)
}

/// `  -n, --name type   Text (default x)`.
fn flag(line: &str) -> Option<Flag> {
    let start = line.trim_start();
    let long = match start.split_once(", --") {
        Some((short, long)) if short.len() == 2 && short.starts_with('-') => long,
        _ => start.strip_prefix("--")?,
    };
    // One space comes before a type, more before the text.
    let end = long.find(' ').unwrap_or(long.len());
    let (name, rest) = long.split_at(end);
    let (kind, text) = match rest.strip_prefix(' ') {
        Some(r) if !r.starts_with(' ') => r.split_once("   ").unwrap_or((r, "")),
        _ => ("", rest),
    };
    let text = text.trim();
    let (text, default) = match text
        .strip_suffix(')')
        .and_then(|t| t.rsplit_once(" (default "))
    {
        Some((t, d)) => (t, d.trim_matches('"')),
        None => (text, ""),
    };
    Some(Flag {
        name: name.into(),
        kind: kind.trim().into(),
        default: default.into(),
        help: text.into(),
    })
}

/// Usage lines that say less than one needs to know.
const USAGE: [(&str, &str); 7] = [
    ("hashsum ", "hashsum <hash> remote:path"),
    ("dedupe ", "dedupe remote:path"),
    ("convmv ", "convmv remote:path"),
    ("backend ", "backend <command> remote:path [args]*"),
    ("obscure ", "obscure"),
    ("rcat ", "rcat remote:path"),
    ("test info ", "test info remote:path"),
];

fn params(usage: &str) -> Vec<Param> {
    let known = USAGE.iter().find(|(start, _)| usage.starts_with(start));
    let usage = known.map_or(usage, |(_, better)| better);
    let mut all = vec![];
    let mut optional = false;
    // The command's own names are plain words. What follows them has other signs in it.
    let own = |w: &&str| {
        w.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && !NAMES.contains(w)
    };
    let command: Vec<_> = usage.split_whitespace().take_while(own).collect();
    let command = command.join(" ");
    for word in usage.split_whitespace().skip_while(own) {
        if matches!(word, "[flags]" | "[opts]" | "|") {
            continue;
        }
        optional |= word.starts_with('[');
        let name = word.trim_matches(|c| "[]<>*+".contains(c));
        let many = word.ends_with(['*', '+']);
        let last = word.contains(']');
        let link = name.starts_with("http");
        all.push(Param {
            name: if link { "address".into() } else { name.into() },
            optional: optional && !word.ends_with('+'),
            many,
            kind: if link {
                Kind::Text
            } else {
                kind(&command, name)
            },
        });
        optional &= !last;
    }
    all
}

fn kind(command: &str, name: &str) -> Kind {
    match (command, name) {
        (c, "remote" | "remote:" | "name") if c.starts_with("config ") => Kind::Remote,
        ("cryptdecode", "encryptedremote:") => Kind::Remote,
        (_, name) if !name.contains(':') && !PLACES.contains(&name) => Kind::Text,
        ("rcat" | "copyurl" | "touch", _) | ("archive create", "destination") => Kind::NewFile,
        ("archive extract", "destination") => Kind::Folder,
        ("about" | "cleanup" | "convmv" | "dedupe" | "lsd" | "rmdirs" | "tree", _) => Kind::Folder,
        (c, _) if c.starts_with("serve ") => Kind::Folder,
        _ => Kind::Any,
    }
}

/// Parameters that look like commands.
const NAMES: [&str; 5] = ["name", "tier", "sumfile", "password", "encryptedfilename"];
const PLACES: [&str; 9] = [
    "remote",
    "source",
    "destination",
    "path",
    "dir",
    "file",
    "sumfile",
    "output_file",
    "output_directory",
];

// Where commands live

/// What to open for a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    Files,
    Remotes,
    Mounts,
    Shares,
    Tasks,
    Settings,
    Compare,
    Usage,
    /// A form made from its help.
    Form,
    /// Not offered, and why.
    LeftOut(&'static str),
}

const DEVELOPERS: Home = Home::LeftOut("It is for people who work on rclone itself.");
const TERMINAL: Home = Home::LeftOut("It is for terminals and other programs.");
const ENGINE: Home = Home::LeftOut("Remotarium does this itself to talk to rclone.");

/// `None` for a command that this version of the app has not heard of. It gets a form too.
pub fn home(path: &str) -> Option<Home> {
    let (first, rest) = path.split_once(' ').unwrap_or((path, ""));
    Some(match (first, rest) {
        ("copy" | "copyto" | "move" | "moveto" | "mkdir" | "deletefile" | "purge" | "rmdir", _)
        | ("link", _) => Home::Files,
        ("sync" | "bisync", _) => Home::Tasks,
        ("mount" | "mount2" | "cmount" | "nfsmount", _) => Home::Mounts,
        ("serve", "docker") => TERMINAL,
        ("serve", "nfs") => Home::Form,
        ("serve", "http" | "webdav" | "sftp" | "ftp" | "dlna" | "s3" | "restic") => Home::Shares,
        ("config", "create" | "delete" | "edit" | "password" | "reconnect" | "update") => {
            Home::Remotes
        }
        ("config", "encryption set" | "encryption remove") | ("selfupdate", _) => Home::Settings,
        ("check" | "checksum" | "cryptcheck", _) => Home::Compare,
        ("ncdu", _) => Home::Usage,
        ("rc" | "rcd" | "gui", _) => ENGINE,
        ("completion" | "gitannex", _) => TERMINAL,
        ("gendocs" | "test", _) => DEVELOPERS,
        (
            "about" | "archive" | "authorize" | "backend" | "cat" | "cleanup" | "config" | "convmv"
            | "copyurl" | "cryptdecode" | "dedupe" | "delete" | "hashsum" | "help" | "index"
            | "listremotes" | "ls" | "lsd" | "lsf" | "lsjson" | "lsl" | "md5sum" | "obscure"
            | "rcat" | "rmdirs" | "settier" | "sha1sum" | "size" | "touch" | "tree" | "version",
            _,
        ) => Home::Form,
        _ => return None,
    })
}

/// Commands that change nothing on any storage. All others are asked about first.
const READERS: [&str; 30] = [
    "about",
    "archive list",
    "authorize",
    "cat",
    "check",
    "checksum",
    "config dump",
    "config encryption check",
    "config file",
    "config paths",
    "config providers",
    "config redacted",
    "config show",
    "config string",
    "config userinfo",
    "cryptcheck",
    "cryptdecode",
    "hashsum",
    "listremotes",
    "ls",
    "lsd",
    "lsf",
    "lsjson",
    "lsl",
    "md5sum",
    "obscure",
    "sha1sum",
    "size",
    "tree",
    "version",
];

pub fn only_reads(path: &str) -> bool {
    READERS.contains(&path) || path.starts_with("help")
}

/// What a command reads from its standard input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    None,
    Text,
    Secret,
}

pub fn input(path: &str) -> Input {
    match path {
        "rcat" => Input::Text,
        "obscure" => Input::Secret,
        _ => Input::None,
    }
}

/// The flag that a command can't do without.
pub fn needs(path: &str) -> Option<&'static str> {
    match path {
        "dedupe" => Some("dedupe-mode"),
        "convmv" => Some("name-transform"),
        _ => None,
    }
}

/// Kinds of hash that rclone can work out for files on this computer.
pub const HASHES: [&str; 13] = [
    "md5",
    "sha1",
    "sha256",
    "sha512",
    "crc32",
    "blake3",
    "xxh3",
    "xxh128",
    "whirlpool",
    "dropbox",
    "hidrive",
    "mailru",
    "quickxor",
];

// Asking rclone

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    /// Such as `config show`.
    pub path: String,
    pub about: String,
}

async fn read(rclone: &Rclone, args: &[&str]) -> Result<String, String> {
    let run = rclone.command().args(args).output();
    let out = tokio::time::timeout(Duration::from_secs(20), run).await;
    let out = out.map_err(|_| "rclone did not answer".to_owned())?;
    let out = out.map_err(|e| e.to_string())?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        return Err(text.lines().last().unwrap_or_default().to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"))
}

pub async fn help(rclone: &Rclone, path: &str) -> Result<Help, String> {
    let mut args: Vec<_> = path.split_whitespace().collect();
    // `help help` and `help --help` are the same, but only one of them has a list.
    args.push("--help");
    Ok(Help::parse(&read(rclone, &args).await?))
}

/// Every command of this rclone, without those that only hold others.
pub async fn all(rclone: &Rclone) -> Result<Vec<Command>, String> {
    let top = Help::parse(&read(rclone, &["help"]).await?);
    let mut open: VecDeque<_> = top.sub.into();
    let mut found = vec![];
    while let Some((path, about)) = open.pop_front() {
        // Asking takes a moment for each, and few commands have others below them.
        let holds = matches!(
            path.as_str(),
            "archive" | "completion" | "config" | "config encryption" | "help" | "serve" | "test"
        );
        let below = match holds {
            true => help(rclone, &path).await?.sub,
            false => vec![],
        };
        if below.is_empty() {
            found.push(Command { path, about });
            continue;
        }
        open.extend(below.into_iter().map(|(n, a)| (format!("{path} {n}"), a)));
    }
    if found.is_empty() {
        return Err("rclone listed no commands".into());
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

// One call

#[derive(Debug, Clone, thiserror::Error)]
pub enum CallError {
    #[error("fill in “{0}”")]
    Missing(String),
    #[error(transparent)]
    Option(#[from] OptionError),
}

/// A command as filled in.
#[derive(Clone, Default)]
pub struct Call {
    pub path: String,
    pub params: Vec<(Param, String)>,
    /// Name and value. A list has one entry for each value.
    pub flags: Vec<(String, String)>,
    /// Further flags, as typed.
    pub more: String,
    /// Given to the command on its standard input. Never shown.
    pub input: Option<Vec<u8>>,
    pub dry_run: bool,
}

/// Whether a form shows the flag.
pub fn is_offered(name: &str) -> bool {
    refused(name).is_none() && !matches!(name, "dry-run" | "help")
}

/// Flags that would break the connection between rclone and this app.
fn refused(name: &str) -> Option<&'static str> {
    match name {
        "config" => Some("choose the config file in Settings"),
        "interactive" | "ask-password" => Some("nobody could answer its questions"),
        "progress" | "progress-terminal-title" => Some("it is for terminals"),
        "daemon" => Some("it would go on without this app"),
        n if n == "rc" || n.starts_with("rc-") => Some("this app uses it itself"),
        _ => None,
    }
}

/// Other programs can read arguments, so these go to rclone another way.
pub fn is_secret(name: &str) -> bool {
    let words = [
        "pass",
        "password",
        "password2",
        "passphrase",
        "secret",
        "token",
        "key",
        "credentials",
        "authorization",
        "sas",
        // They can hold a login.
        "header",
        "headers",
    ];
    let known = name.split('-').any(|w| words.contains(&w)) || name.ends_with("connection-string");
    let harmless = ["password-command", "dump-headers"];
    known && !harmless.contains(&name) && !name.ends_with("client-credentials")
}

/// Stands for what is not filled in.
const GAP: &str = "…";

type Words = (Vec<String>, Vec<(String, String)>);

impl Call {
    pub fn new(path: &str, help: &Help) -> Self {
        Self {
            path: path.into(),
            params: help
                .params
                .iter()
                .map(|p| (p.clone(), String::new()))
                .collect(),
            ..Self::default()
        }
    }

    /// Whether it changes nothing, as it is filled in.
    pub fn only_reads(&self) -> bool {
        let lists = |(n, v): &(String, String)| n == "dedupe-mode" && v == "list";
        let explains = |(p, v): &(Param, String)| p.name == "command" && v == "help";
        self.dry_run
            || only_reads(&self.path)
            || (self.path == "backend" && self.params.iter().any(explains))
            || (self.path == "dedupe"
                && self.more.trim().is_empty()
                && self.flags.iter().any(lists))
    }

    /// Whether rclone can show what it would do. The special commands of some storages
    /// ignore the flag that `backend` advertises.
    pub fn can_try(&self, help: &Help) -> bool {
        let known = help.flag("dry-run").is_some() && self.path != "backend";
        known && !self.only_reads()
    }

    /// What to type before it may run, because it could empty a whole remote or drive.
    pub fn name_to_type(&self) -> Option<String> {
        if self.path != "delete" || self.only_reads() {
            return None;
        }
        self.places().find_map(|text| {
            let Some(at) = Location::parse(text.trim()) else {
                // A remote made up on the spot, such as `:s3:`. Better to ask once too often.
                return text.trim().starts_with(':').then(|| text.trim().to_owned());
            };
            // rclone takes `x:a/..` for `x:`.
            let mut parts = at.path.split(['/', '\\']);
            let inside = at.path.split(['/', '\\']).any(|p| !matches!(p, "" | "."));
            let whole = !inside || parts.any(|p| p == "..");
            whole.then(|| at.root_name().to_owned())
        })
    }

    /// The places it is about, for questions.
    pub fn places(&self) -> impl Iterator<Item = &str> {
        let places = self
            .params
            .iter()
            .filter(|(p, v)| p.is_place() && !v.is_empty());
        places.map(|(_, v)| v.as_str())
    }

    /// The arguments, and what goes into the environment.
    fn words(&self) -> Result<Words, CallError> {
        self.words_so_far(false)
    }

    /// `open` leaves a gap for what is not filled in yet.
    fn words_so_far(&self, open: bool) -> Result<Words, CallError> {
        let mut args: Vec<_> = self.path.split_whitespace().map(str::to_owned).collect();
        let mut env = vec![];
        let more = Options::parse(&self.more)?;
        let typed = more.iter().map(|(n, v)| (n.to_owned(), v.to_owned()));
        let flags: Vec<_> = self.flags.iter().cloned().chain(typed).collect();
        if let Some(name) = needs(&self.path)
            && !flags.iter().any(|(n, v)| n == name && !v.trim().is_empty())
        {
            if !open {
                return Err(CallError::Missing(name.replace('-', " ")));
            }
            args.push(format!("--{name}={GAP}"));
        }
        // Then the file is called as on the web.
        let named = flags.iter().any(|(n, _)| n == "auto-filename") || self.path == "touch";
        for (name, value) in flags {
            if let Some(why) = refused(&name) {
                return Err(OptionError::Refused(name, why).into());
            }
            if name == "dry-run" {
                return Err(OptionError::Refused(name, "use the button for it instead").into());
            }
            if name == "dedupe-mode" && value == "interactive" {
                let why = "nobody could answer its questions";
                return Err(OptionError::Refused(name, why).into());
            }
            if is_secret(&name) {
                let key = format!("RCLONE_{}", name.replace('-', "_").to_uppercase());
                if env.iter().any(|(k, _)| *k == key) {
                    return Err(OptionError::Refused(name, "it is there twice").into());
                }
                env.push((key, value));
            } else {
                args.push(format!("--{name}={value}"));
            }
        }
        if self.dry_run {
            args.push("--dry-run".into());
        }
        // Names may start with a dash.
        args.push("--".into());
        let last = self.params.iter().rposition(|(_, v)| !v.trim().is_empty());
        for (i, (p, value)) in self.params.iter().enumerate() {
            let empty = value.trim().is_empty();
            if empty && (!p.optional || last.is_some_and(|l| l > i)) {
                if !open {
                    return Err(CallError::Missing(p.name.clone()));
                }
                args.push(GAP.into());
            }
            let is_folder = value.trim_end().ends_with(['/', '\\', ':']);
            if p.kind == Kind::NewFile && is_folder && !named {
                if !open {
                    return Err(CallError::Missing("Name of the file".into()));
                }
                args.push(format!("{}{GAP}", value.trim_end()));
                continue;
            }
            match (empty, p.many) {
                (true, _) => {}
                (_, true) => args.extend(crate::options::split(value)?),
                (_, false) => args.push(value.clone()),
            }
        }
        if input(&self.path) == Input::Secret {
            args.push("-".into());
        }
        Ok((args, env))
    }

    pub fn check(&self) -> Result<(), CallError> {
        let missing = CallError::Missing("text".into());
        self.words()?;
        match input(&self.path) {
            Input::Secret if self.input.as_ref().is_none_or(Vec::is_empty) => Err(missing),
            _ => Ok(()),
        }
    }

    /// As one would type it. Secrets are left out, and gaps show what is missing.
    pub fn text(&self) -> String {
        let (args, env) = match self.words_so_far(true) {
            Ok(w) => w,
            Err(_) => (vec![self.path.clone()], vec![]),
        };
        let hidden = env.iter().map(|(n, _)| {
            let name = n.trim_start_matches("RCLONE_").replace('_', "-");
            format!("--{}=…", name.to_lowercase())
        });
        let args = args.iter().filter(|a| *a != "--");
        let args = args.map(|a| match a.ends_with(GAP) {
            true => a.clone(),
            false => Shell::HERE.quote(a),
        });
        let words: Vec<_> = std::iter::once("rclone".into())
            .chain(args)
            .chain(hidden)
            .collect();
        words.join(" ")
    }
}

// Running

pub type RunId = u64;

#[derive(Debug, Clone, PartialEq)]
pub enum RunState {
    Running,
    Done,
    Failed(String),
    Stopped,
}

/// The newest lines a command printed. Older ones go when there are too many.
#[derive(Default)]
pub struct Output {
    lines: VecDeque<Line>,
    bytes: usize,
    pub dropped: usize,
}

const MOST_LINES: usize = 20_000;
const MOST_BYTES: usize = 8 << 20;

impl Output {
    fn push(&mut self, line: Line) {
        self.bytes += line.text.len();
        self.lines.push_back(line);
        while self.lines.len() > MOST_LINES || self.bytes > MOST_BYTES {
            let Some(old) = self.lines.pop_front() else {
                break;
            };
            self.bytes -= old.text.len();
            self.dropped += 1;
        }
    }
    pub fn len(&self) -> usize {
        self.lines.len()
    }
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
    pub fn get(&self, i: usize) -> Option<&Line> {
        self.lines.get(i)
    }
    pub fn text(&self) -> String {
        let lines: Vec<_> = self.lines.iter().map(|l| l.text.as_str()).collect();
        lines.join("\n")
    }
}

#[derive(Clone)]
pub struct RunInfo {
    pub id: RunId,
    pub call: Call,
    pub state: RunState,
    output: Arc<Mutex<Output>>,
}

impl RunInfo {
    pub fn output(&self) -> MutexGuard<'_, Output> {
        self.output.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("this command changes things and was not confirmed")]
    NotAgreed,
    #[error(transparent)]
    Call(#[from] CallError),
}

struct Entry {
    info: RunInfo,
    stop: watch::Sender<bool>,
}

struct Inner {
    rclone: Rclone,
    remotes: Remotes,
    all: Mutex<Vec<Entry>>,
    changed: watch::Sender<u64>,
}

/// The commands that ran since the app started. Clones share them.
#[derive(Clone)]
pub struct Commands(Arc<Inner>);

impl Commands {
    pub fn new(rclone: Rclone, remotes: Remotes) -> Self {
        Self(Arc::new(Inner {
            rclone,
            remotes,
            all: Mutex::default(),
            changed: watch::Sender::new(0),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.0.all.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn touch(&self) {
        self.0.changed.send_modify(|n| *n += 1);
    }
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }
    pub fn list(&self) -> Vec<RunInfo> {
        self.lock().iter().map(|e| e.info.clone()).collect()
    }
    pub fn get(&self, id: RunId) -> Option<RunInfo> {
        let all = self.lock();
        all.iter().find(|e| e.info.id == id).map(|e| e.info.clone())
    }

    /// Runs a command. Anything that is not known to only read needs `agreed`: a person
    /// confirmed what [`Call::text`] shows, and typed this for [`Call::name_to_type`].
    /// Must run inside tokio.
    pub fn start(&self, call: Call, agreed: Option<&str>) -> Result<RunId, Refused> {
        let (args, env) = call.words()?;
        call.check()?;
        let enough = agreed.is_some_and(|typed| call.name_to_type().is_none_or(|n| n == typed));
        if !call.only_reads() && !enough {
            return Err(Refused::NotAgreed);
        }
        let (stop, stopped) = watch::channel(false);
        let output = Arc::new(Mutex::default());
        let mut all = self.lock();
        let id = all.last().map_or(1, |e| e.info.id + 1);
        all.push(Entry {
            info: RunInfo {
                id,
                call: call.clone(),
                state: RunState::Running,
                output: output.clone(),
            },
            stop,
        });
        drop(all);
        self.touch();
        let me = self.clone();
        tokio::spawn(async move {
            let state = me.follow(&call, args, env, &output, stopped).await;
            if let Some(e) = me.lock().iter_mut().find(|e| e.info.id == id) {
                e.info.state = state;
                // It may hold a secret.
                e.info.call.input = None;
            }
            me.touch();
        });
        Ok(id)
    }

    async fn follow(
        &self,
        call: &Call,
        args: Vec<String>,
        env: Vec<(String, String)>,
        output: &Mutex<Output>,
        mut stopped: watch::Receiver<bool>,
    ) -> RunState {
        if call.path.starts_with("config ")
            && !call.only_reads()
            && let Err(e) = self.0.remotes.backup().await
        {
            return RunState::Failed(e.to_string());
        }
        let mut rclone = self.0.rclone.clone();
        rclone.env.extend(env);
        let mut run = match Run::start(&rclone, &args, call.input.clone()) {
            Ok(r) => r,
            Err(e) => return RunState::Failed(e.to_string()),
        };
        loop {
            tokio::select! {
                line = run.next() => {
                    let Some(line) = line else { break };
                    let mut o = output.lock().unwrap_or_else(PoisonError::into_inner);
                    o.push(line);
                    drop(o);
                    self.touch();
                }
                _ = async { drop(stopped.wait_for(|s| *s).await) } => {
                    run.stop().await;
                    return RunState::Stopped;
                }
            }
        }
        match run.wait().await {
            Ok(()) => RunState::Done,
            Err(e) => RunState::Failed(e),
        }
    }

    pub fn stop(&self, id: RunId) {
        let all = self.lock();
        if let Some(e) = all.iter().find(|e| e.info.id == id) {
            e.stop.send_replace(true);
        }
    }
    /// Forgets a command that ended, with its output.
    pub fn remove(&self, id: RunId) {
        self.lock()
            .retain(|e| e.info.id != id || e.info.state == RunState::Running);
        self.touch();
    }
    pub fn running(&self) -> usize {
        let all = self.lock();
        let on = |e: &&Entry| e.info.state == RunState::Running;
        all.iter().filter(on).count()
    }
    pub async fn stop_all(&self) {
        for e in self.lock().iter() {
            e.stop.send_replace(true);
        }
        let mut changes = self.changes();
        while self.running() > 0 {
            if changes.changed().await.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEDUPE: &str = "By default `dedupe` interactively finds files.\n\nUsage:\n  rclone dedupe [mode] remote:path [flags]\n\nFlags:\n      --by-hash              Find identical hashes rather than names\n      --dedupe-mode string   Dedupe mode interactive|skip|first|rename (default \"interactive\")\n  -h, --help                 help for dedupe\n\nImportant flags useful for most commands (flag group Important):\n  -n, --dry-run         Do a trial run with no permanent changes\n  -v, --verbose count   Print lots more stuff (repeat for more)\n\nUse \"rclone [command] --help\" for more information about a command.\n";

    fn names(usage: &str) -> Vec<(String, bool, bool, Kind)> {
        let all = params(usage).into_iter();
        all.map(|p| (p.name, p.optional, p.many, p.kind)).collect()
    }

    #[test]
    fn reads_help() {
        let h = Help::parse(DEDUPE);
        assert_eq!(h.about, "By default `dedupe` interactively finds files.");
        assert_eq!(h.params.len(), 1);
        let groups: Vec<_> = h
            .groups
            .iter()
            .map(|g| (&g.name[..], g.flags.len()))
            .collect();
        assert_eq!(groups, [("", 3), ("Important", 2)]);
        let mode = h.flag("dedupe-mode").unwrap();
        assert_eq!(
            (&mode.kind[..], &mode.default[..]),
            ("string", "interactive")
        );
        assert_eq!(mode.choices(), ["list", "skip", "first", "rename"]);
        assert!(h.flag("dry-run").unwrap().is_switch());
        assert_eq!(h.flag("verbose").unwrap().kind, "count");
        let h = Help::parse(
            "Usage:\n  rclone archive [command]\n\nAvailable commands:\n  create      Archive files.\n  list        List contents.\n\nFlags:\n  -h, --help   help for archive\n",
        );
        assert_eq!(h.sub[1], ("list".into(), "List contents.".into()));
    }

    #[test]
    fn reads_what_a_command_takes() {
        let one = |n: &str, optional, many, kind| (n.to_owned(), optional, many, kind);
        assert_eq!(
            names("archive create [flags] <source> [<destination>]"),
            [
                one("source", false, false, Kind::Any),
                one("destination", true, false, Kind::NewFile)
            ]
        );
        assert_eq!(
            names("copyurl https://example.com dest:path [flags]"),
            [
                one("address", false, false, Kind::Text),
                one("dest:path", false, false, Kind::NewFile)
            ]
        );
        assert_eq!(
            names("settier tier remote:path [flags]")[0],
            one("tier", false, false, Kind::Text)
        );
        assert_eq!(names("config paths [flags]"), []);
        assert_eq!(
            names("config unset name [key]+ [flags]")[1],
            one("key", false, true, Kind::Text)
        );
        assert_eq!(
            names("backend <command> remote:path [opts] <args>").len(),
            3
        );
        assert_eq!(names("config redacted [<remote>] [flags]")[0].0, "remote");
    }

    fn call(path: &str, values: &[&str]) -> Call {
        let usage = match path {
            "archive create" => "archive create <source> [<destination>]".into(),
            p => format!("{p} remote:path [flags]"),
        };
        let values = values.iter().map(|v| (*v).to_owned());
        Call {
            path: path.into(),
            params: params(&usage).into_iter().zip(values).collect(),
            ..Call::default()
        }
    }

    #[test]
    fn odd_names_stay_one_argument() {
        for odd in ["--rc", "a b", "it's \"x\"", "-", "x:--y"] {
            let (args, _) = call("lsf", &[odd]).words().unwrap();
            assert_eq!(args, ["lsf", "--", odd]);
        }
    }

    #[test]
    fn missing_parts_are_named() {
        let missing = |c: Call| c.words().unwrap_err().to_string();
        assert_eq!(missing(call("lsf", &[" "])), "fill in “remote:path”");
        assert_eq!(missing(call("dedupe", &["x:"])), "fill in “dedupe mode”");
        assert_eq!(
            missing(call("archive create", &["", "b"])),
            "fill in “source”"
        );
        let (args, _) = call("archive create", &["a", ""]).words().unwrap();
        assert_eq!(args, ["archive", "create", "--", "a"]);
    }

    #[test]
    fn a_new_file_needs_a_name() {
        let mut c = call("rcat", &["box:notes/"]);
        assert_eq!(
            c.words().unwrap_err().to_string(),
            "fill in “Name of the file”"
        );
        assert_eq!(c.text(), "rclone rcat box:notes/…");
        c.params[0].1 = "box:notes/a.txt".into();
        assert!(c.words().is_ok());
        // Unless rclone finds one itself, or it is about the files that are there.
        assert!(call("touch", &["box:"]).words().is_ok());
        let mut c = Call {
            path: "copyurl".into(),
            params: params("copyurl https://example.com dest:path [flags]")
                .into_iter()
                .zip(["https://x/y".into(), "box:".into()])
                .collect(),
            ..Call::default()
        };
        assert!(c.words().is_err());
        c.flags = vec![("auto-filename".into(), "true".into())];
        assert!(c.words().is_ok());
    }

    #[test]
    fn harmful_flags_are_refused() {
        for bad in [
            "--rc",
            "--rc-addr=:5572",
            "--interactive",
            "--config=x",
            "--dry-run=false",
            "--dedupe-mode=interactive",
        ] {
            let c = Call {
                more: bad.into(),
                ..call("lsf", &["x:"])
            };
            assert!(c.words().is_err(), "{bad}");
        }
    }

    #[test]
    fn secrets_stay_out_of_arguments() {
        let mut c = Call {
            more: "--sftp-pass hunter2 --max-depth 1".into(),
            ..call("lsf", &["x:"])
        };
        let (args, env) = c.words().unwrap();
        assert_eq!(args, ["lsf", "--max-depth=1", "--", "x:"]);
        assert_eq!(env, [("RCLONE_SFTP_PASS".into(), "hunter2".into())]);
        assert_eq!(c.text(), "rclone lsf --max-depth=1 x: --sftp-pass=…");
        // Something is missing, which a gap shows.
        c.params[0].1.clear();
        assert_eq!(c.text(), "rclone lsf --max-depth=1 … --sftp-pass=…");
        assert!(c.check().is_err());
    }

    #[test]
    fn every_kind_of_secret_is_known() {
        for name in [
            "azureblob-sas-url",
            "azurefiles-connection-string",
            "drive-service-account-credentials",
            "storj-passphrase",
            "sugarsync-authorization",
            "header",
            "header-upload",
            "webdav-headers",
            "drive-token",
            "crypt-password2",
        ] {
            assert!(is_secret(name), "{name}");
        }
        for name in [
            "checksum",
            "drive-client-credentials",
            "webdav-url",
            "password-command",
        ] {
            assert!(!is_secret(name), "{name}");
        }
        // rclone takes only one from the environment, and would drop the others.
        let mut c = call("lsf", &["x:"]);
        c.more = "--header 'A: 1' --header 'B: 2'".into();
        assert!(c.check().is_err());
        c.more = "--header 'A: 1'".into();
        assert!(c.check().is_ok() && !c.text().contains("A: 1"));
    }

    #[test]
    fn unknown_commands_count_as_changing() {
        assert_eq!(home("brandnew"), None);
        assert!(!call("brandnew", &["x:"]).only_reads());
        assert!(!only_reads("backend") && !only_reads("link") && only_reads("ls"));
        let mut c = call("dedupe", &["x:"]);
        c.flags = vec![("dedupe-mode".into(), "list".into())];
        assert!(c.only_reads());
        // The last one counts for rclone.
        c.more = "--dedupe-mode newest".into();
        assert!(!c.only_reads());
    }

    #[test]
    fn emptying_a_whole_remote_needs_its_name() {
        let name = |path: &str, at: &str| call(path, &[at]).name_to_type();
        for at in ["box:", "box:/", "box:.", "box:a/..", " box: "] {
            assert_eq!(name("delete", at).as_deref(), Some("box"), "{at}");
        }
        assert_eq!(name("delete", ":memory:").as_deref(), Some(":memory:"));
        assert_eq!(name("delete", "box:a"), None);
        assert_eq!(name("rmdirs", "box:"), None);
    }

    #[test]
    fn output_is_bounded() {
        let mut o = Output::default();
        for i in 0..MOST_LINES + 10 {
            let text = i.to_string();
            o.push(Line { err: false, text });
        }
        assert_eq!((o.len(), o.dropped), (MOST_LINES, 10));
        assert_eq!(o.get(0).unwrap().text, "10");
        for _ in 0..200 {
            let text = "x".repeat(64 << 10);
            o.push(Line { err: false, text });
        }
        assert!(o.bytes <= MOST_BYTES && o.len() <= 128);
    }
}
