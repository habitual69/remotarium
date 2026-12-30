//! What a program without a window and the app that shows it say to each other.
//!
//! A finished picture is a list of triangles and the images in them. Most of it is the same as
//! the picture before, so only what lies between the first and the last change is sent.
use super::talk::Facts;
use crate::desktop::notify::Answer;
use eframe::{
    egui::{
        ColorImage, CursorIcon, Mesh, OutputCommand, RawInput, Rect, TextureId, TextureOptions,
        ViewportCommand,
        epaint::{ClippedPrimitive, ImageData, ImageDelta, Primitive, Vertex},
        output::IMEOutput,
    },
    epaint::textures::TexturesDelta,
};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{Read, Write};

/// Both sides must have the same. Goes up with every change here, and with every new egui.
pub const VERSION: u32 = 1;

/// No honest message is larger.
const MOST: u64 = 512 << 20;

#[derive(Debug, thiserror::Error)]
pub enum Garbled {
    #[error("the message could not be read: {0}")]
    Unreadable(String),
    #[error("the picture does not fit the one before")]
    Unfitting,
}

/// From the app that shows the interface.
#[derive(Serialize, Deserialize)]
pub enum Ask {
    /// What the mouse and the keyboard did, and how large the window is.
    Input(Box<RawInput>),
    /// The last picture arrived, so the next one may come.
    Seen,
    /// The person clicked on a message of the system.
    Answered(Answer),
    /// Something changed about this computer.
    Facts(Facts),
}

/// Everything that is not in the picture itself.
#[derive(Default, Serialize, Deserialize)]
pub struct Around {
    pub cursor: CursorIcon,
    pub commands: Vec<OutputCommand>,
    /// Text is being typed there.
    pub ime: Option<IMEOutput>,
    /// The app with the window shows a film in the place of this image.
    pub film: Option<TextureId>,
    /// For the window, such as to close it.
    pub window: Vec<ViewportCommand>,
}

/// A picture that can be painted.
#[derive(Default, Clone)]
pub struct Picture {
    pub scale: f32,
    pub parts: Vec<Part>,
}

#[derive(Clone, PartialEq)]
pub struct Part {
    pub clip: Rect,
    pub mesh: Mesh,
}

impl Picture {
    pub fn new(scale: f32, all: Vec<ClippedPrimitive>) -> Self {
        let part = |p: ClippedPrimitive| match p.primitive {
            Primitive::Mesh(mesh) => Some(Part {
                clip: p.clip_rect,
                mesh,
            }),
            // Nothing here draws with either of these.
            Primitive::Callback(_) | Primitive::Clear(_) => None,
        };
        Self {
            scale,
            parts: all.into_iter().filter_map(part).collect(),
        }
    }
}

/// A whole image, or a piece of one that is there already.
#[derive(Serialize, Deserialize)]
struct Pixels {
    id: TextureId,
    size: [usize; 2],
    at: Option<[usize; 2]>,
    options: TextureOptions,
}

/// How many numbers stay the same at both ends, and how many new ones are in between.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Change {
    front: usize,
    new: usize,
    back: usize,
}

impl Change {
    fn between<T: PartialEq>(old: &[T], new: &[T]) -> Self {
        let both = old.iter().zip(new);
        let front = both.take_while(|(a, b)| a == b).count();
        let both = old[front..].iter().rev().zip(new[front..].iter().rev());
        let back = both.take_while(|(a, b)| a == b).count();
        Self {
            front,
            new: new.len() - front - back,
            back,
        }
    }
    fn of<'a, T>(&self, new: &'a [T]) -> &'a [T] {
        &new[self.front..self.front + self.new]
    }
    fn apply<T: Copy>(&self, old: &[T], new: &[T]) -> Option<Vec<T>> {
        let front = old.get(..self.front)?;
        let back = old.get(old.len().checked_sub(self.back)?..)?;
        (self.front + self.back <= old.len()).then(|| [front, new, back].concat())
    }
}

#[derive(Serialize, Deserialize)]
struct Piece {
    clip: Rect,
    texture: TextureId,
    corners: Change,
    order: Change,
}

/// Before the raw numbers, which follow in the same order.
#[derive(Serialize, Deserialize)]
struct Head {
    around: Around,
    scale: f32,
    pieces: Vec<Piece>,
    pixels: Vec<Pixels>,
    gone: Vec<TextureId>,
}

