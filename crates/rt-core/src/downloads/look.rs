//! Finds out what a link leads to, before anything is downloaded.
use super::browser::{Browser, same_site};
use crate::{installer, proxy::Proxy};
use percent_encoding::percent_decode_str;
use reqwest::{
    RequestBuilder, Response, StatusCode, Url,
    header::{
        ACCEPT, ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_RANGE, CONTENT_TYPE, ETAG, HeaderMap,
        HeaderName, HeaderValue, IF_RANGE, LAST_MODIFIED, LOCATION, RANGE, SET_COOKIE, USER_AGENT,
    },
};
use std::time::Duration;
use tokio::time::sleep;

const MOST_REDIRECTS: usize = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Where the file really is, after all redirects.
    pub url: String,
    /// What to say there.
    pub browser: Browser,
    /// Safe to use as a file name on any system.
    pub name: String,
    pub size: Option<i64>,
    /// A broken download can go on where it stopped.
    pub resumable: bool,
    /// Changes when the file does. Empty if the server doesn't tell.
    pub tag: String,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LookError {
    #[error("this link opens a web page, not a file")]
    Page,
    /// Another browser, cookies or a login may help.
    #[error("the server refused it ({0})")]
    Refused(u16),
    #[error("the server has no such file ({0})")]
    Missing(u16),
    #[error("the server answered with an error ({0})")]
    Server(u16),
    #[error("the link leads from one address to the next without end")]
    Endless,
    #[error("{0}")]
    Address(String),
    #[error("could not reach the server: {0}")]
    Network(String),
}

/// Reads an address that people typed or pasted.
pub fn address(text: &str) -> Result<Url, LookError> {
    let bad = |t: &str| LookError::Address(t.into());
    let url = Url::parse(text.trim()).map_err(|_| bad("this is not a complete address"))?;
    if !matches!(url.scheme(), "http" | "https" | "ftp" | "sftp") {
        return Err(bad(
            "links must start with https, http, ftp, sftp or magnet",
        ));
    }
    match url.host_str() {
        Some(h) if !h.is_empty() => Ok(url),
        _ => Err(bad("this is not a complete address")),
    }
}

/// Moves a login out of the address, which is saved and shown.
pub fn split_login(url: &mut Url, browser: &mut Browser) {
    if url.username().is_empty() && url.password().is_none() {
        return;
    }
    let plain = |t: &str| percent_decode_str(t).decode_utf8_lossy().into_owned();
    browser.user = plain(url.username());
    browser.password = plain(url.password().unwrap_or_default());
    let _ = url.set_username("");
    let _ = url.set_password(None);
}

/// A part of the file that was found before.
pub(super) struct Rest<'a> {
    pub from: u64,
    /// The last byte that is wanted, or all.
    pub to: Option<u64>,
    /// Which file it was. Empty if the server didn't tell.
    pub tag: &'a str,
}

/// Asks for the file, but reads none of it.
pub async fn look(url: &str, browser: &Browser, proxy: &Proxy) -> Result<Found, LookError> {
    Ok(open(url, browser, proxy, None).await?.0)
}

