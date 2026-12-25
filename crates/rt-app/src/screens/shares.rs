//! Folders that other devices can reach.
use super::shell::{icon_button, primary_button};
use crate::{
    dialogs::{Dialog, shares::Form},
    state::{Screen, State, sentence},
    theme::{Tokens, regular, semibold},
};
use eframe::egui::{Align, Color32, Frame, Label, Layout, Margin, RichText, ScrollArea, Ui, vec2};
use egui_phosphor::regular as icon;
use rt_core::{
    location::Location,
    shares::{Kind, Reach, Share, ShareId, ShareSpec, ShareState},
};

impl State {
    /// Opens the form for a folder.
    pub fn ask_share(&mut self, from: Location) {
        let spec = ShareSpec {
            id: 0,
            from,
            kind: Kind::Web,
            reach: Reach::ThisComputer,
            port: None,
            user: String::new(),
            read_only: true,
            at_start: false,
            places: None,
        };
        self.show(Dialog::Share(Box::new(Form::new(spec, false))));
    }

    /// Saves the form that is open. A new one starts at once.
    pub fn save_share(&mut self) {
        let id = self.dialog_id;
        let Some(shares) = self.core().map(|c| c.shares.clone()) else {
            return;
        };
        let Some(Dialog::Share(d)) = &mut self.dialog else {
            return;
        };
        if d.busy {
            return;
        }
        let (spec, password, open) = match d.finish() {
            Ok(f) => f,
            Err(e) => {
                d.error = Some(e);
                return;
            }
        };
        (d.busy, d.error) = (true, None);
        let new = spec.id == 0;
        self.tasks.run(async move {
            // The password store may ask the person first.
            let save = move || shares.save(spec, password.as_deref(), open);
            let saved = tokio::task::spawn_blocking(save).await;
            let saved = saved.map_err(|e| e.to_string());
            let saved = saved.and_then(|r| r.map_err(|e| e.to_string()));
            move |s: &mut Self| {
                match saved {
                    Ok(share) => {
                        if s.dialog_for(id).is_some() {
                            s.close_dialog();
                            s.screen = Screen::Shares;
                        }
                        if new {
                            s.start_share(share);
                        }
                    }
                    Err(e) => {
                        if let Some(Dialog::Share(d)) = s.dialog_for(id) {
                            (d.busy, d.error) = (false, Some(sentence(&e)));
                        }
                    }
                };
            }
        });
    }

    pub fn start_share(&mut self, id: ShareId) {
        if let Some(shares) = self.core().map(|c| c.shares.clone()) {
            self.tasks.run(async move {
                // The list shows how it went.
                shares.start(id).await;
                |_: &mut Self| {}
            });
        }
    }

    pub fn stop_share(&mut self, id: ShareId) {
        let Some(shares) = self.core().map(|c| c.shares.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let r = shares.stop(id).await;
            move |s: &mut Self| {
                if let Err(e) = r {
                    s.show(Dialog::message("The share could not be stopped", &e));
                }
            }
        });
    }

    pub fn remove_share(&mut self, id: ShareId) {
        let Some(shares) = self.core().map(|c| c.shares.clone()) else {
            return;
        };
        self.tasks.run(async move {
            let r = tokio::task::spawn_blocking(move || shares.remove(id)).await;
            move |s: &mut Self| {
                if let Ok(Err(e)) = r {
                    s.notify(sentence(&e.to_string()));
                }
            }
        });
    }
}

pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Web => "Web page",
        Kind::WebDav => "WebDAV",
        Kind::Sftp => "SFTP",
        Kind::Ftp => "FTP",
        Kind::Dlna => "DLNA",
        Kind::S3 => "S3",
        Kind::Restic => "restic",
    }
}

enum Act {
    Start,
    Stop,
    Copy(String),
    Open(String),
    Edit,
    Remove,
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let all = s.core().map(|c| c.shares.list()).unwrap_or_default();
    let mut todo = None;
    Frame::new()
        .inner_margin(Margin::symmetric(24, 18))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Shares");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, "Share a folder").clicked() {
                        s.ask_share(Location {
                            fs: String::new(),
                            path: String::new(),
                        });
                    }
                });
            });
            ui.add_space(8.0);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if all.is_empty() {
                        ui.add_space(40.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("Nothing is shared").font(semibold(16.0)));
                            let text = "Share a remote or a folder with a browser, a TV or another computer.";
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
    let id = m.spec.id;
    match act {
        Act::Start => s.start_share(id),
        Act::Stop => s.stop_share(id),
        Act::Copy(url) => {
            s.tasks.copy_text(url);
            s.notify("Copied the address.");
        }
        Act::Open(url) => s.tasks.open_url(url),
        Act::Edit => {
            let form = Form::new(m.spec, m.state.is_on());
            s.show(Dialog::Share(Box::new(form)));
        }
        Act::Remove => {
            let name = m.spec.from.name().to_owned();
            s.show(Dialog::RemoveShare { id, name });
        }
    }
}

fn row(ui: &mut Ui, m: &Share) -> Option<Act> {
    let t = Tokens::of(ui);
    let mut todo = None;
    let mut set = |act| todo = Some(act);
    let (text, color) = status(m, t);
    Frame::new()
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let size = vec2(ui.available_width(), 30.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                let off = matches!(m.state, ShareState::Off | ShareState::Failed(_));
                if off && icon_button(ui, icon::TRASH, "Remove").clicked() {
                    set(Act::Remove);
                }
                if icon_button(ui, icon::PENCIL_SIMPLE, "Edit").clicked() {
                    set(Act::Edit);
                }
                match &m.state {
                    ShareState::Off | ShareState::Failed(_) => {
                        if ui.button("Start").clicked() {
                            set(Act::Start);
                        }
                    }
                    ShareState::Starting => {
                        ui.spinner();
                    }
                    ShareState::On { url, .. } => {
                        if ui.button("Stop").clicked() {
                            set(Act::Stop);
                        }
                        if let Some(url) = url {
                            if ui.button("Copy address").clicked() {
                                set(Act::Copy(url.clone()));
                            }
                            if m.spec.kind == Kind::Web && ui.button("Open").clicked() {
                                set(Act::Open(url.clone()));
                            }
                        }
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let tint = if m.state.is_on() { t.accent } else { t.muted };
                    ui.label(RichText::new(icon::SHARE_NETWORK).size(18.0).color(tint));
                    let from = RichText::new(m.spec.from.display()).font(semibold(14.0));
                    ui.add(Label::new(from).truncate());
                    ui.label(RichText::new(kind_name(m.spec.kind)).color(t.muted));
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

fn status(m: &Share, t: Tokens) -> (String, Color32) {
    match &m.state {
        ShareState::Off => ("Not shared".into(), t.muted),
        ShareState::Starting => ("Starting…".into(), t.muted),
        ShareState::Failed(why) => (sentence(why), t.danger),
        ShareState::On { url, .. } => {
            let at = match url {
                Some(url) => url.clone(),
                None => "Players in your network find it by themselves".into(),
            };
            if m.spec.reach == Reach::Network && m.spec.user.is_empty() {
                (format!("{at}  Open to everyone in your network."), t.warn)
            } else if m.spec.reach == Reach::Network {
                (format!("{at}  In your network, with a password."), t.muted)
            } else {
                (format!("{at}  Only on this computer."), t.muted)
            }
        }
    }
}
