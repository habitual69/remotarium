//! Adding, editing and removing entries in rclone's config.
use crate::cli::{Leash, Rclone};
use crate::handover;
use crate::runner::Run;
use rt_forms::Values;
use rt_rc::{
    Client, RcError,
    types::{ConfigReply, Provider, ProviderOption},
};
use std::{path::PathBuf, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    sync::Mutex,
};

const BACKUPS: usize = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteInfo {
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum RemoteError {
    #[error("{0}")]
    Name(&'static str),
    #[error("a remote named {0} already exists")]
    Exists(String),
    #[error("rclone did not keep the settings of {0} as they were sent")]
    Changed(String),
    #[error("could not back up your rclone settings, so nothing was changed: {0}")]
    Backup(String),
    #[error("sign-in did not finish: {0}")]
    SignIn(String),
    #[error("the password is empty")]
    NoPassword,
    #[error("a password can't start or end with a space, or have line breaks or tabs")]
    OddPassword,
    #[error("rclone could not change the encryption: {0}")]
    Encryption(String),
    #[error(transparent)]
    Rclone(#[from] RcError),
}

/// What setup needs next.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Ask {
        question: ProviderOption,
        error: String,
    },
    /// Call [`RemoteWizard::sign_in`].
    SignIn,
    Done,
}

#[derive(Clone)]
pub struct Remotes {
    client: Client,
    rclone: Rclone,
    backups: PathBuf,
    backed_up: Arc<Mutex<bool>>,
}

impl Remotes {
    pub fn new(client: Client, rclone: Rclone, backups: PathBuf) -> Self {
        Self {
            client,
            rclone,
            backups,
            backed_up: Arc::default(),
        }
    }

    pub async fn list(&self) -> Result<Vec<RemoteInfo>, RcError> {
        let all = self.client.dump_config().await?;
        Ok(all
            .into_iter()
            .map(|(name, values)| RemoteInfo {
                kind: values.get("type").cloned().unwrap_or_default(),
                name,
            })
            .collect())
    }
    pub async fn providers(&self) -> Result<Vec<Provider>, RcError> {
        let mut all = self.client.providers().await?;
        all.retain(|p| !p.hide);
        Ok(all)
    }
    pub async fn values(&self, name: &str) -> Result<Values, RcError> {
        let mut all = self.client.dump_config().await?;
        Ok(all.remove(name).unwrap_or_default())
    }

    /// Removes the entry from the config. Files on the remote are not touched.
    pub async fn delete(&self, name: &str) -> Result<(), RemoteError> {
        self.backup().await?;
        self.client.delete_remote(name).await?;
        forget_connections(&self.client).await;
        Ok(())
    }

    pub async fn create(
        &self,
        name: &str,
        provider: &Provider,
        values: &Values,
    ) -> Result<(RemoteWizard, Step), RemoteError> {
        check_name(name)?;
        let taken = self.client.remotes().await?;
        if taken.iter().any(|r| r == name) {
            return Err(RemoteError::Exists(name.into()));
        }
        self.backup().await?;
        let mut wizard = self.wizard(name, provider, true);
        // rclone saves the remote at once, even when this call fails or asks a question.
        let reply = self
            .client
            .create_remote(name, &provider.name, values)
            .await;
        match wizard.advance(reply).await {
            Ok(step) => Ok((wizard, step)),
            Err(e) => {
                let _ = wizard.cancel().await;
                Err(e)
            }
        }
    }

    /// Adds what another computer sent, and never replaces one of ours. Returns how many are new.
    pub async fn take(&self, new: handover::Remotes) -> Result<usize, RemoteError> {
        // Its sign-in may have been renewed on one side since.
        let same = |a: &Values, b: &Values| {
            let mut all = a.keys().chain(b.keys()).filter(|k| *k != "token");
            all.all(|k| a.get(k) == b.get(k))
        };
        let ours = self.client.dump_config().await?;
        for (name, values) in &new {
            check_name(name)?;
            if ours.get(name).is_some_and(|o| !same(o, values)) {
                return Err(RemoteError::Exists(name.clone()));
            }
        }
        self.backup().await?;
        let mut added = 0;
        for (name, values) in &new {
            // Somebody else may have added it meanwhile.
            match self.client.dump_config().await?.get(name) {
                None => {}
                Some(o) if same(o, values) => continue,
                Some(_) => return Err(RemoteError::Exists(name.clone())),
            }
            // The answer may be a question that has no meaning here. What counts is what it kept.
            let answer = self.client.put_remote(name, values).await;
            let mut now = self.client.dump_config().await?;
            if !now.remove(name).is_some_and(|kept| same(&kept, values)) {
                // Half of it would be in the way of the next try.
                let _ = self.client.delete_remote(name).await;
                answer?;
                return Err(RemoteError::Changed(name.clone()));
            }
            added += 1;
        }
        Ok(added)
    }

    /// Adds the drives of another computer, which has its own port here. `known` is what they
    /// were called before, and `same` whether the password is still the one from then. Returns
    /// what they are called.
    pub async fn take_guest(
        &self,
        known: Option<&str>,
        wish: &str,
        mut settings: Values,
        password: &str,
        same: bool,
    ) -> Result<String, RemoteError> {
        let all = self.client.dump_config().await?;
        // Somebody may have given the name to something else since.
        let ours = |v: &Values| {
            ["type", "host", "user"]
                .iter()
                .all(|k| v.get(*k) == settings.get(*k))
        };
        let old = known.and_then(|n| Some((n, all.get(n).filter(|v| ours(v))?)));
        if let Some((name, old)) = old
            && same
            && settings.iter().all(|(k, v)| old.get(k) == Some(v))
        {
            return Ok(name.to_owned());
        }
        let name = match old {
            Some((name, _)) => name.to_owned(),
            None => {
                let plain = |c: char| {
                    if c.is_alphanumeric() || "_-.".contains(c) {
                        c
                    } else {
                        '-'
                    }
                };
                let base: String = wish.chars().map(plain).collect();
                let base = match base.trim_start_matches('-') {
                    // One letter would look like a drive.
                    b if b.len() < 2 => "Other computer",
                    b => b,
                };
                let names = (2..).map(|i| format!("{base} {i}"));
                let mut names = std::iter::once(base.to_owned()).chain(names);
                names
                    .find(|n| !all.contains_key(n))
                    .expect("without an end")
            }
        };
        self.backup().await?;
        let kind = settings.remove("type").unwrap_or_default();
        settings.insert("pass".into(), password.into());
        self.client.create_remote(&name, &kind, &settings).await?;
        if old.is_some() {
            forget_connections(&self.client).await;
        }
        Ok(name)
    }

    /// `changes` holds only the values that differ.
    pub async fn edit(
        &self,
        name: &str,
        provider: &Provider,
        changes: &Values,
    ) -> Result<(RemoteWizard, Step), RemoteError> {
        self.backup().await?;
        let mut wizard = self.wizard(name, provider, false);
        let reply = self.client.update_remote(name, changes).await;
        let step = wizard.advance(reply).await?;
        Ok((wizard, step))
    }

    fn wizard(&self, name: &str, provider: &Provider, created: bool) -> RemoteWizard {
        RemoteWizard {
            client: self.client.clone(),
            rclone: self.rclone.clone(),
            name: name.into(),
            kind: provider.name.clone(),
            prefix: provider.prefix.clone(),
            created,
            state: String::new(),
        }
    }

    /// Protects the config file with a password, or changes it. `None` removes the protection.
    ///
    /// The running rclone still has the old password in its memory and would use it for its
    /// next change, so start it again after this.
    pub async fn encrypt(&self, new: Option<&str>) -> Result<(), RemoteError> {
        let (verb, input) = match new {
            None => ("remove", None),
            Some(p) if p.trim().is_empty() => return Err(RemoteError::NoPassword),
            // rclone cuts spaces off the ends without a word, so nobody could unlock it again.
            Some(p) if p.trim() != p || p.contains(char::is_control) => {
                return Err(RemoteError::OddPassword);
            }
            Some(p) => ("set", Some(format!("{p}\n{p}\n").into_bytes())),
        };
        // Losing this password would lose everything, so an older copy is not enough.
        *self.backed_up.lock().await = false;
        self.backup().await?;
        let args = ["config", "encryption", verb].map(str::to_owned);
        let failed = |e: String| RemoteError::Encryption(e);
        let run = Run::start(&self.rclone, &args, input).map_err(|e| failed(e.to_string()))?;
        run.wait().await.map_err(failed)
    }

    /// Whether the config file itself is protected with a password.
    pub async fn is_encrypted(&self) -> Result<bool, RcError> {
        let path = self.client.config_path().await?;
        let text = tokio::fs::read(path).await.unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        Ok(text.lines().any(|l| l.starts_with("RCLONE_ENCRYPT_V")))
    }

    /// Copies the config once per session, before the first change.
    pub(crate) async fn backup(&self) -> Result<(), RemoteError> {
        let mut done = self.backed_up.lock().await;
        if *done {
            return Ok(());
        }
        let config = PathBuf::from(self.client.config_path().await?);
        let fail = |e: std::io::Error| RemoteError::Backup(e.to_string());
        if config.is_file() {
            std::fs::create_dir_all(&self.backups).map_err(fail)?;
            let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S-%3f");
            let to = self.backups.join(format!("rclone-{stamp}.conf"));
            std::fs::copy(&config, to).map_err(fail)?;
            let read = std::fs::read_dir(&self.backups).map_err(fail)?;
            let mut old: Vec<_> = read.flatten().map(|f| f.path()).collect();
            old.retain(|p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                name.starts_with("rclone-") && name.ends_with(".conf")
            });
            old.sort();
            for p in old.iter().rev().skip(BACKUPS) {
                let _ = std::fs::remove_file(p);
            }
        }
        *done = true;
        Ok(())
    }
}

