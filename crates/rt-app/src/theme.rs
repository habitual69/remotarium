//! Every color, size and font used by the app.
use eframe::egui::{
    self, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke,
    TextStyle, Theme, vec2,
};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Tokens {
    pub bg: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub selection: Color32,
    pub warn: Color32,
    pub danger: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Tokens {
    pub const DARK: Self = Self {
        bg: rgb(0x15181C),
        panel: rgb(0x1B1F24),
        raised: rgb(0x262C34),
        line: rgb(0x2F363F),
        text: rgb(0xE6E9ED),
        muted: rgb(0x9AA4B1),
        accent: rgb(0x45BFAB),
        on_accent: rgb(0x06231F),
        selection: rgb(0x1E3B39),
        warn: rgb(0xE5B454),
        danger: rgb(0xF28579),
    };
    pub const LIGHT: Self = Self {
        bg: rgb(0xFFFFFF),
        panel: rgb(0xF3F5F7),
        raised: rgb(0xE6EAEE),
        line: rgb(0xD6DCE2),
        text: rgb(0x1B2128),
        muted: rgb(0x586470),
        accent: rgb(0x0B7466),
        on_accent: rgb(0xFFFFFF),
        selection: rgb(0xD8EEEA),
        warn: rgb(0x855A00),
        danger: rgb(0xB5362A),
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
pub const RADIUS: u8 = 6;

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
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
