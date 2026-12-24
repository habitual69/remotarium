//! Window frame: sidebar navigation and the transfer bar.
use crate::theme::{RADIUS, Tokens, regular, semibold};
use eframe::egui::{
    self, Align2, Button, Color32, CornerRadius, Frame, Label, Margin, Panel, ProgressBar, Rect,
    RichText, Sense, Stroke, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Remotes,
    Files,
    Transfers,
    Mounts,
    Sync,
    Serve,
    Tasks,
    Tools,
    Settings,
}

const NAV: [(Screen, &str, &str, &str); 8] = [
    (Screen::Files, icon::FOLDERS, "Files", ""),
    (Screen::Remotes, icon::CLOUD, "Remotes", "5"),
    (Screen::Transfers, icon::ARROWS_DOWN_UP, "Transfers", "2"),
    (Screen::Mounts, icon::HARD_DRIVES, "Mounts", "1"),
    (Screen::Sync, icon::ARROWS_CLOCKWISE, "Sync", ""),
    (Screen::Serve, icon::BROADCAST, "Serve", ""),
    (Screen::Tasks, icon::CALENDAR_CHECK, "Tasks", ""),
    (Screen::Tools, icon::WRENCH, "Tools", ""),
];

pub fn sidebar(ui: &mut Ui, current: &mut Screen) {
    let t = Tokens::of(ui);
    Panel::left("sidebar")
        .exact_size(184.0)
        .resizable(false)
        .frame(
            Frame::new()
                .fill(t.panel)
                .inner_margin(Margin::symmetric(10, 14)),
        )
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new("Remotarium").font(semibold(16.0)));
            });
            ui.add_space(14.0);
            for (screen, glyph, label, count) in NAV {
                nav_item(ui, current, screen, glyph, label, count);
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("rclone 1.74.3")
                            .font(regular(12.0))
                            .color(t.muted),
                    );
                });
                ui.add_space(4.0);
                nav_item(ui, current, Screen::Settings, icon::GEAR, "Settings", "");
            });
        });
}

fn nav_item(ui: &mut Ui, current: &mut Screen, screen: Screen, glyph: &str, label: &str, n: &str) {
    let t = Tokens::of(ui);
    let selected = *current == screen;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, label));
    let fill = if selected {
        t.selection
    } else if resp.hovered() || resp.has_focus() {
        t.raised
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(RADIUS), fill);
    let (color, font) = if selected {
        (t.text, semibold(14.0))
    } else {
        (t.text, regular(14.0))
    };
    let y = rect.center().y;
    let tint = if selected { t.accent } else { t.muted };
    p.text(
        pos2(rect.left() + 10.0, y),
        Align2::LEFT_CENTER,
        glyph,
        regular(18.0),
        tint,
    );
    p.text(
        pos2(rect.left() + 38.0, y),
        Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    p.text(
        pos2(rect.right() - 10.0, y),
        Align2::RIGHT_CENTER,
        n,
        regular(12.0),
        t.muted,
    );
    if resp.clicked() {
        *current = screen;
    }
}

pub fn transfer_bar(ui: &mut Ui) {
    let t = Tokens::of(ui);
    Panel::bottom("transfer_bar")
        .exact_size(52.0)
        .resizable(false)
        .frame(
            Frame::new()
                .fill(t.panel)
                .inner_margin(Margin::symmetric(16, 0)),
        )
        .show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                icon_button(ui, icon::X, "Stop this transfer");
                icon_button(
                    ui,
                    icon::PAUSE,
                    "Pause the queue. The current transfer continues.",
                );
                ui.label(RichText::new("1 waiting").color(t.muted));
                ui.label("2 min left");
                ui.label("12.4 MB/s");
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(RichText::new(icon::ARROW_RIGHT).size(18.0).color(t.accent));
                    ui.add(Label::new("Copying Goa trip to D:\\Backup").truncate());
                    progress(ui, 0.68, 200.0);
                    ui.label(RichText::new("68%").font(semibold(14.0)));
                });
            });
        });
}

pub fn progress(ui: &mut Ui, value: f32, width: f32) {
    let t = Tokens::of(ui);
    ui.add(
        ProgressBar::new(value)
            .desired_width(width)
            .desired_height(6.0)
            .corner_radius(3)
            .fill(t.accent),
    );
}

pub fn icon_button(ui: &mut Ui, glyph: &str, tip: &str) -> egui::Response {
    let t = Tokens::of(ui);
    let r = ui
        .add_sized(
            [30.0, 30.0],
            Button::new(RichText::new(glyph).size(17.0).color(t.muted))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE),
        )
        .on_hover_text(tip);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    r
}

pub fn primary_button(ui: &mut Ui, text: &str) -> egui::Response {
    let t = Tokens::of(ui);
    ui.add(
        Button::new(RichText::new(text).font(semibold(14.0)).color(t.on_accent))
            .fill(t.accent)
            .stroke(Stroke::NONE),
    )
}

pub fn hline(ui: &Ui, rect: Rect, y: f32) {
    let t = Tokens::of(ui);
    ui.painter()
        .hline(rect.x_range(), y, Stroke::new(1.0, t.line));
}
