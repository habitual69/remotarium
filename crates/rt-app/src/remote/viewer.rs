//! Paints what a program without a window drew.
use super::wire::{Around, Garbled, Known, Picture};
use eframe::{
    egui::{ColorImage, Context, Shape, TextureHandle, TextureId, Ui},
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
        // The graphics chip takes nothing else, and would end this whole program.
        let most = ctx.input(|i| i.max_texture_side);
        let fits = |image: &ColorImage| image.resolution().iter().all(|n| (1..=most).contains(n));
        for id in self.gone.drain(..) {
            self.textures.remove(&id);
        }
        for (id, changes) in delta.set.drain() {
            for change in changes {
                let ImageData::Color(image) = change.image;
                if !fits(&image) {
                    return Err(Garbled::Unfitting);
                }
                match (change.pos, self.textures.get_mut(&id)) {
                    (Some(at), Some(t)) => {
                        let (part, whole) = (image.resolution(), t.resolution());
                        let inside = |i: usize| {
                            let end = at[i].checked_add(part[i]);
                            end.is_some_and(|end| end <= whole[i])
                        };
                        if inside(0) && inside(1) {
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

    pub fn is_empty(&self) -> bool {
        self.picture.parts.is_empty()
    }

    /// Fills the window. Both sides count from its top left corner. `film` is shown instead of
    /// the image with the first number.
    pub fn paint(&self, ui: &Ui, film: Option<(TextureId, TextureId)>) {
        // The window may have moved to a screen with another scale since.
        let scale = self.picture.scale / ui.pixels_per_point();
        for part in &self.picture.parts {
            let id = part.mesh.texture_id;
            let film = film.filter(|f| f.0 == id).map(|f| f.1);
            let Some(texture) = film.or_else(|| Some(self.textures.get(&id)?.id())) else {
                continue;
            };
            let (mut mesh, mut clip) = (part.mesh.clone(), part.clip);
            mesh.texture_id = texture;
            if scale != 1.0 {
                clip = clip * scale;
                for v in &mut mesh.vertices {
                    v.pos = (v.pos.to_vec2() * scale).to_pos2();
                }
            }
            ui.painter().with_clip_rect(clip).add(Shape::mesh(mesh));
        }
    }
}
