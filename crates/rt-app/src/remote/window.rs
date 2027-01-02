//! The window that shows the interface of another computer.
use super::{
    client::{Session, Status},
    wire::Ask,
};
use crate::{
    format,
    screens::{frame, shell::primary_button},
    state::{State, sentence},
    theme::{ROUND, Tokens, regular, semibold},
    widgets::loader,
};
use eframe::egui::{
    Align2, CentralPanel, Color32, ColorImage, Context, Event, Frame, Id, OpenUrl, OutputCommand,
    RawInput, Rect, RichText, Ui, UiBuilder, ViewportBuilder, ViewportCommand, ViewportId,
    ViewportInfo, vec2,
};
use std::{path::PathBuf, sync::Arc};

/// What was told last, besides what happens at one moment.
#[derive(Clone, PartialEq)]
struct Steady {
    rect: Option<Rect>,
    scale: Option<f32>,
    focused: bool,
    maximized: Option<bool>,
    minimized: Option<bool>,
    dark: Option<bool>,
    hovering: usize,
}

/// Keeps a window open for everything that should be. Whatever is not asked for here goes away.
pub fn show(ctx: &Context, s: &State) {
    if s.leaving {
        return;
    }
    for session in &s.links.open {
        let look = ViewportBuilder::default()
            .with_title(format!("{} – Remotarium", session.name))
            .with_decorations(!frame::OWN)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 560.0]);
        #[cfg(windows)]
        let look = look.with_drag_and_drop(true);
        let session = session.clone();
        let window = session.window;
        ctx.show_viewport_deferred(window, look, move |ui, _| page(ui, &session));
    }
}

/// What is in that window.
pub fn page(ui: &mut Ui, s: &Arc<Session>) {
    if ui.input(|i| i.viewport().close_requested()) {
        return close(s);
    }
    let arrived = receive(ui, s);
    let shared = s.lock();
    let ctx = ui.ctx().clone();
    let film = shared.around.film;
    let film = film.zip(shared.film.as_ref().and_then(|f| f.texture(&ctx)));
    let on = matches!(shared.status, Status::On);
    let t = Tokens::of(ui);
    ui.painter().rect_filled(ctx.content_rect(), 0, t.bg);
    let empty = shared.viewer.is_empty();
    if !empty {
        shared.viewer.paint(ui, film);
    }
    if on && !empty {
        ctx.set_cursor_icon(shared.around.cursor);
        if let Some(ime) = shared.around.ime {
            ctx.output_mut(|o| o.ime = Some(ime));
        }
    }
    let sending = shared.sending;
    let over = match (&shared.status, empty) {
        (Status::On, false) => None,
        (Status::On | Status::Connecting, true) => {
            Some((format!("Connecting to {}…", s.name), String::new(), None))
        }
        (Status::Connecting, false) => {
            let text = format!("Connecting to {} again…", s.name);
            Some((text, "It goes on with its work.".into(), None))
        }
        (Status::Elsewhere(who), _) => Some((
            format!("Opened on {who}"),
            format!("{} shows its window on one device at a time.", s.name),
            Some("Use it here"),
        )),
        (Status::Lost(e), _) => Some((
            format!("No connection to {}", s.name),
            format!(
                "{}. This window tries again by itself.",
                sentence(&e.to_string()).trim_end_matches('.')
            ),
            Some("Try now"),
        )),
        (Status::Failed(e), _) => Some((
            format!("{} can't be shown", s.name),
            sentence(&e.to_string()),
            Some("Try again"),
        )),
    };
    drop(shared);
    if arrived {
        s.lock().waits = false;
        s.say(Ask::Seen);
    }
    if let Some((title, text, button)) = over {
        cover(ui, s, !empty, &title, &text, button);
    }
    if on {
        tell(ui, s, !empty);
    }
    if let Some((done, total)) = sending {
        progress(ui, t, done, total);
    }
}

fn close(s: &Arc<Session>) {
    let id = s.id;
    s.tasks.send(move |s: &mut State| s.close_session(id));
}

/// Takes over the pictures that came since the last time. Returns whether there were any.
fn receive(ui: &Ui, s: &Arc<Session>) -> bool {
    let mut shared = s.lock();
    let arrived = std::mem::take(&mut shared.arrived);
    let any = !arrived.is_empty();
    for message in arrived {
        if std::mem::take(&mut shared.fresh) {
            shared.viewer = Default::default();
        }
        let Ok(around) = shared.viewer.receive(ui.ctx(), &message) else {
            // Nothing after it would fit either. A new conversation starts from nothing.
            if let Some(link) = &shared.link {
                link.close();
            }
            return false;
        };
        for c in &around.commands {
            command(ui.ctx(), s, c.clone());
        }
        for c in &around.window {
            match c {
                ViewportCommand::Close => close(s),
                c if is_fine(c) => ui.ctx().send_viewport_cmd(c.clone()),
                _ => {}
            }
        }
        shared.around = around;
        shared.pictures += 1;
    }
    any
}

/// What another computer may do with this window. The rest is for one of its own.
fn is_fine(c: &ViewportCommand) -> bool {
    use ViewportCommand as C;
    matches!(
        c,
        C::StartDrag
            | C::BeginResize(_)
            | C::Maximized(_)
            | C::Minimized(_)
            | C::Focus
            | C::RequestUserAttention(_)
    )
}

fn is_whole(image: &ColorImage) -> bool {
    let [w, h] = image.resolution();
    w > 0 && h > 0 && w.checked_mul(h) == Some(image.pixels().len())
}

