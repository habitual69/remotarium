//! What the names of remotes stand for.
//!
//! A person agrees to a job or a share by the names of its remotes. Under another
//! configuration file, or after a remote was edited, the same names lead elsewhere.
use crate::{jobs::JobSpec, location::Location};
use rt_rc::{Client, RcError};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

type Config = BTreeMap<String, BTreeMap<String, String>>;

/// Parts of names of settings that change by themselves, or that say who may enter and not
/// where a remote leads.
const PASSING: [&str; 8] = [
    "token", "pass", "secret", "key", "session", "cookie", "expir", "client_",
];

/// Changes when the remotes in these places lead elsewhere. Empty without any remote.
pub(crate) async fn identity(client: &Client, texts: &[String]) -> Result<String, RcError> {
    let config = client.dump_config().await?;
    let used = used(&config, texts);
    if used.is_empty() {
        return Ok(String::new());
    }
    // Two files can have remotes that differ only in who signed in.
    let file = client.config_path().await?;
    let mut hash = Sha256::new();
    let mut add = |text: &str| {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text);
    };
    add(&file);
    for name in used {
        add(name);
        for (key, value) in &config[name] {
            if !PASSING.iter().any(|p| key.contains(p)) {
                add(key);
                add(value);
            }
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// What the remotes of a job stand for now.
pub async fn of_job(client: &Client, spec: &JobSpec) -> Result<String, RcError> {
    let mut texts = vec![spec.from.full(), spec.to.full()];
    // Such as a folder for what is replaced.
    texts.extend(spec.options.args());
    identity(client, &texts).await
}

pub(crate) async fn of_folder(client: &Client, at: &Location) -> Result<String, RcError> {
    identity(client, &[at.full()]).await
}

/// The remotes named in these texts, and those that they are built on.
pub(crate) fn used<'a>(config: &'a Config, texts: &[String]) -> BTreeSet<&'a str> {
    let mut found = BTreeSet::new();
    let mut texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    while let Some(text) = texts.pop() {
        for (name, settings) in config {
            if names(text, name) && found.insert(name.as_str()) {
                texts.extend(settings.values().map(String::as_str));
            }
        }
    }
    found
}

/// Whether `remote:` or `remote,setting=x:` is in the text. Rather too often than too rarely.
fn names(text: &str, remote: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || "_-.+@".contains(c);
    text.match_indices(remote).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + remote.len()..].chars().next();
        !before.is_some_and(part) && matches!(after, Some(':' | ','))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_a_remote_is_built_on() {
        let of = |all: &[(&str, &str)]| {
            let one = |(k, v): &(&str, &str)| (k.to_string(), v.to_string());
            all.iter().map(one).collect::<BTreeMap<_, _>>()
        };
        let config = Config::from([
            ("disk".into(), of(&[("type", "drive")])),
            ("my disk".into(), of(&[("type", "drive")])),
            ("safe".into(), of(&[("remote", "all:x")])),
            ("all".into(), of(&[("upstreams", "disk:a \"my disk:b\"")])),
            ("other".into(), of(&[("type", "drive")])),
        ]);
        let found = |t: &str| used(&config, &[t.into()]).into_iter().collect::<Vec<_>>();
        assert_eq!(found("safe:"), ["all", "disk", "my disk", "safe"]);
        assert_eq!(found("other,shared_with_me=true:a"), ["other"]);
        assert_eq!(found("--backup-dir=other:old"), ["other"]);
        for none in ["C:/other/x", "another:x", "D:/disk"] {
            assert!(found(none).is_empty(), "{none}");
        }
    }
}
