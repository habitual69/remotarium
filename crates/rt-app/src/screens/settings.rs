//! App settings.
use super::{setup::pick_rclone, shell::primary_button};
use crate::{
    asking::SYNC_KEY,
    dialogs::{Dialog, Encrypt, download::agents, limit_box},
    format, motion,
    peek::Found,
    state::{NOTIFY_KEY, OPTIONS_KEY, SCHEDULE_KEY, State, UPDATES_KEY, sentence},
    theme::Tokens,
    widget::options::{Gauge, Look, Size},
    widgets::{
        glass::{GAP, block, divide, grid, heading, pair, picks, segments, setting, switch},
        option_form::{dropdown, error_text, input, labelled, named},
    },
};
use eframe::egui::{Id, RichText, Role, ScrollArea, Slider, ThemePreference, Ui, WidgetInfo, vec2};
use egui_phosphor::regular as icon;
use rt_core::{
    downloads::{Settings, aria2, browser::AGENTS},
    proxy::Proxy,
};
use std::path::PathBuf;

/// How people get aria2 where it has no download of its own.
pub const GET_ARIA2: &str = match cfg!(target_os = "macos") {
    true => "brew install aria2",
    false => "sudo apt install aria2",
};

/// How people get mpv where it has no download of its own.
pub const GET_MPV: &str = match cfg!(target_os = "macos") {
    true => "brew install mpv",
    false => "sudo apt install libmpv2",
};

pub const THEME_KEY: &str = "theme";
pub const MOTION_KEY: &str = "motion";

pub fn theme_from(name: Option<&str>) -> ThemePreference {
    match name {
        Some("light") => ThemePreference::Light,
        Some("dark") => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let area = ScrollArea::vertical().auto_shrink(false);
    area.show(ui, |ui| {
        if let Some((version, page)) = &s.newer_app {
            let version = version.trim_start_matches('v');
            block(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("Remotarium {version} is available."));
                    ui.hyperlink_to("Open its page", page);
                });
            });
        }
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        pair(ui, "look", |ui, i| match i {
            0 => {
                let about = "How Remotarium looks.";
                card(ui, icon::PALETTE, "Appearance", about, |ui| {
                    appearance(ui, s);
                });
            }
            _ => {
                let about = "What opens films and songs from your storage.";
                card(
                    ui,
                    icon::PLAY_CIRCLE,
                    "Playing videos and music",
                    about,
                    |ui| {
                        player(ui, s);
                        divide(ui);
                        preview(ui, s);
                    },
                );
            }
        });
        pair(ui, "work", |ui, i| match i {
            0 => {
                let about = "What happens while the window is closed.";
                card(ui, icon::MOON_STARS, "In the background", about, |ui| {
                    background(ui, s);
                });
            }
            _ => {
                let about = "Where Remotarium keeps what it knows.";
                card(ui, icon::DATABASE, "Your data", about, |ui| data(ui, s));
            }
        });
        block(ui, |ui| match s.is_headless() {
            true => {
                let about = "Who may open this Remotarium from another computer.";
                card(ui, icon::DEVICES, "Paired devices", about, |ui| {
                    devices(ui, s)
                });
            }
            false => {
                let about = "How full your storage is and what goes on, on your desktop.";
                card(
                    ui,
                    icon::PICTURE_IN_PICTURE,
                    "Desktop widget",
                    about,
                    |ui| desktop_widget(ui, s),
                );
            }
        });
        let busy = s.engine_in_use();
        pair(ui, "rclone", |ui, i| match i {
            0 => {
                let about = "The program that does the work.";
                card(ui, icon::TERMINAL_WINDOW, "rclone", about, |ui| {
                    rclone(ui, s, busy);
                });
            }
            _ => {
                let about = "The settings of rclone, with your sign-ins.";
                card(ui, icon::CLOUD, "Your remotes", about, |ui| {
                    config(ui, s, busy);
                });
            }
        });
        block(ui, |ui| {
            let about = "Links, magnets and torrents that go to your remotes.";
            card(ui, icon::DOWNLOAD_SIMPLE, "Downloads", about, |ui| {
                downloads(ui, s);
            });
        });
        block(ui, |ui| {
            let about = "Added to every command. Most people leave this empty.";
            let title = "Options for everything that rclone does";
            card(ui, icon::SLIDERS_HORIZONTAL, title, about, |ui| {
                everything(ui, s, busy);
            });
        });
        block(ui, |ui| {
            let about = "For storage that rclone reaches over the web, and for downloads.";
            card(ui, icon::GLOBE, "Proxy", about, |ui| proxy(ui, s));
        });
        ui.vertical_centered(|ui| {
            hint(ui, concat!("Remotarium ", env!("CARGO_PKG_VERSION")));
        });
    });
}

