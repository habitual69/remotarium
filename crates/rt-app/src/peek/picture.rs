//! Photos that are read without mpv, and drawing any picture the right way up.
use eframe::egui::{
    Color32, ColorImage, Context, Mesh, Painter, Pos2, Rect, Shape, TextureHandle, TextureId,
    TextureOptions, Vec2, pos2, vec2,
};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, metadata::Orientation};
use rt_core::peek::Turn;
use std::io::Cursor;

pub struct Picture {
    pub texture: TextureHandle,
}

impl Picture {
    pub fn new(ctx: &Context, image: ColorImage) -> Self {
        let texture = ctx.load_texture("preview", image, TextureOptions::LINEAR);
        Self { texture }
    }
}

/// Upright, and not larger than `room`.
pub fn decode(bytes: &[u8], room: [usize; 2]) -> Result<ColorImage, String> {
    let bad = |e: image::ImageError| match e {
        image::ImageError::Limits(_) => "the picture is too large".to_owned(),
        _ => "the picture is damaged, or of a kind that is not known".to_owned(),
    };
    // Its content tells the kind, as endings are often wrong.
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let mut decoder = reader
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(bad)?;
    // It may claim any size, and memory for all of it is taken at once.
    let mut limits = Limits::default();
    limits.reserve(decoder.total_bytes()).map_err(bad)?;
    decoder.set_limits(limits).map_err(bad)?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(bad)?;
    if image.width() == 0 || image.height() == 0 {
        return Err("the picture has no size".into());
    }
    let [w, h] = room.map(|n| n.max(1) as u32);
    let longest = w.max(h);
    if image.width() > longest || image.height() > longest {
        image = image.thumbnail(longest, longest);
    }
    image.apply_orientation(turn);
    if image.width() > w || image.height() > h {
        image = image.thumbnail(w, h);
    }
    let image = image.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, &image))
}

/// Where something of this size goes in the middle of `room`, as large as possible, or at most
/// as large as it is.
pub fn place(size: Vec2, room: Rect, grow: bool) -> Rect {
    let mut by = (room.width() / size.x).min(room.height() / size.y);
    if !grow {
        by = by.min(1.0);
    }
    Rect::from_center_size(room.center(), size * by.max(0.0))
}

/// Draws a picture into `rect`, which already has the shape of the turned one.
pub fn paint(p: &Painter, texture: TextureId, rect: Rect, turn: Turn) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    let mut mesh = Mesh::with_texture(texture);
    for (at, from) in corners.into_iter().zip(sources(turn)) {
        mesh.vertices.push(eframe::egui::epaint::Vertex {
            pos: at,
            uv: from,
            color: Color32::WHITE,
        });
    }
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    p.add(Shape::mesh(mesh));
}

/// Which corner of the file's picture is seen at the top left, top right, bottom right and
/// bottom left.
fn sources(turn: Turn) -> [Pos2; 4] {
    let all = [
        pos2(0.0, 0.0),
        pos2(1.0, 0.0),
        pos2(1.0, 1.0),
        pos2(0.0, 1.0),
    ];
    [0, 1, 2, 3].map(|seen: usize| {
        let seen = if turn.mirrored {
            [1, 0, 3, 2][seen]
        } else {
            seen
        };
        all[(seen + 4 - usize::from(turn.quarters % 4)) % 4]
    })
}