/// Starts to read the file, or only `rest` of it. Anything else than that part of that same
/// file is an error.
pub(super) async fn open(
    url: &str,
    browser: &Browser,
    proxy: &Proxy,
    rest: Option<Rest<'_>>,
) -> Result<(Found, Response), LookError> {
    // Redirects are followed here, because secrets must not go along to another site.
    let http = installer::http(false, proxy, reqwest::redirect::Policy::none());
    let http = http.map_err(|e| LookError::Network(e.to_string()))?;
    let first = address(url)?;
    let (mut now, mut jar, mut ranges) = (first.clone(), Jar::default(), true);
    let mut left = MOST_REDIRECTS;
    loop {
        if !matches!(now.scheme(), "http" | "https") {
            return Err(LookError::Address("this link leads out of the web".into()));
        }
        let mut say = browser.at(&first, &now);
        jar.add_to(&mut say.cookies, &now);
        let mut request = http.get(now.clone()).headers(headers(&say)?);
        match &rest {
            Some(Rest { from, to, tag }) => {
                let to = to.map_or(String::new(), |n| n.to_string());
                request = request.header(RANGE, format!("bytes={from}-{to}"));
                if !tag.is_empty() {
                    request = request.header(IF_RANGE, *tag);
                }
            }
            // The answer tells whether the server can go on in the middle.
            None if ranges => request = request.header(RANGE, "bytes=0-"),
            None => {}
        }
        let reply = send(request).await;
        let reply = reply.map_err(|e| LookError::Network(installer::cause(&e)))?;
        jar.take(reply.headers(), &now);
        let status = reply.status();
        if status.is_redirection() {
            let to = text(reply.headers(), LOCATION).and_then(|l| now.join(&l).ok());
            let Some(to) = to else {
                return Err(LookError::Server(status.as_u16()));
            };
            left = left.checked_sub(1).ok_or(LookError::Endless)?;
            now = to;
            continue;
        }
        match status {
            // An empty file has no first byte.
            StatusCode::RANGE_NOT_SATISFIABLE if rest.is_none() && ranges => {
                ranges = false;
                continue;
            }
            StatusCode::OK if rest.is_some() => {
                return Err(LookError::Address("the file changed meanwhile".into()));
            }
            StatusCode::OK | StatusCode::PARTIAL_CONTENT => {}
            StatusCode::UNAUTHORIZED
            | StatusCode::FORBIDDEN
            | StatusCode::NOT_ACCEPTABLE
            | StatusCode::TOO_MANY_REQUESTS
            | StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS => {
                return Err(LookError::Refused(status.as_u16()));
            }
            StatusCode::NOT_FOUND | StatusCode::GONE => {
                return Err(LookError::Missing(status.as_u16()));
            }
            _ => return Err(LookError::Server(status.as_u16())),
        }
        let h = reply.headers();
        let part = status == StatusCode::PARTIAL_CONTENT;
        let range = text(h, CONTENT_RANGE).unwrap_or_default();
        let start = range.strip_prefix("bytes ").and_then(|r| r.split_once('-'));
        let start = start.and_then(|(n, _)| n.trim().parse::<u64>().ok());
        if part && start != Some(rest.as_ref().map_or(0, |r| r.from)) {
            return Err(LookError::Server(status.as_u16()));
        }
        let size = match part {
            true => range.rsplit_once('/').and_then(|(_, n)| n.parse().ok()),
            false => reply.content_length(),
        };
        let given = text(h, CONTENT_DISPOSITION).unwrap_or_default();
        let given = disposition(&given);
        let kind = text(h, CONTENT_TYPE).unwrap_or_default().to_lowercase();
        let page = kind.starts_with("text/html") || kind.starts_with("application/xhtml");
        let name = given.clone().or_else(|| last_part(&now));
        let name = name.or_else(|| last_part(&first)).unwrap_or_default();
        let wanted = name.to_lowercase();
        let wanted = wanted.ends_with(".html") || wanted.ends_with(".htm");
        if page && given.is_none() && !wanted {
            return Err(LookError::Page);
        }
        // Only a strong tag promises that every byte is the same.
        let tag = text(h, ETAG).filter(|t| !t.starts_with("W/"));
        let tag = tag.or_else(|| text(h, LAST_MODIFIED)).unwrap_or_default();
        let found = Found {
            name: safe_name(&name),
            size: size.and_then(|n: u64| i64::try_from(n).ok()),
            resumable: part || text(h, ACCEPT_RANGES).is_some_and(|r| r == "bytes"),
            tag,
            browser: say,
            url: now.to_string(),
        };
        return Ok((found, reply));
    }
}

/// Asks again if the connection broke before any answer came. A server that can't be reached
/// at all, or stays silent, would only cost time.
async fn send(request: RequestBuilder) -> reqwest::Result<Response> {
    let mut pauses = [300, 1000].into_iter();
    loop {
        let Some(again) = request.try_clone() else {
            return request.send().await;
        };
        match again.send().await {
            Err(e) if !e.is_connect() && !e.is_timeout() => {
                let Some(pause) = pauses.next() else {
                    return Err(e);
                };
                sleep(Duration::from_millis(pause)).await;
            }
            r => return r,
        }
    }
}

