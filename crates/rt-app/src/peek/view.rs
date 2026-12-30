//! The window of the preview.
use super::{
    Found, Peek, Shown,
    film::{Film, clock},
    page::Pages,
    picture::{paint, place as fit},
};
use crate::widgets::loader;
use crate::{
    format, motion,
    screens::shell::{primary_button, progress},
    state::{State, sentence},
    theme::{ROUND, Tokens, regular, semibold},
    widgets::glass::round_button,
};
use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, CursorIcon, Frame, Id, Label, Layout, Margin,
    Modal, Rect, Response, RichText, ScrollArea, Sense, Shadow, Ui, UiBuilder, Vec2, WidgetInfo,
    pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::peek::Kind;
use std::cmp::Ordering;

const HEAD: f32 = 56.0;
const FOOT: f32 = 40.0;
const CONTROLS: f32 = 48.0;
const SIDE: f32 = 18.0;

/// Something the person asked for. Collected while drawing, done afterwards.
enum Act {
    Close,
    Open,
    Toggle,
    Seek(f64),
    Volume(f64, bool),
    Turn(isize),
    Install,
    Look,
    Copy,
}

/// What is seen, to tell where the next thing comes from.
#[derive(Clone, PartialEq)]
struct Look {
    row: usize,
    name: String,
    page: usize,
    waits: bool,
}

impl Look {
    /// Files are below each other in their list, and pages next to each other.
    fn way(&self, new: &Self) -> Vec2 {
        let side = |a: usize, b: usize| match a.cmp(&b) {
            Ordering::Less => 26.0,
            Ordering::Equal => 0.0,
            Ordering::Greater => -26.0,
        };
        match self.name == new.name {
            true => vec2(side(self.page, new.page), 0.0),
            false => vec2(0.0, side(self.row, new.row)),
        }
    }
}

pub fn show(ctx: &Context, s: &mut State) {
    if s.peek.is_none() {
        return;
    }
    let t = if ctx.style_of(ctx.theme()).visuals.dark_mode {
        Tokens::DARK
    } else {
        Tokens::LIGHT
    };
    let around = ctx.content_rect();
    let size = vec2(
        (around.width() - 80.0).min(1500.0),
        (around.height() - 90.0).min(1100.0),
    );
    let pixels = ctx.pixels_per_point();
    let has_controls = |p: &Peek| match &p.shown {
        Shown::Film(f) => !f.photo && f.now.error.is_none(),
        Shown::Pages(d) => d.count > 1,
        _ => false,
    };
    let controls = s.peek.as_ref().is_some_and(has_controls);
    let inside = vec2(
        size.x,
        size.y - HEAD - FOOT - if controls { CONTROLS } else { 0.0 },
    );
    s.peek_room = [inside.x, inside.y].map(|n| (n * pixels).max(1.0) as usize);
    let (place, room) = (s.peek_place(), s.peek_room);
    let mut width = None;
    let command = s.mpv_command();
    let (mpv, getting) = (&s.mpv, s.mpv_progress);
    let Some(p) = &mut s.peek else { return };
    if let Shown::Film(f) = &mut p.shown {
        f.update(ctx, room);
    }
    let picture = match &p.shown {
        Shown::Picture(i) => Some(&i.texture),
        Shown::Film(f) => f.texture.as_ref(),
        Shown::Pages(d) => d.texture.as_ref(),
        _ => None,
    };
    if let Some(picture) = picture {
        motion::keep(ctx, picture);
    }
    let (page, waits) = match &p.shown {
        Shown::Loading => (0, true),
        Shown::Pages(d) => (d.page, d.error.is_none() && !d.is_current()),
        _ => (0, false),
    };
    let now = Look {
        row: place.map_or(0, |p| p.0),
        name: p.name.clone(),
        page,
        waits,
    };
    let frame = Frame::new()
        .fill(t.panel)
        .stroke((1.0, t.line))
        .corner_radius(ROUND)
        .shadow(Shadow {
            offset: [0, 16],
            blur: 48,
            spread: 0,
            color: Color32::from_black_alpha(110),
        });
    let mut todo = None;
    let modal = Modal::new(Id::unique("preview")).frame(frame);
    let modal = modal.show(ctx, |ui| {
        let (all, _) = ui.allocate_exact_size(size, Sense::hover());
        let (head, rest) = all.split_top_bottom_at_y(all.top() + HEAD);
        let (rest, foot) = rest.split_top_bottom_at_y(rest.bottom() - FOOT);
        let (middle, bar) = rest.split_top_bottom_at_y(rest.top() + inside.y);
        let at = |rect: Rect| UiBuilder::new().max_rect(rect);
        let row = Layout::left_to_right(Align::Center);
        let line = |rect: Rect| at(rect.shrink2(vec2(SIDE, 0.0))).layout(row);
        ui.scope_builder(line(head), |ui| header(ui, t, p, place, &mut todo));
        ui.painter().rect_filled(middle, 0.0, t.bg);
        ui.scope_builder(at(middle), |ui| {
            ui.set_clip_rect(middle.intersect(ui.clip_rect()));
            let id = Id::unique("previewed");
            motion::swap(ui, id, &now, waits, Look::way, |ui| match &mut p.shown {
                Shown::Loading => loader::wide(ui, loader::Kind::Swirl, "Loading…"),
                Shown::Nothing(why) => says(ui, t, why, Some(glyph(p.is_dir, &p.name))),
                Shown::NoMpv => no_mpv(ui, t, mpv, getting, command.as_deref(), &mut todo),
                Shown::Picture(i) => {
                    let size = i.texture.resolution_vec2() / pixels;
                    let rect = fit(size, middle.shrink(1.0), false);
                    paint(ui.painter(), i.texture.id(), rect, Default::default());
                    named(ui, rect, "Picture");
                }
                Shown::Film(f) => film(ui, t, f, &mut todo),
                Shown::Pages(d) => width = Some(pages(ui, t, d, pixels)),
                Shown::Text { text, .. } => words(ui, text),
            });
        });
        if controls {
            ui.scope_builder(line(bar), |ui| match &mut p.shown {
                Shown::Film(f) => player(ui, t, f, &mut todo),
                Shown::Pages(d) => leaf(ui, d, &mut todo),
                _ => {}
            });
        }
        ui.scope_builder(line(foot), |ui| footer(ui, t, p));
    });
    if modal.backdrop_response.clicked() {
        todo = Some(Act::Close);
    }
    if let Some(width) = width {
        s.draw_page(width);
    }
    match todo {
        None => {}
        Some(Act::Close) => s.peek = None,
        Some(Act::Open) => s.peek_open(),
        Some(Act::Volume(v, keep)) => s.set_volume(v, keep),
        Some(Act::Install) => s.install_mpv(),
        Some(Act::Look) => s.look_for_mpv(),
        Some(Act::Copy) => s.tasks.copy_text(command.unwrap_or_default()),
        Some(act) => match s.peek.as_mut().map(|p| &mut p.shown) {
            Some(Shown::Film(f)) => match act {
                Act::Seek(to) => f.seek(to),
                _ => f.toggle(),
            },
            Some(Shown::Pages(d)) => {
                if let Act::Turn(by) = act {
                    d.turn_by(by);
                }
            }
            _ => {}
        },
    }
}

