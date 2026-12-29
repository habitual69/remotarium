//! Surfaces and small controls that all screens share.
use crate::{
    motion::{self, fade},
    theme::{CONTROL, EDGE, ROUND, Tokens, display, regular, semibold},
};
use eframe::egui::{
    self, Align, Align2, Color32, Label, Layout, Mesh, Painter, Pos2, Rect, Response, RichText,
    Sense, Shape, Ui, WidgetText,
    collapsing_header::CollapsingState,
    epaint::{PathShape, PathStroke},
    lerp, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::f32::consts::FRAC_PI_2;

/// Points around a box with round corners, clockwise from its top left.
fn outline(rect: Rect, radius: f32) -> Vec<Pos2> {
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let inner = rect.shrink(r);
    let corners = [
        (inner.left_top(), 2.0),
        (inner.right_top(), 3.0),
        (inner.right_bottom(), 0.0),
        (inner.left_bottom(), 1.0),
    ];
    let steps = (r / 2.0).ceil().clamp(3.0, 12.0) as usize;
    let mut all = vec![];
    for (center, turn) in corners {
        for i in 0..=steps {
            let a = (turn + i as f32 / steps as f32) * FRAC_PI_2;
            all.push(center + r * vec2(a.cos(), a.sin()));
        }
    }
    all
}

/// A surface that catches some light at its top left.
pub fn glass(p: &Painter, t: Tokens, rect: Rect, radius: f32, fill: Color32) {
    p.add(surface(t, rect, radius, fill));
}

fn surface(t: Tokens, rect: Rect, radius: f32, fill: Color32) -> Shape {
    let whole = Shape::rect_filled(rect, radius, fill);
    let points = outline(rect.shrink(0.5), radius);
    // A little lighter at the top.
    let light = t.shine.gamma_multiply(0.16);
    let mut mesh = Mesh::default();
    for q in &points {
        let down = ((q.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        mesh.colored_vertex(*q, light.gamma_multiply(1.0 - down));
    }
    for i in 2..points.len() as u32 {
        mesh.add_triangle(0, i - 1, i);
    }
    Shape::Vec(vec![whole, Shape::mesh(mesh), edge(t, rect, radius)])
}

/// A thin line around a surface that is lighter at its top left.
pub fn edge(t: Tokens, rect: Rect, radius: f32) -> Shape {
    let points = outline(rect.shrink(0.5), radius);
    let edge = PathStroke::new_uv(1.0, move |r, at| {
        let across = (at.x - r.left()) / r.width().max(1.0);
        let down = (at.y - r.top()) / r.height().max(1.0);
        let shade = ((across + down) * 0.9).clamp(0.0, 1.0);
        t.shine.lerp_to_gamma(t.line, shade)
    });
    let edge = PathShape::closed_line(points, edge);
    edge.into()
}

/// Diagonal lines inside a box with round corners.
pub fn hatch(p: &Painter, rect: Rect, radius: f32, gap: f32, line: (f32, Color32)) {
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let inner = rect.shrink(r);
    let inside = |q: Pos2| rect.contains(q) && q.distance(q.clamp(inner.min, inner.max)) <= r;
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        // From the bottom up to the right.
        let at = |i: usize| pos2(x + i as f32, rect.bottom() - i as f32);
        let all = 0..=rect.height() as usize;
        let first = all.clone().find(|&i| inside(at(i)));
        let last = all.rev().find(|&i| inside(at(i)));
        if let (Some(a), Some(b)) = (first, last) {
            p.line_segment([at(a), at(b)], line);
        }
        x += gap;
    }
}

/// The rounded box that a screen or a pane is in. Fills all the room there is.
pub fn card<R>(ui: &mut Ui, active: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = Tokens::of(ui);
    let rect = ui.available_rect_before_wrap();
    glass(ui.painter(), t, rect, f32::from(ROUND), t.panel);
    let active = fade(ui.ctx(), ui.scope_id().with("active"), active);
    if active > 0.0 {
        let line = (1.0, t.accent.gamma_multiply(0.7 * active));
        let inside = egui::StrokeKind::Inside;
        ui.painter().rect_stroke(rect, ROUND, line, inside);
    }
    let inside = rect.shrink(1.0);
    let r = ui.scope_builder(egui::UiBuilder::new().max_rect(inside), |ui| {
        ui.set_clip_rect(ui.clip_rect().intersect(inside));
        add(ui)
    });
    ui.advance_cursor_after_rect(rect);
    r.inner
}

/// Draws in a part of the screen, without moving what comes after.
pub fn within<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), add)
        .inner
}

/// The space between cards.
pub const GAP: f32 = 12.0;

