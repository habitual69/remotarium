//! The band above every screen: its name, search, which settings are in use, and messages.
use super::{settings::pick_config, shell::engine};
use crate::{
    dialogs::{Dialog, transfer::Edit},
    motion::fade,
    screens::files,
    screens::messages,
    state::{Screen, State},
    theme::{Tokens, display, regular, semibold},
    widgets::glass::{glass, round_button},
};
use eframe::egui::{
    self, Align, Align2, Button, Color32, Id, Layout, Popup, PopupCloseBehavior, RichText, Sense,
    Stroke, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{daemon::DaemonState, jobs::JobKind};

/// Of everything in this band.
const TALL: f32 = 38.0;

pub fn show(ui: &mut Ui, s: &mut State) {
    let width = ui.max_rect().width();
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_space(4.0);
        bell(ui, s);
        workspace(ui, s);
        new_menu(ui, s);
        search(ui, s, width);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(14.0);
            ui.label(RichText::new(title(s.screen)).font(display(24.0)));
            computer(ui, s);
        });
    });
}

fn title(screen: Screen) -> &'static str {
    match screen {
        Screen::Dashboard => "Dashboard",
        Screen::Files => "Files",
        Screen::Remotes => "Remotes",
        Screen::Transfers => "Transfers",
        Screen::Downloads => "Downloads",
        Screen::Mounts => "Mounts",
        Screen::Shares => "Shares",
        Screen::Tasks => "Tasks",
        Screen::Tools => "Tools",
        Screen::Settings => "Settings",
    }
}

/// Which computer this is, if it is shown on another one, and the way back from it.
pub fn computer(ui: &mut Ui, s: &mut State) {
    let Some(on) = s.computer() else { return };
    let color = Tokens::of(ui).muted;
    let text = RichText::new(format!("on {on}  {}", icon::CARET_DOWN)).color(color);
    let button = Button::new(text)
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .truncate();
    let r = ui.add(button);
    Popup::menu(&r).show(|ui| {
        let you = s.visitor().map(|v| v.link.peer.name.clone());
        let you = you.unwrap_or_else(|| "your computer".into());
        if ui.button(format!("Back to {you}")).clicked() {
            s.ask_quit();
            ui.close();
        }
        if s.core().is_some()
            && s.places.loaded
            && s.drives_to_ask_for().is_some()
            && ui
                .button(format!("Use the drives of {you} here…"))
                .clicked()
        {
            s.ask_for_drives(s.active);
            ui.close();
        }
    });
}

/// Which rclone settings, and so which remotes, are in use, and how rclone is.
fn workspace(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let own = s.has_own_config();
    let config = s.core().and_then(|c| c.rclone.config.clone());
    let name = config.as_deref().and_then(|c| c.file_stem());
    let mut name = match name {
        Some(n) if own => n.to_string_lossy().into_owned(),
        _ => "My remotes".into(),
    };
    if name.chars().count() > 14 {
        name = name.chars().take(13).chain(['…']).collect();
    }
    let color = match s.daemon_state() {
        Some(DaemonState::Ready { .. }) => t.good,
        Some(DaemonState::Failed(_)) => t.danger,
        _ => t.warn,
    };
    let state = engine(s);
    let (rect, r) = ui.allocate_exact_size(vec2(176.0, TALL), Sense::click());
    let label = format!("{name}, {state}");
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    let over = fade(ui.ctx(), r.id.with("over"), r.hovered() || r.has_focus());
    let fill = t.panel.lerp_to_gamma(t.raised, over);
    glass(ui.painter(), t, rect, TALL / 2.0, fill);
    let p = ui.painter();
    let y = rect.center().y;
    let round = pos2(rect.left() + 20.0, y);
    p.circle_filled(round, 14.0, t.raised);
    let middle = Align2::CENTER_CENTER;
    p.text(round, middle, icon::CLOUD, regular(16.0), t.text);
    // How rclone is, as a dot at the edge of the picture.
    p.circle(round + vec2(10.0, 10.0), 4.5, color, (2.0, fill));
    let x = rect.left() + 42.0;
    let left = Align2::LEFT_CENTER;
    p.text(pos2(x, y - 7.5), left, &name, semibold(12.5), t.text);
    p.text(pos2(x, y + 8.0), left, &state, regular(11.0), t.muted);
    let end = pos2(rect.right() - 18.0, y);
    p.text(end, middle, icon::CARET_DOWN, regular(12.0), t.muted);
    let r = r.on_hover_text("The rclone config file that holds your remotes");
    Popup::menu(&r).show(|ui| {
        let busy = s.engine_in_use();
        ui.add_enabled_ui(!busy, |ui| {
            if ui.selectable_label(!own, "My remotes").clicked() && own {
                s.use_config(None);
                ui.close();
            }
            if own {
                let _ = ui.selectable_label(true, &name);
            }
            ui.separator();
            if ui.button("Open another rclone config file…").clicked() {
                pick_config(s);
                ui.close();
            }
        });
        if busy {
            ui.label("Not while something runs or is mounted.");
        }
        // One without a window leads nowhere else.
        if !s.is_headless() {
            ui.separator();
            for (p, _) in s.recent_servers() {
                if ui
                    .button(format!("{}  {}", icon::DESKTOP, p.name))
                    .clicked()
                {
                    s.connect_to(&p.key);
                    ui.close();
                }
            }
            if ui.button("Connect to another Remotarium…").clicked() {
                s.ask_connect();
                ui.close();
            }
        }
    });
}

