//! Every color, size and font used by the app.
use eframe::egui::{
    self, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke,
    TextStyle, Theme, vec2,
};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Tokens {
    /// Behind everything, and inside text fields.
    pub bg: Color32,
    pub title: Color32,
    /// Sidebar, cards and dialogs.
    pub panel: Color32,
    pub raised: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// For text, icons and thin marks.
    pub accent: Color32,
    /// For buttons and other filled shapes that carry `on_accent` text.
    pub fill: Color32,
    pub on_accent: Color32,
    pub selection: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub info: Color32,
    /// Sent and received, in charts. Checked for color blindness on `panel`.
    pub up: Color32,
    pub down: Color32,
    /// The empty part of a ring.
    pub track: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Tokens {
    pub const DARK: Self = Self {
        bg: rgb(0x0C1219),
        title: rgb(0x1A1D20),
        panel: rgb(0x141C26),
        raised: rgb(0x1E2834),
        line: rgb(0x2A3643),
        text: rgb(0xE8EDF2),
        muted: rgb(0x9AA7B5),
        accent: rgb(0x34C3A1),
        fill: rgb(0x08846C),
        on_accent: rgb(0xFFFFFF),
        selection: rgb(0x173B3A),
        warn: rgb(0xE8B04A),
        danger: rgb(0xF07F74),
        info: rgb(0x63ABF0),
        up: rgb(0x1FA886),
        down: rgb(0x4A90E2),
        track: rgb(0x34414F),
    };
    pub const LIGHT: Self = Self {
        bg: rgb(0xF1F4F7),
        title: rgb(0xE4E9EE),
        panel: rgb(0xFFFFFF),
        raised: rgb(0xECF0F4),
        line: rgb(0xD3DAE1),
        text: rgb(0x1B2128),
        muted: rgb(0x556270),
        accent: rgb(0x0B7466),
        fill: rgb(0x0B7466),
        on_accent: rgb(0xFFFFFF),
        selection: rgb(0xD8EEEA),
        warn: rgb(0x855A00),
        danger: rgb(0xB5362A),
        info: rgb(0x1F62B0),
        up: rgb(0x0E9A80),
        down: rgb(0x2F6FD0),
        track: rgb(0xD3DAE1),
    };

    pub fn of(ui: &egui::Ui) -> Self {
        if ui.visuals().dark_mode {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }
}

pub const ROW: f32 = 28.0;
pub const RADIUS: u8 = 6;
/// Of cards.
pub const ROUND: u8 = 10;

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// Icons that are filled instead of drawn with lines.
pub fn solid(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("solid".into()))
}

/// Installs fonts and both color themes. Call once at startup.
pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    for (theme, t) in [(Theme::Dark, Tokens::DARK), (Theme::Light, Tokens::LIGHT)] {
        ctx.style_mut_of(theme, |s| {
            s.text_styles = [
                (TextStyle::Heading, semibold(20.0)),
                (TextStyle::Body, regular(14.0)),
                (TextStyle::Button, regular(14.0)),
                (TextStyle::Small, regular(12.0)),
                (TextStyle::Monospace, FontId::monospace(13.0)),
            ]
            .into();
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.button_padding = vec2(12.0, 6.0);
            s.spacing.interact_size.y = 30.0;

            let v = &mut s.visuals;
            v.panel_fill = t.bg;
            v.window_fill = t.panel;
            v.window_stroke = Stroke::new(1.0, t.line);
            v.extreme_bg_color = t.bg;
            v.faint_bg_color = t.panel;
            v.weak_text_color = Some(t.muted);
            v.hyperlink_color = t.accent;
            v.warn_fg_color = t.warn;
            v.error_fg_color = t.danger;
            v.selection.bg_fill = t.selection;
            v.selection.stroke = Stroke::new(1.0, t.accent);
            let w = &mut v.widgets;
            for (state, fill, border) in [
                (&mut w.noninteractive, t.panel, t.line),
                (&mut w.inactive, t.raised, t.line),
                (&mut w.hovered, t.raised, t.muted),
                (&mut w.active, t.selection, t.accent),
                (&mut w.open, t.raised, t.accent),
            ] {
                state.bg_fill = fill;
                state.weak_bg_fill = fill;
                state.bg_stroke = Stroke::new(1.0, border);
                state.fg_stroke = Stroke::new(1.0, t.text);
                state.corner_radius = CornerRadius::same(RADIUS);
                state.expansion = 0.0;
            }
        });
    }
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let solid = egui_phosphor::Variant::Fill.font_data();
    fonts.font_data.insert("solid".into(), Arc::new(solid));
    let family = FontFamily::Name("solid".into());
    fonts.families.insert(family, vec!["solid".into()]);
    let bytes = include_bytes!("../assets/fonts/IBMPlexSans.ttf");
    for (name, weight) in [("plex", 400.0), ("plex-semibold", 600.0)] {
        let mut data = FontData::from_static(bytes);
        data.tweak.coords.push(b"wght", weight);
        fonts.font_data.insert(name.into(), Arc::new(data));
    }
    let base = fonts.families[&FontFamily::Proportional].clone();
    for (family, first) in [
        (FontFamily::Proportional, "plex"),
        (FontFamily::Name("semibold".into()), "plex-semibold"),
    ] {
        let mut list = vec![first.to_owned()];
        list.extend(base.iter().cloned());
        fonts.families.insert(family, list);
    }
    fonts
}
