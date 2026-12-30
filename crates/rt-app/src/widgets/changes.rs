//! What a transfer would do, file by file: what happens, to which file, from where to where.
use super::{
    file_table::file_icon,
    glass::{glass, segments},
};
use crate::{
    format,
    theme::{Tokens, regular, semibold, solid},
};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Label, Layout, Rect, RichText, ScrollArea, Sense, Ui,
    Vec2, pos2, text::LayoutJob, text::TextWrapping, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{
    jobs::{JobKind, JobSpec},
    location::Location,
    preview::{Change, Preview, What},
};
use std::ops::{Deref, Range};

/// A preview with its list, which is made once and not for every picture.
pub struct Shown {
    preview: Preview,
    /// Those with the same fate are next to each other.
    rows: Vec<Change>,
    /// How many would be replaced by an older version.
    older: usize,
    /// Only these, if any.
    only: Option<What>,
}

const FILTERS: [What; 4] = [What::New, What::Updated, What::Both, What::Deleted];
const ROW: f32 = 46.0;

impl From<Preview> for Shown {
    fn from(preview: Preview) -> Self {
        Self {
            rows: preview.changes(),
            older: preview.replaces.iter().filter(|c| c.loses_newer()).count(),
            preview,
            only: None,
        }
    }
}

impl Deref for Shown {
    type Target = Preview;
    fn deref(&self) -> &Preview {
        &self.preview
    }
}

impl From<Shown> for Preview {
    fn from(shown: Shown) -> Self {
        shown.preview
    }
}

impl Shown {
    /// Where the files with this fate are in the list.
    fn range(&self, what: What) -> Range<usize> {
        let start = self.rows.iter().position(|c| c.what == what);
        let start = start.unwrap_or(self.rows.len());
        let n = self.rows[start..].iter().take_while(|c| c.what == what);
        start..start + n.count()
    }
}

/// One word, a picture and a color for what happens to a file.
fn fate(what: What, t: Tokens) -> (&'static str, &'static str, Color32) {
    match what {
        What::New => ("New", icon::PLUS, t.good),
        What::Updated => ("Updated", icon::ARROWS_CLOCKWISE, t.warn),
        What::Deleted => ("Deleted", icon::TRASH, t.danger),
        What::Both => ("Both kept", icon::COPY, t.info),
    }
}

/// The two places of a transfer, and which way it goes.
pub fn route(ui: &mut Ui, spec: &JobSpec) {
    const HIGH: f32 = 54.0;
    const GAP: f32 = 46.0;
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), HIGH), Sense::hover());
    let both = spec.kind == JobKind::TwoWay;
    let (from, to) = (spec.from.display(), spec.to.display());
    let text = match both {
        true => format!("{from} and {to}, both ways"),
        false => format!("From {from} to {to}"),
    };
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    let size = vec2((rect.width() - GAP) / 2.0, HIGH);
    let right = pos2(rect.right() - size.x, rect.top());
    let p = ui.painter();
    for (at, place) in [(rect.min, &spec.from), (right, &spec.to)] {
        let card = Rect::from_min_size(at, size);
        glass(p, t, card, 14.0, t.bg);
        let glyph = match place.is_local() {
            true => icon::HARD_DRIVES,
            false => icon::CLOUD,
        };
        let middle = pos2(card.left() + 24.0, card.center().y);
        p.text(
            middle,
            Align2::CENTER_CENTER,
            glyph,
            regular(20.0),
            t.accent,
        );
        let words = Rect::from_min_max(
            pos2(card.left() + 46.0, card.top() + 8.0),
            pos2(card.right() - 10.0, card.bottom() - 8.0),
        );
        let (top, bottom) = words.split_top_bottom_at_fraction(0.5);
        let inside = match place.is_root() {
            true => "Everything".to_owned(),
            false => place.display(),
        };
        line(ui, top, place.root_name(), semibold(13.5), t.text);
        line(ui, bottom, &inside, regular(12.0), t.muted);
    }
    let glyph = match both {
        true => icon::ARROWS_LEFT_RIGHT,
        false => icon::ARROW_RIGHT,
    };
    let middle = Align2::CENTER_CENTER;
    p.text(rect.center(), middle, glyph, regular(20.0), t.accent);
    r.on_hover_text(format!("{from}\n{to}"));
    ui.add_space(10.0);
}

