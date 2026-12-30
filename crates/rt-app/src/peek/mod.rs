//! A quick look at one file, above the file list. Space opens and closes it.
use crate::remote::{film::FarPlayer, talk::Say};
use crate::{
    canvas::Canvas,
    format,
    pane::Side,
    state::{Phase, State},
};
use eframe::egui::{Context, Event, Key, Modifiers, ViewportId};
use film::{Film, Plays};
use page::Pages;
use picture::Picture;
use player::Player;
use rt_core::{
    installer::InstallError,
    location::Location,
    mpv::{self, Mpv, MpvError, Open},
    peek::{self, Kind, LIMIT, Much, Turn},
    streams::Streams,
};
use std::time::Duration;
use tokio::task::AbortHandle;
use worker::Book;

pub use view::show;

pub mod film;
pub mod page;
pub mod picture;
pub mod player;
mod view;
pub mod worker;

/// How long to stay on a file before it is loaded, while walking through a folder.
const REST: Duration = Duration::from_millis(150);
/// Where the notes of a photo are.
const NOTES: u64 = 256 << 10;
const VOLUME_KEY: &str = "preview_volume";

/// The file that is looked at.
pub struct Peek {
    /// Goes up with every file, so late results never reach the wrong one.
    ticket: u64,
    pub side: Side,
    folder: Location,
    pub name: String,
    pub size: i64,
    pub time: Option<i64>,
    pub is_dir: bool,
    pub shown: Shown,
    work: Option<AbortHandle>,
}

pub enum Shown {
    Loading,
    /// This needs mpv, and it is not there.
    NoMpv,
    /// Why there is nothing to see.
    Nothing(String),
    Picture(Picture),
    Film(Box<Film>),
    Pages(Box<Pages>),
    Text {
        text: String,
        /// Only the start of it.
        cut: bool,
    },
}

/// What is known about mpv on this computer.
#[derive(Default)]
pub enum Found {
    #[default]
    Unknown,
    Looking,
    /// And why it does not work, if there is one.
    Missing(Option<String>),
    Ready(Mpv),
    /// On the computer that shows our interface.
    There {
        version: String,
        tiles: bool,
    },
}

impl Drop for Peek {
    fn drop(&mut self) {
        if let Some(w) = self.work.take() {
            w.abort();
        }
    }
}

impl Peek {
    pub fn kind(&self) -> Kind {
        peek::kind(&self.name)
    }
    fn into_player(mut self) -> Option<Player> {
        match std::mem::replace(&mut self.shown, Shown::Loading) {
            Shown::Film(f) => match f.player {
                Some(Plays::Here(p)) => Some(p),
                _ => None,
            },
            _ => None,
        }
    }
}

impl State {
    /// Opens the preview of the file under the cursor, or closes it.
    pub fn peek(&mut self, side: Side) {
        if self.peek.take().is_none() {
            self.peek_at(side, Duration::ZERO);
        }
    }

    /// To the next file, or by as many as this.
    pub fn peek_by(&mut self, by: isize) {
        let Some(side) = self.peek.as_ref().map(|p| p.side) else {
            return;
        };
        let at = self.peek_row();
        let tab = self.pane_mut(side).tab_mut();
        if let Some(at) = at {
            tab.click(at, false, false);
        }
        let before = tab.cursor;
        tab.move_cursor(by, false);
        if tab.cursor != before {
            self.peek_at(side, REST);
        }
    }

    fn peek_at(&mut self, side: Side, rest: Duration) {
        let ticket = self.next_id();
        let tab = self.pane(side).tab();
        let (Some(folder), Some(row)) = (tab.at.clone(), tab.cursor_row()) else {
            return;
        };
        let e = &row.entry;
        let mut new = Peek {
            ticket,
            side,
            folder,
            name: e.name.clone(),
            size: e.size,
            time: row.time,
            is_dir: e.is_dir,
            shown: Shown::Loading,
            work: None,
        };
        let known = |all: &[Kind]| all.contains(&new.kind());
        let whole = known(&[Kind::Picture, Kind::Photo, Kind::Pdf]);
        let nothing = if new.is_dir {
            Some("This is a folder. Enter opens it.".into())
        } else if known(&[Kind::Other]) {
            Some("There is no preview for this kind of file.".into())
        } else if whole && new.size > LIMIT as i64 {
            let most = format::size(LIMIT as i64);
            Some(format!("Files over {most} are not loaded for a preview."))
        } else {
            None
        };
        match nothing {
            Some(why) => new.shown = Shown::Nothing(why),
            None => {
                let wait = async move {
                    tokio::time::sleep(rest).await;
                    move |s: &mut Self| s.peek_load(ticket)
                };
                new.work = Some(self.tasks.run(wait));
            }
        }
        // The one before ends here, and with it its sound.
        self.peek = Some(new);
    }

