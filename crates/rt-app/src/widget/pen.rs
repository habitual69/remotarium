//! Drawing on glass: text with a halo, rings, bars and the surface itself.
use super::look::Ink;
use crate::theme::Tokens;
use crate::traffic::{KEPT, Speeds};
use eframe::egui::{
    Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke,
    epaint::PathShape,
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use std::{collections::VecDeque, f32::consts::TAU};

pub const ROUND: f32 = 26.0;

pub struct Pen<'a> {
    pub p: &'a Painter,
    pub ink: Ink,
    /// Nothing solid is behind the text.
    pub clear: bool,
}

impl Pen<'_> {
    /// Text in one line, cut off where it gets wider than `width`. Returns where it is.
    pub fn text(
        &self,
        at: Pos2,
        align: Align2,
        text: &str,
        font: FontId,
        color: Color32,
        width: f32,
    ) -> Rect {
        let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
        job.wrap = TextWrapping::truncate_at_width(width);
        let galley = self.p.layout_job(job);
        let rect = align.anchor_size(at, galley.size());
        if self.clear {
            // Wide and faint, then narrow and stronger.
            for (far, strength) in [(3.2, 0.3), (2.0, 0.6), (1.0, 1.0)] {
                let halo = self.ink.halo.gamma_multiply(strength);
                for i in 0..8 {
                    let a = i as f32 / 8.0 * TAU;
                    let at = rect.min + far * vec2(a.cos(), a.sin());
                    let g = galley.clone();
                    self.p.galley_with_override_text_color(at, g, halo);
                }
            }
        }
        self.p.galley(rect.min, galley, color);
        rect
    }

    fn arc(&self, center: Pos2, radius: f32, part: f32, stroke: Stroke) {
        let steps = (part * TAU * radius / 2.0).ceil().max(2.0) as usize;
        let at = |i: usize| {
            let a = part * TAU * i as f32 / steps as f32;
            center + radius * vec2(a.sin(), -a.cos())
        };
        self.p
            .add(PathShape::line((0..=steps).map(at).collect(), stroke));
        // Round ends.
        for i in [0, steps] {
            self.p
                .circle_filled(at(i), stroke.width / 2.0, stroke.color);
        }
    }

    /// A ring that is filled clockwise from the top.
    pub fn ring(&self, center: Pos2, size: f32, part: f32, color: Color32) {
        let width = (size * 0.125).max(5.0);
        let radius = (size - width) / 2.0;
        if self.clear {
            let around = Stroke::new(width + 3.0, self.ink.halo.gamma_multiply(0.5));
            self.p.circle_stroke(center, radius, around);
        }
        let empty = Stroke::new(width, self.ink.track);
        self.p.circle_stroke(center, radius, empty);
        if part >= 0.999 {
            let whole = Stroke::new(width, color);
            self.p.circle_stroke(center, radius, whole);
        } else if part > 0.0 {
            // Its round ends reach a little further.
            let ends = width / radius / TAU;
            let part = (part - ends).max(0.002);
            self.arc(center, radius, part, Stroke::new(width, color));
        }
    }

    pub fn bar(&self, rect: Rect, part: f32, color: Color32) {
        let r = rect.height() / 2.0;
        if self.clear {
            let halo = self.ink.halo.gamma_multiply(0.5);
            self.p.rect_filled(rect.expand(1.5), r + 1.5, halo);
        }
        self.p.rect_filled(rect, r, self.ink.track);
        if part > 0.0 {
            let mut full = rect;
            full.set_width((rect.width() * part).max(rect.height()));
            self.p.rect_filled(full, r, color);
        }
    }

    /// Sent and received during the last minute.
    pub fn graph(&self, rect: Rect, samples: &VecDeque<Speeds>) {
        let base = Stroke::new(1.0, self.ink.line);
        self.p.hline(rect.x_range(), rect.bottom(), base);
        let most = samples.iter().flatten().fold(0.0, |a: f64, b| a.max(*b));
        if most <= 0.0 {
            return;
        }
        let step = rect.width() / (KEPT - 1) as f32;
        let first = KEPT - samples.len().min(KEPT);
        let colors = [self.ink.up, self.ink.down];
        for (side, color) in colors.into_iter().enumerate().rev() {
            if !samples.iter().any(|s| s[side] > 0.0) {
                continue;
            }
            let points: Vec<_> = samples
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let x = rect.left() + (first + i) as f32 * step;
                    // Room for half of the line.
                    let high = (s[side] / most) as f32 * (rect.height() - 2.0);
                    pos2(x, rect.bottom() - high)
                })
                .collect();
            let mut mesh = Mesh::default();
            for (i, q) in points.iter().enumerate() {
                mesh.colored_vertex(*q, color.gamma_multiply(0.32));
                mesh.colored_vertex(pos2(q.x, rect.bottom()), color.gamma_multiply(0.10));
                if i > 0 {
                    let n = i as u32 * 2;
                    mesh.add_triangle(n - 2, n - 1, n);
                    mesh.add_triangle(n - 1, n, n + 1);
                }
            }
            self.p.add(Shape::mesh(mesh));
            self.p.add(PathShape::line(points, Stroke::new(2.0, color)));
        }
    }

    /// The card. On glass only its edge, and as much color as people asked for.
    pub fn surface(&self, rect: Rect, radius: f32, tint: f32) {
        let fill = match self.clear {
            true if tint <= 0.0 => Color32::TRANSPARENT,
            true => self.ink.back.gamma_multiply(tint * 0.92),
            false => self.ink.back,
        };
        if fill != Color32::TRANSPARENT {
            self.p.rect_filled(rect, radius, fill);
        }
        self.surface_edge(rect, radius);
    }

    pub fn surface_edge(&self, rect: Rect, radius: f32) {
        let light = Tokens {
            shine: self.ink.shine,
            line: self.ink.line,
            ..Tokens::DARK
        };
        self.p.add(crate::widgets::glass::edge(light, rect, radius));
    }
}