/// One remote being set up. Call [`cancel`](Self::cancel) to give up.
#[derive(Clone)]
pub struct RemoteWizard {
    client: Client,
    rclone: Rclone,
    name: String,
    kind: String,
    prefix: String,
    created: bool,
    state: String,
}

impl RemoteWizard {
    pub async fn answer(&mut self, answer: &str) -> Result<Step, RemoteError> {
        let state = self.state.clone();
        let reply = self.client.answer_config(&self.name, &state, answer).await;
        self.advance(reply).await
    }

    /// Signs in through the browser. `open` gets the page to show.
    /// Dropping the future stops waiting and frees the sign-in port.
    pub async fn sign_in(&mut self, open: impl Fn(String)) -> Result<Step, RemoteError> {
        let fail = |e: std::io::Error| RemoteError::SignIn(e.to_string());
        let config = self.client.dump_config().await?;
        let mut command = self.rclone.command();
        command.args(["authorize", &self.kind, "--auth-no-open-browser"]);
        // A custom client ID and secret, by environment so they stay out of process lists.
        for (key, value) in config.get(&self.name).into_iter().flatten() {
            if !matches!(key.as_str(), "type" | "token") {
                let name = format!("RCLONE_{}_{key}", self.prefix).replace('-', "_");
                command.env(name.to_uppercase(), value);
            }
        }
        let mut child = command.spawn().map_err(fail)?;
        let _leash = Leash::attach(&child).map_err(fail)?;
        let mut out = child.stdout.take().expect("stdout is piped");
        let mut log = BufReader::new(child.stderr.take().expect("stderr is piped")).lines();
        let mut last = String::new();
        let read_log = async {
            while let Ok(Some(line)) = log.next_line().await {
                if let Some((_, url)) = line.split_once("go to the following link: ") {
                    open(url.trim().to_owned());
                }
                last = line;
            }
        };
        let mut text = String::new();
        let (_, read) = tokio::join!(read_log, out.read_to_string(&mut text));
        read.map_err(fail)?;
        child.wait().await.map_err(fail)?;
        let token = pasted(&text).ok_or_else(|| RemoteError::SignIn(message(&last)))?;
        self.answer(&token).await
    }

