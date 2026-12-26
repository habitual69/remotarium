//! Every color, size and font used by the app.
use eframe::egui::{
    self, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin,
    Stroke, TextStyle, Theme, vec2,
};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Tokens {
    /// Behind everything, and inside text fields.
    pub bg: Color32,
    /// Navigation, cards and dialogs.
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
    pub good: Color32,
    pub info: Color32,
    /// Sent and received, in charts. Checked for color blindness on `panel`.
    pub up: Color32,
    pub down: Color32,
    /// Blue, orange, purple, green and yellow, for the parts of a chart. Blue next to purple and
    /// orange next to yellow look the same to some people.
    pub parts: [Color32; 5],
    /// The empty part of a ring.
    pub track: Color32,
    /// Where light falls on the edge of a surface.
    pub shine: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Tokens {
    pub const DARK: Self = Self {
        bg: rgb(0x080809),
        panel: rgb(0x111113),
        raised: rgb(0x1D1D20),
        line: rgb(0x2B2B2F),
        text: rgb(0xF3F3F5),
        muted: rgb(0xA0A0A7),
        accent: rgb(0x7DB0FA),
        fill: rgb(0xF6F6F7),
        on_accent: rgb(0x0B0B0D),
        selection: rgb(0x1D2C47),
        warn: rgb(0xF0B849),
        danger: rgb(0xF2807A),
        good: rgb(0x55C98A),
        info: rgb(0x7DB0FA),
        up: rgb(0x2FA36B),
        down: rgb(0x4A86E8),
        parts: [
            rgb(0x4A86E8),
            rgb(0xE8752A),
            rgb(0x9A78F0),
            rgb(0x2FA36B),
            rgb(0xBD9200),
        ],
        track: rgb(0x2A2A2E),
        shine: rgb(0x55555C),
    };
    pub const LIGHT: Self = Self {
        bg: rgb(0xEDEDF0),
        panel: rgb(0xFFFFFF),
        raised: rgb(0xF2F2F5),
        line: rgb(0xD9D9DF),
        text: rgb(0x17171A),
        muted: rgb(0x5C5C65),
        accent: rgb(0x2A62C9),
        fill: rgb(0x18181B),
        on_accent: rgb(0xFFFFFF),
        selection: rgb(0xDCE7FB),
        warn: rgb(0x855A00),
        danger: rgb(0xB5362A),
        good: rgb(0x157347),
        info: rgb(0x2A62C9),
        up: rgb(0x1C9A62),
        down: rgb(0x2F6FD0),
        parts: [
            rgb(0x2F6FD0),
            rgb(0xD9600F),
            rgb(0x7E5BD8),
            rgb(0x1C9A62),
            rgb(0xB98700),
        ],
        track: rgb(0xE0E0E6),
        shine: rgb(0xD9D9DF),
    };

    pub fn of(ui: &egui::Ui) -> Self {
        if ui.visuals().dark_mode {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }
}

pub const ROW: f32 = 30.0;
/// The height of buttons and text fields.
pub const CONTROL: f32 = 38.0;
/// Between the edge of a text field and its text.
pub const FIELD: Margin = Margin::symmetric(14, 10);
/// Of rows and boxes inside cards.
pub const RADIUS: u8 = 10;
/// Of buttons, text fields and choices.
pub const EDGE: u8 = 12;
pub const PILL: u8 = 15;
/// Of cards.
pub const ROUND: u8 = 20;

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// For titles and large numbers.
pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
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
                (TextStyle::Heading, display(21.0)),
                (TextStyle::Body, regular(14.0)),
                (TextStyle::Button, regular(14.0)),
                (TextStyle::Small, regular(12.0)),
                (TextStyle::Monospace, FontId::monospace(13.0)),
            ]
            .into();
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.button_padding = vec2(16.0, 9.0);
            s.spacing.interact_size.y = CONTROL;
            s.spacing.icon_width = 18.0;
            s.spacing.icon_width_inner = 11.0;
            s.spacing.icon_spacing = 9.0;
            s.spacing.combo_height = 320.0;

            let v = &mut s.visuals;
            v.panel_fill = t.bg;
            v.window_fill = t.panel;
            v.window_stroke = Stroke::new(1.0, t.line);
            v.window_corner_radius = CornerRadius::same(RADIUS + 6);
            v.menu_corner_radius = CornerRadius::same(RADIUS + 6);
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
                state.corner_radius = CornerRadius::same(EDGE);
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
    let figtree = include_bytes!("../assets/fonts/figtree/Figtree.ttf");
    // For Greek and Cyrillic, which the other one does not have.
    let plex = include_bytes!("../assets/fonts/plex/IBMPlexSans.ttf");
    let base = fonts.families[&FontFamily::Proportional].clone();
    for (name, weight) in [("text", 400.0), ("semibold", 600.0), ("display", 500.0)] {
        let mut list = vec![];
        for (font, bytes) in [("figtree", &figtree[..]), ("plex", &plex[..])] {
            let mut data = FontData::from_static(bytes);
            data.tweak.coords.push(b"wght", weight);
            let id = format!("{font}-{name}");
            fonts.font_data.insert(id.clone(), Arc::new(data));
            list.push(id);
        }
        list.extend(base.iter().cloned());
        let family = match name {
            "text" => FontFamily::Proportional,
            name => FontFamily::Name(name.into()),
        };
        fonts.families.insert(family, list);
    }
    fonts
}
