//! What turns while something is not there yet. Each kind of work has its own picture, and all of
//! them are lit like the tail of a comet that runs clockwise.
use crate::{
    motion::{self, Level},
    theme::{Tokens, regular},
};
use eframe::egui::{
    Color32, Mesh, Painter, Pos2, Response, RichText, Role, Sense, Shape, Ui, Vec2, WidgetInfo,
    lerp, vec2,
};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Something short, next to a button or in a line of text.
    Ring,
    /// A program that starts.
    Dots,
    /// Counting and searching.
    Ticks,
    /// A folder that opens.
    Iris,
    /// A picture, a film or a document that is on its way.
    Swirl,
    /// Two places that are compared or kept the same.
    Chase,
    /// The same thing once more.
    Turn,
}

impl Kind {
    pub const ALL: [Self; 7] = [
        Self::Ring,
        Self::Dots,
        Self::Ticks,
        Self::Iris,
        Self::Swirl,
        Self::Chase,
        Self::Turn,
    ];
}

/// Seconds for one round.
const ROUND: f64 = 1.1;

/// How bright a place is that the light passed `ago`, from 0 for now to 1 for a round ago.
fn tail(ago: f32) -> f32 {
    0.05 + 0.95 * (1.0 - ago).powf(1.5)
}

/// The same for one of `n` pieces, which lights up before the light has reached the next one.
fn light(ago: f32, n: usize) -> f32 {
    let soon = (ago - 1.0) * n as f32 + 1.0;
    match soon > 0.0 {
        true => lerp(tail(1.0)..=1.0, soon),
        false => tail(ago),
    }
}

/// Clockwise from the top, for `turn` from 0 to 1.
fn way(turn: f32) -> Vec2 {
    let a = turn * TAU;
    vec2(a.sin(), -a.cos())
}

/// A point of a band: its middle, the direction across, half of its width, and its color.
type Rib = (Pos2, Vec2, f32, Color32);

/// A band that can change its width and color on its way, with smooth edges.
fn band(p: &Painter, ribs: &[Rib]) {
    let soft = 1.0 / p.pixels_per_point();
    let mut mesh = Mesh::default();
    let mut rib = |(at, across, half, color): Rib| {
        let half = (half - soft / 2.0).max(0.0);
        mesh.colored_vertex(at + across * (half + soft), Color32::TRANSPARENT);
        mesh.colored_vertex(at + across * half, color);
        mesh.colored_vertex(at - across * half, color);
        mesh.colored_vertex(at - across * (half + soft), Color32::TRANSPARENT);
    };
    let (Some(&first), Some(&last)) = (ribs.first(), ribs.last()) else {
        return;
    };
    // The ends are smooth, too.
    let end = |(at, across, half, _): Rib, side: f32| {
        let out = vec2(across.y, -across.x) * side * soft;
        (at + out, across, half, Color32::TRANSPARENT)
    };
    let along = |r: Rib| vec2(r.1.y, -r.1.x);
    let ahead = ribs.get(1).map_or(1.0, |r| {
        if along(first).dot(r.0 - first.0) > 0.0 {
            1.0
        } else {
            -1.0
        }
    });
    rib(end(first, -ahead));
    ribs.iter().for_each(|r| rib(*r));
    rib(end(last, ahead));
    for i in 0..ribs.len() as u32 + 1 {
        for j in 0..3 {
            let a = i * 4 + j;
            mesh.add_triangle(a, a + 1, a + 4);
            mesh.add_triangle(a + 1, a + 4, a + 5);
        }
    }
    p.add(Shape::mesh(mesh));
}

/// A part of a circle that ends at `head` and goes back by `length`, both in rounds.
fn arc(
    p: &Painter,
    c: Pos2,
    r: f32,
    half: f32,
    head: f32,
    length: f32,
    color: impl Fn(f32) -> Color32,
) {
    let steps = (r * length * 4.0).clamp(12.0, 96.0) as usize;
    let rib = |i: usize| {
        let part = i as f32 / steps as f32;
        let out = way(head - part * length);
        (c + out * r, out, half, color(part))
    };
    band(p, &(0..=steps).map(rib).collect::<Vec<_>>());
}

