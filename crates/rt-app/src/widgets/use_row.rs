//! One line about a file that is or was in use.
use crate::{
    format,
    screens::shell::line,
    state::State,
    theme::{Tokens, regular, semibold},
};
use eframe::egui::{self, Color32, Rect, Sense, Ui, vec2};
use egui_phosphor::regular as icon;
use rt_core::activity::{Use, Way};

/// What one line says.
pub struct Line {
    pub glyph: &'static str,
    pub tint: Color32,
    pub name: String,
    pub note: String,
    /// At the right: how much, and how fast or since when.
    pub much: String,
    pub more: String,
}

pub const HEIGHT: f32 = 42.0;

pub fn show(ui: &mut Ui, l: &Line) {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let all = [&l.name, &l.note, &l.much, &l.more].map(String::as_str);
    let label = all.into_iter().filter(|t| !t.is_empty());
    let label = label.collect::<Vec<_>>().join(", ");
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let at = Rect::from_min_size(rect.min + vec2(0.0, 5.0), vec2(32.0, 32.0));
    ui.painter().rect_filled(at, 9, t.raised);
    let middle = egui::Align2::CENTER_CENTER;
    ui.painter()
        .text(at.center(), middle, l.glyph, regular(16.0), l.tint);
    let mut text = rect;
    text.min.x = at.right() + 10.0;
    let mut upper = text;
    upper.min.y += 3.0;
    upper.set_height(18.0);
    let lower = upper.translate(vec2(0.0, 17.0));
    let right = egui::Align2::RIGHT_CENTER;
    let end = |row: Rect, text: &str, font, color| {
        let r = ui
            .painter()
            .text(row.right_center(), right, text, font, color);
        let mut left = row;
        left.max.x = r.left() - 8.0;
        left
    };
    let upper = end(upper, &l.much, semibold(12.5), t.text);
    let lower = end(lower, &l.more, regular(12.0), t.muted);
    line(ui, upper, &l.name, semibold(13.0), t.text);
    line(ui, lower, &l.note, regular(12.0), t.muted);
    r.on_hover_text(format!("{}\n{}", l.name, l.note));
}

impl State {
    /// A picture and a word for a file, such as `Played`, and all about it.
    pub fn about_use(&self, u: &Use) -> (&'static str, &'static str, String) {
        let folder = match u.name.rsplit_once('/') {
            Some((folder, _)) => u.at.join(folder),
            None => u.at.clone(),
        };
        let place = folder.display();
        if u.way == Way::Sent {
            let (word, text) = match (u.failed, u.active) {
                (true, _) => ("Failed", "Not uploaded to"),
                (_, true) => ("Uploading", "Uploading to"),
                _ => ("Uploaded", "Uploaded to"),
            };
            return (icon::ARROW_UP, word, format!("{text} {place}"));
        }
        let Some(core) = self.core() else {
            return (icon::FILE, "Read", format!("Read from {place}"));
        };
        let plays = core.streams.folders().unwrap_or_default().contains(&u.at);
        let mounts = core.mounts.list();
        let drive = mounts.iter().filter(|m| m.spec.from == u.at);
        let drive = drive.filter_map(|m| m.state.at()).next();
        let shares = core.shares.list();
        let shared = shares
            .iter()
            .any(|s| s.state.is_on() && s.spec.from == u.at);
        // rclone does not say who reads it.
        match (plays, drive, shared) {
            (true, None, false) if u.active => {
                let text = format!("Playing from {place}");
                (icon::PLAY, "Playing", text)
            }
            (true, None, false) => (icon::PLAY, "Played", format!("Played from {place}")),
            (false, Some(at), false) => {
                let text = format!("Opened on {at} from {place}");
                (icon::FILE, "Opened", text)
            }
            (false, None, true) => {
                let text = format!("Someone reads the share {place}");
                (icon::SHARE_NETWORK, "Shared", text)
            }
            _ => (icon::FILE, "Read", format!("Read from {place}")),
        }
    }

    pub fn use_line(&self, u: &Use, t: Tokens) -> Line {
        let (glyph, _, note) = self.about_use(u);
        let tint = match u.way {
            _ if u.failed => t.danger,
            _ if !u.active => t.muted,
            Way::Sent => t.up,
            _ => t.down,
        };
        let more = if !u.active {
            let (day, time) = format::day_and_time(u.last, self.now().date());
            format!("{day} {time}")
        } else if u.speed >= 1.0 {
            format::speed(u.speed)
        } else {
            "Open".into()
        };
        let name = u.name.rsplit('/').next().unwrap_or_default().to_owned();
        let much = format::size(u.bytes);
        Line {
            glyph,
            tint,
            name,
            note,
            much,
            more,
        }
    }
}