fn new_menu(ui: &mut Ui, s: &mut State) {
    let r = round_button(ui, icon::PLUS, TALL, "New remote or transfer");
    Popup::menu(&r).show(|ui| {
        if ui.button("Add a remote…").clicked() {
            files::add_remote(s);
        }
        ui.separator();
        let chosen = s.selected(s.active).is_some();
        let copy = Button::new("Copy the selected files…");
        let hint = "Select files in one pane first. They go to the other one.";
        if ui
            .add_enabled(chosen, copy)
            .on_disabled_hover_text(hint)
            .clicked()
        {
            s.screen = Screen::Files;
            s.transfer(s.active, JobKind::Copy, true);
        }
        if ui.button("Download from a link…").clicked() {
            s.ask_download(None);
        }
        if ui.button("Create a task…").clicked() {
            s.screen = Screen::Tasks;
            s.show(Dialog::Task(Box::new(Edit::blank(&s.now()))));
        }
    });
}

/// Looks like a text field, but opens the search over everything.
fn search(ui: &mut Ui, s: &mut State, band: f32) {
    let tip = "Search everything (Ctrl+K)";
    let r = if band < 816.0 {
        round_button(ui, icon::MAGNIFYING_GLASS, TALL, tip)
    } else {
        let width = if band < 1216.0 { 210.0 } else { 260.0 };
        search_box(ui, width, "Search", tip)
    };
    if r.clicked() {
        s.toggle_palette();
    }
}

pub fn search_box(ui: &mut Ui, width: f32, text: &str, tip: &str) -> egui::Response {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(width, TALL), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let over = fade(ui.ctx(), r.id.with("over"), r.hovered() || r.has_focus());
    let fill = t.panel.lerp_to_gamma(t.raised, over);
    glass(ui.painter(), t, rect, TALL / 2.0, fill);
    let y = rect.center().y;
    let (left, right) = (Align2::LEFT_CENTER, Align2::RIGHT_CENTER);
    for (x, align, text, size) in [
        (rect.left() + 14.0, left, icon::MAGNIFYING_GLASS, 15.0),
        (rect.left() + 37.0, left, text, 13.0),
        (rect.right() - 14.0, right, "Ctrl+K", 11.0),
    ] {
        ui.painter()
            .text(pos2(x, y), align, text, regular(size), t.muted);
    }
    r
}

/// The messages of this session.
fn bell(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let r = round_button(ui, icon::BELL, TALL, "Notifications");
    if s.unread {
        let at = r.rect.center() + vec2(5.0, -6.0);
        ui.painter().circle(at, 4.0, t.parts[1], (1.5, t.panel));
    }
    if Popup::menu(&r).is_open() {
        s.unread = false;
    }
    if r.clicked() {
        s.unread = false;
    }
    Popup::menu(&r)
        .id(Id::unique("messages"))
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| messages::list(ui, s));
}
