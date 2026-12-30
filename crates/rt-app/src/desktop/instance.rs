//! One Remotarium per person. A second start shows the window of the first.
use rt_core::daemon::secret;
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

const ANSWER: &[u8] = b"shown";
const PATIENCE: Duration = Duration::from_secs(3);
/// For one that is quitting. It may still have to let go of drives.
const QUITTING: Duration = Duration::from_secs(15);

pub enum Claim {
    First(Instance),
    /// Another one runs. `shown` tells whether it answered.
    Second {
        shown: bool,
    },
}

pub struct Instance {
    listener: TcpListener,
    token: String,
    /// The system lets go of it when we end, however that happens.
    _lock: File,
}

pub fn claim(data: &Path) -> io::Result<Claim> {
    claim_within(data, QUITTING)
}

/// Waits this long for another one that neither answers nor ends.
pub fn claim_within(data: &Path, patience: Duration) -> io::Result<Claim> {
    let end = Instant::now() + patience;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join("lock"))?;
    let contact = data.join("instance");
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e),
        }
        let shown = call(&contact).unwrap_or(false);
        if shown || Instant::now() >= end {
            return Ok(Claim::Second { shown });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let token = secret().map_err(io::Error::other)?;
    let _ = std::fs::remove_file(&contact);
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let port = listener.local_addr()?.port();
    write!(options.open(&contact)?, "{port} {token}")?;
    Ok(Claim::First(Instance {
        listener,
        token,
        _lock: lock,
    }))
}

impl Instance {
    /// Calls `show` whenever another start asks for the window. It tells whether it can: one that
    /// is quitting can't, and the other start waits for its end.
    pub fn serve(self, show: impl Fn() -> bool + Send + 'static) {
        std::thread::spawn(move || {
            for stream in self.listener.incoming().flatten() {
                // Only programs that can read our private file know the token.
                if self.is_ours(&stream).unwrap_or(false) && show() {
                    let _ = (&stream).write_all(ANSWER);
                    // Windows sometimes drops the answer if we hang up first.
                    let _ = (&stream).read(&mut [0]);
                }
            }
        });
    }

    /// For a program without a window: `reply` talks with each program that may talk to us.
    pub fn answer(self, reply: impl Fn(TcpStream) + Send + Sync + 'static) {
        std::thread::spawn(move || {
            std::thread::scope(|all| {
                for stream in self.listener.incoming().flatten() {
                    let (me, reply) = (&self, &reply);
                    all.spawn(move || {
                        if me.is_ours(&stream).unwrap_or(false) {
                            reply(stream);
                        }
                    });
                }
            });
        });
    }

    fn is_ours(&self, mut stream: &TcpStream) -> io::Result<bool> {
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        let mut said = vec![0; self.token.len()];
        stream.read_exact(&mut said)?;
        Ok(said == self.token.as_bytes())
    }
}

/// Reaches the program that runs with this data folder.
pub fn contact(data: &Path) -> io::Result<TcpStream> {
    reach(&data.join("instance"))
}

fn reach(contact: &Path) -> io::Result<TcpStream> {
    let text = std::fs::read_to_string(contact)?;
    let (port, token) = text.split_once(' ').unwrap_or_default();
    let port: u16 = port.parse().map_err(io::Error::other)?;
    let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), PATIENCE)?;
    stream.write_all(token.as_bytes())?;
    Ok(stream)
}

fn call(contact: &Path) -> io::Result<bool> {
    let mut stream = reach(contact)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    let mut answer = [0; ANSWER.len()];
    stream.read_exact(&mut answer)?;
    Ok(answer == *ANSWER)
}