fn header(ui: &mut Ui, t: Tokens, p: &Peek, place: Option<(usize, usize)>, todo: &mut Option<Act>) {
    ui.label(
        RichText::new(glyph(p.is_dir, &p.name))
            .size(20.0)
            .color(t.muted),
    );
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if round_button(ui, icon::X, 32.0, "Close").clicked() {
            *todo = Some(Act::Close);
        }
        if p.kind().plays() && !p.is_dir {
            ui.spacing_mut().interact_size.y = 32.0;
            ui.spacing_mut().button_padding.y = 5.0;
            if ui.button("Open in player").clicked() {
                *todo = Some(Act::Open);
            }
        }
        if let Some((at, all)) = place {
            let text = format!("{at} of {all}");
            ui.label(RichText::new(text).font(regular(13.0)).color(t.muted));
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let name = RichText::new(&p.name).font(semibold(15.0));
            ui.add(Label::new(name).truncate());
        });
    });
}

fn footer(ui: &mut Ui, t: Tokens, p: &Peek) {
    let mut facts = vec![];
    if !p.is_dir && p.size >= 0 {
        facts.push(format::size(p.size));
    }
    facts.extend(p.time.map(format::date));
    match &p.shown {
        Shown::Film(f) => {
            let size = f.size().filter(|_| f.texture.is_some());
            facts.extend(size.map(|s| format!("{} × {}", s.x, s.y)));
        }
        Shown::Text { cut: true, .. } => facts.push("only the start is shown".into()),
        _ => {}
    }
    let text = RichText::new(facts.join(", ")).font(regular(13.0));
    ui.label(text.color(t.muted));
}

fn glyph(is_dir: bool, name: &str) -> &'static str {
    match rt_core::peek::kind(name) {
        _ if is_dir => icon::FOLDER,
        Kind::Picture | Kind::Photo => icon::IMAGE,
        Kind::Film => icon::FILM_STRIP,
        Kind::Song => icon::MUSIC_NOTES,
        Kind::Pdf => icon::FILE_PDF,
        Kind::Text => icon::FILE_TEXT,
        _ => icon::FILE,
    }
}

/// In the middle of what is left.
fn centered(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui)) {
    ui.add_space((ui.available_height() - height).max(0.0) / 2.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(440.0);
        add(ui);
    });
}