/// The point of an arrow that goes clockwise along a circle.
fn point(p: &Painter, c: Pos2, r: f32, size: f32, head: f32, color: Color32) {
    let out = way(head);
    let on = vec2(-out.y, out.x);
    let at = c + out * r;
    let all = vec![
        at + on * size * 1.15,
        at - on * size * 0.25 - out * size,
        at - on * size * 0.25 + out * size,
    ];
    p.add(Shape::convex_polygon(all, color, (0.0, color)));
}

/// How far behind its head the shaft of an arrow ends, so that they don't lie on each other.
fn neck(r: f32, size: f32) -> f32 {
    size * 0.25 / r / TAU
}

/// The blades of a camera's iris, around a hole of the size `hole`.
fn iris(p: &Painter, c: Pos2, r: f32, hole: f32, n: usize, color: impl Fn(usize) -> Color32) {
    let gap = (r * 0.045).max(0.5);
    // The edge `i` touches the hole and goes on to the rim, moved by `side` for the gap.
    let edge = |i: f32, side: f32| {
        let out = way(i / n as f32);
        (out * (hole + side), vec2(-out.y, out.x))
    };
    let rim = |(q, on): (Vec2, Vec2)| {
        let along = (r * r - q.length_sq()).max(0.0).sqrt();
        q - on * along
    };
    let cross = |(a, u): (Vec2, Vec2), (b, v): (Vec2, Vec2)| {
        let d = b - a;
        a + u * ((d.x * v.y - d.y * v.x) / (u.x * v.y - u.y * v.x))
    };
    for i in 0..n {
        let (here, after) = (edge(i as f32, gap), edge(i as f32 + 1.0, -gap));
        let (a, b) = (rim(here), rim(after));
        let from = a.x.atan2(-a.y);
        let to = from + (b.x.atan2(-b.y) - from).rem_euclid(TAU);
        let mut all: Vec<_> = (0..=8)
            .map(|k| c + way(lerp(from..=to, k as f32 / 8.0) / TAU) * r)
            .collect();
        all.push(c + cross(after, here));
        let color = color(i);
        p.add(Shape::convex_polygon(all, color, (0.0, color)));
    }
}

