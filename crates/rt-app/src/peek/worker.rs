//! Reads pictures and PDFs in a process of its own: this program again, with an argument.
//!
//! A tiny damaged file can ask for more memory than there is, which ends a program written in
//! Rust, or keep a decoder busy for hours. Here that ends only the helper. It gets the file
//! through its input and gives plain pixels back, and it ends when nobody waits for it.
use super::{page, picture, player};
use eframe::egui::ColorImage;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicIsize, AtomicUsize, Ordering},
        mpsc::{RecvTimeoutError, channel},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
};

const ARGUMENT: &str = "--read-for-preview";
/// What the helper may use at most. A picture may take half of it.
const MEMORY: usize = 1 << 30;
/// For one picture or page.
const TIME: Duration = Duration::from_secs(20);
/// Of an answer. More would be no picture of ours.
const LONGEST: u32 = 8192;
const PAGES: u32 = 100_000;

// Memory

/// The allocator of the whole program. It limits only the helper.
pub struct Limited;

static MOST: AtomicUsize = AtomicUsize::new(0);
static USED: AtomicIsize = AtomicIsize::new(0);

/// Notes that this much more is used, or less. Ends the helper if that is too much.
fn note(more: isize) {
    let most = MOST.load(Ordering::Relaxed);
    if most == 0 {
        return;
    }
    let used = USED.fetch_add(more, Ordering::Relaxed) + more;
    if more > 0 && used > most as isize {
        MOST.store(0, Ordering::Relaxed);
        std::process::exit(1);
    }
}

// Safety: passes everything on to the allocator of the system.
unsafe impl GlobalAlloc for Limited {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note(l.size() as isize);
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        note(l.size() as isize);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        note(-(l.size() as isize));
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        note(new as isize - l.size() as isize);
        unsafe { System.realloc(p, l, new) }
    }
}

// The helper

/// Keeps Windows from opening a black window for a helper.
pub(super) fn hidden(c: &mut std::process::Command) {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(c, 0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(not(windows))]
    let _ = c;
}

/// Does the work of a helper if this program was started for that. Must come first in `main`.
pub fn serve() -> bool {
    let Some(argument) = std::env::args_os().nth(1) else {
        return false;
    };
    if argument == player::ARGUMENT {
        // It ends when the app does, which is no error.
        let _ = player::serve();
        // mpv may still have threads that do something.
        std::process::exit(0);
    }
    if argument != ARGUMENT {
        return false;
    }
    MOST.store(MEMORY, Ordering::Relaxed);
    // Damaged files can be nested deeply.
    let thread = std::thread::Builder::new().stack_size(64 << 20);
    if let Ok(t) = thread.spawn(|| work(&mut io::stdin().lock(), &mut io::stdout().lock())) {
        let _ = t.join();
    }
    true
}

/// Runs this, and ends the helper if it takes too long.
fn in_time<T>(work: impl FnOnce() -> T) -> T {
    let (done, wait) = channel::<()>();
    std::thread::spawn(move || {
        if wait.recv_timeout(TIME) == Err(RecvTimeoutError::Timeout) {
            std::process::exit(2);
        }
    });
    let r = work();
    drop(done);
    r
}

fn work(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    let is_pdf = number(from)? == 1;
    let room = [number(from)? as usize, number(from)? as usize];
    let mut bytes = vec![0; number(from)? as usize];
    from.read_exact(&mut bytes)?;
    if !is_pdf {
        return answer(to, in_time(|| picture::decode(&bytes, room)));
    }
    let pdf = match in_time(|| page::open(bytes)) {
        Ok(p) => p,
        Err(e) => return refuse(to, &e),
    };
    let heights = in_time(|| page::heights(&pdf));
    put(to, &[0, heights.len() as u32])?;
    for h in heights {
        to.write_all(&h.to_le_bytes())?;
    }
    to.flush()?;
    // Until nobody asks any more.
    loop {
        let (n, width) = (number(from)? as usize, number(from)? as usize);
        answer(to, in_time(|| page::draw(&pdf, n, width)))?;
    }
}

fn number(from: &mut impl Read) -> io::Result<u32> {
    let mut b = [0; 4];
    from.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}
fn put(to: &mut impl Write, all: &[u32]) -> io::Result<()> {
    all.iter().try_for_each(|n| to.write_all(&n.to_le_bytes()))
}
fn refuse(to: &mut impl Write, why: &str) -> io::Result<()> {
    put(to, &[1, why.len() as u32])?;
    to.write_all(why.as_bytes())?;
    to.flush()
}
fn answer(to: &mut impl Write, r: Result<ColorImage, String>) -> io::Result<()> {
    match r {
        Err(e) => refuse(to, &e),
        Ok(i) => {
            let [w, h] = i.resolution();
            put(to, &[0, w as u32, h as u32])?;
            to.write_all(i.as_raw())?;
            to.flush()
        }
    }
}

