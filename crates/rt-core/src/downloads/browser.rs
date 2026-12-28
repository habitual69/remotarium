//! What a request says about who asks. Some servers give a file only to the browser that
//! showed its page.
use reqwest::Url;
use serde::{Deserialize, Serialize};

/// Names of browsers, as they introduce themselves.
pub const AGENTS: [(&str, &str); 3] = [
    (
        "Chrome",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
         Chrome/143.0.0.0 Safari/537.36",
    ),
    (
        "Firefox",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:146.0) Gecko/20100101 Firefox/146.0",
    ),
    (
        "Safari",
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like \
         Gecko) Version/26.0 Safari/605.1.15",
    ),
];
const OWN: &str = concat!("Remotarium/", env!("CARGO_PKG_VERSION"));

/// Cookies, the login and other headers are never saved.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Browser {
    /// Empty for our own name.
    pub agent: String,
    /// The page with the link.
    pub referer: String,
    /// As in the header: `a=1; b=2`.
    #[serde(skip)]
    pub cookies: String,
    #[serde(skip)]
    pub user: String,
    #[serde(skip)]
    pub password: String,
    #[serde(skip)]
    pub headers: Vec<(String, String)>,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let secret = if self.has_secrets() { "yes" } else { "no" };
        let mut d = f.debug_struct("Browser");
        d.field("agent", &self.agent)
            .field("secrets", &secret)
            .finish()
    }
}

/// These describe one connection, or make the server send something else than the file.
const NOT_KEPT: [&str; 12] = [
    "accept-encoding",
    "connection",
    "content-length",
    "content-type",
    "host",
    "if-match",
    "if-modified-since",
    "if-none-match",
    "if-range",
    "proxy-authorization",
    "range",
    "te",
];

impl Browser {
    /// Whether it holds something that is forgotten when the app closes.
    pub fn has_secrets(&self) -> bool {
        self.has_login() || !(self.cookies.is_empty() && self.headers.is_empty())
    }
    pub(super) fn has_login(&self) -> bool {
        !(self.user.is_empty() && self.password.is_empty())
    }

    pub fn agent(&self) -> &str {
        match self.agent.trim() {
            "" => OWN,
            a => a,
        }
    }