    /// The preview that a result belongs to, if it is still open.
    fn peek_for(&mut self, ticket: u64) -> Option<&mut Peek> {
        self.peek.as_mut().filter(|p| p.ticket == ticket)
    }

    fn peek_load(&mut self, ticket: u64) {
        let Some(p) = self.peek_for(ticket) else {
            return;
        };
        let (kind, folder, name) = (p.kind(), p.folder.clone(), p.name.clone());
        let Some(streams) = self.core().map(|c| c.streams.clone()) else {
            return;
        };
        if kind.needs_mpv() {
            return self.peek_with_mpv(ticket, kind, streams, folder, name);
        }
        streams.looks(true);
        let (room, exe) = (self.peek_room, self.decoder.clone());
        self.peek_work(ticket, async move {
            let much = match kind {
                Kind::Picture | Kind::Pdf => Much::All(LIMIT),
                _ => Much::Start(peek::TEXT + 1),
            };
            let bytes = peek::read(&streams, &folder, &name, much).await;
            let bytes = bytes.map_err(|e| e.to_string())?;
            Ok(match kind {
                Kind::Picture => Loaded::Picture(worker::read_picture(exe, bytes, room).await?),
                Kind::Pdf => Loaded::Pages(Pages::new(Book::open(exe, bytes).await?)),
                _ => {
                    let cut = bytes.len() as u64 > peek::TEXT;
                    let bytes = &bytes[..bytes.len().min(peek::TEXT as usize)];
                    let text = peek::text(bytes).ok_or("")?;
                    Loaded::Text(text, cut)
                }
            })
        });
    }

    /// Shows what comes out of this, unless another file is looked at by then.
    fn peek_work(
        &mut self,
        ticket: u64,
        work: impl Future<Output = Result<Loaded, String>> + Send + 'static,
    ) {
        let work = self.tasks.run(async move {
            let r = work.await;
            move |s: &mut Self| {
                let ctx = s.tasks.context().clone();
                let (volume, silent, room) = (s.volume(), s.silent, s.peek_room);
                let exe = s.decoder.clone();
                let mpv = match &s.mpv {
                    Found::Ready(m) => Some(m.clone()),
                    _ => None,
                };
                let tasks = s.tasks.clone();
                let far = s.far.as_ref();
                let there = far.and_then(|f| {
                    let link = f.visitor.as_ref()?.link.clone();
                    Some((link, f.told.clone(), tasks.enter()))
                });
                let Some(p) = s.peek_for(ticket) else { return };
                p.shown = match r {
                    Ok(Loaded::Picture(i)) => Shown::Picture(Picture::new(&ctx, i)),
                    Ok(Loaded::Pages(d)) => Shown::Pages(Box::new(d)),
                    Ok(Loaded::Text(text, cut)) => Shown::Text { text, cut },
                    Ok(Loaded::Address(address, turn)) => {
                        let photo = p.kind() == Kind::Photo;
                        let open = Open {
                            address,
                            photo,
                            volume,
                            silent,
                            room,
                            paused: false,
                        };
                        let tell = move || ctx.request_repaint_of(ViewportId::ROOT);
                        let player = match (there, mpv) {
                            (Some((link, told, _inside)), _) => {
                                told.note(&open.address);
                                Ok(Plays::There(FarPlayer::open(link, open, tell)))
                            }
                            (None, Some(mpv)) => {
                                Player::open(&exe, &mpv, open, tell).map(Plays::Here)
                            }
                            (None, None) => return,
                        };
                        match player {
                            Ok(p) => Shown::Film(Box::new(Film::new(p, photo, turn, volume))),
                            Err(e) => Shown::Nothing(crate::state::sentence(&e)),
                        }
                    }
                    Err(e) if e.is_empty() => {
                        Shown::Nothing("There is no preview for this kind of file.".into())
                    }
                    Err(e) => Shown::Nothing(crate::state::sentence(&e)),
                };
            }
        });
        if let Some(p) = self.peek_for(ticket) {
            p.work = Some(work);
        }
    }