/// Room for a list to choose from and, next to it, for what is chosen.
pub fn halves(ui: &Ui, wide: f32) -> (Rect, Rect) {
    let all = ui.available_rect_before_wrap();
    let wide = wide.min(all.width() * 0.34);
    let (menu, mut main) = all.split_left_right_at_x(all.left() + wide);
    main.min.x += GAP;
    (menu, main)
}

/// Things of the same kind next to each other, as many as there is room for.
pub fn grid(ui: &mut Ui, n: usize, least: f32, mut add: impl FnMut(&mut Ui, usize)) {
    let gap = 20.0;
    let fit = ((ui.available_width() + gap) / (least + gap)) as usize;
    let columns = match (n, fit) {
        // Three and then one alone would look unfinished.
        (4, 4..) => 4,
        (4, 3) => 2,
        _ => fit.clamp(1, n.clamp(1, 3)),
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for first in (0..n).step_by(columns) {
            ui.columns(columns, |ui| {
                for (i, ui) in (first..n).zip(ui) {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    // The columns would stretch buttons and text.
                    ui.vertical(|ui| add(ui, i));
                }
            });
        }
    });
}

/// A card that is as high as what is in it.
pub fn block<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    padded(ui, 20, add)
}

pub fn padded<R>(ui: &mut Ui, margin: i8, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = Tokens::of(ui);
    // Its size is known only once everything is in it.
    let behind = ui.painter().add(Shape::Noop);
    let r = egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        add(ui)
    });
    let shape = surface(t, r.response.rect, 18.0, t.panel);
    ui.painter().set(behind, shape);
    r.inner
}

/// Two cards next to each other that are as high as the higher one. Below each other, and as high
/// as they need to be, if there is too little room.
pub fn pair(ui: &mut Ui, id: &str, mut add: impl FnMut(&mut Ui, usize)) {
    let all = ui.available_width();
    if all < 760.0 {
        for i in 0..2 {
            block(ui, |ui| add(ui, i));
        }
        return;
    }
    let id = ui.make_persistent_id(("pair", id));
    let least = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let start = ui.cursor().min;
    let width = (all - GAP) / 2.0;
    let mut most = 0.0_f32;
    let mut end = start;
    for i in 0..2 {
        let at = start + vec2(i as f32 * (width + GAP), 0.0);
        let rect = Rect::from_min_size(at, vec2(width, f32::INFINITY));
        let builder = egui::UiBuilder::new().id_salt((id, i)).max_rect(rect);
        let mut ui = ui.new_child(builder.layout(Layout::top_down(Align::Min)));
        block(&mut ui, |ui| {
            let own = ui.scope(|ui| add(ui, i)).response.rect.height();
            most = most.max(own);
            ui.expand_to_include_y(ui.min_rect().top() + least);
        });
        end = end.max(ui.min_rect().max);
    }
    if (most - least).abs() > 0.5 {
        // Known only now, so this is drawn once more before anyone sees it.
        ui.data_mut(|d| d.insert_temp(id, most));
        ui.ctx().request_discard("the height of two cards");
    }
    ui.advance_cursor_after_rect(Rect::from_min_max(start, end));
}

/// One thing to set: what it is and how it is now, with its buttons at the right.
/// They go below if they would leave too little room.
pub fn setting(ui: &mut Ui, title: &str, text: &str, controls: impl FnOnce(&mut Ui)) {
    let t = Tokens::of(ui);
    let id = ui.make_persistent_id(("setting", title));
    let wide = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(150.0);
    let all = ui.available_rect_before_wrap();
    let below = wide > all.width() * 0.45;
    let words = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new(title).font(semibold(14.0)));
        if !text.is_empty() {
            let text = RichText::new(text).font(regular(13.0)).color(t.muted);
            ui.add(Label::new(text).wrap());
        }
    };
    let new = if below {
        ui.scope(words);
        ui.horizontal(controls).response.rect.width()
    } else {
        let mut left = all;
        left.max.x -= wide + 16.0;
        let builder = egui::UiBuilder::new().max_rect(left);
        let mut words_ui = ui.new_child(builder.layout(Layout::top_down(Align::Min)));
        words(&mut words_ui);
        let height = words_ui.min_rect().height().max(CONTROL);
        // Words that are lower than a button are in the middle of it.
        let row = Rect::from_min_size(all.min, vec2(all.width(), height));
        let builder = egui::UiBuilder::new().max_rect(row);
        let from_right = Layout::right_to_left(Align::Center);
        let mut side = ui.new_child(builder.layout(from_right));
        controls(&mut side);
        ui.advance_cursor_after_rect(row);
        side.min_rect().width()
    };
    if (new - wide).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, new));
        ui.ctx().request_discard("the width of buttons");
    }
}

