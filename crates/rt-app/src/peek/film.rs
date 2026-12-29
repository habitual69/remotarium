//! Films, songs and photos that mpv shows.
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions, Vec2};
use rt_core::{
    mpv::{Player, Playing},
    peek::Turn,
};

use super::picture::turned;

pub struct Film {
    /// Missing in pictures of the app.
    pub player: Option<Player>,
    pub photo: bool,
    /// Read from the notes of a photo by ourselves.
    turn: Turn,
    pub now: Playing,
    pub texture: Option<TextureHandle>,
    /// Where the person drags the time to.
    pub drag: Option<f64>,
    pub volume: f64,
}

impl Film {
    pub fn new(player: Player, photo: bool, turn: Turn, volume: f64) -> Self {
        Self {
            now: player.now(),
            player: Some(player),
            photo,
            turn,
            texture: None,
            drag: None,
            volume,
        }
    }
    /// For pictures of the app.
    pub fn pretend(now: Playing, texture: Option<TextureHandle>) -> Self {
        Self {
            player: None,
            photo: false,
            turn: Turn::default(),
            now,
            texture,
            drag: None,
            volume: 80.0,
        }
    }

    /// Takes over what the player has done since the last frame.
    pub fn update(&mut self, ctx: &Context, room: [usize; 2]) {
        let Some(player) = &self.player else { return };
        self.now = player.now();
        let turn = self.turn();
        // The player draws the picture before it is turned.
        let [w, h] = room;
        player.set_room(if turn.swaps_sides() { [h, w] } else { room });
        if let Some(f) = player.frame() {
            let image = ColorImage::from_rgba_premultiplied(f.size, &f.pixels);
            match &mut self.texture {
                Some(t) => t.set(image, TextureOptions::LINEAR),
                None => {
                    let new = ctx.load_texture("preview", image, TextureOptions::LINEAR);
                    self.texture = Some(new);
                }
            }
        }
    }

    pub fn turn(&self) -> Turn {
        match self.turn == Turn::default() {
            true => self.now.turn,
            false => self.turn,
        }
    }
    /// How large the picture in the file is, once it is turned.
    pub fn size(&self) -> Option<Vec2> {
        let size = match &self.texture {
            Some(t) => self.now.size.unwrap_or(t.resolution()),
            None => self.now.size?,
        };
        Some(turned(size, self.turn()))
    }

    /// It came to its end, and there was nothing to see or hear.
    pub fn is_empty(&self) -> bool {
        let nothing = self.photo || self.now.length.is_none();
        self.now.ended && self.texture.is_none() && nothing
    }

    pub fn is_playing(&self) -> bool {
        !(self.now.paused || self.now.ended)
    }
    pub fn toggle(&self) {
        if let Some(p) = &self.player {
            p.pause(self.is_playing());
        }
    }
    pub fn skip(&self, by: f64) {
        if let Some(p) = &self.player {
            p.skip(by);
        }
    }
    pub fn seek(&self, to: f64) {
        if let Some(p) = &self.player {
            p.seek(to);
        }
    }
}

/// `0:42` or `1:03:10`.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s % 3600 / 60, s % 60),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times_read_like_on_a_player() {
        let all = [0.0, 42.9, 190.0, 3790.0, -1.0].map(super::clock);
        assert_eq!(all, ["0:00", "0:42", "3:10", "1:03:10", "0:00"]);
    }
}
