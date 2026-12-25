//! The few charts of the app: how much is free, and how fast transfers go.
use crate::{
    format,
    theme::{Tokens, regular, semibold},
    traffic::{KEPT, Speeds},
};
use eframe::egui::{
    self, Align2, Color32, Mesh, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, epaint::PathShape,
    pos2, vec2,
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
    for &(part, color) in parts {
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

/// The number in the middle of a ring.
pub fn in_ring(ui: &Ui, rect: Rect, value: &str, note: &str, size: f32) {
    let t = Tokens::of(ui);
    let p = ui.painter();
    let shift = if note.is_empty() { 0.0 } else { size * 0.35 };
    let at = rect.center() - vec2(0.0, shift);
    p.text(at, Align2::CENTER_CENTER, value, semibold(size), t.text);
    if !note.is_empty() {
        let at = rect.center() + vec2(0.0, size * 0.6);
        p.text(at, Align2::CENTER_CENTER, note, regular(11.5), t.muted);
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
        assert_eq!(ceiling(0.0), 1024.0);
        assert_eq!(ceiling(13.0 * 1024.0 * 1024.0), 20.0 * 1024.0 * 1024.0);
        assert_eq!(ceiling(1001.0 * 1024.0), 1024.0 * 1024.0);
    }
}