/// Indexes as steps from the one before. These stay the same if something is added in front.
fn steps(order: &[u32]) -> Vec<u32> {
    let mut last = 0;
    let step = |i: &u32| i.wrapping_sub(std::mem::replace(&mut last, *i));
    order.iter().map(step).collect()
}
fn unsteps(steps: &[u32]) -> Vec<u32> {
    let mut last = 0_u32;
    let add = |s: &u32| {
        last = last.wrapping_add(*s);
        last
    };
    steps.iter().map(add).collect()
}

/// What the other side has, to send only what is new.
#[derive(Default)]
pub struct Known(Vec<Part>);

impl Known {
    /// The message that turns the last picture into this one.
    pub fn send(
        &mut self,
        picture: Picture,
        mut textures: TexturesDelta,
        around: Around,
    ) -> Vec<u8> {
        let nothing = Mesh::default();
        let mut raw: Vec<u8> = vec![];
        let mut pieces = Vec::with_capacity(picture.parts.len());
        for (i, p) in picture.parts.iter().enumerate() {
            let old = self.0.get(i).map_or(&nothing, |o| &o.mesh);
            let corners = Change::between(&old.vertices, &p.mesh.vertices);
            let (before, now) = (steps(&old.indices), steps(&p.mesh.indices));
            let order = Change::between(&before, &now);
            raw.extend_from_slice(bytemuck::cast_slice(corners.of(&p.mesh.vertices)));
            raw.extend_from_slice(bytemuck::cast_slice(order.of(&now)));
            pieces.push(Piece {
                clip: p.clip,
                texture: p.mesh.texture_id,
                corners,
                order,
            });
        }
        let mut pixels = vec![];
        for (id, deltas) in textures.set.drain() {
            for d in deltas {
                let ImageData::Color(image) = d.image;
                raw.extend_from_slice(bytemuck::cast_slice(image.pixels()));
                pixels.push(Pixels {
                    id,
                    size: image.resolution(),
                    at: d.pos,
                    options: d.options,
                });
            }
        }
        let head = Head {
            around,
            scale: picture.scale,
            pieces,
            pixels,
            gone: textures.free.drain().collect(),
        };
        self.0 = picture.parts;
        pack(&head, &raw)
    }

    /// The picture that a message leads to.
    pub fn receive(&mut self, message: &[u8]) -> Result<(Picture, TexturesDelta, Around), Garbled> {
        let (head, raw): (Head, Vec<u8>) = unpack(message)?;
        let mut raw = raw.as_slice();
        let nothing = Mesh::default();
        let mut parts = Vec::with_capacity(head.pieces.len());
        for (i, p) in head.pieces.iter().enumerate() {
            let old = self.0.get(i).map_or(&nothing, |o| &o.mesh);
            let corners: Vec<Vertex> = take(&mut raw, p.corners.new)?;
            let order: Vec<u32> = take(&mut raw, p.order.new)?;
            let vertices = p.corners.apply(&old.vertices, &corners);
            let indices = p.order.apply(&steps(&old.indices), &order);
            let (vertices, indices) = vertices.zip(indices).ok_or(Garbled::Unfitting)?;
            let mesh = Mesh {
                indices: unsteps(&indices),
                vertices,
                texture_id: p.texture,
            };
            // The graphics chip would read past the end.
            if !mesh.is_valid() || !mesh.indices.len().is_multiple_of(3) {
                return Err(Garbled::Unfitting);
            }
            parts.push(Part { clip: p.clip, mesh });
        }
        let mut images = vec![];
        for p in head.pixels {
            let count = p.size[0].checked_mul(p.size[1]);
            let pixels = take(&mut raw, count.ok_or(Garbled::Unfitting)?)?;
            let image = ColorImage::new(p.size, pixels);
            let delta = match p.at {
                Some(at) => ImageDelta::partial(at, image, p.options),
                None => ImageDelta::full(image, p.options),
            };
            images.push((p.id, delta));
        }
        // Only now, because it must not be thrown away.
        let mut textures = TexturesDelta::default();
        for (id, delta) in images {
            textures.push(id, delta);
        }
        textures.free.extend(head.gone);
        self.0.clone_from(&parts);
        let scale = head.scale;
        Ok((Picture { scale, parts }, textures, head.around))
    }
}

