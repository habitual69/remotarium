//! Remotes that are shown as drives.
use super::shell::{icon_button, primary_button};
use crate::{
    dialogs::{Dialog, mounts::Form},
    format,
    state::{Screen, State, sentence},
    theme::{RADIUS, Tokens, regular, semibold},
};
use eframe::egui::{Align, Color32, Frame, Label, Layout, Margin, RichText, ScrollArea, Ui, vec2};
use egui_phosphor::regular as icon;
use rt_core::{
    location::Location,
    mounts::{self, Mount, MountId, MountSpec, MountState, Preset, Target},
    streams,
};
use std::path::Path;

impl State {
    /// Opens the form for a folder, with what was chosen for it last time.
    pub fn ask_mount(&mut self, from: Location) {
        let all = self.core().map(|c| c.mounts.list()).unwrap_or_default();
        if let Some(m) = all.into_iter().find(|m| m.spec.from == from) {
            self.screen = Screen::Mounts;
            if let MountState::Off | MountState::Failed(_) = m.state {
                self.mount(m.spec.id);
            }
            return;
        }
        let spec = MountSpec {
            id: 0,
            from,
            target: Target::Auto,
            preset: Preset::Browse,
            read_only: false,
            at_start: false,
        };
        self.show(Dialog::Mount(Box::new(Form::new(spec, false))));
    }

    /// Saves the form that is open. A new one is mounted at once.
    pub fn save_mount(&mut self) {
        let Some(mounts) = self.core().map(|c| c.mounts.clone()) else {
            return;
        };
        let Some(Dialog::Mount(d)) = &mut self.dialog else {
            return;
        };
        let saved = d.finish().and_then(|spec| {
            let new = spec.id == 0;
            let id = mounts.save(spec).map_err(|e| sentence(&e.to_string()))?;
            Ok((id, new))
        });
        match saved {
            Err(e) => d.error = Some(e),
            Ok((id, new)) => {
                self.close_dialog();
                self.screen = Screen::Mounts;
                if new {
                    self.mount(id);
                }
            }
        }
    }

    pub fn mount(&mut self, id: MountId) {
        if let Some(mounts) = self.core().map(|c| c.mounts.clone()) {
            self.tasks.run(async move {
                // The list shows how it went.
                mounts.mount(id).await;
                |_: &mut Self| {}
            });
        }
    }

    /// Unmounts, or asks first if files still have to be uploaded.
    pub fn ask_unmount(&mut self, id: MountId, name: String) {
        let Some(mounts) = self.core().map(|c| c.mounts.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let pending = mounts.pending(id).await;
            move |s: &mut Self| {
                if pending == Some(0) {
                    s.unmount(id, true);
                } else {
                    s.show(Dialog::Unmount { id, name, pending });
                }
            }
        });
    }

    pub fn unmount(&mut self, id: MountId, now: bool) {
        let Some(mounts) = self.core().map(|c| c.mounts.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let r = if now {
                mounts.unmount(id).await
            } else {
                mounts.unmount_when_done(id).await
            };
            move |s: &mut Self| {
                if let Err(e) = r {
                    s.show(Dialog::message("It could not be unmounted", &e));
                }
            }
        });
    }

    pub fn remove_mount(&mut self, id: MountId) {
        let removed = self.core().map(|c| c.mounts.remove(id));
        if let Some(Err(e)) = removed {
            self.notify(sentence(&e.to_string()));
        }
    }

    /// Shows a drive in the system's file manager.
    fn open_folder(&mut self, at: &str) {
        let program = match std::env::consts::OS {
            "windows" => "explorer",
            "macos" => "open",
            _ => "xdg-open",
        };
        if let Err(e) = streams::play(Path::new(program), &mounts::folder(at)) {
            self.notify(sentence(&e.to_string()));
        }
    }
}