/// Its size once it is turned.
pub fn turned(size: [usize; 2], turn: Turn) -> Vec2 {
    let [w, h] = size.map(|n| n as f32);
    if turn.swaps_sides() {
        vec2(h, w)
    } else {
        vec2(w, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgb, RgbImage};

    /// Red at the top left, green at the top right, blue at the bottom left.
    fn sample() -> RgbImage {
        RgbImage::from_fn(60, 40, |x, y| match (x < 30, y < 20) {
            (true, true) => Rgb([255, 0, 0]),
            (false, true) => Rgb([0, 255, 0]),
            (true, false) => Rgb([0, 0, 255]),
            _ => Rgb([255, 255, 255]),
        })
    }
    fn file(format: ImageFormat) -> Vec<u8> {
        let mut all = Cursor::new(vec![]);
        let mut image = DynamicImage::from(sample());
        if format == ImageFormat::Ico {
            // These always can be seen through.
            image = image.into_rgba8().into();
        }
        image.write_to(&mut all, format).unwrap();
        all.into_inner()
    }
    fn is(c: Color32, wanted: Color32) -> bool {
        let far = |a: u8, b: u8| a.abs_diff(b) > 12;
        !(far(c.r(), wanted.r()) || far(c.g(), wanted.g()) || far(c.b(), wanted.b()))
    }

    #[test]
    fn every_kind_is_read() {
        use ImageFormat::*;
        for f in [Jpeg, Png, Gif, WebP, Bmp, Tiff, Ico] {
            let i = decode(&file(f), [500, 500]).unwrap_or_else(|e| panic!("{f:?}: {e}"));
            assert_eq!(i.resolution(), [60, 40], "{f:?}");
            assert!(is(i[(5, 5)], Color32::RED), "{f:?}: {:?}", i[(5, 5)]);
            assert!(is(i[(55, 5)], Color32::GREEN), "{f:?}: {:?}", i[(55, 5)]);
        }
    }

    #[test]
    fn large_ones_shrink_and_damaged_ones_say_so() {
        let i = decode(&file(ImageFormat::Png), [30, 30]).unwrap();
        assert_eq!(i.resolution(), [30, 20]);
        let whole = file(ImageFormat::Png);
        assert!(decode(&whole[..60], [30, 30]).is_err());
        assert!(decode(b"no picture", [30, 30]).is_err());
    }

    /// These would end the program: more memory than there is, and a texture without a size.
    #[test]
    fn impossible_sizes_are_refused() {
        let mut png = file(ImageFormat::Png);
        png[16..24].copy_from_slice(&[0, 1, 0x86, 0xA0, 0, 1, 0x86, 0xA0]);
        // The checksum over the kind and the content of this part.
        let mut sum = u32::MAX;
        for b in &png[12..29] {
            sum ^= u32::from(*b);
            for _ in 0..8 {
                sum = (sum >> 1) ^ (0xEDB8_8320 * (sum & 1));
            }
        }
        png[29..33].copy_from_slice(&(!sum).to_be_bytes());
        let e = decode(&png, [500, 500]).unwrap_err();
        assert_eq!(e, "the picture is too large");

        let mut gif = file(ImageFormat::Gif);
        gif[6..10].fill(0);
        assert!(decode(&gif, [500, 500]).is_err());
        let mut bmp = file(ImageFormat::Bmp);
        bmp[22..26].fill(0);
        assert!(decode(&bmp, [500, 500]).is_err());
    }

    /// Cameras store every photo lying down, and note how they were held.
    #[test]
    fn photos_stand_upright() {
        let jpeg = file(ImageFormat::Jpeg);
        let with = |n: u8| {
            let mut exif = b"\xFF\xE1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
            exif.extend([0x12, 1, 3, 0, 1, 0, 0, 0, n, 0, 0, 0, 0, 0, 0, 0]);
            [&jpeg[..2], &exif, &jpeg[2..]].concat()
        };
        let i = decode(&with(1), [500, 500]).unwrap();
        assert_eq!(i.resolution(), [60, 40]);
        // Turned right: what was at the bottom left comes to the top left.
        let i = decode(&with(6), [500, 500]).unwrap();
        assert_eq!(i.resolution(), [40, 60]);
        assert!(is(i[(5, 5)], Color32::BLUE) && is(i[(35, 5)], Color32::RED));
        let i = decode(&with(8), [30, 30]).unwrap();
        assert_eq!(i.resolution(), [20, 30]);
        assert!(is(i[(2, 2)], Color32::GREEN), "{:?}", i[(2, 2)]);
    }

    /// Drawing turned must give what turning the pixels gives.
    #[test]
    fn corners_come_from_the_right_place() {
        let image = sample();
        for quarters in 0..4 {
            for mirrored in [false, true] {
                let mut wanted = DynamicImage::from(image.clone());
                wanted = match quarters {
                    1 => wanted.rotate90(),
                    2 => wanted.rotate180(),
                    3 => wanted.rotate270(),
                    _ => wanted,
                };
                if mirrored {
                    wanted = wanted.fliph();
                }
                let wanted = wanted.to_rgb8();
                let (w, h) = wanted.dimensions();
                let turn = Turn { quarters, mirrored };
                let size = turned([60, 40], turn);
                assert_eq!(size, vec2(w as f32, h as f32));
                let seen = [(0, 0), (w - 1, 0), (w - 1, h - 1), (0, h - 1)];
                for ((x, y), from) in seen.into_iter().zip(sources(turn)) {
                    let from = image.get_pixel((from.x * 59.0) as u32, (from.y * 39.0) as u32);
                    assert_eq!(wanted.get_pixel(x, y), from, "{turn:?} at {x} {y}");
                }
            }
        }
    }
}
