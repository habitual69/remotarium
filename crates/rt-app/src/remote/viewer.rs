//! Paints what a program without a window drew.
use super::wire::{Around, Garbled, Known, Picture};
use eframe::{
    egui::{Context, Shape, TextureHandle, TextureId, Ui},
    epaint::ImageData,
};
use std::collections::HashMap;

#[derive(Default)]
pub struct Viewer {
    known: Known,
    picture: Picture,
    /// Its images have other numbers there than here.
    textures: HashMap<TextureId, TextureHandle>,
    /// Not used after the picture that is shown now.
    gone: Vec<TextureId>,
}

impl Viewer {
    /// Takes the next picture. What else came with it is for the window.
    pub fn receive(&mut self, ctx: &Context, message: &[u8]) -> Result<Around, Garbled> {
        let (picture, mut delta, around) = self.known.receive(message)?;
        for id in self.gone.drain(..) {
            self.textures.remove(&id);
        }
        for (id, changes) in delta.set.drain() {
            for change in changes {
                let ImageData::Color(image) = change.image;
                match (change.pos, self.textures.get_mut(&id)) {
                    (Some(at), Some(t)) => {
                        let ([x, y], [w, h], [across, down]) =
                            (at, image.resolution(), t.resolution());
                        if x + w <= across && y + h <= down {
                            t.set_partial(at, image, change.options);
                        }
                    }
                    (None, Some(t)) => t.set(image, change.options),
                    (None, None) => {
                        let new = ctx.load_texture("from afar", image, change.options);
                        self.textures.insert(id, new);
                    }
                    // A piece of something that never came.
                    (Some(_), None) => {}
                }
            }
        }
        self.gone.extend(delta.free.drain());
        self.picture = picture;
        Ok(around)
    }

    /// Fills the window. Both sides count from its top left corner.
    pub fn paint(&self, ui: &Ui) {
        for part in &self.picture.parts {
            let Some(texture) = self.textures.get(&part.mesh.texture_id) else {
                continue;
            };
            let mut mesh = part.mesh.clone();
            mesh.texture_id = texture.id();
            ui.painter()
                .with_clip_rect(part.clip)
                .add(Shape::mesh(mesh));
        }
    }
}
