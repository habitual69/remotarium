//! Hands remotes from this app to one on another device in the same network.
//!
//! The receiver shows an address and a code. Both ends derive a key from the code, so nobody
//! else in the network can read what is sent, or send something of their own.
use crate::{places::used, shares::own_address};
use argon2::Argon2;
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, aead::Aead};
use rt_rc::RcError;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::{AbortHandle, JoinSet},
    time::timeout,
};

/// Settings by remote, as rclone keeps them.
pub type Remotes = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Debug, thiserror::Error)]
pub enum HandoverError {
    #[error("the system could not provide random numbers")]
    Random,
    #[error("“{0}” leads to a folder of this computer, so it is of no use elsewhere")]
    Local(String),
    #[error("choose at least one remote")]
    Nothing,
    #[error("this is not an address such as 192.168.1.20:47620")]
    Address,
    #[error(
        "the other device does not answer. Check the address, and that both are in the same network"
    )]
    Unreachable,
    #[error("the code is wrong")]
    WrongCode,
    #[error("too many wrong codes. Start again")]
    TooManyTries,
    #[error("the connection broke off: {0}")]
    Broken(#[from] std::io::Error),
    #[error("the other device uses a version that this one does not understand")]
    Unknown,
    #[error("{0}")]
    There(String),
    #[error(transparent)]
    Rclone(#[from] RcError),
}

const MAGIC: &[u8; 8] = b"RTARIUM1";
/// A config file is much smaller.
const LONGEST: u32 = 4 << 20;
const PATIENCE: Duration = Duration::from_secs(15);
const TRIES: u8 = 5;
/// At the same time.
const GUESTS: usize = 16;
/// Without letters and digits that look alike.
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// The usual port, so that it looks the same every time.
const PORT: u16 = 47_620;

/// Twelve letters. Nobody guesses them in a lifetime.
pub(crate) fn new_code() -> Result<String, HandoverError> {
    let mut b = [0u8; 12];
    getrandom::fill(&mut b).map_err(|_| HandoverError::Random)?;
    let letters = b.iter().map(|b| LETTERS[(b % 32) as usize] as char);
    Ok(letters.collect())
}
/// `ABCD-EFGH-JKLM`
pub(crate) fn spelled(code: &str) -> String {
    [&code[..4], &code[4..8], &code[8..]].join("-")
}
/// The code itself, however a person typed it.
pub(crate) fn typed(code: &str) -> String {
    let letters = code.chars().filter(char::is_ascii_alphanumeric);
    letters.collect::<String>().to_ascii_uppercase()
}

/// The chosen remotes with those that they are built on.
pub fn pack(all: &Remotes, names: &[String]) -> Result<Remotes, HandoverError> {
    let texts: Vec<_> = names.iter().map(|n| format!("{n}:")).collect();
    let used = used(all, &texts);
    if used.is_empty() {
        return Err(HandoverError::Nothing);
    }
    let mut packed = Remotes::new();
    for name in used {
        if is_local(&all[name]) {
            return Err(HandoverError::Local(name.into()));
        }
        packed.insert(name.into(), all[name].clone());
    }
    Ok(packed)
}

/// Whether a remote is a folder of this computer, or is built right on one.
pub fn is_local(settings: &BTreeMap<String, String>) -> bool {
    let kind = settings.get("type").map_or("", String::as_str);
    let below = settings.get("remote").map(String::as_str);
    let folder = |text: &str| {
        let drive =
            text.as_bytes().get(1) == Some(&b':') && text.as_bytes()[0].is_ascii_alphabetic();
        // `\\?\` and shares of the network start with one of these, too.
        drive || text.starts_with(['/', '\\', '.', '~']) || !text.contains(':')
    };
    // Only for these is `remote` a place. For others it could be anything.
    let wraps = [
        "alias", "crypt", "chunker", "compress", "hasher", "cache", "archive",
    ];
    kind == "local" || (wraps.contains(&kind) && below.is_some_and(folder))
}

#[derive(Serialize, Deserialize)]
struct Parcel {
    remotes: Remotes,
}

/// Waits for a delivery. Closed when dropped.
pub struct Receiver {
    listener: TcpListener,
    code: String,
}

impl Receiver {
    pub async fn open() -> Result<Self, HandoverError> {
        Self::bind(PORT).await
    }

    async fn bind(port: u16) -> Result<Self, HandoverError> {
        let at = |port| TcpListener::bind((Ipv4Addr::UNSPECIFIED, port));
        let listener = match at(port).await {
            Ok(l) => l,
            Err(_) => at(0).await?,
        };
        let code = new_code()?;
        Ok(Self { listener, code })
    }

    /// `ABCD-EFGH-JKLM`
    pub fn code(&self) -> String {
        spelled(&self.code)
    }

    pub fn port(&self) -> u16 {
        self.listener.local_addr().map_or(0, |a| a.port())
    }

    /// Where to send to. `None` without a network.
    pub fn address(&self) -> Option<String> {
        Some(SocketAddr::new(own_address()?, self.port()).to_string())
    }

    /// The remotes that someone with the code sent.
    pub async fn receive(&self) -> Result<Remotes, HandoverError> {
        let mut wrong = 0;
        // Others may knock here by accident, or never finish what they say. Nobody waits for them.
        let mut guests = JoinSet::new();
        let mut oldest = VecDeque::new();
        loop {
            tokio::select! {
                guest = self.listener.accept() => {
                    let (stream, _) = guest?;
                    oldest.retain(|g: &AbortHandle| !g.is_finished());
                    if oldest.len() >= GUESTS && let Some(silent) = oldest.pop_front() {
                        silent.abort();
                    }
                    oldest.push_back(guests.spawn(timeout(PATIENCE, listen(stream))));
                }
                // One after the other: each try costs memory, and every one has to count.
                Some(end) = guests.join_next() => {
                    let Ok(Ok(Ok(said))) = end else { continue };
                    match timeout(PATIENCE, open(&self.code, said)).await {
                        Ok(Ok(remotes)) => return Ok(remotes),
                        Ok(Err(HandoverError::WrongCode)) => wrong += 1,
                        _ => {}
                    }
                }
            }
            if wrong == TRIES {
                return Err(HandoverError::TooManyTries);
            }
        }
    }
}

/// What a guest said, still sealed.
struct Said {
    stream: TcpStream,
    salt: [u8; 16],
    sealed: Vec<u8>,
}

async fn listen(mut stream: TcpStream) -> Result<Said, HandoverError> {
    let mut head = [0u8; 8 + 16 + 4];
    stream.read_exact(&mut head).await?;
    let length = u32::from_be_bytes([head[24], head[25], head[26], head[27]]);
    if head[..8] != *MAGIC || length > LONGEST {
        return Err(HandoverError::Unknown);
    }
    let mut sealed = vec![0; length as usize];
    stream.read_exact(&mut sealed).await?;
    let mut salt = [0; 16];
    salt.copy_from_slice(&head[8..24]);
    Ok(Said {
        stream,
        salt,
        sealed,
    })
}

async fn open(code: &str, said: Said) -> Result<Remotes, HandoverError> {
    let Said {
        mut stream,
        salt,
        sealed,
    } = said;
    let cipher = cipher(code, &salt).await?;
    let Ok(open) = cipher.decrypt(&TO.into(), sealed.as_slice()) else {
        // Counts as a try even if the sender is gone already.
        let _ = stream.write_all(&[0; 17]).await;
        heard(&mut stream).await;
        return Err(HandoverError::WrongCode);
    };
    let parcel: Parcel = serde_json::from_slice(&open).map_err(|_| HandoverError::Unknown)?;
    // Sealed too, so nobody else can say that it arrived.
    let done = cipher
        .encrypt(&BACK.into(), &b"1"[..])
        .map_err(|_| HandoverError::Unknown)?;
    stream.write_all(&done).await?;
    // The sender may know already that it arrived.
    heard(&mut stream).await;
    Ok(parcel.remotes)
}

/// Waits a moment for the other side to hang up. Windows sometimes drops the answer if we do so
/// first.
async fn heard(stream: &mut TcpStream) {
    let _ = stream.shutdown().await;
    let _ = timeout(Duration::from_secs(1), stream.read(&mut [0])).await;
}

/// Each key is used for one message in each direction, because the salt is always new.
const TO: [u8; 12] = [0; 12];
const BACK: [u8; 12] = [1; 12];

async fn cipher(code: &str, salt: &[u8]) -> Result<ChaCha20Poly1305, HandoverError> {
    let (code, salt) = (code.to_owned(), salt.to_owned());
    // Takes a moment on purpose, so that nobody can try all codes.
    let key = tokio::task::spawn_blocking(move || {
        let mut key = [0u8; 32];
        let done = Argon2::default().hash_password_into(code.as_bytes(), &salt, &mut key);
        done.ok().map(|()| key)
    });
    let key = key.await.ok().flatten().ok_or(HandoverError::Unknown)?;
    Ok(ChaCha20Poly1305::new(&key.into()))
}

/// Sends remotes to a [`Receiver`]. `code` as it is typed.
pub async fn send(address: &str, code: &str, remotes: Remotes) -> Result<(), HandoverError> {
    let address: SocketAddr = address.trim().parse().map_err(|_| HandoverError::Address)?;
    let code = typed(code);
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|_| HandoverError::Random)?;
    let cipher = cipher(&code, &salt).await?;
    let open = serde_json::to_vec(&Parcel { remotes }).map_err(|_| HandoverError::Unknown)?;
    let sealed = cipher
        .encrypt(&TO.into(), open.as_slice())
        .map_err(|_| HandoverError::Unknown)?;
    let stream = timeout(Duration::from_secs(8), TcpStream::connect(address)).await;
    let mut stream = match stream {
        Ok(Ok(s)) => s,
        _ => return Err(HandoverError::Unreachable),
    };
    let talk = async {
        stream.write_all(MAGIC).await?;
        stream.write_all(&salt).await?;
        stream
            .write_all(&(sealed.len() as u32).to_be_bytes())
            .await?;
        stream.write_all(&sealed).await?;
        let mut reply = [0u8; 17];
        stream.read_exact(&mut reply).await?;
        Ok::<_, std::io::Error>(reply)
    };
    let reply = match timeout(PATIENCE, talk).await {
        Ok(r) => r?,
        Err(_) => return Err(HandoverError::Unreachable),
    };
    match cipher.decrypt(&BACK.into(), &reply[..]) {
        Ok(_) => Ok(()),
        Err(_) => Err(HandoverError::WrongCode),
    }
}

