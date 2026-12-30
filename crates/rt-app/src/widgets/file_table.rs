//! The list of files in a pane. Lays out only the rows on screen.
use crate::{
    format,
    motion::fade,
    pane::{Column, Side, Tab},
    screens::{
        carry::{self, Grab},
        shell::hline,
    },
    theme::{ROW, Tokens, regular, semibold, solid},
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, DragAndDrop, ScrollArea, Sense, Stroke, Ui, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use egui_phosphor::regular as icon;
use rt_core::location::Location;

/// Carried while files are dragged from one pane to another.
pub struct Dragged(pub Side);

/// The folder under the pointer while files are dragged, and where to mark it.
#[derive(Clone)]
pub struct Under(pub Location, pub egui::Rect);

pub fn under_id() -> egui::Id {
    egui::Id::unique("drop_under")
}

/// Lets dragged files be dropped here. Later calls win, so call the inner ones last.
pub fn drop_target(ui: &Ui, rect: egui::Rect, to: impl FnOnce() -> Option<Location>) {
    let rect = rect.intersect(ui.clip_rect());
    let over = |p| rect.contains(p);
    if DragAndDrop::has_payload_of_type::<Dragged>(ui.ctx())
        && ui.ctx().pointer_latest_pos().is_some_and(over)
        && let Some(to) = to()
    {
        ui.data_mut(|d| d.insert_temp(under_id(), Under(to, rect)));
    }
}

#[derive(Default)]
pub struct Events {
    /// Double-click or Enter.
    pub activate: bool,
    pub menu: Option<egui::Response>,
}

const NAME_X: f32 = 38.0;
/// Right ends of the columns, from the right.
const BADGE_X: f32 = 150.0;
const SIZE_X: f32 = 96.0;
const DATE_X: f32 = 14.0;
/// Free room after the last row, so that nothing hides below what floats there.
const AFTER: f32 = 52.0;

pub fn show(ui: &mut Ui, side: Side, tab: &mut Tab) -> Events {
    header(ui, tab);
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut events = Events::default();
    let reveal = std::mem::take(&mut tab.reveal)
        .then_some(tab.cursor)
        .flatten();
    let mut area = ScrollArea::vertical()
        .id_salt(("files", side as usize, tab.id))
        .content_margin(egui::Margin {
            bottom: AFTER as i8,
            ..Default::default()
        })
        .auto_shrink([false, false]);
    if let Some(at) = reveal {
        // Move only as far as needed to show the row.
        let id = ui.make_persistent_id(egui::IdSalt::new(("files", side as usize, tab.id)));
        let top = at as f32 * ROW;
        let view = ui.available_height() - AFTER;
        let now =
            egui::scroll_area::State::load(ui.ctx(), id).map_or(0.0, |s| s.clamped_offset().y);
        if top < now {
            area = area.vertical_scroll_offset(top);
        } else if top + ROW > now + view {
            area = area.vertical_scroll_offset(top + ROW - view);
        }
    }
    area.show_rows(ui, ROW, tab.shown.len(), |ui, range| {
        scroll_while_dragging(ui);
        for position in range {
            row(ui, side, tab, position, &mut events);
        }
    });
    events
}

/// Near the top or bottom edge, so that files can be dropped on a folder out of view.
fn scroll_while_dragging(ui: &Ui) {
    let (view, pointer) = (ui.clip_rect(), ui.ctx().pointer_latest_pos());
    let Some(p) = pointer.filter(|p| view.contains(*p)) else {
        return;
    };
    if !DragAndDrop::has_payload_of_type::<Dragged>(ui.ctx()) {
        return;
    }
    let edge = ROW * 1.2;
    let up = (edge - (p.y - view.top())).max(0.0);
    let down = (edge - (view.bottom() - p.y)).max(0.0);
    if up + down > 0.0 {
        let speed = (up - down) * 12.0 * ui.input(|i| i.stable_dt).min(0.1);
        ui.scroll_with_delta_animation(vec2(0.0, speed), egui::style::ScrollAnimation::none());
        ui.ctx().request_repaint();
    }
}

fn header(ui: &mut Ui, tab: &mut Tab) {
    let t = Tokens::of(ui);
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    ui.painter()
        .rect_filled(head, 0, t.raised.gamma_multiply(0.6));
    hline(ui, head, head.top());
    let x = [
        head.left() + NAME_X,
        head.right() - SIZE_X,
        head.right() - DATE_X,
    ];
    let columns = [
        (
            Column::Name,
            "Name",
            x[0],
            Align2::LEFT_CENTER,
            x[0] - 24.0..=x[1] - 60.0,
        ),
        (
            Column::Size,
            "Size",
            x[1],
            Align2::RIGHT_CENTER,
            x[1] - 60.0..=x[1] + 6.0,
        ),
        (
            Column::Modified,
            "Modified",
            x[2],
            Align2::RIGHT_CENTER,
            x[1] + 6.0..=x[2] + 6.0,
        ),
    ];
    for (column, name, x, align, span) in columns {
        let rect = egui::Rect::from_x_y_ranges(span, head.y_range());
        let r = ui.interact(rect, ui.scope_id().with(name), Sense::click());
        let (sorted, up) = (tab.sort.0 == column, tab.sort.1);
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Sort by {name}"))
        });
        let text = match (sorted, up) {
            (false, _) => name.to_owned(),
            (_, true) => format!("{name} {}", icon::ARROW_UP),
            (_, false) => format!("{name} {}", icon::ARROW_DOWN),
        };
        let color = if r.hovered() || r.has_focus() {
            t.text
        } else {
            t.muted
        };
        ui.painter()
            .text(pos2(x, head.center().y), align, text, regular(12.0), color);
        if r.clicked() {
            tab.sort_by(column);
        }
    }
    hline(ui, head, head.bottom());
}

