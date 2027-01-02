//! mpv as a library, which plays films and songs and reads new kinds of photos for a quick
//! preview. It draws into memory. Everything unsafe about it is in this file.
use crate::{
    installer::{self, InstallError},
    peek::Turn,
    proxy::Proxy,
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::{CStr, CString, c_char, c_int, c_ulong, c_void},
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::JoinHandle,
};

const DOWNLOADS: &str = "https://github.com/mpv-player/mpv/releases/download/v0.42.0";
/// The official build, which may be used by any program (LGPL), and what it must look like.
const BUILD: Option<(&str, &str)> = if cfg!(all(windows, target_arch = "x86_64")) {
    Some((
        "libmpv-v0.42.0-x86_64-w64-mingw32-lgpl.zip",
        "8e5f77430efc53ef175804ba6618527e3af0448a0dcabf04d3cc72659d1a6fce",
    ))
} else {
    None
};
/// With its version, so that a later one is not taken for this one.
const FOLDER: &str = "mpv-0.42.0";
const LIBRARY: &str = "libmpv-2.dll";
const LICENSE: &str = "LICENSE.LGPL";
/// Phones store a photo as many tiles. Older versions show one of them.
const JOINS_TILES: (u32, u32) = (0, 42);

pub const CAN_INSTALL: bool = BUILD.is_some();

/// Where mpv may be. On Windows only our own copy counts, because a file of that name in
/// another place could be anything.
pub fn places(managed: &Path) -> Vec<PathBuf> {
    if cfg!(windows) {
        let ours = managed.join(FOLDER).join(LIBRARY);
        return Vec::from_iter(ours.exists().then_some(ours));
    }
    if cfg!(target_os = "macos") {
        let all = ["/opt/homebrew/lib", "/usr/local/lib"];
        let all = all.map(|d| Path::new(d).join("libmpv.2.dylib"));
        return all.into_iter().filter(|p| p.exists()).collect();
    }
    vec!["libmpv.so.2".into()]
}

/// Downloads the official build into `managed`.
pub async fn install(
    managed: &Path,
    proxy: &Proxy,
    progress: impl Fn(u64, Option<u64>),
) -> Result<PathBuf, InstallError> {
    let (name, sum) = BUILD.ok_or(InstallError::Unsupported)?;
    install_from(
        &format!("{DOWNLOADS}/{name}"),
        sum,
        managed,
        proxy,
        progress,
    )
    .await
}