    /// What is wrong with it, if anything. A line break could smuggle in another header.
    pub fn problem(&self) -> Option<&'static str> {
        let parts = [&self.agent, &self.referer, &self.cookies];
        let parts = parts.into_iter().chain([&self.user, &self.password]);
        let headers = self.headers.iter().flat_map(|(n, v)| [n, v]);
        if parts
            .chain(headers)
            .any(|t| t.chars().any(char::is_control))
        {
            return Some("Remove line breaks and other control characters.");
        }
        let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
        let bad = |n: &str| n.is_empty() || !n.chars().all(token);
        if self.headers.iter().any(|(n, _)| bad(n)) {
            return Some("Write each header as Name: value.");
        }
        self.user
            .contains(':')
            .then_some("A user name can't contain a colon.")
    }

    /// Everything as headers, without the name of the browser.
    pub fn all_headers(&self) -> Vec<(String, String)> {
        let mut all = self.headers.clone();
        let mut add = |name: &str, value: &str| {
            if !value.trim().is_empty() {
                all.push((name.into(), value.trim().into()));
            }
        };
        add("Referer", &self.referer);
        add("Cookie", &self.cookies);
        if self.has_login() {
            let login = format!("{}:{}", self.user, self.password);
            add(
                "Authorization",
                &format!("Basic {}", super::base64(login.as_bytes())),
            );
        }
        all
    }

    /// What a request to `now` may say, when all this was meant for `first`.
    pub(super) fn at(&self, first: &Url, now: &Url) -> Self {
        if same_site(first, now) {
            return self.clone();
        }
        // Browsers tell another site only where someone comes from, and nothing without
        // encryption.
        let from = Url::parse(&self.referer).ok();
        let from = from.filter(|r| !(r.scheme() == "https" && now.scheme() == "http"));
        Self {
            agent: self.agent.clone(),
            referer: from.map_or(String::new(), |r| r.origin().ascii_serialization() + "/"),
            ..Self::default()
        }
    }

    /// One header per line, as in `Name: value`.
    pub fn headers_from(text: &str) -> Vec<(String, String)> {
        let lines = text.lines().filter(|l| !l.trim().is_empty());
        let split = |l: &str| match l.split_once(':') {
            Some((n, v)) => (n.trim().to_owned(), v.trim().to_owned()),
            None => (String::new(), l.trim().to_owned()),
        };
        lines.map(split).collect()
    }

    fn take(&mut self, name: &str, value: &str) {
        let (lower, value) = (name.trim().to_ascii_lowercase(), value.trim());
        match lower.as_str() {
            "user-agent" => self.agent = value.into(),
            "referer" => self.referer = value.into(),
            "cookie" => self.cookies = value.into(),
            n if NOT_KEPT.contains(&n) || n.starts_with(':') || n.is_empty() => {}
            _ => self.headers.push((name.trim().into(), value.into())),
        }
    }

    /// Reads what "Copy as cURL" in a browser gives. Nothing in it is ever run.
    pub fn from_curl(text: &str) -> Result<(String, Self), String> {
        let text = text.trim();
        if text.contains("Invoke-WebRequest") {
            return Err("This is for PowerShell. Choose “Copy as cURL” instead.".into());
        }
        let mut words = words(text)?.into_iter();
        let first = words.next().unwrap_or_default();
        if !matches!(first.as_str(), "curl" | "curl.exe") {
            return Err("This is not a request. In the browser, choose “Copy as cURL”.".into());
        }
        let (mut url, mut browser) = (None, Self::default());
        while let Some(word) = words.next() {
            // Also `-HName: value` and `--header=Name: value`.
            let (flag, joined) = match word.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
                _ if word.starts_with('-') && !word.starts_with("--") && word.len() > 2 => {
                    match word.split_at_checked(2) {
                        Some((f, v)) if "-H-A-e-b-u-X-o-d-F-m-x".contains(f) => {
                            (f.to_owned(), Some(v.to_owned()))
                        }
                        _ => (word, None),
                    }
                }
                _ => (word, None),
            };
            let mut value = || joined.clone().or_else(|| words.next()).unwrap_or_default();
            match flag.as_str() {
                "-H" | "--header" => {
                    let header = value();
                    if let Some((name, value)) = header.split_once(':') {
                        browser.take(name, value);
                    }
                }
                "-A" | "--user-agent" => browser.agent = value(),
                "-e" | "--referer" => browser.referer = value(),
                "-b" | "--cookie" => browser.cookies = value(),
                "-u" | "--user" => {
                    let login = value();
                    let (user, password) = login.split_once(':').unwrap_or((&login, ""));
                    (browser.user, browser.password) = (user.into(), password.into());
                }
                "-X" | "--request" if value().eq_ignore_ascii_case("get") => {}
                "-X" | "--request" | "-F" | "--form" | "-d" | "--json" => return Err(form()),
                f if f.starts_with("--data") => return Err(form()),
                "--url" => url = Some(value()),
                "-o" | "--output" | "-m" | "--max-time" | "-x" | "--proxy" => drop(value()),
                f if f.starts_with('-') => {}
                _ => url = url.or(Some(flag)),
            }
        }
        let url = url.ok_or("There is no address in this request.")?;
        match browser.problem() {
            Some(p) => Err(p.into()),
            None => Ok((url, browser)),
        }
    }
}

fn form() -> String {
    "This request sends a form, so it can't be repeated. Copy the request that gives the file \
     itself."
        .into()
}