fn says(ui: &mut Ui, t: Tokens, text: &str, glyph: Option<&str>) {
    centered(ui, 100.0, |ui| {
        if let Some(g) = glyph {
            ui.label(RichText::new(g).size(52.0).color(t.muted));
            ui.add_space(8.0);
        }
        ui.label(RichText::new(text).color(t.muted));
    });
}

fn no_mpv(
    ui: &mut Ui,
    t: Tokens,
    mpv: &Found,
    getting: Option<(u64, Option<u64>)>,
    command: Option<&str>,
    todo: &mut Option<Act>,
) {
    centered(ui, 190.0, |ui| {
        ui.label(RichText::new(icon::PLAY_CIRCLE).size(52.0).color(t.muted));
        ui.add_space(8.0);
        ui.label(RichText::new("This needs mpv").font(semibold(17.0)));
        let text = "mpv is a free player. Remotarium uses it for films, music and new kinds of \
                    photos, such as HEIC.";
        ui.label(RichText::new(text).color(t.muted));
        ui.add_space(10.0);
        if let Some((done, total)) = getting {
            let part = total.map_or(0.0, |n| done as f32 / n.max(1) as f32);
            ui.visuals_mut().extreme_bg_color = t.track;
            progress(ui, part, 260.0);
            ui.add_space(4.0);
            let done = format::size(done as i64);
            let text = match total {
                Some(n) => format!("{done} of {}", format::size(n as i64)),
                None => done,
            };
            ui.label(RichText::new(text).font(regular(13.0)).color(t.muted));
            return;
        }
        if let Found::Missing(Some(why)) = mpv {
            ui.label(RichText::new(sentence(why)).color(t.danger));
            ui.add_space(6.0);
        }
        let Some(command) = command else {
            if primary_button(ui, "Get mpv (56 MB)").clicked() {
                *todo = Some(Act::Install);
            }
            return;
        };
        ui.label(RichText::new(command).monospace());
        ui.add_space(6.0);
        if ui.button("Copy command").clicked() {
            *todo = Some(Act::Copy);
        }
        if ui.button("Look again").clicked() {
            *todo = Some(Act::Look);
        }
    });
}

/// Tells people who can't see the screen what is there.
fn named(ui: &Ui, rect: Rect, name: &str) -> Response {
    let r = ui.interact(rect, ui.scope_id().with("shown"), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, name));
    r
}

fn film(ui: &mut Ui, t: Tokens, f: &Film, todo: &mut Option<Act>) {
    let all = ui.max_rect();
    if let Some(e) = &f.now.error {
        return says(ui, t, &sentence(e), Some(icon::FILE_X));
    }
    if f.is_empty() {
        let why = "The file is damaged, or of a kind that mpv can't show.";
        return says(ui, t, why, Some(icon::FILE_X));
    }
    if let (Some(texture), Some(size)) = (&f.texture, f.size()) {
        // A film fills the room, and a small photo stays sharp.
        let pixels = ui.ctx().pixels_per_point();
        let rect = fit(size / pixels, all, !f.photo);
        paint(ui.painter(), texture.id(), rect, f.turn());
        let what = if f.photo { "Picture" } else { "Film" };
        if named(ui, rect, what).clicked() && !f.photo {
            *todo = Some(Act::Toggle);
        }
    } else if f.now.opened && f.now.length.is_some() && !f.photo {
        centered(ui, 96.0, |ui| {
            ui.label(RichText::new(icon::MUSIC_NOTES).size(80.0).color(t.muted));
        });
    } else {
        loader::wide(ui, loader::Kind::Swirl, "Loading…");
    }
    if f.now.waiting {
        let at = all.center_bottom() - vec2(0.0, 24.0);
        let font = regular(13.0);
        let words = ui
            .painter()
            .layout_no_wrap("Waiting for more…".into(), font, t.text);
        let rect = Rect::from_center_size(at, words.size() + vec2(24.0, 10.0));
        ui.painter().rect_filled(rect, rect.height() / 2.0, t.panel);
        ui.painter()
            .galley(rect.min + vec2(12.0, 5.0), words, t.text);
    }
}