async fn install_from(
    url: &str,
    sum: &str,
    managed: &Path,
    proxy: &Proxy,
    progress: impl Fn(u64, Option<u64>),
) -> Result<PathBuf, InstallError> {
    let http = installer::client(url, proxy)?;
    let folder = managed.join(FOLDER);
    std::fs::create_dir_all(&folder)?;
    let archive = installer::fetch(&http, url, sum, &folder, progress).await?;
    // The library comes last: once it is there, everything is.
    for name in [LICENSE, LIBRARY] {
        let new = installer::unpack(archive.try_clone()?, name, &folder, name)?;
        installer::replace(new, &folder.join(name))?;
    }
    Ok(folder.join(LIBRARY))
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum MpvError {
    #[error("mpv is not on this computer")]
    Missing,
    #[error("mpv does not start: {0}")]
    Library(String),
    #[error("this mpv is too old, version 0.35 or newer is needed")]
    TooOld,
    #[error("mpv does not know a setting that keeps files from opening others: {0}")]
    Unsafe(&'static str),
}

type Handle = *mut c_void;
type Context = *mut c_void;
type Callback = unsafe extern "C" fn(*mut c_void);

#[repr(C)]
struct Param {
    kind: c_int,
    data: *mut c_void,
}
#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    user: u64,
    data: *mut c_void,
}
#[repr(C)]
struct Property {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}
#[repr(C)]
struct End {
    reason: c_int,
    error: c_int,
}

/// The functions of the library that are used, as declared in `client.h` and `render.h`.
macro_rules! functions {
    ($($name:ident = $symbol:literal: fn($($arg:ty),*) $(-> $out:ty)?;)*) => {
        struct Functions { $($name: unsafe extern "C" fn($($arg),*) $(-> $out)?,)* }
        impl Functions {
            /// Safety: `lib` must be mpv, and must stay loaded.
            unsafe fn find(lib: &libloading::Library) -> Result<Self, libloading::Error> {
                Ok(Self { $($name: *unsafe { lib.get($symbol) }?,)* })
            }
        }
    };
}
functions! {
    api_version = c"mpv_client_api_version": fn() -> c_ulong;
    create = c"mpv_create": fn() -> Handle;
    set_option = c"mpv_set_option_string": fn(Handle, *const c_char, *const c_char) -> c_int;
    initialize = c"mpv_initialize": fn(Handle) -> c_int;
    command = c"mpv_command_async": fn(Handle, u64, *mut *const c_char) -> c_int;
    set = c"mpv_set_property_async": fn(Handle, u64, *const c_char, c_int, *mut c_void) -> c_int;
    get = c"mpv_get_property_string": fn(Handle, *const c_char) -> *mut c_char;
    observe = c"mpv_observe_property": fn(Handle, u64, *const c_char, c_int) -> c_int;
    wait = c"mpv_wait_event": fn(Handle, f64) -> *mut Event;
    wake = c"mpv_wakeup": fn(Handle);
    free = c"mpv_free": fn(*mut c_void);
    error = c"mpv_error_string": fn(c_int) -> *const c_char;
    destroy = c"mpv_terminate_destroy": fn(Handle);
    context_create = c"mpv_render_context_create": fn(*mut Context, Handle, *mut Param) -> c_int;
    context_callback = c"mpv_render_context_set_update_callback": fn(Context, Callback, *mut c_void);
    context_update = c"mpv_render_context_update": fn(Context) -> u64;
    context_render = c"mpv_render_context_render": fn(Context, *mut Param) -> c_int;
    context_free = c"mpv_render_context_free": fn(Context);
}

/// The library, loaded once and never let go.
#[derive(Clone)]
pub struct Mpv(Arc<Loaded>);

struct Loaded {
    f: Functions,
    version: String,
    path: PathBuf,
}

impl Mpv {
    /// The first of these that works. Takes a moment, so not for the thread of the window.
    pub fn load(places: &[PathBuf]) -> Result<Self, MpvError> {
        let mut last = MpvError::Missing;
        for place in places {
            match Self::open(place) {
                Ok(all) => return Ok(all),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn open(path: &Path) -> Result<Self, MpvError> {
        // On Linux it is looked for by its name, and simply may not be there. The same words
        // about another library mean that this one is broken.
        let absent = format!("{}: cannot open shared object file", path.display());
        let bad = |e: libloading::Error| {
            // Windows gives its reason only as the cause.
            let cause = std::error::Error::source(&e).map(|c| format!(" ({c})"));
            let text = format!("{e}{}", cause.unwrap_or_default());
            match text.contains(&absent) {
                true => MpvError::Missing,
                false => MpvError::Library(text),
            }
        };
        // Safety: mpv may be loaded at any time. It is never unloaded, as it has threads.
        let f = unsafe {
            let lib = std::mem::ManuallyDrop::new(library(path).map_err(bad)?);
            Functions::find(&lib).map_err(bad)?
        };
        // Safety: takes nothing.
        if unsafe { (f.api_version)() } >> 16 != 2 {
            return Err(MpvError::TooOld);
        }
        let core = Core::new(&f, &[])?;
        let version = core.text(c"mpv-version").unwrap_or_default();
        core.destroy();
        let version = version.trim_start_matches("mpv ").trim_start_matches('v');
        let version = version.to_owned();
        Ok(Self(Arc::new(Loaded {
            f,
            version,
            path: path.to_owned(),
        })))
    }

    pub fn version(&self) -> &str {
        &self.0.version
    }
    /// The one that works.
    pub fn path(&self) -> &Path {
        &self.0.path
    }
    /// Whether photos that phones made come out whole.
    pub fn joins_tiles(&self) -> bool {
        joins_tiles(&self.0.version)
    }
}

fn joins_tiles(version: &str) -> bool {
    let mut parts = version.split(['.', '-']).map(|p| p.parse::<u32>().ok());
    let number = parts.next().flatten().zip(parts.next().flatten());
    number.is_some_and(|n| n >= JOINS_TILES)
}

/// Safety: runs the code at the start of the library.
#[cfg(windows)]
unsafe fn library(path: &Path) -> Result<libloading::Library, libloading::Error> {
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library,
    };
    // What it needs itself is not looked for in the current folder either.
    let from = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
    unsafe { Library::load_with_flags(path, from) }.map(Into::into)
}
/// Safety: runs the code at the start of the library.
#[cfg(not(windows))]
unsafe fn library(path: &Path) -> Result<libloading::Library, libloading::Error> {
    unsafe { libloading::Library::new(path) }
}

/// A file must not make mpv open another one, or an address on the internet.
const NEEDED: &[(&str, &str)] = &[
    ("config", "no"),
    ("access-references", "no"),
    ("load-unsafe-playlists", "no"),
    // mpv reads the file itself. A description of a broadcast would open ports.
    ("demuxer-lavf-o", "protocol_whitelist=none"),
    ("vo", "libmpv"),
    // A damaged film can hang the driver of the graphics card, and with it the computer.
    ("hwdec", "no"),
    // Its other scaler ends the whole program at some sizes of the window (mpv 0.42).
    ("sws-allow-zimg", "no"),
    // It would turn the size of an upright film but not its picture, and read past its end or end
    // the whole program. We turn it ourselves.
    ("video-rotate", "no"),
];
/// Not every build has them, or needs them.
const WANTED: &[(&str, &str)] = &[
    ("load-scripts", "no"),
    ("ytdl", "no"),
    ("osc", "no"),
    ("input-default-bindings", "no"),
    ("input-vo-keyboard", "no"),
    ("terminal", "no"),
    ("ordered-chapters", "no"),
    ("autoload-files", "no"),
    ("sub-auto", "no"),
    ("audio-file-auto", "no"),
    ("cover-art-auto", "no"),
    ("keep-open", "yes"),
    ("image-display-duration", "inf"),
    ("audio-fallback-to-null", "yes"),
    ("audio-client-name", "Remotarium"),
    // Enough for a slow remote, without fetching the whole film ahead.
    ("demuxer-max-bytes", "64MiB"),
    ("demuxer-max-back-bytes", "16MiB"),
    // A small file can claim to hold a picture that fills all memory.
    ("vd-lavc-o", "max_pixels=268435456"),
    (
        "stream-lavf-o",
        "reconnect=1,reconnect_streamed=1,reconnect_on_network_error=1,reconnect_delay_max=2",
    ),
];

const DOUBLE: c_int = 5;
const INT64: c_int = 4;
const FLAG: c_int = 3;

/// One running mpv.
#[derive(Clone, Copy)]
struct Core<'a> {
    f: &'a Functions,
    handle: Handle,
}

impl<'a> Core<'a> {
    fn new(f: &'a Functions, more: &[(&str, &str)]) -> Result<Self, MpvError> {
        // mpv refuses to start where numbers are written with a comma, which other libraries
        // turn on.
        // Safety: a constant text.
        #[cfg(unix)]
        unsafe {
            libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
        }
        // Safety: takes nothing.
        let handle = unsafe { (f.create)() };
        if handle.is_null() {
            return Err(MpvError::Library("it could not be started".into()));
        }
        let this = Self { f, handle };
        for (name, value) in NEEDED {
            if !this.option(name, value) {
                this.destroy();
                return Err(MpvError::Unsafe(name));
            }
        }
        for (name, value) in WANTED.iter().chain(more) {
            this.option(name, value);
        }
        // Safety: a handle that was just made.
        let r = unsafe { (f.initialize)(handle) };
        if r < 0 {
            let why = this.reason(r);
            this.destroy();
            return Err(MpvError::Library(why));
        }
        Ok(this)
    }

    fn option(self, name: &str, value: &str) -> bool {
        let (Ok(name), Ok(value)) = (CString::new(name), CString::new(value)) else {
            return false;
        };
        // Safety: the handle lives, and mpv copies both texts.
        unsafe { (self.f.set_option)(self.handle, name.as_ptr(), value.as_ptr()) >= 0 }
    }

    fn text(self, name: &CStr) -> Option<String> {
        // Safety: the handle lives. The answer is ours until it is freed.
        unsafe {
            let p = (self.f.get)(self.handle, name.as_ptr());
            let text = (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned());
            (self.f.free)(p.cast());
            text
        }
    }

    fn reason(self, error: c_int) -> String {
        // Safety: gives a constant text for every number.
        let text = unsafe { CStr::from_ptr((self.f.error)(error)) };
        text.to_string_lossy().into_owned()
    }

    fn command(self, words: &[&str]) {
        let Ok(words) = words
            .iter()
            .map(|w| CString::new(*w))
            .collect::<Result<Vec<_>, _>>()
        else {
            return;
        };
        let mut list: Vec<_> = words.iter().map(|w| w.as_ptr()).collect();
        list.push(std::ptr::null());
        // Safety: the handle lives, the list ends with null, and mpv copies it.
        unsafe { (self.f.command)(self.handle, 0, list.as_mut_ptr()) };
    }

    fn set_flag(self, name: &CStr, on: bool) {
        let mut on = c_int::from(on);
        // Safety: the handle lives, a flag is an int, and mpv copies it.
        unsafe { (self.f.set)(self.handle, 0, name.as_ptr(), FLAG, (&raw mut on).cast()) };
    }
    fn set_number(self, name: &CStr, mut n: f64) {
        // Safety: as above, with a double.
        unsafe { (self.f.set)(self.handle, 0, name.as_ptr(), DOUBLE, (&raw mut n).cast()) };
    }

    /// Nothing may use this one afterwards.
    fn destroy(self) {
        // Safety: called once, after everything else that uses the handle.
        unsafe { (self.f.destroy)(self.handle) }
    }
}

/// What to show, and how.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Open {
    /// A full path, or an address of our own rclone.
    pub address: String,
    /// A photo, not a film or song.
    pub photo: bool,
    /// From 0 to 100.
    pub volume: f64,
    pub paused: bool,
    /// Without the loudspeaker, for tests.
    pub silent: bool,
    /// The largest picture that is of use.
    pub room: [usize; 2],
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Playing {
    /// In seconds.
    pub at: f64,
    pub length: Option<f64>,
    pub paused: bool,
    pub ended: bool,
    /// Waiting for more of the file.
    pub waiting: bool,
    /// The file could be read.
    pub opened: bool,
    /// Of the picture in the file, before it is turned.
    pub size: Option<[usize; 2]>,
    /// As noted in the file.
    pub turn: Turn,
    pub error: Option<String>,
}

/// A picture, row by row: red, green, blue and 255.
pub struct Frame {
    pub size: [usize; 2],
    pub pixels: Vec<u8>,
}

/// One file that is open in mpv, until this is dropped.
pub struct Player {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

struct Shared {
    mpv: Mpv,
    /// Missing before the start and after the end.
    core: Mutex<Option<Raw>>,
    playing: Mutex<Playing>,
    frame: Mutex<Option<Frame>>,
    asked: Mutex<Asked>,
    changed: Condvar,
    tell: Box<dyn Fn() + Send + Sync>,
}

/// What the thread that draws has to do.
#[derive(Default)]
struct Asked {
    new: bool,
    /// The same picture in another size.
    again: bool,
    stop: bool,
    room: [usize; 2],
}

struct Raw(Handle);
// Safety: every function of `client.h` may be called from every thread.
unsafe impl Send for Raw {}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Player {
    /// Returns at once. `tell` is called from other threads whenever something changed.
    pub fn open(mpv: &Mpv, open: Open, tell: impl Fn() + Send + Sync + 'static) -> Self {
        let playing = Playing {
            paused: open.paused,
            ..Default::default()
        };
        let asked = Asked {
            room: open.room,
            ..Default::default()
        };
        let shared = Arc::new(Shared {
            mpv: mpv.clone(),
            core: Mutex::default(),
            playing: Mutex::new(playing),
            frame: Mutex::default(),
            asked: Mutex::new(asked),
            changed: Condvar::new(),
            tell: Box::new(tell),
        });
        let s = shared.clone();
        let run = move || {
            if let Err(e) = s.run(&open) {
                lock(&s.playing).error = Some(e.to_string());
                (s.tell)();
            }
        };
        let thread = std::thread::Builder::new().name("mpv".into()).spawn(run);
        if thread.is_err() {
            lock(&shared.playing).error = Some("the computer is out of memory".into());
        }
        Self {
            shared,
            thread: thread.ok(),
        }
    }

    pub fn now(&self) -> Playing {
        lock(&self.shared.playing).clone()
    }
    /// The newest picture, if there is a new one since the last time.
    pub fn frame(&self) -> Option<Frame> {
        lock(&self.shared.frame).take()
    }

    pub fn set_room(&self, room: [usize; 2]) {
        let mut asked = lock(&self.shared.asked);
        if asked.room != room {
            (asked.room, asked.again) = (room, true);
            self.shared.changed.notify_all();
        }
    }

    pub fn pause(&self, pause: bool) {
        self.with(|c| {
            if !pause && lock(&self.shared.playing).ended {
                c.command(&["seek", "0", "absolute"]);
            }
            c.set_flag(c"pause", pause);
        });
    }
    pub fn seek(&self, to: f64) {
        self.with(|c| c.command(&["seek", &format!("{:.3}", to.max(0.0)), "absolute"]));
    }
    /// Back or on by this many seconds.
    pub fn skip(&self, by: f64) {
        self.with(|c| c.command(&["seek", &format!("{by:.3}"), "relative+exact"]));
    }
    pub fn set_volume(&self, volume: f64) {
        self.with(|c| c.set_number(c"volume", volume.clamp(0.0, 100.0)));
    }

    fn with(&self, act: impl FnOnce(Core)) {
        // Held all the while, so that the handle cannot end in between.
        if let Some(raw) = &*lock(&self.shared.core) {
            act(Core {
                f: &self.shared.mpv.0.f,
                handle: raw.0,
            });
        }
    }

    fn stop(&self) {
        lock(&self.shared.asked).stop = true;
        self.shared.changed.notify_all();
        // Safety: the handle lives while it is locked. This call may come from anywhere.
        self.with(|c| unsafe { (c.f.wake)(c.handle) });
    }

    /// Waits until nothing of it is left, for the end of the app.
    pub fn close(mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Safety: `shared` is a `Shared` that lives until the callback is no longer used.
unsafe extern "C" fn new_picture(shared: *mut c_void) {
    let shared = unsafe { &*shared.cast::<Shared>() };
    lock(&shared.asked).new = true;
    shared.changed.notify_all();
}

impl Shared {
    fn is_over(&self) -> bool {
        lock(&self.asked).stop
    }

    fn run(&self, open: &Open) -> Result<(), MpvError> {
        let volume = open.volume.to_string();
        let mut more = vec![
            ("pause", if open.paused { "yes" } else { "no" }),
            ("volume", &volume),
        ];
        if open.silent {
            more.push(("ao", "null"));
        }
        if open.photo {
            // Otherwise photos come out a little too bright.
            more.push(("vf", "format=gamma=bt.1886"));
        } else {
            // The finer ones are too slow for large films.
            more.push(("sws-scaler", "bilinear"));
        }
        // An address of our own is never asked from the proxy of this computer. mpv has no way
        // to turn that off, but the server may stand in for the proxy.
        let server = open.address.strip_prefix("http://").map(|rest| {
            let end = rest.find('/').unwrap_or(rest.len());
            format!("http://{}", &rest[..end])
        });
        if let Some(server) = &server {
            more.push(("http-proxy", server));
        }
        let core = Core::new(&self.mpv.0.f, &more)?;
        let context = match self.context(core) {
            Ok(c) => c,
            Err(e) => {
                core.destroy();
                return Err(e);
            }
        };
        *lock(&self.core) = Some(Raw(core.handle));
        let drawer = SendContext(context);
        std::thread::scope(|threads| {
            // mpv wants its pictures drawn by a thread that does nothing else with it.
            threads.spawn(|| {
                let drawer = drawer;
                self.draw(core.f, drawer.0);
            });
            for (i, (name, format)) in OBSERVED.iter().enumerate() {
                // Safety: the handle lives.
                unsafe { (core.f.observe)(core.handle, i as u64, name.as_ptr(), *format) };
            }
            core.command(&["loadfile", &open.address]);
            let mut sides = [0; 2];
            while !self.is_over() {
                // Safety: only this thread waits for events.
                let event = unsafe { &*(core.f.wait)(core.handle, 60.0) };
                if self.take(core, event, &mut sides) {
                    (self.tell)();
                }
            }
            // From here on nobody else can use it.
            lock(&self.core).take();
        });
        // The other thread let go of the context, as it must before this.
        core.destroy();
        Ok(())
    }

    fn context(&self, core: Core) -> Result<Context, MpvError> {
        let mut context = null_mut();
        let mut how = [
            Param {
                kind: 1, // How to draw: into memory.
                data: c"sw".as_ptr().cast_mut().cast(),
            },
            END,
        ];
        // Safety: the list ends with zero. `self` outlives the context, see `run`.
        let r = unsafe { (core.f.context_create)(&mut context, core.handle, how.as_mut_ptr()) };
        if r < 0 {
            return Err(MpvError::Library(core.reason(r)));
        }
        let this = std::ptr::from_ref(self).cast_mut().cast();
        unsafe { (core.f.context_callback)(context, new_picture, this) };
        Ok(context)
    }

    /// Draws whenever there is something new, until it is told to stop.
    fn draw(&self, f: &Functions, context: Context) {
        let mut memory: Vec<Line> = vec![];
        loop {
            let (room, again) = {
                let mut asked = lock(&self.asked);
                while !(asked.new || asked.again || asked.stop) {
                    asked = self.changed.wait(asked).unwrap_or_else(|e| e.into_inner());
                }
                if asked.stop {
                    break;
                }
                asked.new = false;
                (asked.room, std::mem::take(&mut asked.again))
            };
            // Safety: only this thread uses the context, and it is freed below.
            let new = unsafe { (f.context_update)(context) } & 1 == 1;
            let size = lock(&self.playing).size;
            // Without a size it is drawn as soon as that is known.
            let Some([w, h]) = size.map(|s| fit(s, room)) else {
                continue;
            };
            if !(new || again) {
                continue;
            }
            // Rows that start at multiples of 64 are drawn fastest.
            let stride = (w * 4).next_multiple_of(64);
            memory.resize(stride / 64 * h, Line([0; 64]));
            let (mut size, mut row) = ([w as c_int, h as c_int], stride);
            let mut how = [
                Param {
                    kind: 17,
                    data: size.as_mut_ptr().cast(),
                },
                Param {
                    kind: 18,
                    data: c"rgb0".as_ptr().cast_mut().cast(),
                },
                Param {
                    kind: 19,
                    data: (&raw mut row).cast(),
                },
                Param {
                    kind: 20,
                    data: memory.as_mut_ptr().cast(),
                },
                END,
            ];
            // Safety: `memory` holds `h` rows of `stride` bytes, and each row `w` pixels of 4.
            if unsafe { (f.context_render)(context, how.as_mut_ptr()) } < 0 {
                continue;
            }
            let mut pixels = Vec::with_capacity(w * h * 4 + 64);
            for row in memory.chunks_exact(stride / 64) {
                let end = pixels.len() + w * 4;
                row.iter().for_each(|l| pixels.extend_from_slice(&l.0));
                pixels.truncate(end);
            }
            // The fourth byte means nothing to mpv.
            for p in pixels.as_chunks_mut::<4>().0 {
                p[3] = 255;
            }
            *lock(&self.frame) = Some(Frame {
                size: [w, h],
                pixels,
            });
            (self.tell)();
        }
        // Safety: the last use of the context.
        unsafe { (f.context_free)(context) };
    }

    /// Takes note of an event. Tells whether there is something new to see.
    fn take(&self, core: Core, event: &Event, sides: &mut [usize; 2]) -> bool {
        let mut now = lock(&self.playing);
        match event.id {
            // The file ended.
            7 => {
                // Safety: such an event always brings this along.
                let end = unsafe { &*event.data.cast::<End>() };
                if end.reason != 4 {
                    return false;
                }
                now.error = Some(match end.error {
                    -13 => "the file could not be opened".into(),
                    -16 | -17 => "the file is damaged, or of a kind that mpv does not know".into(),
                    n => core.reason(n),
                });
            }
            8 => now.opened = true,
            // Something changed that we wanted to know of.
            22 => {
                // Safety: such an event always brings this along.
                let p = unsafe { &*event.data.cast::<Property>() };
                let n = number(p);
                let before = now.clone();
                match event.user {
                    0 => now.at = n.unwrap_or(now.at),
                    1 => now.length = n.filter(|n| *n > 0.0),
                    2 => now.paused = n == Some(1.0),
                    3 => now.ended = n == Some(1.0),
                    4 => now.waiting = n == Some(1.0),
                    5 | 6 => {
                        let side = n.filter(|n| *n >= 1.0).map(|n| n as usize);
                        // They come one after the other, and one alone is no size.
                        sides[event.user as usize - 5] = side.unwrap_or(0);
                        now.size = (!sides.contains(&0)).then_some(*sides);
                        if now.size.is_some() {
                            drop(now);
                            lock(&self.asked).again = true;
                            self.changed.notify_all();
                            return true;
                        }
                    }
                    _ => now.turn.quarters = (n.unwrap_or(0.0) / 90.0) as u8 % 4,
                }
                // The time goes on many times a second, which nobody can read.
                let tenth = |p: &Playing| (p.at * 10.0) as i64;
                if tenth(&before) == tenth(&now) {
                    let same = Playing {
                        at: now.at,
                        ..before
                    };
                    return same != *now;
                }
            }
            _ => return false,
        }
        true
    }
}

const OBSERVED: [(&CStr, c_int); 8] = [
    (c"time-pos", DOUBLE),
    (c"duration", DOUBLE),
    (c"pause", FLAG),
    (c"eof-reached", FLAG),
    (c"paused-for-cache", FLAG),
    (c"dwidth", INT64),
    (c"dheight", INT64),
    (c"current-tracks/video/demux-rotation", INT64),
];

const END: Param = Param {
    kind: 0,
    data: null_mut(),
};

/// `None` if it is not known right now.
fn number(p: &Property) -> Option<f64> {
    if p.data.is_null() {
        return None;
    }
    // Safety: the format tells what the data is.
    unsafe {
        match p.format {
            DOUBLE => Some(*p.data.cast::<f64>()),
            INT64 => Some(*p.data.cast::<i64>() as f64),
            FLAG => Some(f64::from(*p.data.cast::<c_int>())),
            _ => None,
        }
    }
}

struct SendContext(Context);
// Safety: a context may be used by any one thread at a time, and it moves only once.
unsafe impl Send for SendContext {}

/// 64 bytes that start at a multiple of 64.
#[derive(Clone, Copy)]
#[repr(align(64))]
struct Line([u8; 64]);

/// The size to draw in: as large as it is, but not larger than the room for it.
fn fit(size: [usize; 2], room: [usize; 2]) -> [usize; 2] {
    let [w, h] = size.map(|n| n as f64);
    let by = (room[0] as f64 / w).min(room[1] as f64 / h).min(1.0);
    [w, h].map(|n| (n * by).round().max(1.0) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    #[test]
    fn old_versions_do_not_join_tiles() {
        for (version, joins) in [
            ("0.42.0", true),
            ("0.43.0-dev-g12345", true),
            ("1.0.0", true),
            ("0.41.0-dev", false),
            ("0.35.1", false),
            ("git-2026", false),
            ("", false),
        ] {
            assert_eq!(joins_tiles(version), joins, "{version}");
        }
    }

    #[test]
    fn pictures_fit_the_room() {
        assert_eq!(fit([3840, 2160], [1280, 1000]), [1280, 720]);
        assert_eq!(fit([100, 50], [1280, 720]), [100, 50]);
        assert_eq!(fit([10_000, 1], [100, 100]), [100, 1]);
    }

    async fn server(files: &[&str]) -> (MockServer, String) {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for f in files {
            let how = zip::write::SimpleFileOptions::default();
            zip.start_file(*f, how).unwrap();
            zip.write_all(f.as_bytes()).unwrap();
        }
        let zip = zip.finish().unwrap().into_inner();
        let sum = Sha256::digest(&zip);
        let sum = sum.iter().map(|b| format!("{b:02x}")).collect();
        let server = MockServer::start().await;
        Mock::given(path("/mpv.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(zip))
            .mount(&server)
            .await;
        (server, sum)
    }

    #[tokio::test]
    async fn only_the_right_file_is_installed() {
        let (server, sum) = server(&[LICENSE, LIBRARY, "other.dll"]).await;
        let url = format!("{}/mpv.zip", server.uri());
        let dir = tempfile::tempdir().unwrap();
        let get = |sum: String| {
            let (url, dir) = (url.clone(), dir.path().to_owned());
            async move { install_from(&url, &sum, &dir, &Proxy::default(), |_, _| ()).await }
        };
        let wrong = get("0".repeat(64)).await;
        assert!(matches!(wrong, Err(InstallError::Checksum)), "{wrong:?}");
        let folder = dir.path().join(FOLDER);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);

        let path = get(sum).await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), LIBRARY.as_bytes());
        assert_eq!(path, folder.join(LIBRARY));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        // It is no library, and says so.
        let e = Mpv::load(&[path]).err().unwrap();
        assert!(matches!(e, MpvError::Library(_)), "{e}");
    }

    #[tokio::test]
    async fn a_library_is_not_installed_without_its_license() {
        let (server, sum) = server(&[LIBRARY]).await;
        let url = format!("{}/mpv.zip", server.uri());
        let dir = tempfile::tempdir().unwrap();
        let r = install_from(&url, &sum, dir.path(), &Proxy::default(), |_, _| ()).await;
        assert!(r.is_err());
        assert!(!dir.path().join(FOLDER).join(LIBRARY).exists());
    }
}
