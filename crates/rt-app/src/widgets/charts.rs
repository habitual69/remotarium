//! The charts of the app.
use super::glass::hatch;
use crate::{
    format,
    motion::{self, MOVE},
    theme::{Tokens, regular, semibold},
    traffic::{KEPT, Speeds},
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Mesh, Pos2, Rect, Response, Sense, Shape, Stroke, Ui,
    epaint::PathShape, pos2, vec2,
};
use std::{collections::VecDeque, f32::consts::TAU};

/// How much of `total` is free, from 0 to 1.
pub fn part(free: i64, total: i64) -> f32 {
    if total > 0 {
        (free as f64 / total as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}
/// Rounds down, so a drive that is not empty never says 100%.
pub fn percent(part: f32) -> String {
    format!("{}%", (part * 100.0 + 0.001) as u32)
}

/// A ring with these parts of it filled, clockwise from the top.
pub fn ring(ui: &mut Ui, size: f32, width: f32, parts: &[(f32, Color32)], tip: &str) -> Response {
    let t = Tokens::of(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tip));
    let (center, radius) = (rect.center(), (size - width) / 2.0);
    let p = ui.painter();
    p.circle_stroke(center, radius, Stroke::new(width, t.track));
    // A gap between parts, so that they are not told apart by color alone.
    let gap = if parts.len() > 1 { 2.0 / radius } else { 0.0 };
    let mut from = 0.0;
    for (i, &(part, color)) in parts.iter().enumerate() {
        let part = motion::follow(ui.ctx(), resp.id.with(i), part, MOVE);
        let to = from + part * TAU;
        if to - from > gap {
            arc(p, center, radius, from, to - gap, Stroke::new(width, color));
        }
        from = to;
    }
    resp.on_hover_text(tip)
}

fn arc(p: &egui::Painter, center: Pos2, radius: f32, from: f32, to: f32, stroke: Stroke) {
    let steps = ((to - from) * radius / 2.0).ceil().max(2.0) as usize;
    let at = |i: usize| {
        let a = from + (to - from) * i as f32 / steps as f32;
        center + radius * vec2(a.sin(), -a.cos())
    };
    p.add(PathShape::line((0..=steps).map(at).collect(), stroke));
}

/// The next round number, for the top of the chart.
fn ceiling(most: f64) -> f64 {
    const KB: f64 = 1024.0;
    let mut unit = KB;
    while most > unit * 1000.0 {
        unit *= KB;
    }
    let steps = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0];
    let fits = steps.into_iter().find(|s| most <= s * unit);
    fits.unwrap_or(1000.0) * unit
}