fn player(ui: &mut Ui, t: Tokens, f: &mut Film, todo: &mut Option<Act>) {
    let (glyph, tip) = match f.is_playing() {
        true => (icon::PAUSE, "Pause"),
        false => (icon::PLAY, "Play"),
    };
    if round_button(ui, glyph, 34.0, tip).clicked() {
        *todo = Some(Act::Toggle);
    }
    let time = |ui: &mut Ui, seconds: f64| {
        let text = RichText::new(clock(seconds)).font(regular(13.0));
        ui.add_sized([46.0, 20.0], Label::new(text.color(t.muted)));
    };
    let length = f.now.length.unwrap_or(0.0);
    time(ui, f.drag.unwrap_or(f.now.at));
    let sound = 46.0 + 18.0 + 90.0 + 3.0 * ui.spacing().item_spacing.x;
    let part = (f.now.at / length.max(0.001)) as f32;
    let wide = (ui.available_width() - sound).max(40.0);
    let (r, to) = slide(ui, t, "Time", wide, part);
    if let Some(to) = to {
        f.drag = Some(f64::from(to) * length);
    }
    // Only the place where it is let go counts, as every jump asks the remote for data.
    if !r.is_pointer_button_down_on()
        && let Some(to) = f.drag.take()
    {
        f.now.at = to;
        *todo = Some(Act::Seek(to));
    }
    time(ui, length);
    let now = f.volume;
    let glyph = match now {
        n if n < 1.0 => icon::SPEAKER_X,
        n if n < 50.0 => icon::SPEAKER_LOW,
        _ => icon::SPEAKER_HIGH,
    };
    ui.label(RichText::new(glyph).size(18.0).color(t.muted));
    let (r, to) = slide(ui, t, "Volume", 90.0, (now / 100.0) as f32);
    if let Some(to) = to {
        *todo = Some(Act::Volume(f64::from(to * 100.0).round(), false));
    } else if r.drag_stopped() || r.clicked() {
        *todo = Some(Act::Volume(now, true));
    }
}

/// A bar with a knob. Gives the part that the person points at while holding the button.
fn slide(ui: &mut Ui, t: Tokens, name: &str, width: f32, part: f32) -> (Response, Option<f32>) {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click_and_drag());
    let line = Rect::from_center_size(rect.center(), vec2(rect.width() - 12.0, 5.0));
    let held = r.is_pointer_button_down_on();
    let to = r.interact_pointer_pos().filter(|_| held);
    let to = to.map(|p| ((p.x - line.left()) / line.width()).clamp(0.0, 1.0));
    let part = to.unwrap_or(part).clamp(0.0, 1.0);
    r.widget_info(|| WidgetInfo::slider(true, f64::from(part * 100.0), name));
    let p = ui.painter();
    p.rect_filled(line, CornerRadius::same(3), t.track);
    let knob = pos2(line.left() + line.width() * part, line.center().y);
    let filled = line.with_max_x(knob.x);
    p.rect_filled(filled, CornerRadius::same(3), t.accent);
    let size = if held || r.hovered() || r.has_focus() {
        7.5
    } else {
        6.0
    };
    p.circle_filled(knob, size, t.text);
    (r.on_hover_cursor(CursorIcon::PointingHand), to)
}

/// Gives the width in pixels that a page should be drawn in.
fn pages(ui: &mut Ui, t: Tokens, d: &Pages, pixels: f32) -> usize {
    let width = (ui.max_rect().width() - 60.0).min(900.0);
    let size = d.size(width);
    let texture = d.texture.as_ref().filter(|_| d.is_current());
    if let Some(e) = &d.error {
        says(ui, t, e, Some(icon::FILE_X));
    } else if let Some(texture) = texture {
        let area = ScrollArea::vertical().id_salt(("page", d.page));
        area.auto_shrink(false).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(14.0);
                let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
                r.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, "Page"));
                paint(ui.painter(), texture.id(), rect, Default::default());
                ui.painter()
                    .rect_stroke(rect, 0.0, (1.0, t.line), egui::StrokeKind::Outside);
                ui.add_space(14.0);
            });
        });
    } else {
        loader::wide(ui, loader::Kind::Swirl, "Loading…");
    }
    (size.x * pixels) as usize
}

fn leaf(ui: &mut Ui, d: &Pages, todo: &mut Option<Act>) {
    let row = Vec2::new(210.0, CONTROLS);
    ui.add_space((ui.available_width() - row.x).max(0.0) / 2.0);
    let mut turn = |ui: &mut Ui, on: bool, glyph: &str, tip: &str, by: isize| {
        ui.add_enabled_ui(on, |ui| {
            if round_button(ui, glyph, 34.0, tip).clicked() {
                *todo = Some(Act::Turn(by));
            }
        });
    };
    turn(ui, d.page > 0, icon::CARET_LEFT, "Page before", -1);
    let text = format!("Page {} of {}", d.page + 1, d.count);
    ui.add_sized([118.0, 20.0], Label::new(text));
    let more = d.page + 1 < d.count;
    turn(ui, more, icon::CARET_RIGHT, "Next page", 1);
}

fn words(ui: &mut Ui, text: &str) {
    let area = ScrollArea::vertical().auto_shrink(false);
    area.show(ui, |ui| {
        let around = Frame::new().inner_margin(Margin::symmetric(SIDE as i8 + 6, 16));
        around.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(text).monospace()).wrap());
        });
    });
}
