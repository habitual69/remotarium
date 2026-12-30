//! Connects Remotarium on this computer with one on another, encrypted.
//!
//! Each side has a key of its own. The first time, both prove that they know the same code, and
//! from then on each accepts the other by its key. The proof counts for one connection only, so
//! somebody in between can't pass it on.
use crate::{handover::typed, secrets::write_private};
use argon2::Argon2;
use quinn::{
    ClientConfig, Connection, Endpoint, IdleTimeout, RecvStream, SendStream, ServerConfig,
    TransportConfig, VarInt,
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
};
use rustls::{
    DigitallySignedStruct, DistinguishedName, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, WebPkiSupportedAlgorithms, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
    server::danger::{ClientCertVerified, ClientCertVerifier},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{task::JoinSet, time::timeout};

mod book;
mod host;
mod nearby;
pub use book::{Book, Peer};
pub use host::{Guest, Host, How};
pub use nearby::{Announcement, Found, Nearby};

/// UDP. One above the port for handing over remotes.
pub const PORT: u16 = 47_621;
const PATIENCE: Duration = Duration::from_secs(8);
/// Working out a proof takes a slow computer some seconds.
const PROOF_PATIENCE: Duration = Duration::from_secs(30);
/// Of everything that is said before both know each other.
const SHORT: usize = 4096;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LinkError {
    #[error("this is not an address such as 192.168.1.20")]
    Address,
    #[error(
        "the other computer does not answer. Check that Remotarium runs there, and that no \
         firewall blocks UDP port {PORT}"
    )]
    Unreachable,
    #[error("the code is wrong")]
    WrongCode,
    #[error("the code is no longer valid. Get a new one there with: remotarium-cli --pair")]
    Closed,
    #[error(
        "this computer is not paired with it any more. Get a code there with: remotarium-cli --pair"
    )]
    Unpaired,
    #[error("another computer answers at this address, so nothing was sent to it")]
    Impostor,
    #[error("the Remotarium on {0} is older than this one. Update it there")]
    TheyAreOlder(String),
    #[error("the Remotarium on {0} is newer than this one. Update this one")]
    TheyAreNewer(String),
    #[error("UDP port {0} can't be used: {1}")]
    Port(u16, String),
    #[error("the connection broke off: {0}")]
    Broken(String),
    /// What the other side could not do, in its own words.
    #[error("{0}")]
    There(String),
}

fn broken(e: impl std::fmt::Display) -> LinkError {
    LinkError::Broken(e.to_string())
}

/// Shown to the other side as the name of this computer.
pub fn own_name() -> String {
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    let name = name.trim_end_matches(".local").trim().to_owned();
    match name.is_empty() {
        true => "Computer".into(),
        false => tame(&name),
    }
}

/// A name that somebody else chose, made fit to be shown.
fn tame(name: &str) -> String {
    let fine = name.chars().filter(|c| !c.is_control());
    fine.take(60).collect()
}

/// The key of this computer.
pub struct Identity {
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
}

impl Identity {
    /// Reads it, or makes a new one the first time.
    pub fn open(data: &Path) -> io::Result<Self> {
        let path = data.join("identity.pem");
        let pem = match std::fs::read(&path) {
            Ok(pem) => pem,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let new = rcgen::generate_simple_self_signed(vec!["remotarium".to_owned()]);
                let new = new.map_err(io::Error::other)?;
                let pem = new.cert.pem() + &new.signing_key.serialize_pem();
                write_private(&path, pem.as_bytes())?;
                pem.into_bytes()
            }
            Err(e) => return Err(e),
        };
        let bad = |e| io::Error::other(format!("{}: {e}", path.display()));
        Ok(Self {
            cert: CertificateDer::from_pem_slice(&pem).map_err(bad)?,
            key: PrivateKeyDer::from_pem_slice(&pem).map_err(bad)?,
        })
    }

    /// What others know this computer by.
    pub fn name(&self) -> String {
        key_of(&self.cert)
    }
}

