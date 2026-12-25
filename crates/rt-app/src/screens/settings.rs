//! App settings.
use super::{setup::pick_rclone, shell::primary_button};
use crate::{
    dialogs::{Dialog, Encrypt},
    state::{NOTIFY_KEY, OPTIONS_KEY, SCHEDULE_KEY, State, UPDATES_KEY},
    theme::{Tokens, semibold},
    widgets::option_form::{error_text, input},
};
use eframe::egui::{Frame, Grid, Id, Margin, RichText, ScrollArea, ThemePreference, Ui};
use rt_core::proxy::Proxy;

pub const THEME_KEY: &str = "theme";

pub fn theme_from(name: Option<&str>) -> ThemePreference {
    match name {
        Some("light") => ThemePreference::Light,
        Some("dark") => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

pub fn show(ui: &mut Ui, s: &mut State) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        Frame::new()
            .inner_margin(Margin::symmetric(24, 18))
            .show(ui, |ui| {
                ui.set_max_width(620.0);
                ui.heading("Settings");
                if let Some((version, page)) = &s.newer_app {
                    let version = version.trim_start_matches('v');
                    ui.horizontal(|ui| {
                        ui.label(format!("Remotarium {version} is available."));
                        ui.hyperlink_to("Open its page", page);
                    });
                }
                section(ui, "Appearance");
                appearance(ui, s);
                section(ui, "In the background");
                background(ui, s);
                section(ui, "rclone");
                rclone(ui, s);
                section(ui, "Playing videos and music");
                player(ui, s);
                section(ui, "Proxy");
                proxy(ui, s);
                section(ui, "Your data");
                let data = s.data.display();
                ui.label(format!(
                    "Remotarium keeps its tasks, history and settings in {data}."
                ));
                ui.label(
                    "Your rclone settings are copied to its folder “backups” before Remotarium \
                     first changes them.",
                );
                ui.add_space(16.0);
                hint(ui, concat!("Remotarium ", env!("CARGO_PKG_VERSION")));
            });
    });
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(16.0);
    ui.label(RichText::new(title).font(semibold(14.0)));
}
fn hint(ui: &mut Ui, text: &str) {
    let muted = Tokens::of(ui).muted;
    ui.label(RichText::new(text).color(muted));
}

fn appearance(ui: &mut Ui, s: &mut State) {
    let now = ui.ctx().options(|o| o.theme_preference);
    ui.horizontal(|ui| {
        for (choice, text, key) in [
            (ThemePreference::System, "Same as system", "system"),
            (ThemePreference::Light, "Light", "light"),
            (ThemePreference::Dark, "Dark", "dark"),
        ] {
            if ui.radio(now == choice, text).clicked() {
                ui.ctx().set_theme(choice);
                if let Err(e) = s.store.set_setting(THEME_KEY, Some(key)) {
                    s.notify(e.to_string());
                }
            }
        }
    });
}

fn background(ui: &mut Ui, s: &mut State) {
    if let Some(login) = &s.desktop.login {
        // Asking the system on every frame would be slow.
        let id = Id::unique("starts_at_login");
        let known = ui.data(|d| d.get_temp(id));
        let mut on = known.unwrap_or_else(|| login.is_on());
        let changed = ui.checkbox(&mut on, "Start when I sign in").changed();
        let result = if changed { login.set(on) } else { Ok(()) };
        ui.data_mut(|d| d.insert_temp(id, on));
        if let Err(e) = result {
            ui.data_mut(|d| d.remove::<bool>(id));
            s.notify(e);
        }
    }
    let mut on = s.flag(NOTIFY_KEY, true);
    let text = "Tell me when transfers end while the window is not in front";
    if ui.checkbox(&mut on, text).changed() {
        s.set_flag(NOTIFY_KEY, on);
    }
    if !on {
        let mut on = s.flag(SCHEDULE_KEY, true);
        let text = "Still tell me when a scheduled task fails";
        if ui.checkbox(&mut on, text).changed() {
            s.set_flag(SCHEDULE_KEY, on);
        }
    }
}

