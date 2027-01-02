//! The windows of the widget and of its menu.
use super::{
    Action, Shared, face,
    lens::Pane,
    lock,
    look::{self, Ink},
    menu,
    options::Look,
    pen,
};
use crate::{backend::Tasks, desktop::wallpaper, state::State};
use eframe::egui::{
    Context, PointerButton, Pos2, Rect, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
    WindowLevel, pos2,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const TITLE: &str = "Remotarium widget";
const MENU_TITLE: &str = "Remotarium widget menu";
/// How often to look whether light or dark text is easier to read there.
const LOOK: Duration = Duration::from_secs(4);
/// How often to look whether the desktop got another picture.
const PICTURE: Duration = Duration::from_secs(10);

pub fn ids() -> [ViewportId; 2] {
    [TITLE, MENU_TITLE].map(ViewportId::from_hash_of)
}

fn builder(title: &str, size: Vec2, top: bool) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(title)
        .with_app_id(crate::desktop::entry::ID)
        .with_decorations(false)
        .with_transparent(true)
        .with_taskbar(false)
        .with_resizable(false)
        .with_has_shadow(false)
        .with_inner_size(size)
        .with_window_level(match top {
            true => WindowLevel::AlwaysOnTop,
            false => WindowLevel::AlwaysOnBottom,
        })
}

/// Opens what should be open. Whatever is not asked for here goes away.
pub fn show(ctx: &Context, s: &mut State) {
    if !s.widget.options.on || s.leaving {
        let mut shared = s.widget.shared();
        (shared.seen, shared.at, shared.menu) = (false, None, None);
        drop(shared);
        s.widget.first = None;
        return;
    }
    let first = *s.widget.first.get_or_insert_with(|| {
        let mut shared = lock(&s.widget.shared);
        shared.app_is_dark = ctx.global_style().visuals.dark_mode;
        let size = face::size(&shared.board, &shared.options);
        place(ctx, s.widget.options.place, size)
    });
    let [widget, its_menu] = ids();
    let (size, menu_at) = {
        let mut shared = s.widget.shared();
        let dark = ctx.global_style().visuals.dark_mode;
        if std::mem::replace(&mut shared.app_is_dark, dark) != dark {
            ctx.request_repaint_of(widget);
        }
        let size = face::size(&shared.board, &shared.options);
        let menu = shared
            .menu
            .map(|at| (at, menu::size(&shared.board, &shared.options)));
        (size, menu)
    };
    let (shared, tasks) = (s.widget.shared.clone(), s.tasks.clone());
    let look = builder(TITLE, size, s.widget.options.pinned)
        .with_active(false)
        .with_position(first);
    ctx.show_viewport_deferred(widget, look, move |ui, _| card(ui, &shared, &tasks));
    if let Some((at, size)) = menu_at {
        let (shared, tasks) = (s.widget.shared.clone(), s.tasks.clone());
        let look = builder(MENU_TITLE, size, true)
            .with_active(true)
            .with_position(points(ctx, at));
        ctx.show_viewport_deferred(its_menu, look, move |ui, _| choices(ui, &shared, &tasks));
    }
}

/// Pixels on Windows, where the main window may be on a screen of another scale. Points elsewhere.
fn points(ctx: &Context, at: [i32; 2]) -> Pos2 {
    let scale = if cfg!(windows) {
        ctx.pixels_per_point()
    } else {
        1.0
    };
    pos2(at[0] as f32, at[1] as f32) / scale
}

#[cfg(windows)]
fn place(ctx: &Context, at: Option<[i32; 2]>, size: Vec2) -> Pos2 {
    use crate::desktop::backdrop;
    let size = pixels(size, ctx.pixels_per_point());
    points(ctx, backdrop::start(at, size))
}
#[cfg(not(windows))]
fn place(ctx: &Context, at: Option<[i32; 2]>, size: Vec2) -> Pos2 {
    let screen = ctx.input(|i| i.viewport().monitor_size);
    let right = screen.map_or(40.0, |s| s.x - size.x - 24.0);
    match at {
        Some(at) => points(ctx, at),
        None => pos2(right, 48.0),
    }
}

#[cfg(windows)]
fn pixels(size: Vec2, scale: f32) -> [i32; 2] {
    [size.x, size.y].map(|n| (n * scale).round() as i32)
}

