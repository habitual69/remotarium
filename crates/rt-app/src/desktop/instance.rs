//! One Remotarium per person. A second start shows the window of the first.
use rt_core::daemon::secret;
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    time::Duration,
};

const ANSWER: &[u8] = b"shown";
const PATIENCE: Duration = Duration::from_secs(3);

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
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join("lock"))?;
    let contact = data.join("instance");
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Ok(Claim::Second {
                shown: call(&contact).unwrap_or(false),
            });
        }
        Err(TryLockError::Error(e)) => return Err(e),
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
    /// Calls `show` whenever another start asks for the window.
    pub fn serve(self, show: impl Fn() + Send + 'static) {
        std::thread::spawn(move || {
            for stream in self.listener.incoming().flatten() {
                // Only programs that can read our private file know the token.
                if self.is_ours(&stream).unwrap_or(false) {
                    show();
                    let _ = (&stream).write_all(ANSWER);
                    // Windows sometimes drops the answer if we hang up first.
                    let _ = (&stream).read(&mut [0]);
                }
            }
        });
    }

    fn is_ours(&self, mut stream: &TcpStream) -> io::Result<bool> {
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        let mut said = vec![0; self.token.len()];
        stream.read_exact(&mut said)?;
        Ok(said == self.token.as_bytes())
    }
}

fn call(contact: &Path) -> io::Result<bool> {
    let text = std::fs::read_to_string(contact)?;
    let (port, token) = text.split_once(' ').unwrap_or_default();
    let port: u16 = port.parse().map_err(io::Error::other)?;
    let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), PATIENCE)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.write_all(token.as_bytes())?;
    let mut answer = [0; ANSWER.len()];
    stream.read_exact(&mut answer)?;
    Ok(answer == *ANSWER)
}