fn rclone(ui: &mut Ui, s: &mut State) {
    let Some(core) = s.core() else { return };
    let own = core.rclone.binary.starts_with(s.data.join("rclone"));
    let path = core.rclone.binary.display().to_string();
    let config = core.rclone.config.clone();
    let has_password = core.rclone.config_password.get().is_some();
    let busy = s.engine_in_use();

    ui.label(if path == "rclone" {
        "Uses the copy found on your system PATH.".into()
    } else {
        format!("Uses {path}")
    });
    let custom = s.rclone_setting().is_some();
    ui.add_enabled_ui(!busy, |ui| {
        if let Some(new) = s.newer_rclone.clone() {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "rclone {} is available.",
                    new.trim_start_matches('v')
                ));
                let text = if own {
                    "Update"
                } else {
                    "Use a copy that Remotarium updates"
                };
                if ui.button(text).clicked() {
                    s.newer_rclone = None;
                    s.install();
                }
            });
        }
        ui.horizontal(|ui| {
            if ui.button("Choose another rclone…").clicked() {
                pick_rclone(s);
            }
            if custom && ui.button("Find rclone automatically").clicked() {
                s.use_rclone(None);
            }
        });
        ui.add_space(6.0);
        ui.label(match &config {
            Some(c) => format!("Remotes are saved in {}", c.display()),
            None => "Remotes are saved where rclone keeps them by default.".into(),
        });
        ui.horizontal(|ui| {
            if ui.button("Choose another config file…").clicked() {
                pick_config(s);
            }
            if s.has_own_config() && ui.button("Use the default one").clicked() {
                s.use_config(None);
            }
        });
    });
    protection(ui, s, busy);
    if busy {
        hint(
            ui,
            "To change this, wait for transfers and other changes to finish and unmount your drives.",
        );
    }
    if has_password && !s.portable {
        let mut on = s.remembers_password();
        let text = "Remember the password of my rclone settings on this computer";
        if ui.checkbox(&mut on, text).changed() {
            s.keep_password(on);
        }
    }
    everything(ui, s, busy);
    let mut on = s.flag(UPDATES_KEY, true);
    let text = match s.releases {
        None => "Ask downloads.rclone.org once a day for a newer version",
        Some(_) => "Ask downloads.rclone.org and github.com once a day for newer versions",
    };
    if ui.checkbox(&mut on, text).changed() {
        s.set_flag(UPDATES_KEY, on);
    }
}

/// The password of the config file.
fn protection(ui: &mut Ui, s: &mut State, busy: bool) {
    let changes = s.encrypted;
    let backups = s.data.join("backups").display().to_string();
    let mut open = None;
    ui.add_space(6.0);
    ui.label(match changes {
        true => "This file is protected with a password.",
        false => "This file has no password. Anyone who can read your files can use your remotes.",
    });
    // A remote that is being set up would be lost.
    ui.add_enabled_ui(!busy && s.editor.is_none(), |ui| {
        ui.horizontal(|ui| {
            let first = match changes {
                true => "Change the password…",
                false => "Protect with a password…",
            };
            if ui.button(first).clicked() {
                open = Some(false);
            }
            if changes && ui.button("Remove the password…").clicked() {
                open = Some(true);
            }
        });
    });
    if let Some(remove) = open {
        s.show(Dialog::Encrypt(Box::new(Encrypt {
            changes,
            remove,
            backups,
            ..Encrypt::default()
        })));
    }
}