/// Makes the window of this frame one without a background. Returns its top left corner.
#[cfg(windows)]
fn settle(ui: &Ui, title: &str, shared: &Mutex<Shared>, size: Vec2) -> Option<[i32; 2]> {
    use crate::desktop::backdrop::{self, Level, Want};
    let window = backdrop::find(title)?;
    let scale = ui.pixels_per_point();
    let is_menu = title == MENU_TITLE;
    let size = pixels(size, scale);
    let mut s = lock(shared);
    let level = match (is_menu, s.options.pinned) {
        (true, _) => Level::Menu,
        (_, true) => Level::Top,
        (_, false) => Level::Bottom,
    };
    if s.clear {
        let round = if is_menu { menu::ROUND } else { pen::ROUND };
        let again = window.arrange(Want {
            size,
            radius: round * scale,
            // Text of a menu has to be easy to read.
            blur: is_menu || s.options.look == Look::Frosted,
            level,
        });
        if again && is_menu {
            window.focus();
        }
        if again {
            ui.ctx().request_repaint_after(Duration::from_millis(80));
        }
    }
    if is_menu {
        window.place(s.menu, size);
        // It does not always get the keyboard, and so can't rely on losing it.
        if window.pressed_elsewhere() {
            s.menu = None;
        }
        ui.ctx().request_repaint_after(Duration::from_millis(60));
        return None;
    }
    if s.at.is_none() {
        window.place(s.options.place, size);
        s.at = window.corner();
    } else if !ui.input(|i| i.pointer.primary_down()) {
        // It may have become larger.
        window.place(window.corner(), size);
    }
    if level == Level::Bottom {
        window.lower();
    }
    if s.clear && s.options.look.is_clear() {
        if s.looked.is_none_or(|l| l.elapsed() >= LOOK) {
            s.looked = Some(Instant::now());
            if let Some(light) = window.light() {
                s.behind = Some(look::is_bright(light, s.behind));
            }
        }
        ui.ctx().request_repaint_after(LOOK);
    }
    window.corner()
}
#[cfg(not(windows))]
fn settle(ui: &Ui, title: &str, shared: &Mutex<Shared>, _: Vec2) -> Option<[i32; 2]> {
    let _ = LOOK;
    if title == MENU_TITLE {
        return None;
    }
    let at = ui.input(|i| i.viewport().outer_rect)?.min;
    let at = [at.x as i32, at.y as i32];
    lock(shared).at.get_or_insert(at);
    Some(at)
}

#[cfg(windows)]
fn drag(_: &Ui) {
    if let Some(window) = crate::desktop::backdrop::find(TITLE) {
        window.drag();
    }
}
#[cfg(not(windows))]
fn drag(ui: &Ui) {
    ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
}

/// The desktop behind the widget, and the part of it that is there. `None` if the system itself
/// lets it through, or nobody knows what it is.
fn behind(
    ui: &Ui,
    shared: &Arc<Mutex<Shared>>,
    at: Option<[i32; 2]>,
    size: Vec2,
) -> Option<(Arc<Pane>, Rect)> {
    let mut s = lock(shared);
    let frosted = s.options.look == Look::Frosted;
    // Windows has a blur of its own.
    let wanted = s.clear && s.options.look.is_clear() && !(frosted && cfg!(windows));
    let Some([x, y]) = at.filter(|_| wanted) else {
        (s.pane, s.pane_looked) = (None, None);
        return None;
    };
    let scale = ui.pixels_per_point();
    let unit = if cfg!(windows) { 1.0 } else { scale };
    let (x, y) = (x as f32 * unit, y as f32 * unit);
    let size = size * scale;
    let middle = [(x + size.x / 2.0) as i32, (y + size.y / 2.0) as i32];
    let there = s.pane.clone().filter(|p| p.wallpaper.is_at(middle));
    let wait = match there.as_ref().is_some_and(|p| p.frosted == frosted) {
        true => PICTURE,
        false => Duration::from_secs(1),
    };
    if !s.pane_busy && s.pane_looked.is_none_or(|l| l.elapsed() >= wait) {
        (s.pane_busy, s.pane_looked) = (true, Some(Instant::now()));
        let old = s.pane.clone();
        let (shared, ctx) = (shared.clone(), ui.ctx().clone());
        std::thread::spawn(move || {
            let found = wallpaper::find(middle);
            let same = |o: &Arc<Pane>| o.frosted == frosted && Some(&o.wallpaper) == found.as_ref();
            let pane = match old {
                Some(old) if same(&old) => Some(old),
                _ => found.and_then(|w| Pane::new(&ctx, w, frosted).map(Arc::new)),
            };
            let mut s = lock(&shared);
            let before = std::mem::replace(&mut s.pane, pane);
            s.pane_busy = false;
            drop(s);
            ctx.request_repaint_of(ids()[0]);
            // The frame being drawn right now may still need it.
            std::thread::sleep(Duration::from_millis(300));
            drop(before);
        });
    }
    ui.ctx().request_repaint_after(PICTURE);
    let pane = there?;
    let part = pane.wallpaper.part([x, y], [size.x, size.y]);
    s.behind = Some(look::is_bright(pane.light(part), s.behind));
    Some((pane, part))
}

