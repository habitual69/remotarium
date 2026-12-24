//! Two-pane file browser.
use super::shell::{hline, icon_button, primary_button};
use crate::{
    mock::{LEFT, RIGHT, Row},
    theme::{ROW, Tokens, regular, semibold},
};
use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, CornerRadius, Frame, Layout, Margin, Panel,
    RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;

struct Pane {
    id: &'static str,
    glyph: &'static str,
    place: &'static str,
    crumbs: &'static [&'static str],
    rows: &'static [Row],
    active: bool,
    summary: &'static str,
    free: &'static str,
}

pub fn show(ui: &mut Ui) {
    let half = ui.available_width() / 2.0;
    Panel::left("left_pane")
        .default_size(half)
        .min_size(320.0)
        .resizable(true)
        .frame(Frame::new())
        .show(ui, |ui| {
            pane(
                ui,
                &Pane {
                    id: "left",
                    glyph: icon::GOOGLE_DRIVE_LOGO,
                    place: "gdrive",
                    crumbs: &["Photos", "2026"],
                    rows: LEFT,
                    active: true,
                    summary: "2 selected",
                    free: "9.8 GB free",
                },
            );
        });
    CentralPanel::no_frame().show(ui, |ui| {
        pane(
            ui,
            &Pane {
                id: "right",
                glyph: icon::DESKTOP,
                place: "This PC",
                crumbs: &["D:", "Backup"],
                rows: RIGHT,
                active: false,
                summary: "5 items",
                free: "170 GB free",
            },
        );
    });
}

fn pane(ui: &mut Ui, pane: &Pane) {
    let t = Tokens::of(ui);
    let top = ui.max_rect();
    if pane.active {
        ui.painter()
            .hline(top.x_range(), top.top() + 1.0, Stroke::new(2.0, t.accent));
    }
    Panel::bottom((pane.id, "footer"))
        .exact_size(50.0)
        .resizable(false)
        .frame(Frame::new().inner_margin(Margin::symmetric(14, 0)))
        .show(ui, |ui| footer(ui, pane));
    CentralPanel::no_frame().show(ui, |ui| {
        ui.add_space(10.0);
        Frame::new()
            .inner_margin(Margin::symmetric(10, 0))
            .show(ui, |ui| header(ui, pane));
        ui.add_space(6.0);
        table(ui, pane);
    });
}

fn header(ui: &mut Ui, pane: &Pane) {
    let t = Tokens::of(ui);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            icon_button(ui, icon::DOTS_THREE_VERTICAL, "More actions");
            icon_button(ui, icon::MAGNIFYING_GLASS, "Filter this folder");
            icon_button(ui, icon::FOLDER_PLUS, "New folder");
            icon_button(ui, icon::ARROW_CLOCKWISE, "Refresh");
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Button::new(
                    RichText::new(format!(
                        "{}  {}  {}",
                        pane.glyph,
                        pane.place,
                        icon::CARET_DOWN
                    ))
                    .font(semibold(14.0)),
                ));
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.spacing_mut().button_padding.x = 6.0;
                for (i, c) in pane.crumbs.iter().enumerate() {
                    ui.label(RichText::new(icon::CARET_RIGHT).size(12.0).color(t.muted));
                    let last = i + 1 == pane.crumbs.len();
                    let color = if last { t.text } else { t.muted };
                    ui.add(
                        Button::new(RichText::new(*c).color(color))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE),
                    );
                }
            });
        });
    });
}

const SIZE_X: f32 = 118.0;
const DATE_X: f32 = 14.0;

fn table(ui: &mut Ui, pane: &Pane) {
    let t = Tokens::of(ui);
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let p = ui.painter();
    let y = head.center().y;
    let small = regular(12.0);
    let name = format!("Name {}", icon::ARROW_UP);
    p.text(
        pos2(head.left() + 46.0, y),
        Align2::LEFT_CENTER,
        name,
        small.clone(),
        t.muted,
    );
    p.text(
        pos2(head.right() - SIZE_X, y),
        Align2::RIGHT_CENTER,
        "Size",
        small.clone(),
        t.muted,
    );
    p.text(
        pos2(head.right() - DATE_X, y),
        Align2::RIGHT_CENTER,
        "Modified",
        small,
        t.muted,
    );
    hline(ui, head, head.bottom());
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(4.0);
    ScrollArea::vertical()
        .id_salt(pane.id)
        .auto_shrink([false, false])
        .show_rows(ui, ROW, pane.rows.len(), |ui, range| {
            for row in &pane.rows[range] {
                file_row(ui, row);
            }
        });
}

fn file_row(ui: &mut Ui, row: &Row) {
    let t = Tokens::of(ui);
    let (rect, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Row, true, row.selected, row.name));
    let fill = if row.selected {
        t.selection
    } else if resp.hovered() {
        t.panel
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect.shrink2(vec2(6.0, 1.0)), CornerRadius::same(4), fill);
    let y = rect.center().y;
    let (glyph, tint) = if row.folder {
        (icon::FOLDER_SIMPLE, t.accent)
    } else {
        (file_icon(row.name), t.muted)
    };
    p.text(
        pos2(rect.left() + 18.0, y),
        Align2::LEFT_CENTER,
        glyph,
        regular(18.0),
        tint,
    );
    let name_area = egui::Rect::from_min_max(
        pos2(rect.left() + 46.0, rect.top()),
        pos2(rect.right() - SIZE_X - 70.0, rect.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(name_area)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.add(egui::Label::new(row.name).truncate().selectable(false));
    let p = ui.painter();
    let small = regular(13.0);
    p.text(
        pos2(rect.right() - SIZE_X, y),
        Align2::RIGHT_CENTER,
        row.size,
        small.clone(),
        t.muted,
    );
    p.text(
        pos2(rect.right() - DATE_X, y),
        Align2::RIGHT_CENTER,
        row.date,
        small,
        t.muted,
    );
}

fn file_icon(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or_default() {
        "jpg" | "png" => icon::FILE_IMAGE,
        "mp4" => icon::FILE_VIDEO,
        "pdf" => icon::FILE_PDF,
        "zip" => icon::FILE_ZIP,
        "txt" => icon::FILE_TEXT,
        _ => icon::FILE,
    }
}

fn footer(ui: &mut Ui, pane: &Pane) {
    let t = Tokens::of(ui);
    ui.horizontal_centered(|ui| {
        if pane.active {
            primary_button(ui, &format!("Copy to Backup  {}", icon::ARROW_RIGHT));
            let _ = ui.button("Move");
            icon_button(ui, icon::TRASH, "Delete selected");
            icon_button(ui, icon::LINK_SIMPLE, "Get public link");
        }
        ui.label(RichText::new(pane.summary).color(t.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(pane.free).font(regular(13.0)).color(t.muted));
        });
    });
}