/// One line that ends in dots if there is no room. Returns how wide it is.
fn line(ui: &Ui, room: Rect, text: &str, font: FontId, color: Color32) -> f32 {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(room.width());
    let text = ui.painter().layout_job(job);
    let (size, at) = (text.size(), room.left_center());
    ui.painter()
        .galley(at - vec2(0.0, text.size().y / 2.0), text, color);
    size.x
}

/// For a list with only one kind of change.
fn summary(d: &Shown) -> String {
    let n = d.rows.len();
    let mut text = match d.rows.first().map(|c| c.what) {
        None | Some(What::New) => format::count(n, "new file"),
        Some(What::Updated) => format!("{n} updated"),
        Some(What::Both) => format!("{n} changed on both sides"),
        Some(What::Deleted) => format!("{n} deleted"),
    };
    if d.copy_bytes > 0 {
        text.push_str(&format!(", {} to copy", format::size(d.copy_bytes)));
    }
    text
}

/// The list. Returns whether the person would rather keep what a one-way sync deletes.
pub fn show(ui: &mut Ui, d: &mut Shown, spec: &JobSpec) -> bool {
    let t = Tokens::of(ui);
    if d.rows.is_empty() {
        let text = match spec.kind.is_sync() {
            true => "Both folders are the same already.",
            false => "Everything is there already, so nothing would be copied.",
        };
        ui.label(text);
        return false;
    }
    if d.drastic {
        let text = "Every file changed, or more than half are deleted. Look at the list before \
                    you go on.";
        ui.label(RichText::new(text).color(t.danger));
    }
    if d.older > 0 {
        let n = format::count(d.older, "file");
        let text = format!("{n} would be replaced by an older version.");
        ui.label(RichText::new(text).color(t.warn));
    }
    let deletes = d.range(What::Deleted).len();
    let mut keep = false;
    if spec.kind == JobKind::Sync && deletes > 0 {
        ui.horizontal(|ui| {
            let to = spec.to.display();
            let text = format!("To keep what is only in {to}:");
            let button = "Make this a two-way sync…";
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                keep = ui.button(button).clicked();
                let left = Layout::left_to_right(Align::Center);
                ui.with_layout(left, |ui| {
                    ui.add(Label::new(RichText::new(text).color(t.muted)).truncate());
                });
            });
        });
    }
    let kinds = FILTERS.iter().filter(|w| !d.range(**w).is_empty());
    let kinds: Vec<_> = kinds.collect();
    if let [_] = kinds[..] {
        ui.label(summary(d));
    } else {
        ui.horizontal(|ui| {
            let mut texts = vec![format!("All {}", d.rows.len())];
            let count = |w: What| format!("{} {}", fate(w, t).0, d.range(w).len());
            texts.extend(kinds.iter().map(|w| count(**w)));
            let texts: Vec<_> = texts.iter().map(String::as_str).collect();
            let on = kinds.iter().position(|w| Some(**w) == d.only);
            if let Some(i) = segments(ui, &texts, on.map_or(0, |i| i + 1)) {
                d.only = i.checked_sub(1).map(|i| *kinds[i]);
            }
            if d.copy_bytes > 0 {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = format!("{} to copy", format::size(d.copy_bytes));
                    ui.label(RichText::new(text).color(t.muted));
                });
            }
        });
    }
    ui.add_space(4.0);
    let range = d.only.map_or(0..d.rows.len(), |w| d.range(w));
    list(ui, &d.rows[range], spec);
    keep
}

fn list(ui: &mut Ui, rows: &[Change], spec: &JobSpec) {
    let t = Tokens::of(ui);
    let back = egui::Frame::new()
        .fill(t.bg)
        .corner_radius(14)
        .inner_margin(egui::Margin::symmetric(6, 4));
    back.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // The buttons must fit the smallest window too.
        let most = (ui.ctx().content_rect().height() * 0.4).clamp(ROW * 3.0, ROW * 8.0);
        ScrollArea::vertical()
            .id_salt("changes")
            .max_height(most)
            .auto_shrink([false, true])
            .show_rows(ui, ROW, rows.len(), |ui, range| {
                for i in range {
                    row(ui, &rows[i], spec, t, i > 0);
                }
            });
    });
}