fn headers(b: &Browser) -> Result<HeaderMap, LookError> {
    let mut all = HeaderMap::new();
    all.insert(ACCEPT, HeaderValue::from_static("*/*"));
    let mine = b.all_headers();
    let agent = ("user-agent".to_owned(), b.agent().to_owned());
    for (name, value) in mine.iter().chain([&agent]) {
        let bad = || LookError::Address(format!("the header {name} can't be sent"));
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| bad())?;
        let mut value = HeaderValue::from_bytes(value.as_bytes()).map_err(|_| bad())?;
        value.set_sensitive(name != USER_AGENT);
        all.insert(name, value);
    }
    Ok(all)
}

fn text(h: &HeaderMap, name: HeaderName) -> Option<String> {
    let value = h.get(name)?.as_bytes();
    Some(String::from_utf8_lossy(value).trim().to_owned())
}

/// Cookies that servers set on the way to the file.
#[derive(Default)]
struct Jar(Vec<(Url, Option<String>, String)>);

impl Jar {
    fn take(&mut self, h: &HeaderMap, from: &Url) {
        for set in h.get_all(SET_COOKIE) {
            let set = String::from_utf8_lossy(set.as_bytes()).into_owned();
            let mut parts = set.split(';').map(str::trim);
            let Some(pair) = parts.next().filter(|p| p.contains('=')) else {
                continue;
            };
            let domain = parts.find_map(|p| {
                let (k, v) = p.split_once('=')?;
                k.trim().eq_ignore_ascii_case("domain").then_some(v)
            });
            // Only for a site that the sender belongs to.
            let domain = domain.map(|d| d.trim().trim_start_matches('.').to_lowercase());
            let domain = domain.filter(|d| d.contains('.') && belongs(from, d));
            self.0.push((from.clone(), domain, pair.to_owned()));
        }
    }

    fn add_to(&self, cookies: &mut String, now: &Url) {
        for (from, domain, pair) in &self.0 {
            let safe = !(from.scheme() == "https" && now.scheme() == "http");
            let wide = domain.as_ref().is_some_and(|d| belongs(now, d));
            if !(same_site(from, now) || wide && safe) {
                continue;
            }
            let name = |p: &str| p.split('=').next().unwrap_or_default().trim().to_owned();
            let old = cookies.split(';').map(str::trim);
            let old = old.filter(|c| !c.is_empty() && name(c) != name(pair));
            let mut all: Vec<_> = old.map(str::to_owned).collect();
            all.push(pair.clone());
            *cookies = all.join("; ");
        }
    }
}

fn belongs(url: &Url, domain: &str) -> bool {
    let host = url.domain().unwrap_or_default();
    host == domain || host.strip_suffix(domain).is_some_and(|h| h.ends_with('.'))
}

/// The file name in a header like `attachment; filename="a.zip"`.
fn disposition(text: &str) -> Option<String> {
    let mut plain = None;
    let mut rest = text.split_once(';')?.1;
    while let Some((key, after)) = rest.split_once('=') {
        let (key, after) = (key.trim().to_lowercase(), after.trim_start());
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            let (mut value, mut end, mut escaped) = (String::new(), quoted.len(), false);
            for (i, c) in quoted.char_indices() {
                match c {
                    '"' if !escaped => {
                        end = i + 1;
                        break;
                    }
                    '\\' if !escaped => escaped = true,
                    c => {
                        value.push(c);
                        escaped = false;
                    }
                }
            }
            (value, &quoted[end..])
        } else {
            let end = after.find(';').unwrap_or(after.len());
            (after[..end].trim().to_owned(), &after[end..])
        };
        rest = next.trim_start().trim_start_matches(';');
        match key.as_str() {
            "filename*" => {
                let mut parts = value.splitn(3, '\'');
                let set = parts.next().unwrap_or_default().to_lowercase();
                let coded = parts.nth(1)?;
                let bytes: Vec<u8> = percent_decode_str(coded).collect();
                return Some(match set.as_str() {
                    "iso-8859-1" => bytes.iter().map(|b| char::from(*b)).collect(),
                    _ => String::from_utf8_lossy(&bytes).into_owned(),
                });
            }
            "filename" => plain = Some(percent_decode_str(&value).decode_utf8_lossy().into()),
            _ => {}
        }
    }
    plain.filter(|p: &String| !p.trim().is_empty())
}

