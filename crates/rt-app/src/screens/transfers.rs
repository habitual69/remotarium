//! Running, waiting and finished transfers.
use super::shell::{icon_button, progress};
use crate::theme::{RADIUS, Tokens, regular, semibold};
use eframe::egui::{self, Align, Color32, Frame, Layout, Margin, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;

pub fn show(ui: &mut Ui) {
    let t = Tokens::of(ui);
    Frame::new()
        .inner_margin(Margin::symmetric(24, 18))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Transfers");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let _ = ui.button(format!("{}  Pause queue", icon::PAUSE));
                    let limit = egui::ComboBox::from_id_salt("limit")
                        .selected_text("Unlimited")
                        .show_ui(ui, |_| {})
                        .response;
                    let label = ui.label(RichText::new("Speed limit").color(t.muted));
                    limit.labelled_by(label.id);
                });
            });
            ui.add_space(8.0);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section(ui, "Running");
                    running(ui, t);
                    section(ui, "Waiting");
                    job(
                        ui,
                        icon::CLOCK,
                        t.muted,
                        "Copy Scans",
                        "gdrive:Photos  to  s3-archive:scans",
                        "",
                        |ui| {
                            icon_button(ui, icon::X, "Remove from queue");
                        },
                    );
                    section(ui, "Finished today");
                    job(
                        ui,
                        icon::WARNING_CIRCLE,
                        t.danger,
                        "Copy Documents",
                        "D:\\Documents  to  dropbox:Documents",
                        "2 of 148 files failed. Dropbox is out of space.",
                        |ui| {
                            let _ = ui.button("Retry failed files");
                            let _ = ui.button("Details");
                        },
                    );
                    job(
                        ui,
                        icon::PLUG,
                        t.warn,
                        "Move Recordings",
                        "D:\\Recordings  to  gdrive:Recordings",
                        "Interrupted because rclone stopped. 31 of 40 files were moved.",
                        |ui| {
                            let _ = ui.button("Resume");
                        },
                    );
                    job(
                        ui,
                        icon::CHECK_CIRCLE,
                        t.accent,
                        "Copy Music",
                        "gdrive:Music  to  D:\\Music",
                        "412 files, 3.6 GB in 6 min",
                        |_| {},
                    );
                });
        });
}

fn section(ui: &mut Ui, title: &str) {
    let t = Tokens::of(ui);
    ui.add_space(10.0);
    ui.label(RichText::new(title).font(semibold(13.0)).color(t.muted));
    ui.add_space(2.0);
}

fn running(ui: &mut Ui, t: Tokens) {
    Frame::new()
        .fill(t.panel)
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            title_line(
                ui,
                icon::ARROW_RIGHT,
                t.accent,
                "Copy Goa trip and 1 file",
                "gdrive:Photos/2026  to  D:\\Backup",
                |ui| {
                    icon_button(ui, icon::X, "Stop this transfer");
                    icon_button(ui, icon::CARET_UP, "Hide files");
                },
            );
            ui.add_space(4.0);
            let width = ui.available_width();
            progress(ui, 0.68, width);
            ui.horizontal(|ui| {
                ui.label(RichText::new("68%").font(semibold(14.0)));
                ui.label("3.3 of 4.8 GB");
                ui.label(RichText::new("61 of 94 files").color(t.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label("2 min left");
                    ui.label("12.4 MB/s");
                });
            });
            ui.add_space(6.0);
            for (name, value, speed) in [
                ("drone-sunset.mp4", 0.82, "7.1 MB/s"),
                ("Goa trip/beach-walk.mov", 0.35, "4.0 MB/s"),
                ("Goa trip/IMG_2291.heic", 0.10, "1.3 MB/s"),
            ] {
                ui.horizontal(|ui| {
                    ui.add_space(2.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width() - 270.0, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                egui::Label::new(RichText::new(name).font(regular(13.0)))
                                    .truncate(),
                            );
                        },
                    );
                    progress(ui, value, 160.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(speed).font(regular(13.0)).color(t.muted));
                    });
                });
            }
        });
}

fn job(
    ui: &mut Ui,
    glyph: &str,
    tint: Color32,
    title: &str,
    route: &str,
    note: &str,
    actions: impl FnOnce(&mut Ui),
) {
    let t = Tokens::of(ui);
    Frame::new()
        .inner_margin(Margin::symmetric(16, 8))
        .show(ui, |ui| {
            title_line(ui, glyph, tint, title, route, actions);
            if !note.is_empty() {
                ui.spacing_mut().interact_size.y = 18.0;
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    ui.add_space(27.0);
                    let color = if tint == t.accent { t.muted } else { tint };
                    ui.label(RichText::new(note).font(regular(13.0)).color(color));
                });
            }
        });
}

fn title_line(
    ui: &mut Ui,
    glyph: &str,
    tint: Color32,
    title: &str,
    route: &str,
    actions: impl FnOnce(&mut Ui),
) {
    let t = Tokens::of(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).size(18.0).color(tint));
        ui.label(RichText::new(title).font(semibold(14.0)));
        ui.label(RichText::new(route).font(regular(13.0)).color(t.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), actions);
    });
}