/// What was sent and received each second of the last minute.
pub fn traffic(ui: &mut Ui, samples: &VecDeque<Speeds>, height: f32) {
    let t = Tokens::of(ui);
    let size = vec2(ui.available_width(), height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let label = "Speed of transfers during the last minute";
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label));
    let plot = Rect::from_min_max(rect.min + vec2(0.0, 15.0), rect.max - vec2(0.0, 1.0));
    let p = ui.painter().with_clip_rect(rect);
    let most = samples.iter().flatten().fold(0.0, |a: f64, b| a.max(*b));
    let top = ceiling(most);
    for i in 0..=3 {
        let y = plot.top() + plot.height() * i as f32 / 3.0;
        p.hline(
            plot.x_range(),
            y,
            Stroke::new(1.0, t.line.gamma_multiply(0.7)),
        );
    }
    let small = regular(10.5);
    let head = if most > 0.0 {
        format::speed(top)
    } else {
        "Nothing sent or received".into()
    };
    p.text(rect.min, Align2::LEFT_TOP, head, small.clone(), t.muted);
    if most > 0.0 {
        p.text(
            rect.right_top(),
            Align2::RIGHT_TOP,
            "Last minute",
            small,
            t.muted,
        );
    }

    let step = plot.width() / (KEPT - 1) as f32;
    let first = KEPT - samples.len().min(KEPT);
    let at = |i: usize, side: usize| {
        let part = (samples[i][side] / top) as f32;
        let y = plot.bottom() - part * plot.height();
        pos2(plot.left() + (first + i) as f32 * step, y)
    };
    let colors = [t.up, t.down];
    for (side, color) in colors.into_iter().enumerate().rev() {
        if !samples.iter().any(|s| s[side] > 0.0) {
            continue;
        }
        let points: Vec<_> = (0..samples.len()).map(|i| at(i, side)).collect();
        let mut mesh = Mesh::default();
        for (i, q) in points.iter().enumerate() {
            let strength = 0.30 * (plot.bottom() - q.y) / plot.height();
            mesh.colored_vertex(*q, color.gamma_multiply(strength));
            mesh.colored_vertex(pos2(q.x, plot.bottom()), Color32::TRANSPARENT);
            if i > 0 {
                let n = i as u32 * 2;
                mesh.add_triangle(n - 2, n - 1, n);
                mesh.add_triangle(n - 1, n, n + 1);
            }
        }
        p.add(Shape::mesh(mesh));
        p.add(PathShape::line(points, Stroke::new(2.0, color)));
    }

    // What it was at the moment under the pointer.
    let Some(over) = resp.hover_pos().filter(|_| most > 0.0) else {
        return;
    };
    let i = ((over.x - plot.left()) / step).round().max(0.0) as usize;
    let i = i.clamp(first, KEPT - 1) - first;
    p.vline(at(i, 0).x, plot.y_range(), Stroke::new(1.0, t.muted));
    for (side, color) in colors.into_iter().enumerate() {
        p.circle(at(i, side), 4.0, color, Stroke::new(2.0, t.panel));
    }
    let [up, down] = samples[i];
    resp.on_hover_ui_at_pointer(|ui| {
        ui.label(format!("Up {}", format::speed(up)));
        ui.label(format!("Down {}", format::speed(down)));
        let ago = samples.len() - 1 - i;
        ui.label(egui::RichText::new(format!("{ago} s ago")).color(t.muted));
    });
}

/// The next round number of bytes that four steps of reach `most`.
fn step(most: i64) -> i64 {
    let mut unit = 1;
    loop {
        for n in [1, 2, 5, 10, 20, 50, 100, 200, 500] {
            if n * unit * 4 >= most.max(1) {
                return n * unit;
            }
        }
        unit *= 1024;
    }
}

/// One bar: the text below it, its value, and what is said about it under the pointer.
pub struct Bar {
    pub name: String,
    /// The lower and the upper part.
    pub parts: [i64; 2],
    pub tip: [String; 3],
}

impl Bar {
    fn value(&self) -> i64 {
        self.parts.iter().sum()
    }
}

/// Cuts a bar into its parts, with a small gap between them. Only the outer corners are round.
fn pieces(
    bar: Rect,
    parts: [i64; 2],
    radius: f32,
    colors: [Color32; 2],
) -> Vec<(Rect, CornerRadius, Color32)> {
    let r = radius as u8;
    let sum = parts.iter().sum::<i64>().max(1);
    if let Some(i) = parts.iter().position(|p| *p == sum) {
        return vec![(bar, CornerRadius::same(r), colors[i])];
    }
    // Neither of them so low that it can't be seen.
    let room = bar.height() - 2.0;
    let least = 3.0_f32.min(room / 2.0);
    let low = (parts[0] as f32 / sum as f32 * room).clamp(least, room - least);
    let (mut lower, mut upper) = (bar, bar);
    lower.min.y = bar.bottom() - low;
    upper.max.y = lower.top() - 2.0;
    let (below, above) = (
        CornerRadius {
            sw: r,
            se: r,
            nw: 2,
            ne: 2,
        },
        CornerRadius {
            nw: r,
            ne: r,
            sw: 2,
            se: 2,
        },
    );
    vec![(lower, below, colors[0]), (upper, above, colors[1])]
}