fn card(ui: &mut Ui, glyph: &str, title: &str, about: &str, add: impl FnOnce(&mut Ui)) {
    heading(ui, glyph, title, about, |_| {});
    ui.add_space(4.0);
    divide(ui);
    add(ui);
}

/// Everybody who was let in with a code.
fn devices(ui: &mut Ui, s: &mut State) {
    let Some(host) = s.far.as_ref().map(|f| f.host.clone()) else {
        return;
    };
    let here = s.visitor().map(|v| v.link.peer.key.clone());
    for d in host.devices() {
        let since = format::date_time(d.since.as_second());
        let this = here.as_ref() == Some(&d.key);
        let text = match this {
            true => format!("This one. Paired {since}."),
            false => format!("Paired {since}."),
        };
        setting(ui, &d.name, &text, |ui| {
            let r = ui.add_enabled(!this, eframe::egui::Button::new("Remove"));
            named(&r, &format!("Remove {}", d.name));
            if r.clicked()
                && let Err(e) = host.forget(|key| key == d.key)
            {
                s.complain(e.to_string());
            }
        });
        divide(ui);
    }
    let id = Id::unique("pairing code");
    let code = ui.data(|d| d.get_temp::<String>(id));
    let code = code.filter(|_| host.is_open());
    let text = match &code {
        Some(code) => format!("Type {code} there. It works once, for ten minutes."),
        None => "Lets one more device in, with a code.".into(),
    };
    setting(ui, "Another device", &text, |ui| {
        if ui.button("Show a code").clicked() {
            match host.let_in() {
                Ok(code) => {
                    ui.data_mut(|d| d.insert_temp(id, code));
                }
                Err(e) => s.complain(sentence(&e.to_string())),
            }
        }
    });
}

fn desktop_widget(ui: &mut Ui, s: &mut State) {
    let mut o = s.widget.options.clone();
    switch(ui, &mut o.on, "Show the widget");
    if o.on && crate::desktop::display::is_limited() {
        ui.add_space(4.0);
        let text = "This desktop decides itself where the widget is and how large.";
        ui.label(RichText::new(text).color(Tokens::of(ui).warn));
    }
    if o.on {
        const SIZES: [Size; 3] = [Size::Small, Size::Medium, Size::Large];
        const GAUGES: [Gauge; 2] = [Gauge::Rings, Gauge::Bars];
        divide(ui);
        setting(ui, "Size", "How much it shows.", |ui| {
            let on = SIZES.iter().position(|x| *x == o.size);
            let texts = ["Small", "Medium", "Large"];
            if let Some(i) = segments(ui, &texts, on.unwrap_or_default()) {
                o.size = SIZES[i];
            }
        });
        divide(ui);
        let text = "Glass and Frosted show your wallpaper.";
        setting(ui, "Background", text, |ui| {
            let on = Look::ALL.iter().position(|(x, _)| *x == o.look);
            let texts = Look::ALL.map(|(_, text)| text);
            if let Some(i) = segments(ui, &texts, on.unwrap_or_default()) {
                o.look = Look::ALL[i].0;
            }
        });
        if o.look.is_clear() {
            divide(ui);
            let text = "None at first. More of it helps on a busy wallpaper.";
            setting(ui, "Color in the glass", text, |ui| {
                let mut percent = o.tint * 100.0;
                let slider = Slider::new(&mut percent, 0.0..=100.0)
                    .step_by(5.0)
                    .fixed_decimals(0);
                if ui.add(slider.suffix("%")).changed() {
                    o.tint = percent / 100.0;
                }
            });
        }
        divide(ui);
        setting(ui, "Gauges", "How it shows what is full.", |ui| {
            let on = usize::from(o.gauge == Gauge::Bars);
            if let Some(i) = segments(ui, &["Rings", "Bars"], on) {
                o.gauge = GAUGES[i];
            }
        });
        divide(ui);
        switch(ui, &mut o.pinned, "Keep it above other windows");
        switch(ui, &mut o.drives, "Show the drives of this computer, too");
    }
    if o != s.widget.options {
        s.set_widget(o);
    }
}