fn row(ui: &mut Ui, side: Side, tab: &mut Tab, position: usize, events: &mut Events) {
    let t = Tokens::of(ui);
    let index = tab.shown[position];
    let selected = tab.is_selected(index);
    // Not focusable: the arrow keys move through rows, so Tab need not visit each one.
    let sense = Sense::CLICK | Sense::DRAG;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), sense);
    let r = &tab.rows[index];
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Row, true, selected, &r.entry.name));
    // While they are carried, the files are only half here.
    let carried = DragAndDrop::payload::<Dragged>(ui.ctx()).filter(|d| d.0 == side);
    let here = ui.opacity();
    if selected {
        let id = egui::Id::unique(("carried from", side as usize));
        let part = fade(ui.ctx(), id, carried.is_some());
        ui.multiply_opacity(1.0 - 0.55 * part);
    }
    let fill = if selected {
        t.selection
    } else if resp.hovered() {
        t.raised
    } else {
        Color32::TRANSPARENT
    };
    let bar = rect.shrink2(vec2(4.0, 1.0));
    let under = Stroke::new(1.0, t.line.gamma_multiply(0.55));
    ui.painter().hline(rect.x_range(), rect.bottom(), under);
    ui.painter().rect_filled(bar, CornerRadius::same(8), fill);
    if tab.cursor == Some(position) && !selected {
        ui.painter()
            .rect_stroke(bar, 8, (1.0, t.line), egui::StrokeKind::Inside);
    }
    let y = rect.center().y;
    let (glyph, tint) = if r.entry.is_dir {
        let over = |p| bar.contains(p) && ui.clip_rect().contains(p);
        let opens = !selected
            && DragAndDrop::has_payload_of_type::<Dragged>(ui.ctx())
            && ui.ctx().pointer_latest_pos().is_some_and(over);
        let glyph = match opens {
            true => icon::FOLDER_OPEN,
            false => icon::FOLDER_SIMPLE,
        };
        (glyph, t.parts[0])
    } else {
        (file_icon(&r.entry.name), t.muted)
    };
    ui.painter().text(
        pos2(rect.left() + 13.0, y),
        Align2::LEFT_CENTER,
        glyph,
        solid(17.0),
        tint,
    );
    let left = rect.left() + NAME_X;
    let mut right = rect.right() - BADGE_X;
    if let Some((text, color)) = badge(&r.entry.name, t).filter(|_| !r.entry.is_dir) {
        let p = ui.painter();
        let text = p.layout_no_wrap(text, semibold(10.0), color);
        let size = text.size() + vec2(12.0, 4.0);
        let at = egui::Rect::from_min_size(pos2(right - size.x, y - size.y / 2.0), size);
        let (fill, line) = (color.gamma_multiply(0.14), color.gamma_multiply(0.45));
        p.rect(at, 7, fill, (1.0, line), egui::StrokeKind::Inside);
        p.galley(at.center() - text.size() / 2.0, text, color);
        right = at.left() - 6.0;
    }
    let room = (right - left).max(40.0);
    let mut name = LayoutJob::simple_singleline(r.entry.name.clone(), regular(13.5), t.text);
    name.wrap = TextWrapping::truncate_at_width(room);
    let name = ui.painter().layout_job(name);
    let at = pos2(left, y - name.size().y / 2.0);
    ui.painter().galley(at, name, t.text);
    let small = regular(12.0);
    let p = ui.painter();
    if !r.entry.is_dir {
        let size = format::size(r.entry.size);
        p.text(
            pos2(rect.right() - SIZE_X, y),
            Align2::RIGHT_CENTER,
            size,
            small.clone(),
            t.muted,
        );
    }
    if let Some(time) = r.time {
        let date = format::date(time);
        p.text(
            pos2(rect.right() - DATE_X, y),
            Align2::RIGHT_CENTER,
            date,
            small,
            t.muted,
        );
    }

    ui.set_opacity(here);

    if resp.drag_started() {
        let at = ui.input(|i| i.pointer.press_origin());
        let grab = Grab {
            row: rect,
            at: at.unwrap_or(rect.center()),
            glyph,
            name: r.entry.name.clone(),
        };
        carry::grab(ui.ctx(), grab);
    }
    if resp.drag_started() || resp.secondary_clicked() {
        // Acting on something outside the selection selects it first.
        if !selected {
            tab.click(position, false, false);
        }
        if resp.secondary_clicked() {
            tab.cursor = Some(position);
        }
    }
    resp.dnd_set_drag_payload(Dragged(side));
    let r = &tab.rows[index];
    if r.entry.is_dir {
        let to = || Some(tab.at.as_ref()?.join(&r.entry.name));
        drop_target(ui, bar, to);
    }
    if resp.clicked() {
        let m = ui.input(|i| i.modifiers);
        tab.click(position, m.command, m.shift);
    }
    if resp.double_clicked() {
        tab.click(position, false, false);
        events.activate = true;
    }
    if resp.context_menu_opened() || resp.secondary_clicked() {
        events.menu = Some(resp);
    }
}