/// Values over time, each in two parts. The one under the pointer stands out, or else the newest.
pub fn bars(ui: &Ui, rect: Rect, all: &[Bar], colors: [Color32; 2], label: &str) {
    let t = Tokens::of(ui);
    let resp = ui.interact(rect, ui.scope_id().with("bars"), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label));
    let p = ui.painter();
    let step = step(all.iter().map(Bar::value).max().unwrap_or(0));
    let plot = Rect::from_min_max(rect.min + vec2(56.0, 8.0), rect.max - vec2(0.0, 24.0));
    for i in 0..=4 {
        let y = plot.bottom() - plot.height() * i as f32 / 4.0;
        let text = format::size(step * i).replace(".0 ", " ");
        let at = pos2(rect.left(), y);
        p.text(at, Align2::LEFT_CENTER, text, regular(12.0), t.muted);
        let line = Stroke::new(1.0, t.line.gamma_multiply(0.45));
        p.hline(plot.x_range(), y, line);
    }
    let slot = plot.width() / all.len().max(1) as f32;
    let gap = (slot * 0.14).clamp(2.0, 14.0);
    let over = resp.hover_pos().filter(|q| q.x >= plot.left());
    let over = over.map(|q| (((q.x - plot.left()) / slot) as usize).min(all.len() - 1));
    let newest = all.iter().rposition(|b| b.value() > 0);
    for (i, bar) in all.iter().enumerate() {
        let column = Rect::from_min_size(
            pos2(plot.left() + i as f32 * slot, plot.top()),
            vec2(slot, plot.height()),
        );
        let middle = column.center().x;
        let on = over.or(newest) == Some(i);
        let color = if on { t.text } else { t.muted };
        let below = pos2(middle, plot.bottom() + 15.0);
        p.text(
            below,
            Align2::CENTER_CENTER,
            &bar.name,
            regular(12.0),
            color,
        );
        if bar.value() <= 0 {
            continue;
        }
        let part = bar.value() as f32 / (step * 4) as f32;
        let mut shape = column.shrink2(vec2(gap / 2.0, 0.0));
        shape.set_width(shape.width().min(72.0));
        shape = shape.translate(vec2(middle - shape.center().x, 0.0));
        // Never so low that it can't be seen.
        shape.min.y = plot.bottom() - (part * plot.height()).max(4.0);
        let radius = (shape.width() * 0.32).min(12.0);
        for (piece, round, color) in pieces(shape, bar.parts, radius, colors) {
            if on {
                p.rect_filled(piece, round, color);
                continue;
            }
            p.rect_filled(piece, round, color.gamma_multiply(0.16));
            let inner = piece.shrink(1.0);
            let line = (1.0, color.gamma_multiply(0.28));
            hatch(
                &p.with_clip_rect(inner),
                shape.shrink(1.0),
                radius,
                7.0,
                line,
            );
            let inside = egui::StrokeKind::Inside;
            p.rect_stroke(piece, round, (1.0, color.gamma_multiply(0.55)), inside);
        }
        if !on {
            continue;
        }
        let value = p.layout_no_wrap(format::size(bar.value()), semibold(11.5), t.text);
        let y = shape.top() - 10.0;
        let color = t.text;
        let half = value.size().x / 2.0;
        let x = middle.clamp(plot.left() + half, plot.right() - half);
        let at = pos2(x, y.max(rect.top() + 6.0)) - value.size() / 2.0;
        p.galley_with_override_text_color(at, value, color);
    }
    if let Some(bar) = over.map(|i| &all[i]) {
        resp.on_hover_ui_at_pointer(|ui| {
            let [name, value, more] = &bar.tip;
            ui.label(egui::RichText::new(name).color(t.muted));
            ui.label(egui::RichText::new(value).font(semibold(14.0)));
            if !more.is_empty() {
                ui.label(more);
            }
        });
    }
}