fn downloads(ui: &mut Ui, s: &mut State) {
    let Some(core) = s.core().map(|c| c.downloads.clone()) else {
        return;
    };
    let old = core.settings();
    let mut new = old.clone();
    let text = match core.program() {
        Some((path, version)) => format!("Uses aria2 {version}, {}", path.display()),
        None if s.aria2_progress.is_some() => "Installing aria2…".into(),
        None if old.aria2.is_some() => "The program that you chose is not aria2.".into(),
        None => match aria2::CAN_INSTALL {
            true => "aria2 is not on this computer.".into(),
            false => format!("aria2 is not on this computer. Get it with: {GET_ARIA2}"),
        },
    };
    setting(ui, "Program", &text, |ui| {
        if ui.button("Choose another aria2…").clicked() {
            pick(s, "Choose aria2c", false, |d, p| d.aria2 = Some(p));
        }
        if old.aria2.is_some() && ui.button("Find aria2 automatically").clicked() {
            new.aria2 = None;
        }
        let ready = s.aria2_progress.is_none() && core.lacks_program();
        if ready && aria2::CAN_INSTALL && ui.button("Install aria2").clicked() {
            new.aria2 = None;
            s.install_aria2();
        }
    });
    divide(ui);
    let text = match &old.folder {
        Some(f) => format!("Files wait in {} until they are complete.", f.display()),
        None => "Files wait next to Remotarium's own data until they are complete.".into(),
    };
    setting(ui, "Unfinished files", &text, |ui| {
        if ui.button("Choose another folder…").clicked() {
            let title = "Choose a folder for unfinished files";
            pick(s, title, true, |d, p| d.folder = Some(p));
        }
        if old.folder.is_some() && ui.button("Use the usual one").clicked() {
            new.folder = None;
        }
    });
    divide(ui);
    let number = |ui: &mut Ui, id: &str, now: &mut u8, all: &[u8]| {
        let list = dropdown(id, now.to_string()).show_ui(ui, |ui| {
            for n in all {
                ui.selectable_value(now, *n, n.to_string());
            }
        });
        named(&list.response, id);
    };
    setting(
        ui,
        "Downloads at once",
        "The others wait for their turn.",
        |ui| {
            number(
                ui,
                "Downloads at once",
                &mut new.at_once,
                &[1, 2, 3, 4, 5, 8, 10],
            );
        },
    );
    divide(ui);
    let text = "More are often faster. Some servers refuse too many.";
    setting(ui, "Connections for each file", text, |ui| {
        number(
            ui,
            "Connections for each file",
            &mut new.connections,
            &[1, 2, 4, 8, 16],
        );
    });
    divide(ui);
    let text = "For everything that aria2 downloads, together.";
    setting(ui, "Speed limit for downloads", text, |ui| {
        let r = match limit_box(ui, "download_limit", old.limit.as_deref()) {
            Ok((r, rate)) => {
                new.limit = rate;
                r
            }
            Err(r) => r,
        };
        named(&r, "Speed limit for downloads");
    });
    divide(ui);
    let text = "Some servers give files only to browsers that they know.";
    setting(ui, "Browser that servers see", text, |ui| {
        let id = Id::unique("own_agent");
        let known = new.agent.is_empty() || AGENTS.iter().any(|(_, a)| *a == new.agent);
        let mut own = ui.data(|d| d.get_temp(id)).unwrap_or(!known);
        if agents(ui, &mut new.agent, &mut own) {
            ui.data_mut(|d| d.insert_temp(id, own));
        }
    });
    divide(ui);
    let text =
        "Give parts of a torrent to others, for a day at most, before it goes to your remote.";
    setting(ui, "Share torrents", text, |ui| {
        const ALL: [Option<f32>; 3] = [None, Some(1.0), Some(2.0)];
        let on = ALL.iter().position(|r| *r == old.ratio);
        let texts = ["Off", "As much as I got", "Twice as much"];
        if let Some(i) = segments(ui, &texts, on.unwrap_or_default()) {
            new.ratio = ALL[i];
        }
    });
    if new != old
        && let Err(e) = core.set_settings(new)
    {
        s.complain(e.to_string());
    }
}

