//! mpv in a process of its own: this program again, with an argument.
//!
//! mpv ends the whole program when it finds a mistake in itself, and some films make it do that.
//! Here that ends only the helper, and transfers go on. The helper gets what to do through its
//! input, tells how it goes through its output, and ends with the app.
use super::worker::hidden;
use rt_core::mpv::{self, Frame, Mpv, Open, Playing};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{Sender, channel, sync_channel},
    },
    thread::JoinHandle,
};

pub const ARGUMENT: &str = "--play-for-preview";
/// Of one message. More would be none of ours.
const LONGEST: u32 = 1 << 20;
/// Of a side of a picture.
const WIDEST: u32 = 16_384;

#[derive(Serialize, Deserialize)]
struct Start {
    library: PathBuf,
    open: Open,
}

#[derive(Serialize, Deserialize)]
pub enum Ask {
    Room([usize; 2]),
    Pause(bool),
    Seek(f64),
    Skip(f64),
    Volume(f64),
}

fn number(from: &mut impl Read) -> io::Result<u32> {
    let mut b = [0; 4];
    from.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}
fn send(to: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let text = serde_json::to_vec(message)?;
    to.write_all(&(text.len() as u32).to_le_bytes())?;
    to.write_all(&text)?;
    to.flush()
}
fn receive<T: DeserializeOwned>(from: &mut impl Read) -> io::Result<T> {
    let long = number(from)?;
    if long > LONGEST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = vec![0; long as usize];
    from.read_exact(&mut text)?;
    Ok(serde_json::from_slice(&text)?)
}

// The helper

/// Plays until the app is gone, or lets go of it.
pub fn serve() -> io::Result<()> {
    let Start { library, open } = receive(&mut io::stdin().lock())?;
    // One thing to tell is enough, as always the newest is sent.
    let (tell, told) = sync_channel(1);
    let player = Mpv::load(&[library]).map(|mpv| {
        mpv::Player::open(&mpv, open, move || {
            let _ = tell.try_send(());
        })
    });
    let mut to = io::stdout().lock();
    let player = match player {
        Ok(p) => Arc::new(p),
        Err(e) => {
            let error = Some(e.to_string());
            to.write_all(&0_u32.to_le_bytes())?;
            return send(
                &mut to,
                &Playing {
                    error,
                    ..Default::default()
                },
            );
        }
    };
    let p = player.clone();
    std::thread::spawn(move || {
        let mut from = io::stdin().lock();
        while let Ok(ask) = receive(&mut from) {
            match ask {
                Ask::Room(room) => p.set_room(room),
                Ask::Pause(on) => p.pause(on),
                Ask::Seek(at) => p.seek(at),
                Ask::Skip(by) => p.skip(by),
                Ask::Volume(v) => p.set_volume(v),
            }
        }
        // Nobody is there any more.
        std::process::exit(0);
    });
    let mut last = None;
    while told.recv().is_ok() {
        if let Some(f) = player.frame() {
            let [w, h] = f.size.map(|n| (n as u32).to_le_bytes());
            to.write_all(&[1_u32.to_le_bytes(), w, h].concat())?;
            to.write_all(&f.pixels)?;
            to.flush()?;
        }
        let now = Some(player.now());
        if now != last {
            to.write_all(&0_u32.to_le_bytes())?;
            send(&mut to, now.as_ref().expect("just set"))?;
            last = now;
        }
    }
    Ok(())
}

// The app

/// One file that is open in mpv, until this is dropped.
pub struct Player {
    shared: Arc<Shared>,
    asks: Sender<Ask>,
    child: Arc<Mutex<Child>>,
    /// Reads what the helper tells, until its end.
    reader: Option<JoinHandle<()>>,
    room: Mutex<[usize; 2]>,
}

struct Shared {
    playing: Mutex<Playing>,
    frame: Mutex<Option<Frame>>,
    tell: Box<dyn Fn() + Send + Sync>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Player {
    /// Returns at once. `tell` is called from another thread whenever something changed.
    pub fn open(
        exe: &Path,
        mpv: &Mpv,
        open: Open,
        tell: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let bad = |e: io::Error| format!("could not start the helper that plays files: {e}");
        let mut c = Command::new(exe);
        c.arg(ARGUMENT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        hidden(&mut c);
        let mut child = c.spawn().map_err(bad)?;
        let (to, from) = child.stdin.take().zip(child.stdout.take()).expect("piped");
        let child = Arc::new(Mutex::new(child));
        let shared = Arc::new(Shared {
            playing: Mutex::new(Playing {
                paused: open.paused,
                ..Default::default()
            }),
            frame: Mutex::default(),
            tell: Box::new(tell),
        });
        let room = Mutex::new(open.room);
        let start = Start {
            library: mpv.path().to_owned(),
            open,
        };
        // A helper that hangs must not make the window wait.
        let (asks, asked) = channel::<Ask>();
        let mut to = to;
        std::thread::spawn(move || {
            if send(&mut to, &start).is_ok() {
                while let Ok(ask) = asked.recv() {
                    if send(&mut to, &ask).is_err() {
                        break;
                    }
                }
            }
        });
        let (s, c) = (shared.clone(), child.clone());
        let reader = std::thread::spawn(move || {
            let mut from = from;
            while s.take(&mut from).is_ok() {
                (s.tell)();
            }
            let mut child = lock(&c);
            let _ = child.kill();
            let _ = child.wait();
            drop(child);
            let mut now = lock(&s.playing);
            if now.error.is_none() {
                now.error = Some("the player mpv stopped working at this file".into());
            }
            drop(now);
            (s.tell)();
        });
        Ok(Self {
            shared,
            asks,
            child,
            reader: Some(reader),
            room,
        })
    }

    pub fn now(&self) -> Playing {
        lock(&self.shared.playing).clone()
    }
    /// The newest picture, if there is a new one since the last time.
    pub fn frame(&self) -> Option<Frame> {
        lock(&self.shared.frame).take()
    }
    /// The number of the helper, for tests.
    pub fn process(&self) -> u32 {
        lock(&self.child).id()
    }

    pub fn ask(&self, ask: Ask) {
        // Without a helper there is an error to see already.
        let _ = self.asks.send(ask);
    }
    pub fn set_room(&self, room: [usize; 2]) {
        if std::mem::replace(&mut *lock(&self.room), room) != room {
            self.ask(Ask::Room(room));
        }
    }
    pub fn pause(&self, pause: bool) {
        self.ask(Ask::Pause(pause));
    }
    pub fn seek(&self, to: f64) {
        self.ask(Ask::Seek(to));
    }
    /// Back or on by this many seconds.
    pub fn skip(&self, by: f64) {
        self.ask(Ask::Skip(by));
    }
    pub fn set_volume(&self, volume: f64) {
        self.ask(Ask::Volume(volume));
    }

    /// Waits until nothing of it is left, for the end of the app.
    pub fn close(mut self) {
        let _ = lock(&self.child).kill();
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // The thread that reads takes care of the rest.
        let _ = lock(&self.child).kill();
    }
}

impl Shared {
    fn take(&self, from: &mut impl Read) -> io::Result<()> {
        if number(from)? == 0 {
            *lock(&self.playing) = receive(from)?;
            return Ok(());
        }
        let (w, h) = (number(from)?, number(from)?);
        let fine = 1..=WIDEST;
        if !fine.contains(&w) || !fine.contains(&h) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let size = [w as usize, h as usize];
        let mut pixels = vec![0; size[0] * size[1] * 4];
        from.read_exact(&mut pixels)?;
        *lock(&self.frame) = Some(Frame { size, pixels });
        Ok(())
    }
}