    fn peek_with_mpv(
        &mut self,
        ticket: u64,
        kind: Kind,
        streams: Streams,
        folder: Location,
        name: String,
    ) {
        let old = match &self.mpv {
            // It comes back here once that is known.
            Found::Unknown => return self.look_for_mpv(),
            Found::Looking => return,
            Found::Missing(_) => None,
            Found::Ready(m) => Some((!m.joins_tiles()).then(|| m.version().to_owned())),
            Found::There { version, tiles } => Some((!tiles).then(|| version.clone())),
        };
        let Some(p) = self.peek_for(ticket) else {
            return;
        };
        let Some(old) = old else {
            p.shown = Shown::NoMpv;
            return;
        };
        let end = name.to_ascii_lowercase();
        let tiles = [".heic", ".heif", ".hif"].iter().any(|e| end.ends_with(e));
        if let (true, Some(version)) = (tiles, old) {
            let text = "Photos of this kind need mpv 0.42 or newer. This computer has";
            p.shown = Shown::Nothing(format!("{text} {version}."));
            return;
        }
        streams.looks(true);
        let headless = self.is_headless();
        self.peek_work(ticket, async move {
            let turn = match kind {
                Kind::Photo => {
                    let start = peek::read(&streams, &folder, &name, Much::Start(NOTES)).await;
                    peek::heif_turn(&start.map_err(|e| e.to_string())?)
                }
                _ => Turn::default(),
            };
            // Another computer can't open our files, only what we send.
            let address = match folder.is_local() && !headless {
                true => folder.join(&name).display(),
                false => {
                    let url = streams.glance(&folder, &name).await;
                    url.map_err(|e| e.to_string())?
                }
            };
            Ok(Loaded::Address(address, turn))
        });
    }

    /// Opens the film or song in the person's own player, or the folder.
    fn peek_open(&mut self) {
        let opens = |p: &Peek| p.is_dir || p.kind().plays();
        if !self.peek.as_ref().is_some_and(opens) {
            return;
        }
        // Several files may be selected, and only this one is meant.
        let at = self.peek_row();
        let Some(side) = self.peek.take().map(|p| p.side) else {
            return;
        };
        if let Some(at) = at {
            self.pane_mut(side).tab_mut().click(at, false, false);
            self.activate(side);
        }
    }

    /// Where it is in the list now. Files may have come or gone since it was opened.
    fn peek_row(&self) -> Option<usize> {
        let p = self.peek.as_ref()?;
        let tab = self.pane(p.side).tab();
        let is = |at: usize| {
            let row = tab.shown.get(at);
            row.is_some_and(|&row| tab.rows[row].entry.name == p.name)
        };
        if tab.at.as_ref() != Some(&p.folder) {
            return None;
        }
        let near = tab.cursor.filter(|&at| is(at));
        near.or_else(|| (0..tab.shown.len()).find(|&at| is(at)))
    }

    /// Where it is in the list, from 1, and how long that is.
    fn peek_place(&self) -> Option<(usize, usize)> {
        let p = self.peek.as_ref()?;
        let all = self.pane(p.side).tab().shown.len();
        Some((self.peek_row()? + 1, all))
    }

    /// Lets go of what a closed preview had open in rclone.
    pub fn after_preview(&mut self) {
        let Some(streams) = self.core().map(|c| c.streams.clone()) else {
            return;
        };
        if self.peek.is_none() && streams.looks(false) {
            self.tasks.run(async move {
                streams.stop_glances().await;
                |_: &mut Self| {}
            });
        }
    }

    /// The image in whose place the computer with the window shows its film.
    pub(crate) fn film_there(&self) -> Option<eframe::egui::TextureId> {
        match &self.peek.as_ref()?.shown {
            Shown::Film(f) if matches!(f.player, Some(Plays::There(_))) => {
                f.texture.as_ref().map(Canvas::id)
            }
            _ => None,
        }
    }

    /// Whether something lies above the page.
    pub fn is_covered(&self) -> bool {
        self.dialog.is_some() || self.peek.is_some() || self.chooser.is_some()
    }

    /// Ends the preview for good, and waits for that. For the end of the app.
    pub(crate) fn end_preview(&mut self) -> impl Future<Output = ()> + Send + use<> {
        let player = self.peek.take().and_then(Peek::into_player);
        async move {
            if let Some(p) = player {
                let end = tokio::task::spawn_blocking(|| p.close());
                let _ = tokio::time::timeout(Duration::from_secs(3), end).await;
            }
        }
    }

    // Sound

    fn volume(&self) -> f64 {
        let saved = self.store.setting(VOLUME_KEY).ok().flatten();
        saved.and_then(|v| v.parse().ok()).unwrap_or(80.0)
    }
    fn set_volume(&mut self, volume: f64, keep: bool) {
        if let Some(Peek {
            shown: Shown::Film(f),
            ..
        }) = &mut self.peek
        {
            f.volume = volume;
            if let Some(p) = &f.player {
                p.set_volume(volume);
            }
        }
        if keep
            && let Err(e) = self
                .store
                .set_setting(VOLUME_KEY, Some(&volume.to_string()))
        {
            self.complain(e.to_string());
        }
    }