/// Says what will be here, in a card that fills the room that is left.
pub fn empty(ui: &mut Ui, glyph: &str, text: &str) {
    let t = Tokens::of(ui);
    let rect = ui.available_rect_before_wrap();
    glass(ui.painter(), t, rect, f32::from(ROUND), t.panel);
    let middle = rect.center();
    let p = ui.painter();
    let at = Rect::from_center_size(middle - vec2(0.0, 26.0), vec2(56.0, 56.0));
    picture(p, t, at, glyph, t.muted);
    let below = Rect::from_center_size(middle + vec2(0.0, 28.0), vec2(rect.width() - 40.0, 24.0));
    let label = Label::new(RichText::new(text).font(regular(14.0)).color(t.muted));
    ui.put(below, label.truncate());
    ui.advance_cursor_after_rect(rect);
}

/// A line between the parts of a card.
pub fn divide(ui: &mut Ui) {
    let t = Tokens::of(ui);
    ui.add_space(6.0);
    let (rect, y) = (ui.max_rect(), ui.cursor().top());
    ui.painter().hline(rect.x_range(), y, (1.0, t.line));
    ui.add_space(8.0);
}

/// A picture in a box of its own, for the start of a card or a row.
pub fn picture(p: &Painter, t: Tokens, rect: Rect, glyph: &str, color: Color32) {
    p.rect_filled(rect, rect.height() * 0.28, t.raised);
    let edge = (1.0, t.line);
    let inside = egui::StrokeKind::Inside;
    p.rect_stroke(rect, rect.height() * 0.28, edge, inside);
    let font = regular((rect.height() * 0.5).round());
    let middle = Align2::CENTER_CENTER;
    p.text(rect.center(), middle, glyph, font, color);
}

/// The first line of a card: a picture, what it is about, and its controls at the right.
pub fn heading(ui: &mut Ui, glyph: &str, title: &str, about: &str, controls: impl FnOnce(&mut Ui)) {
    let t = Tokens::of(ui);
    let row = vec2(ui.available_width(), 42.0);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
        controls(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
            picture(ui.painter(), t, rect, glyph, t.accent);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = 0.0;
                ui.add_space(if about.is_empty() { 9.0 } else { 0.0 });
                ui.add(Label::new(RichText::new(title).font(display(18.0))).truncate());
                if !about.is_empty() {
                    let about = RichText::new(about).font(regular(13.0)).color(t.muted);
                    ui.add(Label::new(about).truncate());
                }
            });
        });
    });
}

/// A card whose contents can be put away.
pub fn folding(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    open: bool,
    add: impl FnOnce(&mut Ui),
) {
    let t = Tokens::of(ui);
    let id = ui.make_persistent_id(id);
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, open);
    block(ui, |ui| {
        let size = vec2(ui.available_width(), 24.0);
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
        if r.clicked() {
            state.toggle(ui);
        }
        let over = r.hovered() || r.has_focus();
        let color = if over { t.accent } else { t.text };
        let p = ui.painter();
        let (left, right) = (Align2::LEFT_CENTER, Align2::RIGHT_CENTER);
        p.text(rect.left_center(), left, title, semibold(14.5), color);
        let glyph = match state.is_open() {
            true => icon::CARET_UP,
            false => icon::CARET_DOWN,
        };
        p.text(rect.right_center(), right, glyph, regular(16.0), t.muted);
        state.show_body_unindented(ui, |ui| {
            ui.add_space(12.0);
            add(ui);
        });
    });
}

/// Something that is on or off, with its text at the left and the switch at the right.
pub fn switch(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let t = Tokens::of(ui);
    let width = ui.available_width();
    let room = width - 56.0;
    let words = ui
        .painter()
        .layout(text.to_owned(), regular(14.0), t.text, room);
    let size = vec2(width, words.size().y.max(24.0) + 6.0);
    let (rect, mut r) = ui.allocate_exact_size(size, Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let enabled = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, *on, text));
    let how = fade(ui.ctx(), r.id.with("on"), *on);
    let p = ui.painter();
    let at = pos2(rect.left(), rect.center().y - words.size().y / 2.0);
    p.galley(at, words, t.text);
    let track =
        Rect::from_center_size(pos2(rect.right() - 20.0, rect.center().y), vec2(40.0, 22.0));
    let blue = t.parts[0];
    p.rect_filled(track, 11, t.track.lerp_to_gamma(blue, how));
    let edge = match (r.has_focus(), r.hovered()) {
        (true, _) => t.accent,
        (_, true) => t.muted,
        _ => t.line.lerp_to_gamma(blue, how),
    };
    p.rect_stroke(track, 11, (1.0, edge), egui::StrokeKind::Inside);
    let x = lerp(track.left() + 11.0..=track.right() - 11.0, how);
    p.circle_filled(pos2(x, track.center().y), 8.0, Color32::WHITE);
    r
}