// The app

/// A helper that runs. It ends with this.
struct Helper {
    _child: Child,
    to: ChildStdin,
    from: ChildStdout,
}

fn failed(_: io::Error) -> String {
    "the file is damaged, or takes too much memory or time to show".into()
}

impl Helper {
    /// Starts it and hands it the file.
    async fn start(exe: &Path, pdf: bool, room: [usize; 2], bytes: &[u8]) -> Result<Self, String> {
        let mut c = Command::new(exe);
        c.arg(ARGUMENT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        hidden(c.as_std_mut());
        let mut child = c
            .spawn()
            .map_err(|e| format!("could not start the helper that reads files: {e}"))?;
        let (to, from) = child.stdin.take().zip(child.stdout.take()).expect("piped");
        let mut new = Self {
            _child: child,
            to,
            from,
        };
        let [w, h] = room.map(|n| n as u32);
        let start = [u32::from(pdf), w, h, bytes.len() as u32];
        new.send(&start).await.map_err(failed)?;
        new.to.write_all(bytes).await.map_err(failed)?;
        new.to.flush().await.map_err(failed)?;
        Ok(new)
    }

    async fn send(&mut self, all: &[u32]) -> io::Result<()> {
        let all: Vec<u8> = all.iter().flat_map(|n| n.to_le_bytes()).collect();
        self.to.write_all(&all).await?;
        self.to.flush().await
    }

    /// Fails if it was refused.
    async fn accepted(&mut self) -> Result<(), String> {
        if self.from.read_u32_le().await.map_err(failed)? == 0 {
            return Ok(());
        }
        let long = self.from.read_u32_le().await.map_err(failed)?;
        let mut text = vec![0; long.min(500) as usize];
        self.from.read_exact(&mut text).await.map_err(failed)?;
        Err(String::from_utf8_lossy(&text).into_owned())
    }

    async fn image(&mut self) -> Result<ColorImage, String> {
        self.accepted().await?;
        let w = self.from.read_u32_le().await.map_err(failed)?;
        let h = self.from.read_u32_le().await.map_err(failed)?;
        let fine = 1..=LONGEST;
        if !fine.contains(&w) || !fine.contains(&h) {
            return Err("the file is damaged".into());
        }
        let size = [w as usize, h as usize];
        let mut pixels = vec![0; size[0] * size[1] * 4];
        self.from.read_exact(&mut pixels).await.map_err(failed)?;
        Ok(ColorImage::from_rgba_premultiplied(size, &pixels))
    }
}

pub async fn read_picture(
    exe: PathBuf,
    bytes: Vec<u8>,
    room: [usize; 2],
) -> Result<ColorImage, String> {
    let mut helper = Helper::start(&exe, false, room, &bytes).await?;
    drop(bytes);
    helper.image().await
}

/// An open PDF.
pub struct Book {
    exe: PathBuf,
    /// For a new helper, after a page that ended the old one.
    bytes: Vec<u8>,
    helper: Mutex<Option<Helper>>,
}

impl Book {
    /// Gives also how high each page is, for a width of 1.
    pub async fn open(exe: PathBuf, bytes: Vec<u8>) -> Result<(Self, Vec<f32>), String> {
        let (helper, heights) = Self::start(&exe, &bytes).await?;
        let helper = Mutex::new(Some(helper));
        Ok((Self { exe, bytes, helper }, heights))
    }

    async fn start(exe: &Path, bytes: &[u8]) -> Result<(Helper, Vec<f32>), String> {
        let mut helper = Helper::start(exe, true, [0, 0], bytes).await?;
        helper.accepted().await?;
        let count = helper.from.read_u32_le().await.map_err(failed)?;
        if !(1..=PAGES).contains(&count) {
            return Err("the PDF is damaged".into());
        }
        let mut heights = vec![];
        for _ in 0..count {
            let h = helper.from.read_f32_le().await.map_err(failed)?;
            // Anything else could not be laid out.
            heights.push(if h.is_finite() {
                h.clamp(0.01, 100.0)
            } else {
                1.0
            });
        }
        Ok((helper, heights))
    }

    pub async fn draw(&self, page: usize, width: usize) -> Result<ColorImage, String> {
        let mut slot = self.helper.lock().await;
        let mut helper = match slot.take() {
            Some(h) => h,
            None => Self::start(&self.exe, &self.bytes).await?.0,
        };
        let ask = helper.send(&[page as u32, width as u32]).await;
        ask.map_err(failed)?;
        let r = helper.image().await;
        // Whether it still lives shows with the next page.
        if r.is_ok() {
            *slot = Some(helper);
        }
        r
    }
}
