//! A web proxy for rclone and for our own downloads.
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};

/// The login is kept apart, so that only the address is ever saved with the settings.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Proxy {
    /// Such as `http://proxy.example:8080`. Empty means none.
    pub address: String,
    /// Names that are reached directly, separated by commas.
    #[serde(default)]
    pub except: String,
    #[serde(skip)]
    pub user: String,
    #[serde(skip)]
    pub password: String,
}

impl Proxy {
    /// What is wrong with the address, if anything.
    pub fn problem(&self) -> Option<&'static str> {
        let address = self.address.trim();
        if address.is_empty() {
            return None;
        }
        let known = ["http://", "https://", "socks5://"];
        let Some(host) = known.iter().find_map(|k| address.strip_prefix(k)) else {
            return Some("Start the address with http://, https:// or socks5://");
        };
        if host.contains('@') {
            return Some("Enter the user name and password in their own fields");
        }
        let host = host.trim_end_matches('/');
        let port = host.rsplit_once(':').map(|(_, p)| p.parse::<u16>());
        let odd = |c: char| c.is_whitespace() || c == '/';
        if !matches!(port, Some(Ok(1..))) || host.contains(odd) || host.starts_with(':') {
            return Some("End the address with a port, as in http://proxy.example:8080");
        }
        None
    }

    /// The address with the login in it. `None` if there is no proxy.
    pub fn url(&self) -> Option<String> {
        let address = self.address.trim().trim_end_matches('/');
        let (scheme, host) = address.split_once("://")?;
        if self.user.is_empty() {
            return Some(address.to_owned());
        }
        let safe = |t: &str| utf8_percent_encode(t, NON_ALPHANUMERIC).to_string();
        let (user, password) = (safe(&self.user), safe(&self.password));
        Some(format!("{scheme}://{user}:{password}@{host}"))
    }

    /// For rclone. Nothing if there is no proxy, so that the system's own settings apply.
    pub fn env(&self) -> Vec<(String, String)> {
        let Some(url) = self.url() else { return vec![] };
        let mut all = vec![];
        let mut both = |name: &str, value: &str| {
            all.push((name.to_owned(), value.to_owned()));
            if !cfg!(windows) {
                all.push((name.to_lowercase(), value.to_owned()));
            }
        };
        both("HTTP_PROXY", &url);
        both("HTTPS_PROXY", &url);
        both("NO_PROXY", self.except.trim());
        all
    }

    /// The login as one text for the password store.
    pub fn login(&self) -> Option<String> {
        (!self.user.is_empty()).then(|| format!("{}\n{}", self.user, self.password))
    }
    pub fn set_login(&mut self, login: Option<&str>) {
        let (user, password) = login.and_then(|l| l.split_once('\n')).unwrap_or_default();
        (self.user, self.password) = (user.into(), password.into());
    }
}