/// A few choices as boxes of the same width, of which one is on. Returns the one that was clicked.
pub fn picks(ui: &mut Ui, all: &[(&str, &str)], on: usize) -> Option<usize> {
    let t = Tokens::of(ui);
    let (gap, high) = (8.0, 46.0);
    let widest = |ui: &Ui, picture: f32| {
        let each = all.iter().map(|(_, text)| {
            let words = (*text).to_owned();
            let words = ui.painter().layout_no_wrap(words, semibold(13.5), t.text);
            words.size().x + picture + 20.0
        });
        each.fold(0.0, f32::max)
    };
    let n = all.len() as f32;
    let room = (ui.available_width() - gap * (n - 1.0)) / n;
    // First the pictures go, and then the choices are below each other.
    let picture = if widest(ui, 26.0) <= room { 26.0 } else { 0.0 };
    let row = widest(ui, picture) <= room;
    let (width, height) = match row {
        true => (room, high),
        false => (ui.available_width(), (high + gap) * n - gap),
    };
    let whole = vec2(ui.available_width(), height);
    let (rect, whole) = ui.allocate_exact_size(whole, Sense::hover());
    let step = match row {
        true => vec2(width + gap, 0.0),
        false => vec2(0.0, high + gap),
    };
    let mut clicked = None;
    for (i, (glyph, text)) in all.iter().enumerate() {
        let item = Rect::from_min_size(rect.min + i as f32 * step, vec2(width, high));
        let r = ui.interact(item, whole.id.with(i), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, i == on, *text));
        choice(ui, item, i == on, &r);
        let (color, font) = match i == on {
            true => (t.accent, semibold(13.5)),
            false => (t.muted, regular(13.5)),
        };
        let p = ui.painter();
        let words = p.layout_no_wrap((*text).to_owned(), font.clone(), t.text);
        let wide = (words.size().x + picture).min(width - 16.0);
        let start = pos2(item.center().x - wide / 2.0, item.center().y);
        if picture > 0.0 {
            p.text(start, Align2::LEFT_CENTER, glyph, regular(18.0), color);
        }
        let mut place = item;
        place.min.x = start.x + picture;
        place.max.x = item.right() - 6.0;
        crate::screens::shell::line(ui, place, text, font, t.text);
        if r.clicked() && i != on {
            clicked = Some(i);
        }
    }
    clicked
}

/// What is behind something that can be chosen.
fn choice(ui: &Ui, rect: Rect, on: bool, r: &Response) {
    let t = Tokens::of(ui);
    let over = fade(ui.ctx(), r.id.with("over"), r.hovered() || r.has_focus());
    let on = fade(ui.ctx(), r.id.with("on"), on);
    let mix = |off: Color32, near: Color32, chosen| {
        off.lerp_to_gamma(near, over).lerp_to_gamma(chosen, on)
    };
    let fill = mix(t.raised.gamma_multiply(0.6), t.raised, t.selection);
    let edge = mix(t.line, t.muted, t.accent);
    let inside = egui::StrokeKind::Inside;
    ui.painter().rect(rect, EDGE, fill, (1.0, edge), inside);
}

/// A round button with an icon.
pub fn round_button(ui: &mut Ui, glyph: &str, size: f32, tip: &str) -> Response {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let over = fade(ui.ctx(), r.id.with("over"), r.hovered() || r.has_focus());
    let fill = t.panel.lerp_to_gamma(t.raised, over);
    glass(ui.painter(), t, rect, size / 2.0, fill);
    let color = t.muted.lerp_to_gamma(t.text, over);
    let font = regular((size * 0.46).round());
    let middle = Align2::CENTER_CENTER;
    ui.painter().text(rect.center(), middle, glyph, font, color);
    r.on_hover_text(tip)
}