fn key_of(cert: &CertificateDer) -> String {
    let hash = Sha256::digest(cert.as_ref());
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

fn key_at(connection: &Connection) -> Result<String, LinkError> {
    let who = connection.peer_identity();
    let certs = who.and_then(|w| w.downcast::<Vec<CertificateDer<'static>>>().ok());
    let first = certs.as_ref().and_then(|c| c.first());
    first.map(key_of).ok_or_else(|| broken("no key"))
}

/// Checks that the other side has the key that it shows. Whose key it is, is looked at right
/// after, before anything is said.
#[derive(Debug)]
struct Shown(WebPkiSupportedAlgorithms);

impl Shown {
    fn check(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0)
    }
}

/// QUIC never uses anything older than TLS 1.3.
fn too_old() -> rustls::Error {
    rustls::Error::General("TLS 1.2 is not used here".into())
}

impl ServerCertVerifier for Shown {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(too_old())
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.check(message, cert, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

impl ClientCertVerifier for Shown {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(too_old())
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.check(message, cert, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

const ALPN: &[u8] = b"remotarium";

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

fn transport() -> TransportConfig {
    let mut t = TransportConfig::default();
    let idle = IdleTimeout::try_from(Duration::from_secs(12)).expect("a short time");
    t.keep_alive_interval(Some(Duration::from_secs(3)));
    t.max_idle_timeout(Some(idle));
    // Everything here is a conversation in both directions.
    t.max_concurrent_uni_streams(0_u8.into());
    t.datagram_receive_buffer_size(None);
    t
}

/// Strangers get one conversation with little in it, so that they can't fill the memory.
fn for_strangers() -> TransportConfig {
    let mut t = transport();
    t.max_concurrent_bidi_streams(1_u8.into());
    t.receive_window(VarInt::from_u32(32 << 10));
    t
}
/// The usual amount, for somebody who is known.
fn trust(connection: &Connection) {
    connection.set_max_concurrent_bi_streams(100_u8.into());
    connection.set_receive_window(VarInt::MAX);
}

fn server_config(me: &Identity) -> Result<ServerConfig, LinkError> {
    let provider = provider();
    let shown = Shown(provider.signature_verification_algorithms);
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(broken)?
        .with_client_cert_verifier(Arc::new(shown))
        .with_single_cert(vec![me.cert.clone()], me.key.clone_key())
        .map_err(broken)?;
    tls.alpn_protocols = vec![ALPN.into()];
    let tls = QuicServerConfig::try_from(tls).map_err(broken)?;
    let mut config = ServerConfig::with_crypto(Arc::new(tls));
    config.transport_config(Arc::new(for_strangers()));
    Ok(config)
}

fn client_config(me: &Identity) -> Result<ClientConfig, LinkError> {
    let provider = provider();
    let shown = Shown(provider.signature_verification_algorithms);
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(broken)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(shown))
        .with_client_auth_cert(vec![me.cert.clone()], me.key.clone_key())
        .map_err(broken)?;
    tls.alpn_protocols = vec![ALPN.into()];
    let tls = QuicClientConfig::try_from(tls).map_err(broken)?;
    let mut config = ClientConfig::new(Arc::new(tls));
    config.transport_config(Arc::new(transport()));
    Ok(config)
}

/// Whether an address is in a network of our own: at home, or a VPN such as Tailscale.
pub fn is_near(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            let shared = a == 100 && (64..128).contains(&b);
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || shared
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

// What is said first

#[derive(Serialize, Deserialize)]
struct Hello {
    version: u32,
    name: String,
    /// Only to be paired.
    proof: Option<[u8; 32]>,
}

#[derive(Serialize, Deserialize)]
enum Answer {
    Welcome {
        name: String,
        proof: Option<[u8; 32]>,
    },
    OtherVersion {
        version: u32,
        name: String,
    },
    WrongCode,
    Closed,
    Unpaired,
}

/// What each side shows to prove that it knows the code: first the one that calls.
type Proofs = [[u8; 32]; 2];

/// Slow on purpose, so that nobody can try all codes.
async fn proofs(connection: &Connection, code: &str) -> Result<Proofs, LinkError> {
    // Both ends of one connection get the same, and nobody else does.
    let mut salt = [0; 32];
    let export = connection.export_keying_material(&mut salt, b"remotarium pairing", b"");
    export.map_err(|_| broken("no key for the code"))?;
    let code = code.to_owned();
    let work = tokio::task::spawn_blocking(move || {
        let mut out = [0; 64];
        let done = Argon2::default().hash_password_into(code.as_bytes(), &salt, &mut out);
        done.map(|()| out).map_err(broken)
    });
    let out = work.await.map_err(broken)??;
    let half = |i: usize| <[u8; 32]>::try_from(&out[i * 32..][..32]).expect("half of 64");
    Ok([half(0), half(1)])
}

/// Takes the same time wherever the difference is.
fn same(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

/// A connection to somebody who is known.
#[derive(Clone)]
pub struct Link {
    pub connection: Connection,
    pub peer: Peer,
}

impl Link {
    /// Starts a conversation. `purpose` tells the other side what it is about.
    pub async fn open(
        &self,
        purpose: &impl Serialize,
        priority: i32,
    ) -> Result<(SendStream, RecvStream), LinkError> {
        let (mut send, recv) = self.connection.open_bi().await.map_err(broken)?;
        let _ = send.set_priority(priority);
        say_as(&mut send, purpose).await?;
        Ok((send, recv))
    }

    /// The next conversation that the other side starts.
    pub async fn accept<T: DeserializeOwned>(
        &self,
    ) -> Result<(T, SendStream, RecvStream), LinkError> {
        let (send, mut recv) = self.connection.accept_bi().await.map_err(broken)?;
        Ok((hear_as(&mut recv).await?, send, recv))
    }

    pub fn close(&self) {
        self.connection.close(0_u32.into(), b"");
    }
}

/// Sends one message of any length.
pub async fn say(to: &mut SendStream, message: &[u8]) -> Result<(), LinkError> {
    let length = u32::try_from(message.len()).map_err(broken)?;
    to.write_all(&length.to_le_bytes()).await.map_err(broken)?;
    to.write_all(message).await.map_err(broken)
}

pub async fn say_as(to: &mut SendStream, message: &impl Serialize) -> Result<(), LinkError> {
    say(to, &serde_json::to_vec(message).map_err(broken)?).await
}

/// The next message, if it is not longer than `most`.
pub async fn hear(from: &mut RecvStream, most: usize) -> Result<Vec<u8>, LinkError> {
    let mut length = [0; 4];
    from.read_exact(&mut length).await.map_err(broken)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > most {
        return Err(broken("a message is too long"));
    }
    let mut message = vec![0; length];
    from.read_exact(&mut message).await.map_err(broken)?;
    Ok(message)
}

/// The next message, for short ones.
pub async fn hear_as<T: DeserializeOwned>(from: &mut RecvStream) -> Result<T, LinkError> {
    let message = hear(from, 1 << 20).await?;
    serde_json::from_slice(&message).map_err(broken)
}

/// The side that connects.
pub struct Caller {
    endpoint: Endpoint,
    /// Both sides must speak the same.
    version: u32,
}

impl Caller {
    /// Needs tokio around it.
    pub fn new(data: &Path, version: u32) -> Result<Self, LinkError> {
        let me = Identity::open(data).map_err(broken)?;
        let mut endpoint = Endpoint::client((Ipv4Addr::UNSPECIFIED, 0).into()).map_err(broken)?;
        endpoint.set_default_client_config(client_config(&me)?);
        Ok(Self { endpoint, version })
    }

    /// Introduces this computer to one that shows `code`. The [`Peer`] in the link is worth
    /// keeping.
    pub async fn pair(&self, at: &[SocketAddr], code: &str) -> Result<Link, LinkError> {
        let connection = self.connect(at, None).await?;
        let [mine, theirs] = proofs(&connection, &typed(code)).await?;
        self.greet(connection, Some((mine, theirs))).await
    }

    /// Connects to one that knows this computer already.
    pub async fn call(&self, at: &[SocketAddr], key: &str) -> Result<Link, LinkError> {
        let connection = self.connect(at, Some(key)).await?;
        self.greet(connection, None).await
    }

    /// Tries all addresses at once, and takes the first that is right.
    async fn connect(&self, at: &[SocketAddr], key: Option<&str>) -> Result<Connection, LinkError> {
        let mut all = JoinSet::new();
        for at in at {
            let Ok(connecting) = self.endpoint.connect(*at, "remotarium") else {
                continue;
            };
            all.spawn(timeout(PATIENCE, connecting));
        }
        let mut problem = LinkError::Unreachable;
        while let Some(end) = all.join_next().await {
            let Ok(Ok(Ok(connection))) = end else {
                continue;
            };
            match key {
                Some(key) if key_at(&connection)? != key => {
                    connection.close(0_u32.into(), b"");
                    problem = LinkError::Impostor;
                }
                _ => return Ok(connection),
            }
        }
        Err(problem)
    }

    async fn greet(
        &self,
        connection: Connection,
        proofs: Option<([u8; 32], [u8; 32])>,
    ) -> Result<Link, LinkError> {
        let (mut send, mut recv) = connection.open_bi().await.map_err(broken)?;
        let hello = Hello {
            version: self.version,
            name: own_name(),
            proof: proofs.map(|p| p.0),
        };
        say_as(&mut send, &hello).await?;
        let answer = timeout(PROOF_PATIENCE, hear(&mut recv, SHORT)).await;
        let answer = answer.map_err(|_| LinkError::Unreachable)??;
        let end = |e| {
            connection.close(0_u32.into(), b"");
            Err(e)
        };
        let name = match serde_json::from_slice(&answer).map_err(broken)? {
            Answer::Welcome { name, proof } => {
                let right = match (proofs, proof) {
                    (Some((_, theirs)), Some(proof)) => same(&theirs, &proof),
                    (Some(_), None) => false,
                    (None, _) => true,
                };
                if !right {
                    return end(LinkError::Impostor);
                }
                tame(&name)
            }
            Answer::OtherVersion { version, name } => {
                let name = tame(&name);
                return end(match version < self.version {
                    true => LinkError::TheyAreOlder(name),
                    false => LinkError::TheyAreNewer(name),
                });
            }
            Answer::WrongCode => return end(LinkError::WrongCode),
            Answer::Closed => return end(LinkError::Closed),
            Answer::Unpaired => return end(LinkError::Unpaired),
        };
        let peer = Peer {
            name,
            key: key_at(&connection)?,
            address: Some(connection.remote_address().to_string()),
            since: jiff::Timestamp::now(),
        };
        Ok(Link { connection, peer })
    }
}

/// Reads an address as people type it, with or without a port. May ask the name service.
pub async fn addresses(text: &str) -> Result<Vec<SocketAddr>, LinkError> {
    let text = text.trim();
    if text.is_empty() || text.starts_with(':') {
        return Err(LinkError::Address);
    }
    let full = match text.rsplit_once(':') {
        Some((_, port)) if port.parse::<u16>().is_ok() => text.to_owned(),
        _ => format!("{text}:{PORT}"),
    };
    let found = timeout(PATIENCE, tokio::net::lookup_host(full)).await;
    let found = found.map_err(|_| LinkError::Address)?;
    let all: Vec<_> = found.map_err(|_| LinkError::Address)?.collect();
    let all: Vec<_> = all.into_iter().filter(SocketAddr::is_ipv4).collect();
    if all.is_empty() {
        return Err(LinkError::Address);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_own_networks_are_near() {
        let near = "127.0.0.1 10.0.0.4 172.16.3.1 192.168.1.20 169.254.7.7 100.101.102.103 ::1 fd00::1 fe80::1 ::ffff:192.168.1.2";
        let far = "8.8.8.8 172.32.0.1 100.128.0.1 100.63.0.1 2001:db8::1 192.169.0.1 ::ffff:8.8.8.8 0.0.0.0";
        for ip in near.split(' ') {
            assert!(is_near(ip.parse().unwrap()), "{ip}");
        }
        for ip in far.split(' ') {
            assert!(!is_near(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_name_from_elsewhere_can_be_shown() {
        assert_eq!(tame("a\u{1b}[31mb\n"), "a[31mb");
        assert_eq!(tame(&"x".repeat(500)).len(), 60);
    }

    #[test]
    fn the_key_stays_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let one = Identity::open(dir.path()).unwrap().name();
        assert_eq!(Identity::open(dir.path()).unwrap().name(), one);
        assert_eq!(one.len(), 64);
        let other = tempfile::tempdir().unwrap();
        assert_ne!(Identity::open(other.path()).unwrap().name(), one);
    }

    #[tokio::test]
    async fn addresses_are_read_as_they_are_typed() {
        for (text, is) in [
            (" 192.168.1.20 ", "192.168.1.20:47621"),
            ("192.168.1.20:5000", "192.168.1.20:5000"),
        ] {
            let is: SocketAddr = is.parse().unwrap();
            assert_eq!(addresses(text).await.unwrap(), [is]);
        }
        assert_eq!(addresses("").await, Err(LinkError::Address));
    }
}