/// Asks for a program or a folder, and saves it in the settings for downloads.
fn pick(s: &mut State, title: &'static str, folder: bool, set: fn(&mut Settings, PathBuf)) {
    s.ask_path(title, folder, move |s, path| {
        let Some(core) = s.core().map(|c| c.downloads.clone()) else {
            return;
        };
        let mut new = core.settings();
        set(&mut new, path);
        if let Err(e) = core.set_settings(new) {
            s.complain(e.to_string());
        }
    });
}

fn data(ui: &mut Ui, s: &State) {
    let text = format!(
        "Remotarium keeps its tasks, history and settings in {}.",
        s.data.display()
    );
    setting(ui, "Folder", &text, |_| {});
    divide(ui);
    let text = "Your rclone settings are copied to the folder “backups” there before Remotarium \
                first changes them.";
    setting(ui, "Copies", text, |_| {});
}

fn hint(ui: &mut Ui, text: &str) {
    let muted = Tokens::of(ui).muted;
    ui.label(RichText::new(text).color(muted));
}

fn appearance(ui: &mut Ui, s: &mut State) {
    let now = ui.ctx().options(|o| o.theme_preference);
    let all = [
        (ThemePreference::System, "system"),
        (ThemePreference::Light, "light"),
        (ThemePreference::Dark, "dark"),
    ];
    let on = all.iter().position(|(choice, _)| *choice == now);
    let texts = [
        (icon::DESKTOP, "Same as system"),
        (icon::SUN, "Light"),
        (icon::MOON, "Dark"),
    ];
    if let Some(i) = picks(ui, &texts, on.unwrap_or_default()) {
        ui.ctx().set_theme(all[i].0);
        if let Err(e) = s.store.set_setting(THEME_KEY, Some(all[i].1)) {
            s.complain(e.to_string());
        }
    }
    divide(ui);
    let text = "Calm lets things fade in their place instead of moving.";
    setting(ui, "Movement", text, |ui| {
        const ALL: [Option<&str>; 3] = [None, Some("full"), Some("calm")];
        let now = s.store.setting(MOTION_KEY).ok().flatten();
        let on = ALL.iter().position(|a| *a == now.as_deref());
        if let Some(i) = segments(ui, &["Same as system", "Full", "Calm"], on.unwrap_or(0)) {
            motion::choose(ui.ctx(), ALL[i]);
            if let Err(e) = s.store.set_setting(MOTION_KEY, ALL[i]) {
                s.complain(e.to_string());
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
        let changed = switch(ui, &mut on, "Start when I sign in").changed();
        let result = if changed { login.set(on) } else { Ok(()) };
        ui.data_mut(|d| d.insert_temp(id, on));
        if let Err(e) = result {
            ui.data_mut(|d| d.remove::<bool>(id));
            s.complain(e);
        }
    }
    let mut on = s.flag(SYNC_KEY, true);
    if switch(ui, &mut on, "Tell me before a sync starts by itself").changed() {
        s.set_flag(SYNC_KEY, on);
    }
    let mut on = s.flag(NOTIFY_KEY, true);
    let text = "Tell me when transfers end while the window is not in front";
    if switch(ui, &mut on, text).changed() {
        s.set_flag(NOTIFY_KEY, on);
    }
    if !on {
        let mut on = s.flag(SCHEDULE_KEY, true);
        let text = "Still tell me when a scheduled task fails";
        if switch(ui, &mut on, text).changed() {
            s.set_flag(SCHEDULE_KEY, on);
        }
    }
}

const BUSY: &str =
    "To change this, wait for transfers and other changes to finish and unmount your drives.";

fn rclone(ui: &mut Ui, s: &mut State, busy: bool) {
    let Some(core) = s.core() else { return };
    let own = core.rclone.binary.starts_with(s.data.join("rclone"));
    let path = core.rclone.binary.display().to_string();
    let text = match path.as_str() {
        "rclone" => "Uses the copy found on your system PATH.".into(),
        _ => format!("Uses {path}"),
    };
    let custom = s.rclone_setting().is_some();
    setting(ui, "Program", &text, |ui| {
        ui.add_enabled_ui(!busy, |ui| {
            if ui.button("Choose another rclone…").clicked() {
                pick_rclone(s);
            }
            if custom && ui.button("Find rclone automatically").clicked() {
                s.use_rclone(None);
            }
        });
    });
    if let Some(new) = s.newer_rclone.clone() {
        divide(ui);
        let new = new.trim_start_matches('v');
        let text = format!("rclone {new} is available.");
        let button = match own {
            true => "Update",
            false => "Use a copy that Remotarium updates",
        };
        setting(ui, "Update", &text, |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if ui.button(button).clicked() {
                    s.newer_rclone = None;
                    s.install();
                }
            });
        });
    }
    divide(ui);
    let mut on = s.flag(UPDATES_KEY, true);
    let text = match s.releases {
        None => "Ask downloads.rclone.org once a day for a newer version",
        Some(_) => {
            "Ask downloads.rclone.org and Remotarium's download page once a day for newer versions"
        }
    };
    if switch(ui, &mut on, text).changed() {
        s.set_flag(UPDATES_KEY, on);
    }
    if busy {
        hint(ui, BUSY);
    }
}