pub(crate) fn file_icon(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "bmp" | "svg" | "tif" | "tiff" => {
            icon::FILE_IMAGE
        }
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" => icon::FILE_VIDEO,
        "mp3" | "flac" | "wav" | "m4a" | "ogg" | "opus" | "aac" => icon::FILE_AUDIO,
        "pdf" => icon::FILE_PDF,
        "zip" | "7z" | "rar" | "gz" | "tar" | "xz" | "zst" => icon::FILE_ZIP,
        "txt" | "md" | "log" => icon::FILE_TEXT,
        "doc" | "docx" | "odt" => icon::FILE_DOC,
        "xls" | "xlsx" | "ods" | "csv" => icon::FILE_XLS,
        "ppt" | "pptx" | "odp" => icon::FILE_PPT,
        _ => icon::FILE,
    }
}

/// The type of documents and archives, which people look for by type.
fn badge(name: &str, t: Tokens) -> Option<(String, Color32)> {
    let (_, ext) = name.rsplit_once('.')?;
    let color = match ext.to_lowercase().as_str() {
        "pdf" => t.danger,
        "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp" => t.info,
        "zip" | "7z" | "rar" | "gz" | "tar" | "xz" | "zst" => t.warn,
        _ => return None,
    };
    Some((ext.to_uppercase(), color))
}