/// A few choices side by side, of which one is on. Returns the one that was clicked.
pub fn segments(ui: &mut Ui, texts: &[&str], on: usize) -> Option<usize> {
    let t = Tokens::of(ui);
    let width = |ui: &Ui, i: usize| {
        let text = texts[i].to_owned();
        // As wide when it is chosen, so nothing moves.
        let g = ui.painter().layout_no_wrap(text, semibold(13.0), t.text);
        g.size().x + 28.0
    };
    let widths: Vec<_> = (0..texts.len()).map(|i| width(ui, i)).collect();
    let size = vec2(widths.iter().sum::<f32>() + 6.0, 36.0);
    let (rect, whole) = ui.allocate_exact_size(size, Sense::hover());
    glass(ui.painter(), t, rect, 18.0, t.bg);
    let place = |i: usize| {
        let left = rect.left() + 3.0 + widths[..i].iter().sum::<f32>();
        Rect::from_min_size(pos2(left, rect.top() + 3.0), vec2(widths[i], 30.0))
    };
    let mut clicked = None;
    for (i, text) in texts.iter().enumerate() {
        let item = place(i);
        let r = ui.interact(item, whole.id.with(i), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == on, *text));
        let over = fade(ui.ctx(), r.id.with("over"), r.hovered() || r.has_focus());
        let color = t.muted.lerp_to_gamma(t.text, over);
        let p = ui.painter();
        if i != on && over > 0.0 {
            p.rect_filled(item, 15, t.raised.gamma_multiply(over));
        }
        p.text(
            item.center(),
            Align2::CENTER_CENTER,
            text,
            regular(13.0),
            color,
        );
        if r.clicked() && i != on {
            clicked = Some(i);
        }
    }
    // The mark covers the texts on its way, and shows what is below it in its own colors.
    if on < texts.len() {
        let mark = motion::glide(ui.ctx(), whole.id.with("mark"), place(on), rect.min);
        ui.painter().rect_filled(mark, 15, t.fill);
        let p = ui.painter().with_clip_rect(mark.intersect(ui.clip_rect()));
        for (i, text) in texts.iter().enumerate() {
            let at = place(i).center();
            p.text(at, Align2::CENTER_CENTER, text, semibold(13.0), t.on_accent);
        }
    }
    clicked
}

/// A state in one word, with a dot in its color.
pub fn chip(ui: &mut Ui, color: Color32, text: &str) -> Response {
    let t = Tokens::of(ui);
    let words = ui
        .painter()
        .layout_no_wrap(text.to_owned(), regular(11.5), t.text);
    let size = vec2(words.size().x + 28.0, 22.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    let p = ui.painter();
    p.rect_filled(rect, 11, t.raised);
    p.circle_filled(pos2(rect.left() + 11.0, rect.center().y), 3.0, color);
    let at = pos2(rect.left() + 19.0, rect.center().y - words.size().y / 2.0);
    p.galley(at, words, t.text);
    r
}

/// A box to tick. Round corners like those of buttons would make it look like a choice.
pub fn check(ui: &mut Ui, on: &mut bool, text: impl Into<WidgetText>) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            state.corner_radius = 5.into();
        }
        edges(ui);
        ui.checkbox(on, text)
    })
    .inner
}

/// One of a few choices below each other, of which `now` is the chosen one.
pub fn radio<T: PartialEq>(ui: &mut Ui, now: &mut T, this: T, text: impl Into<String>) -> Response {
    let (t, text, on) = (Tokens::of(ui), text.into(), *now == this);
    let size = vec2(ui.available_width(), 40.0);
    let (rect, mut r) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, on, &text));
    choice(ui, rect, on, &r);
    let p = ui.painter();
    let dot = pos2(rect.left() + 22.0, rect.center().y);
    p.circle_stroke(dot, 8.0, (1.5, if on { t.accent } else { t.muted }));
    let dotted = fade(ui.ctx(), r.id.with("on"), on);
    if dotted > 0.0 {
        p.circle_filled(dot, 4.5 * dotted, t.accent);
    }
    let mut room = rect;
    room.min.x += 40.0;
    room.max.x -= 12.0;
    crate::screens::shell::line(ui, room, &text, regular(14.0), t.text);
    if r.clicked() && !on {
        *now = this;
        r.mark_changed();
    }
    r
}

/// The edge of an empty box has to be easy to see.
fn edges(ui: &mut Ui) {
    let w = &mut ui.visuals_mut().widgets;
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
        state.bg_stroke.color = lerp_color(state.bg_stroke.color, state.fg_stroke.color);
    }
}

fn lerp_color(a: Color32, b: Color32) -> Color32 {
    let mix = |x: u8, y: u8| lerp(f32::from(x)..=f32::from(y), 0.35) as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

/// One entry of a list, such as a mount or a task.
pub fn tile(t: Tokens) -> egui::Frame {
    egui::Frame::new()
        .fill(t.raised.gamma_multiply(0.85))
        .corner_radius(14)
        .inner_margin(egui::Margin::symmetric(16, 9))
        .outer_margin(egui::Margin {
            bottom: 8,
            ..egui::Margin::ZERO
        })
}