/// Parts of a whole as a thick ring, clockwise from the top. Returns the part under the pointer.
pub fn donut(ui: &Ui, rect: Rect, parts: &[(f32, Color32)], label: &str) -> Option<usize> {
    const GAP: f32 = 4.0;
    let t = Tokens::of(ui);
    let resp = ui.interact(rect, ui.scope_id().with("donut"), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label));
    let (center, outer) = (rect.center(), rect.width() / 2.0);
    let width = (outer * 0.29).max(10.0);
    let middle = outer - width / 2.0;
    let over = resp.hover_pos().map(|q| q - center).and_then(|v| {
        let away = v.length();
        let angle = v.x.atan2(-v.y).rem_euclid(TAU);
        (outer - width..=outer).contains(&away).then_some(angle)
    });
    if parts.len() < 2 {
        let color = parts.first().map_or(t.track, |p| p.1);
        let ring = Stroke::new(width, color);
        ui.painter().circle_stroke(center, middle, ring);
        return over.and(parts.first()).map(|_| 0);
    }
    let gap = GAP / middle;
    let (mut from, mut found) = (0.0, None);
    for (i, &(part, color)) in parts.iter().enumerate() {
        let to = from + part * TAU;
        if over.is_some_and(|a| (from..to).contains(&a)) {
            found = Some(i);
        }
        if to - from > gap * 1.5 {
            let grow = if found == Some(i) { 2.0 } else { 0.0 };
            let ring = (outer - width - grow, outer + grow);
            slice(
                ui.painter(),
                center,
                ring,
                (from + gap / 2.0, to - gap / 2.0),
                color,
            );
        }
        from = to;
    }
    found
}

/// A part of a ring with round corners.
fn slice(p: &egui::Painter, center: Pos2, ring: (f32, f32), angles: (f32, f32), color: Color32) {
    let (inner, outer) = ring;
    let (from, to) = angles;
    let middle = (inner + outer) / 2.0;
    let length = (to - from) * middle;
    let corner = 5.0_f32.min(length / 2.0);
    let steps = (length / 1.5).ceil().max(4.0) as usize;
    let at = |radius: f32, a: f32| center + radius * vec2(a.sin(), -a.cos());
    let (mut mesh, mut above, mut below) = (Mesh::default(), vec![], vec![]);
    for i in 0..=steps {
        let a = from + (to - from) * i as f32 / steps as f32;
        let away = ((a - from).min(to - a) * middle).min(corner);
        let less = corner - (corner * corner - (corner - away).powi(2)).max(0.0).sqrt();
        above.push(at(outer - less, a));
        below.push(at(inner + less, a));
        mesh.colored_vertex(above[i], color);
        mesh.colored_vertex(below[i], color);
        if i > 0 {
            let n = i as u32 * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1);
        }
    }
    p.add(Shape::mesh(mesh));
    // Smooths the edges.
    above.extend(below.into_iter().rev());
    p.add(PathShape::closed_line(above, Stroke::new(1.0, color)));
}

/// A part of a whole as a row of thin lines.
pub fn meter(ui: &Ui, rect: Rect, part: f32, color: Color32) {
    let t = Tokens::of(ui);
    let n = (rect.width() / 4.0) as usize;
    for i in 0..n {
        let on = (i as f32) < part * n as f32;
        let x = rect.left() + i as f32 * 4.0 + 1.0;
        let color = if on { color } else { t.track };
        ui.painter()
            .vline(x, rect.y_range(), Stroke::new(2.0, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_never_flatter() {
        assert_eq!(percent(part(999, 1000)), "99%");
        assert_eq!(percent(part(1000, 1000)), "100%");
        assert_eq!(percent(part(5, 0)), "0%");
        assert_eq!([0, 4, 5, 4096].map(step), [1, 1, 2, 1024]);
        assert_eq!(step(13 << 20), 5 << 20);
        assert_eq!(ceiling(0.0), 1024.0);
        assert_eq!(ceiling(13.0 * 1024.0 * 1024.0), 20.0 * 1024.0 * 1024.0);
        assert_eq!(ceiling(1001.0 * 1024.0), 1024.0 * 1024.0);
    }
}
