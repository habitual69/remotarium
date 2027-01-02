//! Runs the app without a window, and draws it for somebody else.
use super::{
    server::no_window,
    wire::{Around, Known, Picture},
};
use crate::App;
use eframe::{
    egui::{
        Color32, ColorImage, Context, OutputCommand, RawInput, TextureId, TextureOptions,
        ViewportId,
    },
    epaint::{ImageData, ImageDelta, textures::TexturesDelta},
};
use std::{collections::HashMap, sync::Arc, time::Duration};

pub struct Stage {
    pub ctx: Context,
    pub app: App,
    known: Known,
    /// Everything that the pictures use, for somebody who comes later.
    textures: HashMap<TextureId, (ColorImage, TextureOptions)>,
    /// Pages and texts for the person, from a time when nothing was drawn.
    later: Vec<OutputCommand>,
}

/// One picture, ready to be sent.
pub struct Shown {
    pub message: Vec<u8>,
    /// When the next one is due, if nothing happens until then.
    pub next: Duration,
    /// Pages that it opens.
    pub links: Vec<String>,
}

impl Stage {
    pub fn new<E>(make: impl FnOnce(&Context) -> Result<App, E>) -> Result<Self, E> {
        let ctx = Context::default();
        let app = make(&ctx)?;
        Ok(Self {
            ctx,
            app,
            known: Known::default(),
            textures: HashMap::new(),
            later: vec![],
        })
    }

    /// Goes on with everything while nothing is drawn. `looks` if somebody only waits, such as with
    /// a minimized window.
    pub fn idle(&mut self, looks: bool) {
        let done = self.ctx.run_logic(&no_window(), |ctx| self.app.step(ctx));
        match looks {
            true => self.later.extend(done.platform_output.commands),
            // Nobody is there to copy a text or to see a page.
            false => self.later.clear(),
        }
    }

    /// Draws the next picture. `whole` sends every image again, for somebody new.
    pub fn draw(&mut self, input: RawInput, whole: bool) -> Shown {
        let mut out = self.ctx.run_ui(input, |ui| {
            self.app.step(ui.ctx());
            self.app.draw(ui);
        });
        let mut delta = std::mem::take(&mut out.textures_delta);
        clean_letters(&mut delta);
        self.keep(&delta);
        if whole {
            self.known = Known::default();
            delta = self.whole(delta);
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
        let scale = out.pixels_per_point;
        let shapes = std::mem::take(&mut out.shapes);
        let picture = Picture::new(scale, self.ctx.tessellate(shapes, scale));
        let window = out.viewport_output.remove(&ViewportId::ROOT);
        let page = |c: &OutputCommand| match c {
            OutputCommand::OpenUrl(o) => Some(o.url.clone()),
            _ => None,
        };
        let mut commands = std::mem::take(&mut self.later);
        commands.append(&mut out.platform_output.commands);
        let links = commands.iter().filter_map(page).collect();
        let around = Around {
            film: self.app.state.film_there(),
            cursor: out.platform_output.cursor_icon,
            commands,
            ime: out.platform_output.ime,
            window: window
                .as_ref()
                .map(|w| w.commands.clone())
                .unwrap_or_default(),
        };
        Shown {
            links,
            next: window.map_or(Duration::MAX, |w| w.repaint_delay),
            message: self.known.send(picture, delta, around),
        }
    }

    fn keep(&mut self, delta: &TexturesDelta) {
        for (id, changes) in &delta.set {
            for change in changes {
                let ImageData::Color(new) = &change.image;
                match (change.pos, self.textures.get_mut(id)) {
                    (Some(at), Some((image, _))) => paste(image, at, new),
                    _ => {
                        let new = (ColorImage::clone(new), change.options);
                        self.textures.insert(*id, new);
                    }
                }
            }
        }
    }

    /// All images, also those that only this picture still uses.
    fn whole(&self, mut delta: TexturesDelta) -> TexturesDelta {
        delta.set.clear();
        for (id, (image, options)) in &self.textures {
            delta.push(*id, ImageDelta::full(image.clone(), *options));
        }
        delta
    }
}

/// Where a letter has no ink, a server that had run for a while sent a colour without any opacity,
/// seen as red blocks beside the letters. No true pixel has that, so it can be told apart.
/// Why the drawing of letters leaves it there is not known.
fn clean_letters(delta: &mut TexturesDelta) {
    // The first image holds all letters.
    for change in delta
        .set
        .get_mut(&TextureId::default())
        .into_iter()
        .flatten()
    {
        let ImageData::Color(image) = &mut change.image;
        let wrong = |p: &Color32| p.r().max(p.g()).max(p.b()) > p.a();
        if image.pixels().iter().any(wrong) {
            let image = Arc::make_mut(image).pixels_mut();
            image
                .iter_mut()
                .filter(|p| wrong(p))
                .for_each(|p| *p = Color32::TRANSPARENT);
        }
    }
}

fn paste(image: &mut ColorImage, [x, y]: [usize; 2], new: &ColorImage) {
    let ([across, _], [w, h]) = (image.resolution(), new.resolution());
    for row in 0..h {
        let to = (y + row) * across + x;
        let from = &new.pixels()[row * w..][..w];
        if let Some(line) = image.pixels_mut().get_mut(to..to + w) {
            line.copy_from_slice(from);
        }
    }
}