fn row(ui: &mut Ui, c: &Change, spec: &JobSpec, t: Tokens, between: bool) {
    let size = vec2(ui.available_width(), ROW);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    let (word, sign, color) = fate(c.what, t);
    let (source, target) = match c.back {
        true => (&spec.to, &spec.from),
        false => (&spec.from, &spec.to),
    };
    let (folder, name) = c.path.rsplit_once('/').unwrap_or(("", &c.path));
    let place = |at: &Location| match folder {
        "" => at.display(),
        f => at.join(f).display(),
    };
    let way = match c.what {
        What::Deleted => format!("from {}", place(target)),
        _ => format!("{}  →  {}", place(source), place(target)),
    };
    let label = format!("{word}: {}, {way}", c.path);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    let p = ui.painter();
    if between {
        p.hline(
            rect.left() + 42.0..=rect.right() - 8.0,
            rect.top(),
            (1.0, t.line),
        );
    }
    if r.hovered() {
        p.rect_filled(rect, 10, t.raised.gamma_multiply(0.6));
    }

    // The file, with a small sign for what happens to it.
    let folder_like = c.size.is_none() && c.what == What::Deleted && !name.contains('.');
    let (glyph, tint) = match folder_like {
        true => (icon::FOLDER_SIMPLE, t.parts[0]),
        false => (file_icon(name), t.muted),
    };
    let at = pos2(rect.left() + 22.0, rect.center().y);
    let middle = Align2::CENTER_CENTER;
    p.text(at, middle, glyph, solid(22.0), tint);
    // The type of the file is written into the lower half.
    let sign_at = at + vec2(9.0, -8.0);
    p.circle_filled(sign_at, 8.0, t.bg);
    p.circle_filled(sign_at, 7.0, color);
    p.text(sign_at, middle, sign, regular(9.0), t.bg);

    let inside = Rect::from_min_max(rect.min + vec2(46.0, 5.0), rect.max - vec2(10.0, 5.0));
    let (top, bottom) = inside.split_top_bottom_at_fraction(0.52);
    let right = |room: Rect, text: String, color| {
        let text = p.layout_no_wrap(text, regular(12.0), color);
        let left = room.right() - text.size().x;
        p.galley(
            pos2(left, room.center().y - text.size().y / 2.0),
            text,
            color,
        );
        // What is left of the line.
        Rect::from_min_max(room.min, pos2(left - 10.0, room.bottom()))
    };
    let top = match c.size {
        Some(size) => right(top, format::size(size), t.text),
        None => top,
    };
    let bottom = match &c.old {
        Some(old) if c.what == What::Updated => {
            let date = format::seconds(&old.old_time).map_or(String::new(), format::date);
            let was = format!("was {}, {date}", format::size(old.old_size));
            let color = if old.loses_newer() { t.warn } else { t.muted };
            right(bottom, was, color)
        }
        _ => bottom,
    };
    line(ui, top, name, semibold(13.5), t.text);
    let used = line(ui, bottom, word, semibold(12.0), color);
    let rest = bottom.with_min_x(bottom.left() + used + 8.0);
    line(ui, rest, &way, regular(12.0), t.muted);

    r.on_hover_ui(|ui| {
        ui.set_max_width(520.0);
        let full = |at: &Location| at.join(&c.path).display();
        match c.what {
            What::Deleted => ui.label(format!("Deleted\n{}", full(target))),
            _ => ui.label(format!("From\n{}\nTo\n{}", full(source), full(target))),
        };
        if let Some(old) = &c.old {
            let date = |time: &str| format::seconds(time).map_or(String::new(), format::date);
            ui.label(format!(
                "Was {} of {}, will be {} of {}{}",
                format::size(old.old_size),
                date(&old.old_time),
                format::size(old.new_size),
                date(&old.new_time),
                if old.loses_newer() {
                    ", which is older"
                } else {
                    ""
                }
            ));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_group_is_found_in_the_list() {
        let d = Shown::from(Preview {
            copies: vec!["a".into(), "b".into()],
            back: vec!["c".into()],
            deletes: vec!["d/e".into(), "d".into(), "f".into()],
            both: vec!["b".into()],
            copy_bytes: 2048,
            ..Preview::default()
        });
        let n = |w| d.range(w).len();
        assert_eq!((n(What::New), n(What::Both), n(What::Updated)), (2, 1, 0));
        // A folder goes with what is in it.
        assert_eq!(n(What::Deleted), 2);
        assert_eq!(d.tally().deleted, 2);
    }
}