/// The file with the remotes, and its password.
fn config(ui: &mut Ui, s: &mut State, busy: bool) {
    let Some(core) = s.core() else { return };
    let has_password = core.rclone.config_password.get().is_some();
    let text = match &core.rclone.config {
        Some(c) => format!("Remotes are saved in {}", c.display()),
        None => "Remotes are saved where rclone keeps them by default.".into(),
    };
    setting(ui, "File", &text, |ui| {
        ui.add_enabled_ui(!busy, |ui| {
            if ui.button("Choose another config file…").clicked() {
                pick_config(s);
            }
            if s.has_own_config() && ui.button("Use the default one").clicked() {
                s.use_config(None);
            }
        });
    });
    divide(ui);
    protection(ui, s, busy);
    if has_password && !s.portable {
        divide(ui);
        let mut on = s.remembers_password();
        let text = "Remember the password of my rclone settings on this computer";
        if switch(ui, &mut on, text).changed() {
            s.keep_password(on);
        }
    }
    if busy {
        hint(ui, BUSY);
    }
}

/// The password of the config file.
fn protection(ui: &mut Ui, s: &mut State, busy: bool) {
    let changes = s.encrypted;
    let backups = s.data.join("backups").display().to_string();
    let mut open = None;
    let text = match changes {
        true => "This file is protected with a password.",
        false => "This file has no password. Anyone who can read your files can use your remotes.",
    };
    // A remote that is being set up would be lost.
    let ready = !busy && s.editor.is_none();
    setting(ui, "Protection", text, |ui| {
        ui.add_enabled_ui(ready, |ui| {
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
    let edit = input(ui, &mut draft, "--tpslimit 10 --user-agent example", false);
    edit.widget_info(|| {
        let name = "Options for everything that rclone does";
        WidgetInfo::labeled(Role::TextInput, true, name)
    });
    if edit.changed() {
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
    hint(ui, "Without one, your system's own settings apply.");
    ui.add_space(6.0);
    let mut fields = [
        (
            "Address",
            &mut draft.address,
            "http://proxy.example:8080",
            false,
        ),
        (
            "Not for",
            &mut draft.except,
            "intranet.example, 10.0.0.0/8",
            false,
        ),
        ("User name", &mut draft.user, "", false),
        ("Password", &mut draft.password, "", true),
    ];
    grid(ui, fields.len(), 200.0, |ui, i| {
        let (label, value, example, secret) = &mut fields[i];
        labelled(ui, label, "", "", None, |ui| {
            ui.push_id(i, |ui| input(ui, value, example, *secret)).inner
        });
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
    if s.is_headless() {
        let text = "Films open on the computer you sit at, in the player that is chosen in its \
                    own Remotarium.";
        return setting(ui, "Player", text, |_| {});
    }
    // Looking for programs on every frame would be slow.
    let id = Id::unique("player");
    let known: Option<Option<String>> = ui.data(|d| d.get_temp(id));
    let now = known.unwrap_or_else(|| s.player().map(|p| p.display().to_string()));
    let text = match &now {
        Some(p) => format!("Uses {p}"),
        None => "No player was found. VLC from videolan.org plays almost everything.".into(),
    };
    ui.data_mut(|d| d.insert_temp(id, now));
    let mut choose = false;
    setting(ui, "Player", &text, |ui| {
        choose = ui.button("Choose another player…").clicked();
    });
    if choose {
        let ctx = ui.ctx().clone();
        s.ask_path("Choose a player", false, move |s, path| {
            s.use_player(&path);
            ctx.data_mut(|d| d.remove::<Option<String>>(id));
        });
    }
}

/// The mpv that films and new kinds of photos in the preview need.
fn preview(ui: &mut Ui, s: &mut State) {
    if matches!(s.mpv, Found::Unknown) {
        s.look_for_mpv();
    }
    let command = s.mpv_command();
    let text = match &s.mpv {
        _ if s.mpv_progress.is_some() => "Getting mpv…".into(),
        Found::Unknown | Found::Looking => "Looking for mpv…".into(),
        Found::Ready(m) => format!("Uses mpv {} for films, music and HEIC photos.", m.version()),
        Found::There { version, .. } => {
            format!("Uses mpv {version} of the computer you sit at.")
        }
        Found::Missing(Some(why)) => sentence(why),
        Found::Missing(None) => match &command {
            None => "Films, music and HEIC photos need mpv, which is not here yet.".into(),
            Some(c) => format!("Films, music and HEIC photos need mpv. Get it with: {c}"),
        },
    };
    let missing = matches!(s.mpv, Found::Missing(_)) && s.mpv_progress.is_none();
    setting(ui, "Preview with Space", &text, |ui| {
        if !missing {
            return;
        }
        if command.is_none() {
            if ui.button("Get mpv (56 MB)").clicked() {
                s.install_mpv();
            }
        } else if ui.button("Look again").clicked() {
            s.look_for_mpv();
        }
    });
}

pub fn pick_config(s: &mut State) {
    s.ask_path("Choose an rclone config file", false, |s, path| {
        s.use_config(Some(path));
    });
}
