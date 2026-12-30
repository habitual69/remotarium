//! Commands from a terminal on the same computer, for the program without a window. Only who can
//! read its private file reaches it.
use super::{
    commands::{Reply, Request, Talk},
    server::Handle,
};
use crate::desktop::instance::contact;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
    net::TcpStream,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

const LONGEST: u32 = 64 << 20;

/// A number that is never used twice while the program runs.
pub fn next() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed)
}

fn send(mut to: &TcpStream, what: &impl Serialize) -> io::Result<()> {
    let text = serde_json::to_vec(what)?;
    to.write_all(&(text.len() as u32).to_le_bytes())?;
    to.write_all(&text)
}

fn receive<T: DeserializeOwned>(mut from: &TcpStream) -> io::Result<T> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length > LONGEST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = vec![0; length as usize];
    from.read_exact(&mut text)?;
    Ok(serde_json::from_slice(&text)?)
}

/// Answers one terminal until it hangs up.
pub fn serve(stream: TcpStream, handle: &Handle) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(600)));
    let mut talk = Talk::default();
    while let Ok(request) = receive::<Request>(&stream) {
        if send(&stream, &talk.answer(request, handle)).is_err() {
            break;
        }
    }
}

/// A terminal's way to the running program.
pub struct Line(TcpStream);

impl Line {
    pub fn open(data: &Path) -> io::Result<Self> {
        contact(data).map(Self)
    }
    pub fn ask(&self, request: &Request) -> io::Result<Reply> {
        send(&self.0, request)?;
        receive(&self.0)
    }
}