pub(super) fn last_part(url: &Url) -> Option<String> {
    let last = url.path_segments()?.next_back()?;
    let name = percent_decode_str(last).decode_utf8_lossy().into_owned();
    (!name.trim().is_empty()).then_some(name)
}

/// A name that stays in its folder and that every system accepts.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let fix = |c: char| match c {
        c if c.is_control() || "<>:\"|?*".contains(c) => '_',
        // Turns the text around, so that `exe` looks like `txt`.
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => '_',
        c => c,
    };
    let clean: String = last.chars().map(fix).collect();
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    if clean.is_empty() {
        return "download".into();
    }
    let (stem, end) = match clean.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.len() <= 16 => (s, format!(".{e}")),
        _ => (clean, String::new()),
    };
    let short = (0..=stem.len().min(180))
        .rev()
        .find(|i| stem.is_char_boundary(*i));
    let stem = &stem[..short.unwrap_or_default()];
    let first = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_uppercase();
    let numbered = |p: &str| {
        let n = first.strip_prefix(p);
        n.is_some_and(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()))
    };
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&first.as_str());
    let mark = if reserved || numbered("COM") || numbered("LPT") {
        "_"
    } else {
        ""
    };
    format!("{mark}{stem}{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_their_folder() {
        for (name, safe) in [
            ("a b.zip", "a b.zip"),
            ("../../etc/passwd", "passwd"),
            (r"..\..\x.exe", "x.exe"),
            ("..", "download"),
            ("", "download"),
            ("a/", "download"),
            ("CON", "_CON"),
            ("nul.tar.gz", "_nul.tar.gz"),
            ("com1.txt", "_com1.txt"),
            ("company.txt", "company.txt"),
            ("C:evil?.txt. ", "C_evil_.txt"),
            ("fdp\u{202E}exe.txt", "fdp_exe.txt"),
            ("a\nb", "a_b"),
            (".bashrc", ".bashrc"),
            ("Übung ☃.pdf", "Übung ☃.pdf"),
        ] {
            assert_eq!(safe_name(name), safe, "{name:?}");
        }
        let long = safe_name(&format!("{}.mkv", "ä".repeat(400)));
        assert!(long.len() < 200 && long.ends_with(".mkv"));
    }

    #[test]
    fn names_from_headers() {
        for (header, name) in [
            ("attachment; filename=a.zip", Some("a.zip")),
            (
                "attachment; filename=\"a; b\\\"c.zip\"; x=1",
                Some("a; b\"c.zip"),
            ),
            (
                "attachment; filename=\"x.zip\"; filename*=UTF-8''%C3%BC.zip",
                Some("ü.zip"),
            ),
            (
                "attachment; filename*=UTF-8''%C3%BC.zip; filename=x.zip",
                Some("ü.zip"),
            ),
            ("attachment; filename*=iso-8859-1'en'%FC.zip", Some("ü.zip")),
            ("attachment; filename=\"open", Some("open")),
            ("attachment; filename=\"\"", None),
            ("attachment", None),
            ("", None),
        ] {
            assert_eq!(disposition(header).as_deref(), name, "{header}");
        }
    }

    #[test]
    fn logins_leave_the_address() {
        let mut url = address(" https://me:p%40ss@e.com/f ").unwrap();
        let mut b = Browser::default();
        split_login(&mut url, &mut b);
        assert_eq!(url.as_str(), "https://e.com/f");
        assert_eq!((b.user.as_str(), b.password.as_str()), ("me", "p@ss"));
        // Some services want a key in place of the password, and no name.
        let (mut url, mut b) = (address("https://:key@e.com/f").unwrap(), Browser::default());
        split_login(&mut url, &mut b);
        assert_eq!(url.as_str(), "https://e.com/f");
        assert!(b.has_secrets());
        let login = ("Authorization".to_owned(), "Basic OmtleQ==".to_owned());
        assert!(b.all_headers().contains(&login));
        for bad in ["file:///c:/x", "javascript:1", "e.com/f", "C:/x", ""] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }
}