/// Whether something meant for the first address may go to the second one. The same address
/// with encryption is fine, the other way round is not.
pub(super) fn same_site(first: &Url, now: &Url) -> bool {
    let usual = |u: &Url| u.port().is_none();
    let port = first.port_or_known_default() == now.port_or_known_default();
    let safe = !(first.scheme() == "https" && now.scheme() != "https");
    first.host() == now.host() && safe && (port || usual(first) && usual(now))
}

/// Splits a command as the shell would that it was copied for.
fn words(text: &str) -> Result<Vec<String>, String> {
    // For the Windows command line, with a ^ before everything special.
    let text = if text.contains("^\"") {
        let mut out = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '^' {
                out.push(c);
                continue;
            }
            chars.next_if_eq(&'\r');
            match chars.next() {
                Some('\n') => out.push(' '),
                Some(c) => out.push(c),
                None => {}
            }
        }
        out
    } else {
        text.replace("^\r\n", " ").replace("^\n", " ")
    };
    let (mut all, mut word, mut open) = (vec![], String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if std::mem::take(&mut open) {
                    all.push(std::mem::take(&mut word));
                }
                continue;
            }
            '\\' => match chars.next() {
                Some('\r') => drop(chars.next()),
                Some('\n') | None => {}
                Some(c) => {
                    word.push(c);
                    open = true;
                }
            },
            '$' if chars.peek() == Some(&'\'') => {
                chars.next();
                open = true;
                special(&mut chars, &mut word)?;
            }
            '\'' => {
                open = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err(cut()),
                    }
                }
            }
            '"' => {
                open = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\' | '$' | '`')) => word.push(c),
                            Some(c) => word.extend(['\\', c]),
                            None => return Err(cut()),
                        },
                        Some(c) => word.push(c),
                        None => return Err(cut()),
                    }
                }
            }
            c => {
                word.push(c);
                open = true;
            }
        }
    }
    if open {
        all.push(word);
    }
    Ok(all)
}

/// The rest of `$'…'`, where `\u0021` stands for a character.
fn special(chars: &mut impl Iterator<Item = char>, word: &mut String) -> Result<(), String> {
    loop {
        match chars.next().ok_or_else(cut)? {
            '\'' => return Ok(()),
            '\\' => match chars.next().ok_or_else(cut)? {
                'n' => word.push('\n'),
                'r' => word.push('\r'),
                't' => word.push('\t'),
                kind @ ('u' | 'x') => {
                    let n = if kind == 'u' { 4 } else { 2 };
                    let digits: String = chars.take(n).collect();
                    let c = u32::from_str_radix(&digits, 16).ok();
                    word.push(c.and_then(char::from_u32).ok_or_else(cut)?);
                }
                c => word.push(c),
            },
            c => word.push(c),
        }
    }
}

fn cut() -> String {
    "The request is not complete. Copy it again.".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header<'a>(b: &'a Browser, name: &str) -> Option<&'a str> {
        let found = b.headers.iter().find(|(n, _)| n == name);
        found.map(|(_, v)| v.as_str())
    }

    #[test]
    fn reads_what_browsers_copy() {
        let bash = r#"curl 'https://dl.example.com/a%20b.zip?x=1&y=2' \
  -H 'accept: */*' \
  -H 'accept-encoding: gzip, br' \
  -b 'sid=a"b; note=it'\''s' \
  -H $'x-odd: \u0021 it\'s' \
  -H 'range: bytes=5-' \
  -H 'referer: https://example.com/page' \
  -H 'user-agent: Mozilla/5.0 (X11)' \
  --compressed --insecure"#;
        // The same from the Windows entry of the menu.
        let cmd = "curl ^\"https://dl.example.com/a^%^20b.zip?x=1^&y=2^\" ^\r\n  \
             -H ^\"accept: */*^\" ^\r\n  -H ^\"accept-encoding: gzip, br^\" ^\r\n  \
             -b ^\"sid=a\\^\"b; note=it's^\" ^\r\n  -H ^\"x-odd: ^! it's^\" ^\r\n  \
             -H ^\"referer: https://example.com/page^\" ^\r\n  \
             -H ^\"user-agent: Mozilla/5.0 (X11)^\" ^\r\n  --compressed";
        for text in [bash, cmd] {
            let (url, b) = Browser::from_curl(text).unwrap();
            assert_eq!(url, "https://dl.example.com/a%20b.zip?x=1&y=2");
            assert_eq!(b.cookies, "sid=a\"b; note=it's");
            assert_eq!(b.referer, "https://example.com/page");
            assert_eq!(b.agent, "Mozilla/5.0 (X11)");
            assert_eq!(header(&b, "x-odd"), Some("! it's"));
            assert_eq!(b.headers.len(), 2, "{:?}", b.headers);
        }
        let firefox = r#"curl --url "https://e.com/f" -X GET -H "Cookie: a=1" -u me:pa:ss"#;
        let (url, b) = Browser::from_curl(firefox).unwrap();
        assert_eq!(
            (url.as_str(), b.cookies.as_str()),
            ("https://e.com/f", "a=1")
        );
        assert_eq!((b.user.as_str(), b.password.as_str()), ("me", "pa:ss"));
    }

    #[test]
    fn refuses_what_it_cannot_repeat() {
        for (text, why) in [
            ("https://e.com/f", "not a request"),
            ("", "not a request"),
            ("curl 'https://e.com/f", "not complete"),
            ("curl -H 'a: b'", "no address"),
            ("curl https://e.com -X POST", "a form"),
            ("curl https://e.com --data-raw 'a=1'", "a form"),
            ("curl https://e.com -d 'a=1'", "a form"),
            ("Invoke-WebRequest -Uri 'https://e.com'", "PowerShell"),
            (r"curl https://e.com -H $'a: b\nCookie: c'", "line breaks"),
        ] {
            let e = Browser::from_curl(text).unwrap_err();
            assert!(e.contains(why), "{text}: {e}");
        }
    }

    #[test]
    fn secrets_stay_at_their_site_and_out_of_sight() {
        let b = Browser {
            agent: "Agent".into(),
            referer: "https://a.com/secret/page?token=1".into(),
            cookies: "sid=topsecret".into(),
            user: "me".into(),
            password: "topsecret".into(),
            headers: vec![("X-Key".into(), "topsecret".into())],
        };
        let shown = format!("{b:?}");
        let saved = serde_json::to_string(&b).unwrap();
        assert!(!shown.contains("topsecret") && !shown.contains("token"));
        assert!(!saved.contains("topsecret"));
        let at = |first: &str, now: &str| {
            let (first, now) = (Url::parse(first).unwrap(), Url::parse(now).unwrap());
            b.at(&first, &now)
        };
        assert_eq!(at("https://a.com/x", "https://a.com/y"), b);
        assert_eq!(at("http://a.com/x", "https://a.com/y"), b);
        for (first, now) in [
            ("https://a.com/x", "https://b.com/x"),
            ("https://a.com/x", "https://a.com:8443/x"),
            ("https://a.com/x", "https://a.com.evil.com/x"),
            ("https://a.com/x", "http://a.com/x"),
        ] {
            let other = at(first, now);
            assert!(!other.has_secrets(), "{now}");
            assert_eq!(other.agent, "Agent");
            assert!(!other.referer.contains("secret"), "{now}");
        }
        assert_eq!(
            at("https://a.com/", "https://b.com/").referer,
            "https://a.com/"
        );
        assert_eq!(at("https://a.com/", "http://b.com/").referer, "");
    }

    #[test]
    fn headers_are_checked() {
        let with = |text: &str| Browser {
            headers: Browser::headers_from(text),
            ..Browser::default()
        };
        assert_eq!(
            with("A: b\n\nX-C:d:e").headers[1],
            ("X-C".into(), "d:e".into())
        );
        assert_eq!(with("A: b").problem(), None);
        assert!(with("no colon").problem().is_some());
        assert!(with("a b: c").problem().is_some());
    }
}