/// Options for all that rclone does.
fn everything(ui: &mut Ui, s: &mut State, busy: bool) {
    let id = Id::unique("everything_draft");
    let saved = s.store.setting(OPTIONS_KEY).ok().flatten();
    let saved = saved.unwrap_or_default();
    let draft = ui.data(|d| d.get_temp::<String>(id));
    let mut draft = draft.unwrap_or_else(|| saved.clone());
    ui.add_space(6.0);
    let label = ui.label("Options for everything that rclone does");
    let edit = input(ui, &mut draft, "--tpslimit 10 --user-agent example", false);
    if edit.labelled_by(label.id).changed() {
        s.options_error = None;
    }
    if let Some(e) = &s.options_error {
        error_text(ui, e);
    }
    if draft.trim() != saved {
        ui.horizontal(|ui| {
            let save = |ui: &mut Ui| primary_button(ui, "Save options");
            if ui.add_enabled_ui(!busy, save).inner.clicked() {
                s.use_options(draft.clone());
            }
            if ui.button("Undo").clicked() {
                draft.clone_from(&saved);
                s.options_error = None;
            }
        });
    }
    ui.data_mut(|d| d.insert_temp(id, draft));
}

fn proxy(ui: &mut Ui, s: &mut State) {
    // What is typed here applies only once it is saved.
    let id = Id::unique("proxy_draft");
    let saved = s.proxy.clone();
    let old: Option<(Proxy, Proxy)> = ui.data(|d| d.get_temp(id));
    let mut draft = match old {
        Some((from, draft)) if from == saved => draft,
        _ => saved.clone(),
    };
    hint(
        ui,
        "For storage that rclone reaches over the web, and for downloads. Without one, your \
         system's own settings apply.",
    );
    Grid::new("proxy")
        .num_columns(2)
        .spacing([16.0, 8.0])
        .show(ui, |ui| {
            for (label, value, example, secret) in [
                (
                    "Address",
                    &mut draft.address,
                    "http://proxy.example:8080",
                    false,
                ),
                ("User name", &mut draft.user, "", false),
                ("Password", &mut draft.password, "", true),
                (
                    "Not for",
                    &mut draft.except,
                    "intranet.example, 10.0.0.0/8",
                    false,
                ),
            ] {
                let label = ui.label(label);
                input(ui, value, example, secret).labelled_by(label.id);
                ui.end_row();
            }
        });
    let problem = draft.problem();
    if let Some(p) = problem {
        error_text(ui, p);
    }
    if draft != saved {
        let ready = problem.is_none() && !s.engine_in_use();
        ui.horizontal(|ui| {
            let save = |ui: &mut Ui| primary_button(ui, "Save proxy");
            if ui.add_enabled_ui(ready, save).inner.clicked() {
                s.use_proxy(draft.clone());
            }
            if ui.button("Undo").clicked() {
                draft = saved.clone();
            }
        });
        if s.engine_in_use() {
            hint(ui, "You can save this once nothing is running or mounted.");
        }
    }
    if s.portable {
        hint(
            ui,
            "The password is forgotten when you quit, because this is a portable copy.",
        );
    }
    ui.data_mut(|d| d.insert_temp(id, (saved, draft)));
}

fn player(ui: &mut Ui, s: &mut State) {
    // Looking for programs on every frame would be slow.
    let id = Id::unique("player");
    let known: Option<Option<String>> = ui.data(|d| d.get_temp(id));
    let now = known.unwrap_or_else(|| s.player().map(|p| p.display().to_string()));
    ui.label(match &now {
        Some(p) => format!("Uses {p}"),
        None => "No player was found. VLC from videolan.org plays almost everything.".into(),
    });
    ui.data_mut(|d| d.insert_temp(id, now));
    if ui.button("Choose another player…").clicked() {
        let ctx = ui.ctx().clone();
        s.tasks.run(async move {
            let dialog = rfd::AsyncFileDialog::new().set_title("Choose a player");
            let file = dialog.pick_file().await;
            move |s: &mut State| {
                if let Some(f) = file {
                    s.use_player(f.path());
                    ctx.data_mut(|d| d.remove::<Option<String>>(id));
                }
            }
        });
    }
}

pub fn pick_config(s: &State) {
    s.tasks.run(async {
        let title = "Choose an rclone config file";
        let file = rfd::AsyncFileDialog::new().set_title(title);
        let file = file.pick_file().await;
        move |s: &mut State| {
            if let Some(f) = file {
                s.use_config(Some(f.path().to_path_buf()));
            }
        }
    });
}