enum Act {
    Mount,
    Unmount,
    UnmountNow,
    Open(String),
    Edit,
    Remove,
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let all = s.core().map(|c| c.mounts.list()).unwrap_or_default();
    let mut todo = None;
    Frame::new()
        .inner_margin(Margin::symmetric(24, 18))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Mounts");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, "Mount a folder").clicked() {
                        let nowhere = Location {
                            fs: String::new(),
                            path: String::new(),
                        };
                        s.ask_mount(nowhere);
                    }
                });
            });
            ui.add_space(8.0);
            if let Some((name, page)) = mounts::missing_driver() {
                driver(ui, s, name, page);
            }
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if all.is_empty() {
                        ui.add_space(40.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("Nothing is mounted").font(semibold(16.0)));
                            let text = "Mount a remote to use its files in every program, as if they were on this computer.";
                            ui.label(RichText::new(text).color(t.muted));
                        });
                    }
                    for m in &all {
                        ui.push_id(m.spec.id, |ui| {
                            if let Some(act) = row(ui, m) {
                                todo = Some((m.clone(), act));
                            }
                        });
                    }
                });
        });
    let Some((m, act)) = todo else { return };
    let (id, name) = (m.spec.id, m.spec.from.name().to_owned());
    match act {
        Act::Mount => s.mount(id),
        Act::Unmount => s.ask_unmount(id, name),
        Act::UnmountNow => s.unmount(id, true),
        Act::Open(at) => s.open_folder(&at),
        Act::Edit => {
            let form = Form::new(m.spec, m.state.is_on());
            s.show(Dialog::Mount(Box::new(form)));
        }
        Act::Remove => {
            s.show(Dialog::RemoveMount { id, name });
        }
    }
}

fn driver(ui: &mut Ui, s: &State, name: &str, page: &str) {
    let t = Tokens::of(ui);
    Frame::new()
        .fill(t.raised.gamma_multiply(0.6))
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).size(18.0).color(t.warn));
                ui.label(format!(
                    "Mounting needs {name}, which was not found on this computer."
                ));
                if ui.button(format!("Get {name}")).clicked() {
                    s.tasks.open_url(page.to_owned());
                }
            });
        });
    ui.add_space(8.0);
}

fn row(ui: &mut Ui, m: &Mount) -> Option<Act> {
    let t = Tokens::of(ui);
    let mut todo = None;
    let mut set = |act| todo = Some(act);
    let (text, color) = status(&m.state, t);
    Frame::new()
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let size = vec2(ui.available_width(), 30.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                let off = matches!(m.state, MountState::Off | MountState::Failed(_));
                if off && icon_button(ui, icon::TRASH, "Remove").clicked() {
                    set(Act::Remove);
                }
                if icon_button(ui, icon::PENCIL_SIMPLE, "Edit").clicked() {
                    set(Act::Edit);
                }
                match &m.state {
                    MountState::Off | MountState::Failed(_) => {
                        if ui.button("Mount").clicked() {
                            set(Act::Mount);
                        }
                    }
                    MountState::Mounting => {
                        ui.spinner();
                    }
                    MountState::On { at, .. } => {
                        if ui.button("Unmount").clicked() {
                            set(Act::Unmount);
                        }
                        if ui.button("Open").clicked() {
                            set(Act::Open(at.clone()));
                        }
                    }
                    MountState::Unmounting { .. } => {
                        if ui.button("Unmount now").clicked() {
                            set(Act::UnmountNow);
                        }
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let tint = if m.state.is_on() { t.accent } else { t.muted };
                    ui.label(RichText::new(icon::HARD_DRIVES).size(18.0).color(tint));
                    if let Some(at) = m.state.at() {
                        ui.label(RichText::new(at).font(semibold(14.0)));
                    }
                    let from = RichText::new(m.spec.from.display()).font(semibold(14.0));
                    ui.add(Label::new(from).truncate());
                });
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 18.0;
                ui.add_space(27.0);
                let text = RichText::new(text).font(regular(13.0)).color(color);
                ui.add(Label::new(text).wrap());
            });
        });
    todo
}

fn status(state: &MountState, t: Tokens) -> (String, Color32) {
    let uploads = |n: u64| format::count(n as usize, "file");
    match state {
        MountState::Off => ("Not mounted".into(), t.muted),
        MountState::Mounting => ("Mounting…".into(), t.muted),
        MountState::On { pending, .. } => match pending {
            Some(0) => ("Mounted. Everything is uploaded.".into(), t.muted),
            Some(n) => (format!("Mounted. Uploading {}.", uploads(*n)), t.accent),
            None => ("Mounted".into(), t.muted),
        },
        MountState::Unmounting { pending, .. } => match pending {
            Some(n) if *n > 0 => (
                format!("Unmounts after uploading {}.", uploads(*n)),
                t.accent,
            ),
            _ => ("Unmounting…".into(), t.muted),
        },
        MountState::Failed(why) => (sentence(why), t.danger),
    }
}
