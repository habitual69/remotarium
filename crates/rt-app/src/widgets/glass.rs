//! Surfaces and small controls that all screens share.
use crate::theme::{ROUND, Tokens, regular, semibold};
use eframe::egui::{
    self, Align2, Color32, Mesh, Painter, Pos2, Rect, Response, Sense, Shape, Ui, WidgetText,
    epaint::{PathShape, PathStroke},
    lerp, pos2, vec2,
};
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
    p.rect_filled(rect, radius, fill);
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
    p.add(Shape::mesh(mesh));
    let edge = PathStroke::new_uv(1.0, move |r, at| {
        let across = (at.x - r.left()) / r.width().max(1.0);
        let down = (at.y - r.top()) / r.height().max(1.0);
        let shade = ((across + down) * 0.9).clamp(0.0, 1.0);
        t.shine.lerp_to_gamma(t.line, shade)
    });
    p.add(PathShape::closed_line(points, edge));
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
    if active {
        let line = (1.0, t.accent.gamma_multiply(0.7));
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

/// A round button with an icon.
pub fn round_button(ui: &mut Ui, glyph: &str, size: f32, tip: &str) -> Response {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let over = r.hovered() || r.has_focus();
    let fill = if over { t.raised } else { t.panel };
    glass(ui.painter(), t, rect, size / 2.0, fill);
    let color = if over { t.text } else { t.muted };
    let font = regular((size * 0.46).round());
    let middle = Align2::CENTER_CENTER;
    ui.painter().text(rect.center(), middle, glyph, font, color);
    r.on_hover_text(tip)
}

/// A few choices side by side, of which one is on. Returns the one that was clicked.
pub fn segments(ui: &mut Ui, texts: &[&str], on: usize) -> Option<usize> {
    let t = Tokens::of(ui);
    let font = |i| {
        if i == on {
            semibold(12.5)
        } else {
            regular(12.5)
        }
    };
    let width = |ui: &Ui, i: usize| {
        let text = texts[i].to_owned();
        // As wide when it is chosen, so nothing moves.
        let g = ui.painter().layout_no_wrap(text, semibold(12.5), t.text);
        g.size().x + 24.0
    };
    let widths: Vec<_> = (0..texts.len()).map(|i| width(ui, i)).collect();
    let size = vec2(widths.iter().sum::<f32>() + 6.0, 32.0);
    let (rect, whole) = ui.allocate_exact_size(size, Sense::hover());
    glass(ui.painter(), t, rect, 16.0, t.bg);
    let mut left = rect.left() + 3.0;
    let mut clicked = None;
    for (i, text) in texts.iter().enumerate() {
        let item = Rect::from_min_size(pos2(left, rect.top() + 3.0), vec2(widths[i], 26.0));
        left += widths[i];
        let r = ui.interact(item, whole.id.with(i), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == on, *text));
        let over = r.hovered() || r.has_focus();
        let (fill, color) = match (i == on, over) {
            (true, _) => (t.fill, t.on_accent),
            (_, true) => (t.raised, t.text),
            _ => (Color32::TRANSPARENT, t.muted),
        };
        let p = ui.painter();
        p.rect_filled(item, 13, fill);
        p.text(item.center(), Align2::CENTER_CENTER, text, font(i), color);
        if r.clicked() && i != on {
            clicked = Some(i);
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

/// One of a few choices, of which `now` is the chosen one.
pub fn radio<T: PartialEq>(
    ui: &mut Ui,
    now: &mut T,
    this: T,
    text: impl Into<WidgetText>,
) -> Response {
    ui.scope(|ui| {
        edges(ui);
        ui.radio_value(now, this, text)
    })
    .inner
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