    // mpv

    fn mpv_folder(&self) -> std::path::PathBuf {
        self.data.join("mpv")
    }

    pub fn look_for_mpv(&mut self) {
        if self.is_headless() {
            self.mpv = match self.visitor() {
                Some(v) => {
                    v.say(&Say::GetMpv);
                    Found::Looking
                }
                None => Found::Missing(None),
            };
            return;
        }
        if matches!(self.mpv, Found::Looking) {
            return;
        }
        self.mpv = Found::Looking;
        let folder = self.mpv_folder();
        self.tasks.run(async move {
            // It is large, so reading it takes a moment.
            let look = move || {
                let places = mpv::places(&folder);
                (!places.is_empty()).then(|| Mpv::load(&places))
            };
            let r = tokio::task::spawn_blocking(look).await;
            move |s: &mut Self| {
                s.mpv = match r {
                    Ok(Some(Ok(m))) => Found::Ready(m),
                    Ok(Some(Err(MpvError::Missing))) => Found::Missing(None),
                    Ok(Some(Err(e))) => Found::Missing(Some(e.to_string())),
                    Ok(None) => Found::Missing(None),
                    Err(e) => Found::Missing(Some(e.to_string())),
                };
                s.peek_again();
            }
        });
    }

    /// Goes on with a file that waited for mpv.
    pub(crate) fn peek_again(&mut self) {
        if let Some(p) = &mut self.peek
            && p.kind().needs_mpv()
            && matches!(p.shown, Shown::NoMpv | Shown::Loading)
        {
            p.shown = Shown::Loading;
            let ticket = p.ticket;
            self.peek_load(ticket);
        }
    }

    pub fn install_mpv(&mut self) {
        if self.is_headless() {
            return self.get_mpv_there();
        }
        if self.mpv_progress.is_some() || matches!(self.phase, Phase::Locating) {
            return;
        }
        self.mpv_progress = Some((0, None));
        let (tasks, proxy, folder) = (self.tasks.clone(), self.proxy.clone(), self.mpv_folder());
        self.tasks.run(async move {
            let report = tasks.reporter(|s, done, total| s.mpv_progress = Some((done, total)));
            let r = mpv::install(&folder, &proxy, report).await;
            move |s: &mut Self| {
                s.mpv_progress = None;
                match r {
                    Ok(_) => s.look_for_mpv(),
                    Err(e) => s.mpv_failed(&e),
                }
            }
        });
    }
    fn mpv_failed(&mut self, e: &InstallError) {
        self.mpv = Found::Missing(Some(e.to_string()));
    }
}

enum Loaded {
    Picture(eframe::egui::ColorImage),
    Pages(Pages),
    Text(String, bool),
    /// For mpv, and how a photo must be turned.
    Address(String, Turn),
}

/// A key that was just pressed. Holding it down does not count, or the preview would flicker.
pub fn pressed(ctx: &Context, key: Key) -> bool {
    let held = |e: &Event| matches!(e, Event::Key { key: k, pressed: true, repeat: true, .. } if *k == key);
    ctx.input_mut(|i| {
        let held = i.events.iter().any(held);
        i.consume_key(Modifiers::NONE, key) && !held
    })
}

/// Must run before anything is drawn, so that Space does not press a button behind it.
pub fn keyboard(ctx: &Context, s: &mut State) {
    let Some(p) = &s.peek else { return };
    if s.dialog.is_some() || s.palette.is_some() {
        return;
    }
    let hit = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let side = p.side;
    if hit(Key::Escape) {
        s.peek = None;
        return;
    }
    // Walking through the buttons with Tab, whoever does that presses them with these keys.
    if ctx.memory(|m| m.focused().is_some()) {
        return;
    }
    if pressed(ctx, Key::Space) {
        return s.peek(side);
    }
    if hit(Key::Enter) {
        return s.peek_open();
    }
    for (key, by) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1)] {
        if hit(key) {
            s.peek_by(by);
        }
    }
    let by = f64::from(hit(Key::ArrowRight)) - f64::from(hit(Key::ArrowLeft));
    let toggle = pressed(ctx, Key::P);
    match s.peek.as_mut().map(|p| &mut p.shown) {
        Some(Shown::Film(f)) if !f.photo => {
            if by != 0.0 {
                f.skip(by * 5.0);
            }
            if toggle {
                f.toggle();
            }
        }
        Some(Shown::Pages(d)) if by != 0.0 => d.turn_by(by as isize),
        _ => {}
    }
}
