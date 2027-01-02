//! Glass that bends what is behind it. In the middle it is flat. Towards the edge it gets round,
//! so that it shows what is further inside, with a little color, and catches light.
use super::look::{Ink, light};
use crate::{canvas::Canvas, desktop::wallpaper::Wallpaper};
use eframe::egui::{
    Color32, ColorImage, Context, Mesh, Painter, Pos2, Rect, Shape, TextureId, Vec2,
    epaint::{Vertex, WHITE_UV},
    lerp, vec2,
};
use image::{RgbaImage, imageops};
use std::f32::consts::FRAC_PI_2;

/// How wide the round part is. Less than the radius of the corners.
const ROUND_PART: f32 = 21.0;
/// How far inside the very edge looks.
const REACH: f32 = 46.0;
/// How much less red is bent, and how much more blue.
const COLORS: f32 = 0.09;
/// Points in a corner, and lines along the edge.
const CORNER: usize = 16;
const LINES: usize = 18;

/// The desktop behind the widget.
pub struct Pane {
    pub wallpaper: Wallpaper,
    pub frosted: bool,
    canvas: Canvas,
    /// Small, to see how bright it is somewhere.
    small: RgbaImage,
}

impl Pane {
    /// Takes a moment.
    pub fn new(ctx: &Context, wallpaper: Wallpaper, frosted: bool) -> Option<Self> {
        let all = wallpaper.paint(frosted)?;
        let size = [all.width() as usize, all.height() as usize];
        Some(Self {
            small: imageops::thumbnail(&all, 64, 36),
            canvas: Canvas::new(ctx, ColorImage::from_rgba_unmultiplied(size, all.as_raw())),
            wallpaper,
            frosted,
        })
    }

    /// How much light there is in a part of it, from 0 to 1.
    pub fn light(&self, part: Rect) -> f32 {
        let (w, h) = (self.small.width(), self.small.height());
        let range = |from: f32, to: f32, n: u32| {
            let first = ((from * n as f32).max(0.0) as u32).min(n - 1);
            first..=((to * n as f32).max(0.0) as u32).clamp(first, n - 1)
        };
        let (mut sum, mut n) = (0.0, 0.0);
        for y in range(part.top(), part.bottom(), h) {
            for x in range(part.left(), part.right(), w) {
                let [r, g, b, _] = self.small.get_pixel(x, y).0.map(f32::from);
                sum += light([r, g, b]);
                n += 1.0;
            }
        }
        sum / n
    }

    /// `part` is what of the desktop is behind `rect`.
    pub fn show(&self, p: &Painter, rect: Rect, radius: f32, part: Rect, ink: Ink) {
        let uv = |at: Pos2| part.min + (at - rect.min) / rect.size() * part.size();
        // One for each color. The others are added to the first.
        for (color, more) in [
            (Color32::from_rgba_premultiplied(255, 0, 0, 255), -COLORS),
            (Color32::from_rgba_premultiplied(0, 255, 0, 0), 0.0),
            (Color32::from_rgba_premultiplied(0, 0, 255, 0), COLORS),
        ] {
            let depth = |i: usize| ROUND_PART * (i as f32 / LINES as f32).powf(1.5);
            let mesh = bowl(
                rect,
                radius,
                self.canvas.id(),
                depth,
                |at, inside, depth| {
                    let steep = 1.0 - depth / ROUND_PART;
                    let shift =
                        REACH * (1.0 + more) * (1.0 - (1.0 - steep * steep).max(0.0).sqrt());
                    // The edge itself is soft.
                    let color = if depth <= 0.0 {
                        Color32::TRANSPARENT
                    } else {
                        color
                    };
                    (uv(at + inside * shift), color)
                },
            );
            p.add(Shape::mesh(mesh));
        }
        // Enough for text to be easy to read.
        let much = match (self.frosted, ink.dark) {
            (true, true) => 0.34,
            (true, false) => 0.42,
            (false, true) => 0.22,
            (false, false) => 0.30,
        };
        p.rect_filled(rect.shrink(0.5), radius, ink.back.gamma_multiply(much));
        // Light from the top left, which also leaves at the bottom right.
        let lit = |at: Pos2| {
            let q = (at - rect.center()) / rect.size();
            (q.x + q.y).abs().min(1.0)
        };
        let white = |a: f32| Color32::from_white_alpha((a * 255.0) as u8);
        let glow = bowl(
            rect,
            radius,
            TextureId::default(),
            |i| lerp(0.5..=15.0, i as f32 / LINES as f32),
            |at, _, depth| {
                let near = (1.0 - depth / 15.0).max(0.0).powi(2);
                (WHITE_UV, white(near * lerp(0.05..=0.26, lit(at))))
            },
        );
        p.add(Shape::mesh(glow));
        let rim = bowl(
            rect,
            radius,
            TextureId::default(),
            |i| [0.0, 0.8, 1.5, 2.6][i.min(3)],
            |at, _, depth| {
                let on = if (0.5..2.0).contains(&depth) {
                    1.0
                } else {
                    0.0
                };
                let much = lerp(0.10..=0.75, lit(at).powf(1.4));
                (WHITE_UV, white(on * much))
            },
        );
        p.add(Shape::mesh(rim));
    }
}

/// Lines along the edge, each further inside, and the flat part in the middle. `point` gets a
/// place, the way inside, and how far inside it is, and returns what is seen there.
fn bowl(
    rect: Rect,
    radius: f32,
    texture: TextureId,
    depth: impl Fn(usize) -> f32,
    point: impl Fn(Pos2, Vec2, f32) -> (Pos2, Color32),
) -> Mesh {
    let inner = rect.shrink(radius);
    let corners = [
        (inner.left_top(), 2.0),
        (inner.right_top(), 3.0),
        (inner.right_bottom(), 0.0),
        (inner.left_bottom(), 1.0),
    ];
    let around = corners.len() * (CORNER + 1);
    let mut mesh = Mesh::with_texture(texture);
    for line in 0..=LINES {
        let deep = depth(line);
        for (center, turn) in corners {
            for i in 0..=CORNER {
                let a = (turn + i as f32 / CORNER as f32) * FRAC_PI_2;
                let out = vec2(a.cos(), a.sin());
                let pos = center + (radius - deep) * out;
                let (uv, color) = point(pos, -out, deep);
                mesh.vertices.push(Vertex { pos, uv, color });
            }
        }
    }
    let at = |line: usize, i: usize| (line * around + i % around) as u32;
    for line in 0..LINES {
        for i in 0..around {
            let (a, b) = (at(line, i), at(line, i + 1));
            let (c, d) = (at(line + 1, i), at(line + 1, i + 1));
            mesh.add_triangle(a, b, c);
            mesh.add_triangle(b, d, c);
        }
    }
    for i in 1..around - 1 {
        mesh.add_triangle(at(LINES, 0), at(LINES, i), at(LINES, i + 1));
    }
    mesh
}