fn command(ctx: &Context, s: &Arc<Session>, c: OutputCommand) {
    match c {
        OutputCommand::OpenUrl(OpenUrl { url, .. }) => {
            // It waits for the lock that is held here.
            let s = s.clone();
            s.tasks
                .clone()
                .send(move |state: &mut State| s.open_page(state, url));
        }
        OutputCommand::CopyText(text) => ctx.copy_text(text),
        OutputCommand::CopyImage(image) if is_whole(&image) => ctx.copy_image(image),
        _ => {}
    }
}

/// Tells the other computer what the person did here. It draws nothing before it knows the size of
/// the window. `sees` is whether the person had a picture to do something with.
fn tell(ui: &Ui, s: &Arc<Session>, sees: bool) {
    let mut raw = ui.input(|i| i.raw.clone());
    let files: Vec<PathBuf> = raw
        .dropped_files
        .drain(..)
        .map(|f| f.path().into())
        .collect();
    if !sees {
        raw.events.clear();
    } else if !files.is_empty() {
        s.send_files(files);
    }
    let did = |e: &Event| {
        matches!(
            e,
            Event::PointerButton { pressed: true, .. } | Event::Key { pressed: true, .. }
        )
    };
    if raw.events.iter().any(did) {
        s.touch();
    }
    let raw = translate(ui, raw);
    let info = &raw.viewports[&ViewportId::ROOT];
    let now = Steady {
        rect: raw.screen_rect,
        scale: info.native_pixels_per_point,
        focused: raw.focused,
        maximized: info.maximized,
        minimized: info.minimized,
        dark: raw.system_theme.map(|t| t == eframe::egui::Theme::Dark),
        hovering: raw.hovered_files.len(),
    };
    // Each connection starts with everything.
    let id = Id::unique(("told", s.id, s.lock().talks));
    let last = ui.data_mut(|d| d.get_temp::<Steady>(id));
    if raw.events.is_empty() && last.as_ref() == Some(&now) {
        return;
    }
    ui.data_mut(|d| d.insert_temp(id, now));
    s.say(Ask::Input(Box::new(raw)));
}

/// What happened in this window, as if it were the only one.
fn translate(ui: &Ui, mut raw: RawInput) -> RawInput {
    let info = raw.viewports.remove(&raw.viewport_id).unwrap_or_default();
    let info = ViewportInfo {
        parent: None,
        title: None,
        events: vec![],
        native_pixels_per_point: Some(ui.pixels_per_point()),
        ..info
    };
    raw.viewport_id = ViewportId::ROOT;
    raw.viewports = [(ViewportId::ROOT, info)].into_iter().collect();
    raw.screen_rect = Some(ui.ctx().viewport_rect());
    // Paths of this computer mean nothing there.
    for f in &mut raw.hovered_files {
        f.path = None;
    }
    raw
}

/// A message over the last picture, with a window frame of our own.
fn cover(ui: &mut Ui, s: &Arc<Session>, dim: bool, title: &str, text: &str, button: Option<&str>) {
    let t = Tokens::of(ui);
    let whole = ui.ctx().content_rect();
    // The picture has buttons there, too.
    if let Some(corner) = frame::corner(ui.ctx()).filter(|_| dim) {
        ui.painter().rect_filled(corner, 0, t.bg);
    }
    let shade = if dim { 170 } else { 255 };
    let [r, g, b, _] = t.bg.to_array();
    let shade = Color32::from_rgba_unmultiplied(r, g, b, shade);
    ui.painter().rect_filled(whole, 0, shade);
    CentralPanel::default().frame(Frame::new()).show(ui, |ui| {
        frame::title_bar(ui, false, |ui| {
            // The last picture has a name there.
            if !dim {
                frame::name(ui, Some(&s.name));
            }
        });
        let room = Rect::from_center_size(whole.center(), vec2(460.0, 220.0));
        ui.scope_builder(UiBuilder::new().max_rect(room), |ui| {
            let mut card = Frame::new().inner_margin(24.0);
            if dim {
                card = card
                    .fill(t.panel)
                    .stroke((1.0, t.line))
                    .corner_radius(ROUND);
            }
            card.show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(title).font(semibold(19.0)));
                    if !text.is_empty() {
                        ui.add_space(6.0);
                        ui.label(RichText::new(text).color(t.muted));
                    }
                    ui.add_space(14.0);
                    match button {
                        Some(b) => {
                            if primary_button(ui, b).clicked() {
                                s.again.notify_one();
                            }
                        }
                        None => drop(loader::small(ui, loader::Kind::Dots)),
                    }
                });
            });
        });
    });
    frame::edges(ui.ctx());
}

/// How far files are that go to the other computer.
fn progress(ui: &Ui, t: Tokens, done: u64, total: u64) {
    let whole = ui.ctx().content_rect();
    let rect = Rect::from_center_size(whole.center_bottom() - vec2(0.0, 44.0), vec2(300.0, 40.0));
    let p = ui.painter();
    p.rect(
        rect,
        20,
        t.panel,
        (1.0, t.line),
        eframe::egui::StrokeKind::Inside,
    );
    let part = done as f32 / total.max(1) as f32;
    let mut bar = rect.shrink2(vec2(20.0, 8.0));
    bar.min.y = bar.max.y - 3.0;
    p.rect_filled(bar, 2, t.raised);
    bar.max.x = bar.min.x + bar.width() * part.clamp(0.0, 1.0);
    p.rect_filled(bar, 2, t.accent);
    let size = |n: u64| format::size(i64::try_from(n).unwrap_or(i64::MAX));
    let text = format!("Sending {} of {}", size(done), size(total));
    let at = rect.center() - vec2(0.0, 5.0);
    p.text(at, Align2::CENTER_CENTER, text, regular(12.5), t.text);
}