fn card(ui: &mut Ui, shared: &Arc<Mutex<Shared>>, tasks: &Tasks) {
    let (board, options, clear, app_is_dark) = {
        let mut s = lock(shared);
        s.seen = true;
        let clear = s.clear && s.options.look.is_clear();
        (s.board.clone(), s.options.clone(), clear, s.app_is_dark)
    };
    let size = face::size(&board, &options);
    let at = settle(ui, TITLE, shared, size);
    if let Some(at) = at {
        let mut s = lock(shared);
        let before = s.at.replace(at);
        let moved = before.is_some_and(|b| b != at);
        if moved && s.dragged.is_some() {
            s.dragged = Some(Instant::now());
        }
        drop(s);
        if moved {
            tasks.send(move |s: &mut State| s.widget_moved(at));
        }
    }
    let pane = behind(ui, shared, at, size);
    let (behind, dragged) = {
        let s = lock(shared);
        (s.behind, s.dragged)
    };
    let ink = Ink::of(options.look, app_is_dark, behind);
    if let Some((pane, part)) = pane {
        let rect = Rect::from_min_size(ui.max_rect().min, size);
        pane.show(ui.painter(), rect, pen::ROUND, part, ink);
        // What is behind it changes all the time, and nobody tells us.
        match dragged.map(|d| d.elapsed()) {
            Some(d) if d < Duration::from_secs(1) => ui.ctx().request_repaint(),
            Some(d) if d < Duration::from_secs(20) => {
                ui.ctx().request_repaint_after(Duration::from_millis(50));
            }
            _ => {}
        }
    }
    let mut did = vec![];
    face::show(ui, &board, &options, ink, clear, &mut did);
    if ui.input(|i| i.viewport().close_requested()) {
        did.push(Action::Close);
    }
    for action in did {
        match action {
            Action::Drag => {
                lock(shared).dragged = Some(Instant::now());
                drag(ui);
                ui.ctx().request_repaint();
            }
            Action::Menu(p) => {
                let scale = if cfg!(windows) {
                    ui.pixels_per_point()
                } else {
                    1.0
                };
                let [x, y] = at.unwrap_or_default();
                let mut s = lock(shared);
                s.menu = Some([x + (p.x * scale) as i32, y + (p.y * scale) as i32]);
                s.menu_used = false;
                drop(s);
                // Opens it.
                tasks.send(|_| {});
            }
            action => tasks.send(move |s: &mut State| s.widget_did(action)),
        }
    }
}

fn choices(ui: &mut Ui, shared: &Arc<Mutex<Shared>>, tasks: &Tasks) {
    let (board, options, app_is_dark, behind, clear) = {
        let s = lock(shared);
        let clear = s.clear && s.options.look.is_clear();
        let (board, options) = (s.board.clone(), s.options.clone());
        (board, options, s.app_is_dark, s.behind, clear)
    };
    settle(ui, MENU_TITLE, shared, menu::size(&board, &options));
    let ink = Ink::of(options.look, app_is_dark, behind);
    let chosen = menu::show(ui, &board, &options, ink, clear);
    let focused = ui.input(|i| i.viewport().focused) == Some(true);
    let mut s = lock(shared);
    let left =
        s.menu_used && !focused && !ui.input(|i| i.pointer.button_down(PointerButton::Primary));
    s.menu_used |= focused;
    if chosen.is_some() || left || s.menu.is_none() {
        s.menu = None;
        tasks.send(|_| {});
    }
    drop(s);
    if let Some(Some(action)) = chosen {
        tasks.send(move |s: &mut State| s.widget_did(action));
    }
}

impl State {
    /// Saved a little later, when it rests.
    fn widget_moved(&mut self, at: [i32; 2]) {
        self.widget.options.place = Some(at);
        self.widget.moved = Some(Instant::now());
        self.widget.shared().looked = None;
    }

    /// A hidden app draws nothing by itself, and so would never open the widget.
    pub fn wake_widget(&self) {
        let waits = self.hidden && self.widget.options.on && !self.leaving;
        if waits && !self.widget.shared().seen {
            self.tasks
                .window([ViewportCommand::RequestPaintWhileHidden]);
        }
    }
}
