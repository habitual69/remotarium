//! Leads a port of this computer to one of the other: for signing in, and for films.
use super::talk::{There, own_port};
use quinn::{RecvStream, SendStream};
use rt_core::link::{Link, LinkError};
use std::{
    collections::HashSet,
    io,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
    task::{AbortHandle, JoinSet},
};

/// Ends when dropped.
pub struct Way(AbortHandle);

impl Way {
    pub(super) fn new(task: AbortHandle) -> Self {
        Self(task)
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Where rclone waits for a sign-in. The browser has to come back to exactly this port.
pub const SIGN_IN_PORT: u16 = 53682;
/// How long a sign-in may take.
const SIGN_IN: Duration = Duration::from_secs(15 * 60);

/// Makes an address of the other computer work on this one. Fails for any other address, because
/// the other computer must not choose what is opened here.
pub async fn lead(link: &Link, address: &str) -> io::Result<(String, Way)> {
    let (port, at) = own_port(address).ok_or(io::ErrorKind::InvalidInput)?;
    let signs_in = port == SIGN_IN_PORT;
    let wish = if signs_in { port } else { 0 };
    let mut tries = 10;
    let listener = loop {
        tries -= 1;
        match TcpListener::bind((Ipv4Addr::LOCALHOST, wish)).await {
            Ok(l) => break l,
            Err(e) if tries == 0 || !signs_in => return Err(e),
            // The one before needs a moment to let go of it.
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };
    let here = listener.local_addr()?.port();
    let mut new = address.to_owned();
    new.replace_range(at, &here.to_string());
    let link = link.clone();
    let task = tokio::spawn(async move {
        // They end with this.
        let mut all = JoinSet::new();
        let ends = async {
            match signs_in {
                true => tokio::time::sleep(SIGN_IN).await,
                false => std::future::pending().await,
            }
        };
        tokio::pin!(ends);
        loop {
            let stream = tokio::select! {
                got = listener.accept() => match got {
                    Ok((stream, _)) => stream,
                    Err(_) => break,
                },
                _ = link.connection.closed() => break,
                () = &mut ends => break,
            };
            while all.try_join_next().is_some() {}
            let link = link.clone();
            all.spawn(async move {
                if let Ok((send, recv)) = link.open(&There::Port(port), 0).await {
                    join(stream, send, recv).await;
                }
            });
        }
    });
    Ok((new, Way(task.abort_handle())))
}

/// Which ports of this computer the other one was told about. Nothing else is open to it.
#[derive(Clone, Default)]
pub struct Told(Arc<Mutex<HashSet<u16>>>);

impl Told {
    pub fn note(&self, address: &str) {
        if let Some((port, _)) = own_port(address) {
            let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
            all.insert(port);
        }
    }

    /// Answers a [`There::Port`].
    pub async fn serve(
        &self,
        port: u16,
        send: SendStream,
        recv: RecvStream,
    ) -> Result<(), LinkError> {
        let known = |all: &HashSet<u16>| all.contains(&port);
        if !known(&self.0.lock().unwrap_or_else(|e| e.into_inner())) {
            return Err(LinkError::Broken("this port is closed".into()));
        }
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await;
        let stream = stream.map_err(|e| LinkError::Broken(e.to_string()))?;
        join(stream, send, recv).await;
        Ok(())
    }
}

pub(super) async fn join(mut stream: TcpStream, mut send: SendStream, mut recv: RecvStream) {
    let (mut from, mut to) = stream.split();
    let there = async {
        let _ = tokio::io::copy(&mut from, &mut send).await;
        let _ = send.finish();
    };
    let back = async {
        let _ = tokio::io::copy(&mut recv, &mut to).await;
        let _ = to.shutdown().await;
    };
    tokio::join!(there, back);
}
