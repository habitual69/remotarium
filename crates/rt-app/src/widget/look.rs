//! The colors of the widget.
use super::{board::Tone, options::Look};
use eframe::egui::Color32;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
const fn white(alpha: u8) -> Color32 {
    Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha)
}
const fn black(alpha: u8) -> Color32 {
    Color32::from_rgba_premultiplied(0, 0, 0, alpha)
}

/// One color for text, and a stronger one for rings and bars.
type Pair = (Color32, Color32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    pub dark: bool,
    /// Of the solid looks, and of the tint in the glass.
    pub back: Color32,
    pub text: Color32,
    pub soft: Color32,
    pub line: Color32,
    /// The empty part of a ring.
    pub track: Color32,
    /// Behind a control, and behind the chosen part of it.
    pub well: Color32,
    pub chosen: Color32,
    /// Where light falls on the edge.
    pub shine: Color32,
    /// Around text that has no background.
    pub halo: Color32,
    pub good: Pair,
    pub warn: Pair,
    pub bad: Pair,
    pub busy: Pair,
    pub up: Color32,
    pub down: Color32,
}

impl Ink {
    /// Light text.
    pub const DARK: Self = Self {
        dark: true,
        back: rgb(0x141417),
        text: rgb(0xFFFFFF),
        soft: rgb(0xC9C9D1),
        line: white(34),
        track: white(46),
        well: white(26),
        chosen: white(70),
        shine: white(90),
        halo: black(105),
        good: (rgb(0x4ADE74), rgb(0x30D158)),
        warn: (rgb(0xFFB547), rgb(0xFF9F0A)),
        bad: (rgb(0xFF938C), rgb(0xFF453A)),
        busy: (rgb(0x8FC1FF), rgb(0x4A9BFF)),
        up: rgb(0x4ADE74),
        down: rgb(0x6FAEFF),
    };
    /// Dark text.
    pub const LIGHT: Self = Self {
        dark: false,
        back: rgb(0xFAFAFC),
        text: rgb(0x08080A),
        soft: rgb(0x45454D),
        line: black(30),
        track: black(34),
        well: black(20),
        chosen: white(215),
        shine: white(200),
        halo: white(110),
        good: (rgb(0x0B6430), rgb(0x1FA653)),
        warn: (rgb(0x7A4700), rgb(0xF08A00)),
        bad: (rgb(0xA3261C), rgb(0xE0382C)),
        busy: (rgb(0x1B4FA8), rgb(0x2F6FD0)),
        up: rgb(0x178A46),
        down: rgb(0x2F6FD0),
    };

    /// `behind` is how bright it is behind the glass, if that is known.
    pub fn of(look: Look, app_is_dark: bool, behind: Option<bool>) -> Self {
        let dark = match look {
            Look::Dark => true,
            Look::Light => false,
            Look::App => app_is_dark,
            Look::Glass | Look::Frosted => !behind.unwrap_or(false),
        };
        if dark { Self::DARK } else { Self::LIGHT }
    }

    /// With nothing solid behind it, text needs all the contrast it can get.
    pub fn on_glass(mut self) -> Self {
        self.soft = self.soft.lerp_to_gamma(self.text, 0.6);
        self.track = self.track.gamma_multiply(1.4);
        self.line = self.line.gamma_multiply(1.6);
        self
    }

    /// For text, and for rings and bars.
    pub fn tone(&self, tone: Tone) -> Pair {
        match tone {
            Tone::Good => self.good,
            Tone::Warn => self.warn,
            Tone::Bad => self.bad,
            Tone::Busy => self.busy,
            Tone::Quiet => (self.soft, self.soft),
        }
    }
}

/// How much light a color gives, from 0 to 1, as eyes see it.
pub fn light(rgb: [f32; 3]) -> f32 {
    let linear = rgb.map(|c| match c / 255.0 {
        c if c <= 0.04045 => c / 12.92,
        c => ((c + 0.055) / 1.055).powf(2.4),
    });
    0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
}

/// Whether dark text is easier to read there. `now` keeps text from changing back and forth
/// where both are about the same.
pub fn is_bright(light: f32, now: Option<bool>) -> bool {
    // White and black text are equally easy to read at 0.18.
    light
        > match now {
            Some(true) => 0.15,
            Some(false) => 0.22,
            None => 0.18,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(c: Color32) -> f32 {
        light([c.r(), c.g(), c.b()].map(f32::from))
    }
    fn contrast(a: f32, b: f32) -> f32 {
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn solid_looks_are_easy_to_read() {
        for ink in [Ink::DARK, Ink::LIGHT] {
            let tones = [Tone::Good, Tone::Warn, Tone::Bad, Tone::Busy];
            let texts = tones.map(|t| ink.tone(t).0);
            for c in texts.into_iter().chain([ink.text, ink.soft]) {
                let r = contrast(of(c), of(ink.back));
                assert!(r >= 4.5, "{c:?} {r}");
            }
            // Rings and lines are larger.
            let rings = tones.map(|t| ink.tone(t).1);
            for c in rings.into_iter().chain([ink.up, ink.down]) {
                let r = contrast(of(c), of(ink.back));
                assert!(r >= 2.3, "{c:?} {r}");
            }
        }
    }

    #[test]
    fn text_on_glass_suits_any_wallpaper() {
        for gray in 0..=255 {
            let behind = light([gray as f32; 3]);
            for now in [None, Some(true), Some(false)] {
                let ink = Ink::of(Look::Glass, true, Some(is_bright(behind, now)));
                let r = contrast(of(ink.text), behind);
                // The halo around the text adds to this.
                assert!(r >= 3.8, "{gray} {now:?} {r}");
            }
        }
    }

    #[test]
    fn text_does_not_flicker_between_two_colors() {
        assert!(is_bright(0.20, Some(true)));
        assert!(!is_bright(0.20, Some(false)));
        assert!(is_bright(0.9, Some(false)) && !is_bright(0.01, Some(true)));
    }

    #[test]
    fn each_look_has_its_text() {
        let dark = |l, app, behind| Ink::of(l, app, behind).dark;
        assert!(dark(Look::Dark, false, Some(true)));
        assert!(!dark(Look::Light, true, Some(false)));
        assert!(dark(Look::App, true, None) && !dark(Look::App, false, None));
        assert!(!dark(Look::Frosted, true, Some(true)));
        assert!(dark(Look::Frosted, false, None));
    }
}