fn take<T: bytemuck::Pod>(raw: &mut &[u8], count: usize) -> Result<Vec<T>, Garbled> {
    let len = count.checked_mul(size_of::<T>());
    let (mine, rest) = len
        .and_then(|len| raw.split_at_checked(len))
        .ok_or(Garbled::Unfitting)?;
    *raw = rest;
    Ok(bytemuck::pod_collect_to_vec(mine))
}

fn unreadable(e: impl std::fmt::Display) -> Garbled {
    Garbled::Unreadable(e.to_string())
}

fn pack(head: &impl Serialize, raw: &[u8]) -> Vec<u8> {
    let head = postcard::to_stdvec(head).expect("only plain values");
    let mut out = DeflateEncoder::new(vec![], Compression::fast());
    let len = (head.len() as u32).to_le_bytes();
    for part in [&len, head.as_slice(), raw] {
        out.write_all(part).expect("memory takes everything");
    }
    out.finish().expect("memory takes everything")
}

fn unpack<T: DeserializeOwned>(message: &[u8]) -> Result<(T, Vec<u8>), Garbled> {
    let mut all = vec![];
    let most = DeflateDecoder::new(message)
        .take(MOST)
        .read_to_end(&mut all);
    most.map_err(unreadable)?;
    let (len, rest) = all.split_first_chunk().ok_or(Garbled::Unfitting)?;
    let len = u32::from_le_bytes(*len) as usize;
    let (head, raw) = rest.split_at_checked(len).ok_or(Garbled::Unfitting)?;
    let head = postcard::from_bytes(head).map_err(unreadable)?;
    Ok((head, raw.to_vec()))
}

impl Ask {
    pub fn send(&self) -> Vec<u8> {
        pack(self, &[])
    }
    pub fn receive(message: &[u8]) -> Result<Self, Garbled> {
        unpack(message).map(|(ask, _)| ask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Color32, pos2, vec2};

    fn square(x: f32) -> Part {
        let mut mesh = Mesh::default();
        for i in 0..4 {
            let rect = Rect::from_min_size(pos2(x + 20.0 * i as f32, 0.0), vec2(9.0, 9.0));
            mesh.add_colored_rect(rect, Color32::RED);
        }
        let clip = Rect::EVERYTHING;
        Part { clip, mesh }
    }
    fn picture(parts: &[Part]) -> Picture {
        Picture {
            scale: 1.5,
            parts: parts.to_vec(),
        }
    }

    #[test]
    fn every_picture_arrives_as_it_was() {
        let (mut here, mut there) = (Known::default(), Known::default());
        let mut grown = square(0.0);
        // In the middle, where everything behind it moves.
        let more = square(500.0).mesh;
        let mut mesh = Mesh::default();
        mesh.append_ref(&more);
        mesh.append_ref(&grown.mesh);
        grown.mesh = mesh;
        let all = [
            vec![square(0.0), square(1.0)],
            vec![square(0.0), square(2.0)],
            vec![grown, square(2.0)],
            vec![square(2.0)],
            vec![],
            vec![square(3.0), square(0.0), square(1.0)],
        ];
        for parts in all {
            let sent = here.send(picture(&parts), Default::default(), Around::default());
            let (got, _, _) = there.receive(&sent).unwrap();
            assert!(got.parts == parts && got.scale == 1.5);
        }
    }

    #[test]
    fn what_stays_the_same_is_not_sent() {
        let mut here = Known::default();
        let many: Vec<_> = (0..200).map(|i| square(i as f32 * 1.37)).collect();
        let first = here.send(picture(&many), Default::default(), Around::default());
        let second = here.send(picture(&many), Default::default(), Around::default());
        assert!(second.len() * 5 < first.len(), "{}", second.len());
    }

    #[test]
    fn a_wrong_message_harms_nothing() {
        let part = [square(0.0)];
        let good = Known::default().send(picture(&part), Default::default(), Around::default());
        let mut far = Known::default();
        let _ = far.send(picture(&part), Default::default(), Around::default());
        let changed = far.send(
            picture(&[square(1.0)]),
            Default::default(),
            Around::default(),
        );
        // Meant for somebody who has the first picture.
        assert!(Known::default().receive(&changed).is_err());
        for cut in [0, 3, good.len() / 2] {
            assert!(Known::default().receive(&good[..cut]).is_err());
        }
        let mut bad = square(0.0);
        bad.mesh.indices[4] = 4000;
        let bad = Known::default().send(picture(&[bad]), Default::default(), Around::default());
        assert!(Known::default().receive(&bad).is_err());
    }
}
