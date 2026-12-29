//! What people see before rclone is ready.
use super::shell::primary_button;
use crate::widgets::glass::check;
use crate::widgets::loader;
use crate::{
    dialogs::fold,
    format,
    state::{Phase, State},
    theme::Tokens,
    widgets::option_form::{error_text, input},
};
use eframe::egui::{Align, Key, Layout, ProgressBar, RichText, Ui, vec2};
use rt_core::daemon::DaemonState;

/// Whether there is a step to show instead of the main screens.
pub fn is_needed(s: &State) -> bool {
    match (&s.phase, s.daemon_state()) {
        (Phase::Running(_), Some(state)) => match state {
            DaemonState::Starting | DaemonState::NeedsConfigPassword { .. } => true,
            // Before the first folder appears there is nothing to show behind a warning.
            DaemonState::Failed(_) => !s.places.loaded,
            _ => false,
        },
        _ => true,
    }
}

/// Draws the current setup step.
pub fn show(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    match &s.phase {
        Phase::Locating => page(ui, |ui| {
            loader::line(ui, loader::Kind::Dots, "Looking for rclone…")
        }),
        Phase::NeedRclone(why) => {
            let why = why.clone();
            page(ui, |ui| {
                ui.heading("Set up rclone");
                ui.label(why);
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Remotarium can download the official version from rclone.org and check it before use. It is installed only for you.")
                        .color(t.muted),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, "Download rclone").clicked() {
                        s.install();
                    }
                    if ui.button("Choose a file…").clicked() {
                        pick_rclone(s);
                    }
                    if ui.button("Look again").clicked() {
                        s.locate();
                    }
                });
            });
        }
        Phase::Installing { done, total, task } => {
            let (done, total, task) = (*done, *total, task.clone());
            page(ui, |ui| {
                ui.heading("Downloading rclone");
                let part = total.map_or(0.0, |t| done as f32 / t.max(1) as f32);
                ui.add(
                    ProgressBar::new(part)
                        .desired_height(6.0)
                        .corner_radius(3)
                        .fill(t.accent),
                );
                let of = total.map_or(String::new(), |t| format!(" of {}", format::size(t as i64)));
                ui.label(format!("{}{of}", format::size(done as i64)));
                ui.add_space(8.0);
                if ui.button("Cancel").clicked() {
                    task.abort();
                    s.locate();
                }
            });
        }
        Phase::Running(core) => {
            let state = core.daemon_state.borrow().clone();
            match state {
                DaemonState::Starting => page(ui, |ui| {
                    loader::line(ui, loader::Kind::Dots, "Starting rclone…")
                }),
                DaemonState::NeedsConfigPassword { wrong } => page(ui, |ui| unlock(ui, s, wrong)),
                DaemonState::Failed(e) => page(ui, |ui| {
                    ui.heading("rclone could not start");
                    ui.label("Check that it is up to date, or choose another copy.");
                    fold(ui, &e);
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, "Try again").clicked() {
                            s.locate();
                        }
                        if ui.button("Download rclone").clicked() {
                            s.install();
                        }
                        if ui.button("Choose a file…").clicked() {
                            pick_rclone(s);
                        }
                    });
                }),
                _ => {}
            }
        }
    }
}

fn unlock(ui: &mut Ui, s: &mut State, wrong: bool) {
    ui.heading("Unlock your rclone settings");
    let label = ui.label("They are encrypted. Enter the password you set in rclone.");
    ui.add_space(6.0);
    let waiting = s.is_unlocking();
    let edit = ui
        .add_enabled_ui(!waiting, |ui| input(ui, &mut s.password, "", true))
        .inner;
    let edit = edit.labelled_by(label.id);
    // Asked before taking the focus back, which would hide that Enter was pressed.
    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if !waiting && !edit.has_focus() && ui.memory(|m| m.focused().is_none()) {
        edit.request_focus();
    }
    if wrong && !waiting {
        error_text(ui, "That password is not right. Try again.");
    }
    // Portable use leaves nothing on the computer.
    if !s.portable {
        ui.add_space(6.0);
        check(ui, &mut s.remember_password, "Remember it on this computer");
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let ready = !waiting && !s.password.is_empty();
        let clicked = ui
            .add_enabled_ui(ready, |ui| primary_button(ui, "Unlock"))
            .inner
            .clicked();
        if waiting {
            loader::small(ui, loader::Kind::Ring);
        }
        if ready && (clicked || enter) {
            s.unlock();
        }
    });
}

fn page(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let width = 460.0;
    let side = ((ui.available_width() - width) / 2.0).max(16.0);
    ui.add_space(ui.available_height() * 0.3);
    ui.horizontal(|ui| {
        ui.add_space(side);
        ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), add);
    });
}

/// Lets the person choose the rclone program. The app stays responsive meanwhile.
pub fn pick_rclone(s: &State) {
    s.tasks.run(async {
        let title = "Choose the rclone program";
        let file = rfd::AsyncFileDialog::new()
            .set_title(title)
            .pick_file()
            .await;
        move |s: &mut State| {
            if let Some(f) = file {
                s.use_rclone(Some(f.path().to_path_buf()));
            }
        }
    });
}