/// Draws one frame. `turn` is where the light is, from 0 to 1.
fn draw(p: &Painter, kind: Kind, c: Pos2, r: f32, turn: f32, ink: Color32) {
    let shade = |part: f32| ink.gamma_multiply(part);
    let ago = |i: usize, n: usize| (turn - i as f32 / n as f32).rem_euclid(1.0);
    let small = r < 13.0;
    match kind {
        Kind::Ring => {
            let half = (r * 0.15).max(1.1);
            arc(p, c, r - half, half, turn, 1.0, |a| shade(tail(a)));
        }
        Kind::Dots => {
            let n = if small { 12 } else { 24 };
            let size = r * 0.62 * TAU / 2.0 / n as f32;
            for i in 0..n {
                let at = c + way(i as f32 / n as f32) * (r - size);
                p.circle_filled(at, size, shade(light(ago(i, n), n)));
            }
        }
        Kind::Ticks => {
            let n = if small { 12 } else { 20 };
            let half = r * 0.27 * TAU / 2.0 / n as f32 * 1.5;
            for i in 0..n {
                let out = way(i as f32 / n as f32);
                let across = vec2(-out.y, out.x);
                let color = shade(light(ago(i, n), n));
                let end = |away: f32, wide: f32| (c + out * r * away, across, half * wide, color);
                band(p, &[end(0.6, 0.8), end(1.0, 1.25)]);
            }
        }
        Kind::Iris => iris(p, c, r, r * 0.42, 8, |i| shade(light(ago(i, 8), 8))),
        Kind::Swirl => {
            let n = 10;
            for i in 0..n {
                let color = shade(light(ago(i, n), n));
                let at = |k: usize| {
                    let part = k as f32 / 10.0;
                    // From the hole outwards, bent against the turn.
                    let a = (i as f32 - part * 1.9) / n as f32;
                    c + way(a) * r * lerp(0.13..=0.97, part)
                };
                let rib = |k: usize| {
                    let on = (at((k + 1).min(10)) - at(k.max(1) - 1)).normalized();
                    let wide = lerp(0.035..=0.17, k as f32 / 10.0) * r;
                    (at(k), vec2(-on.y, on.x), wide, color)
                };
                band(p, &(0..=10).map(rib).collect::<Vec<_>>());
            }
        }
        Kind::Chase => {
            let (half, size) = ((r * 0.13).max(1.0), r * 0.31);
            let r = r - size;
            for (head, bright) in [(turn, 1.0), (turn + 0.5, 0.55)] {
                let fade = |a: f32| shade(bright * (1.0 - a * 0.92));
                arc(p, c, r, half, head - neck(r, size), 0.31, fade);
                point(p, c, r, size, head, shade(bright));
            }
        }
        Kind::Turn => {
            let (half, size) = ((r * 0.14).max(1.0), r * 0.34);
            let r = r - size;
            arc(p, c, r, half, turn - neck(r, size), 0.76, |a| {
                shade(tail(a))
            });
            point(p, c, r, size, turn, ink);
        }
    }
}

/// Draws it there, `size` wide, and goes on with it in the next frame.
pub fn paint(ui: &Ui, kind: Kind, center: Pos2, size: f32, ink: Color32) {
    let turn = match motion::level(ui.ctx()) {
        Level::Still => 0.0,
        _ => {
            ui.ctx().request_repaint();
            (ui.input(|i| i.time) / ROUND).fract() as f32
        }
    };
    draw(ui.painter(), kind, center, size / 2.0, turn, ink);
}

/// As high as text, for a line or next to a button.
pub fn small(ui: &mut Ui, kind: Kind) -> Response {
    sized(ui, kind, 20.0)
}

pub fn sized(ui: &mut Ui, kind: Kind, size: f32) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    r.widget_info(|| WidgetInfo::new(Role::ProgressIndicator));
    if ui.is_rect_visible(rect) {
        paint(ui, kind, rect.center(), size, Tokens::of(ui).text);
    }
    r
}

/// Says what is going on, in one line.
pub fn line(ui: &mut Ui, kind: Kind, text: &str) {
    ui.horizontal(|ui| {
        small(ui, kind);
        ui.label(text);
    });
}

/// In the middle of the room that is waiting for its contents.
pub fn wide(ui: &mut Ui, kind: Kind, text: &str) {
    let t = Tokens::of(ui);
    let all = ui.available_height();
    let before = ui.opacity();
    let id = ui.next_auto_id().with("loader");
    ui.multiply_opacity(motion::late(ui.ctx(), id));
    ui.vertical_centered(|ui| {
        ui.add_space(((all - 84.0) / 2.0).max(8.0));
        sized(ui, kind, 48.0);
        ui.add_space(12.0);
        ui.label(RichText::new(text).font(regular(13.5)).color(t.muted));
    });
    ui.set_opacity(before);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_never_jumps() {
        for n in [8, 12, 24] {
            let mut last = light(0.0, n);
            for i in 1..=1000 {
                let now = light(i as f32 / 1000.0, n);
                assert!((0.0..=1.0).contains(&now));
                assert!((now - last).abs() < 0.05, "{n} at {i}: {last} to {now}");
                last = now;
            }
            // A round later it is where it began.
            assert!((last - light(0.0, n)).abs() < 0.01);
        }
    }
}