/// `rclone.conf` with these remotes in it, in place of those with the same name.
pub fn merge(old: Remotes, new: Remotes) -> String {
    let mut all = old;
    all.extend(new);
    let mut text = String::new();
    for (name, settings) in all {
        // A line break would start another setting, or another remote.
        let plain = |t: &str| !t.contains(['\n', '\r']);
        if !plain(&name) || name.contains([']', '[']) {
            continue;
        }
        text.push_str(&format!("[{name}]\n"));
        for (key, value) in settings {
            if plain(&key) && plain(&value) && !key.contains('=') {
                text.push_str(&format!("{key} = {value}\n"));
            }
        }
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(all: &[(&str, &str)]) -> BTreeMap<String, String> {
        let one = |(k, v): &(&str, &str)| (k.to_string(), v.to_string());
        all.iter().map(one).collect()
    }
    fn config() -> Remotes {
        Remotes::from([
            (
                "films".into(),
                of(&[("type", "crypt"), ("remote", "cloud:enc")]),
            ),
            (
                "cloud".into(),
                of(&[("type", "drive"), ("token", "{\"a\":1}")]),
            ),
            (
                "here".into(),
                of(&[("type", "alias"), ("remote", "D:/Films")]),
            ),
            (
                "safe".into(),
                of(&[("type", "crypt"), ("remote", "/srv/x")]),
            ),
            ("other".into(), of(&[("type", "s3")])),
        ])
    }
    async fn pair() -> (Receiver, String) {
        let r = Receiver::bind(0).await.unwrap();
        let at = format!("127.0.0.1:{}", r.port());
        (r, at)
    }

    #[test]
    fn what_a_remote_is_built_on_goes_along() {
        let packed = pack(&config(), &["films".into()]).unwrap();
        assert_eq!(packed.keys().collect::<Vec<_>>(), ["cloud", "films"]);
        for local in ["here", "safe"] {
            let r = pack(&config(), &[local.into()]);
            assert!(matches!(r, Err(HandoverError::Local(n)) if n == local));
        }
        assert!(matches!(pack(&config(), &[]), Err(HandoverError::Nothing)));
    }

    #[tokio::test]
    async fn the_right_code_delivers() {
        let (r, at) = pair().await;
        let typed = r.code().to_lowercase().replace('-', " ");
        let sent = pack(&config(), &["films".into()]).unwrap();
        let (got, done) = tokio::join!(r.receive(), send(&at, &typed, sent.clone()));
        done.unwrap();
        assert_eq!(got.unwrap(), sent);
    }

    #[tokio::test]
    async fn wrong_codes_open_nothing_and_end_it() {
        let (r, at) = pair().await;
        let receiving = tokio::spawn(async move { r.receive().await });
        // Noise is not a try.
        for noise in [&b"GET / HTTP/1.1\r\n\r\n              "[..], b"RTARIUM1"] {
            let mut s = TcpStream::connect(&at).await.unwrap();
            s.write_all(noise).await.unwrap();
        }
        for _ in 0..TRIES {
            let r = send(&at, "AAAA-AAAA-AAAA", config()).await;
            assert!(matches!(r, Err(HandoverError::WrongCode)), "{r:?}");
        }
        let end = receiving.await.unwrap();
        assert!(matches!(end, Err(HandoverError::TooManyTries)));
        let r = send(&at, "AAAA-AAAA-AAAA", config()).await;
        assert!(matches!(r, Err(HandoverError::Unreachable)), "{r:?}");
    }

    #[tokio::test]
    async fn a_silent_guest_does_not_block_the_owner() {
        let (r, at) = pair().await;
        let _guest = TcpStream::connect(&at).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let code = r.code();
        let both = async { tokio::join!(r.receive(), send(&at, &code, config())) };
        let (got, done) = timeout(Duration::from_secs(8), both).await.unwrap();
        done.unwrap();
        assert_eq!(got.unwrap(), config());
    }

    #[tokio::test]
    async fn many_silent_guests_do_not_block_the_owner() {
        let (r, at) = pair().await;
        let code = r.code();
        let receiving = tokio::spawn(async move { r.receive().await });
        let mut guests = vec![];
        for _ in 0..GUESTS + 5 {
            guests.push(TcpStream::connect(&at).await.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let done = timeout(Duration::from_secs(8), send(&at, &code, config())).await;
        done.expect("the owner waits in vain").unwrap();
        assert_eq!(receiving.await.unwrap().unwrap(), config());
    }

    #[tokio::test]
    async fn nothing_readable_travels() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap().to_string();
        let spy = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut seen = vec![0; 28];
            s.read_exact(&mut seen).await.unwrap();
            let mut rest = vec![0; u32::from_be_bytes(seen[24..].try_into().unwrap()) as usize];
            s.read_exact(&mut rest).await.unwrap();
            seen.append(&mut rest);
            // Says "arrived" without knowing the code.
            s.write_all(&[0; 17]).await.unwrap();
            heard(&mut s).await;
            seen
        });
        let r = send(&at, "ABCDEFGHJKLM", config()).await;
        assert!(matches!(r, Err(HandoverError::WrongCode)));
        let seen = String::from_utf8_lossy(&spy.await.unwrap()).into_owned();
        assert!(!seen.contains("drive") && !seen.contains("ABCD"));
        let bad = send("tv", "x", config()).await;
        assert!(matches!(bad, Err(HandoverError::Address)));
    }

    #[test]
    fn a_config_can_not_be_smuggled_in() {
        let bad = Remotes::from([
            ("a\n[b".into(), of(&[("type", "s3")])),
            (
                "ok".into(),
                of(&[("type", "s3"), ("x", "1\n[evil]\ntype = local")]),
            ),
        ]);
        let old = Remotes::from([("old".into(), of(&[("type", "drive")]))]);
        assert_eq!(
            merge(old, bad),
            "[ok]\ntype = s3\n\n[old]\ntype = drive\n\n"
        );
    }
}