    /// Deletes the remote if this setup created it. An edited remote is left alone.
    pub async fn cancel(self) -> Result<(), RcError> {
        if self.created {
            self.client.delete_remote(&self.name).await?;
        }
        Ok(())
    }

    async fn advance(
        &mut self,
        mut reply: Result<ConfigReply, RcError>,
    ) -> Result<Step, RemoteError> {
        loop {
            let r = reply?;
            self.state = r.state;
            if self.state.is_empty() {
                forget_connections(&self.client).await;
                return Ok(Step::Done);
            }
            let Some(question) = r.option else {
                // Nothing to ask, only a message or a step to pass through.
                reply = self.client.answer_config(&self.name, &self.state, "").await;
                continue;
            };
            match question.name.as_str() {
                // "false" makes rclone ask for a token, which our own sign-in provides.
                "config_is_local" => {
                    let state = &self.state;
                    reply = self.client.answer_config(&self.name, state, "false").await;
                }
                "config_token" => return Ok(Step::SignIn),
                _ => {
                    return Ok(Step::Ask {
                        question,
                        error: r.error,
                    });
                }
            }
        }
    }
}

/// rclone keeps using old settings for remotes it has open, unless told to drop them.
async fn forget_connections(client: &Client) {
    let _ = client.raw("fscache/clear", Default::default()).await;
}

/// The token between rclone's paste markers.
fn pasted(out: &str) -> Option<String> {
    let (_, rest) = out.split_once("--->")?;
    let token = rest.split_once("<---")?.0.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

/// A log line without its date and level.
fn message(line: &str) -> String {
    let text = line.split_once(": ").map_or(line, |(_, m)| m);
    text.to_owned()
}

fn check_name(name: &str) -> Result<(), RemoteError> {
    let allowed = |c: char| c.is_alphanumeric() || "_-.+@ ".contains(c);
    if name.is_empty() {
        return Err(RemoteError::Name("Enter a name"));
    }
    if !name.chars().all(allowed) {
        return Err(RemoteError::Name(
            "Use only letters, numbers, spaces and _ - . + @",
        ));
    }
    if name.starts_with(['-', ' ']) || name.ends_with(' ') {
        return Err(RemoteError::Name(
            "Names can't start with - or a space, or end with a space",
        ));
    }
    if cfg!(windows) && name.len() == 1 && name.is_ascii() {
        return Err(RemoteError::Name("One letter would look like a drive"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_pasted_token() {
        let out = "Paste the following into your remote machine --->\n{\"a\":1}\n<---End paste\n";
        assert_eq!(pasted(out).as_deref(), Some("{\"a\":1}"));
        assert_eq!(pasted("--->\n\n<---End paste"), None);
        assert_eq!(pasted("Error"), None);
    }

    #[test]
    fn names_follow_rclones_rules() {
        assert!(check_name("my drive_1").is_ok() && check_name("फोटो").is_ok());
        for bad in ["", "-x", " x", "x ", "a:b", "a/b"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }
}
