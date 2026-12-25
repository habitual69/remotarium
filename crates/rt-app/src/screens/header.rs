//! The band above every screen: which settings are in use, numbers, search and messages.
use super::{frame::logo, settings::pick_config, shell::icon_button};
use crate::{
    dialogs::{Dialog, transfer::Edit},
    format,
    screens::files,
    state::{Screen, State},
    theme::{RADIUS, Tokens, regular, semibold},
};
use eframe::egui::{
    self, Align, Align2, Button, CornerRadius, Frame, Id, Layout, Margin, Panel, Popup, Rect,
    RichText, ScrollArea, Sense, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{daemon::DaemonState, jobs::JobKind};

pub fn show(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let window = ui.ctx().content_rect().width();
    Panel::top("header")
        .exact_size(56.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(t.panel)
                .inner_margin(Margin::symmetric(16, 0)),
        )
        .show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                bell(ui, s);
                search(ui, s, window);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                    logo(ui, rect);
                    ui.label(RichText::new("Remotarium").font(semibold(18.0)));
                    ui.add_space(6.0);
                    if window >= 1000.0 {
                        workspace(ui, s);
                        ui.add_space(6.0);
                    }
                    numbers(ui, s, window);
                    ui.add_space(4.0);
                    new_menu(ui, s);
                });
            });
        });
}

/// Which rclone settings, and so which remotes, are in use.
fn workspace(ui: &mut Ui, s: &mut State) {
    let own = s.has_own_config();
    let config = s.core().and_then(|c| c.rclone.config.clone());
    let name = config.as_deref().and_then(|c| c.file_stem());
    let mut name = match name {
        Some(n) if own => n.to_string_lossy().into_owned(),
        _ => "My remotes".into(),
    };
    if name.chars().count() > 18 {
        name = name.chars().take(17).chain(['…']).collect();
    }
    let text = format!("{name}  {}", icon::CARET_DOWN);
    let r = ui.menu_button(text, |ui| {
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
    });
    r.response
        .on_hover_text("The rclone config file that holds your remotes");
}

fn numbers(ui: &mut Ui, s: &State, window: f32) {
    let t = Tokens::of(ui);
    let mut all = vec![];
    if window >= 1100.0
        && let Some(about) = s.pane(s.active).tab().about
        && let (Some(free), Some(total)) = (about.free, about.total)
    {
        let text = format!("{} / {}", format::size(free), format::size(total));
        all.push((text, "Storage free", 0.0));
    }
    if window >= 1200.0 {
        let [up, down] = s.speeds();
        // Wide enough for any speed, so that nothing moves while it changes.
        all.push((format::speed(up), "Upload", 62.0));
        all.push((format::speed(down), "Download", 62.0));
    }
    if window >= 1240.0
        && let Some(DaemonState::Ready { version }) = s.daemon_state()
    {
        all.push((version, "rclone", 0.0));
    }
    for (value, name, least) in all {
        let value = ui.painter().layout_no_wrap(value, semibold(13.5), t.text);
        let name = ui
            .painter()
            .layout_no_wrap(name.into(), regular(11.5), t.muted);
        let width = value.size().x.max(name.size().x).max(least);
        let label = format!("{}: {}", name.text(), value.text());
        let (rect, r) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
        ui.painter().galley(rect.min, value, t.text);
        let at = rect.left_bottom() - vec2(0.0, name.size().y);
        ui.painter().galley(at, name, t.muted);
        ui.add_space(4.0);
    }
}

fn new_menu(ui: &mut Ui, s: &mut State) {
    let text = format!("{}  New remote / transfer", icon::PLUS);
    ui.menu_button(RichText::new(text).font(semibold(13.0)), |ui| {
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
        if ui.button("Create a task…").clicked() {
            s.screen = Screen::Tasks;
            s.show(Dialog::Task(Box::new(Edit::blank())));
        }
    });
}

/// Looks like a text field, but opens the search over everything.
fn search(ui: &mut Ui, s: &mut State, window: f32) {
    let t = Tokens::of(ui);
    let tip = "Search everything (Ctrl+K)";
    if window < 1100.0 {
        if icon_button(ui, icon::MAGNIFYING_GLASS, tip).clicked() {
            s.toggle_palette();
        }
        return;
    }
    let width = if window < 1400.0 { 150.0 } else { 220.0 };
    let (rect, r) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let line = if r.hovered() || r.has_focus() {
        t.muted
    } else {
        t.line
    };
    let p = ui.painter();
    let round = CornerRadius::same(RADIUS);
    p.rect(rect, round, t.bg, (1.0, line), egui::StrokeKind::Inside);
    let y = rect.center().y;
    for (x, align, text, size) in [
        (
            rect.left() + 10.0,
            Align2::LEFT_CENTER,
            icon::MAGNIFYING_GLASS,
            15.0,
        ),
        (rect.left() + 32.0, Align2::LEFT_CENTER, "Search", 13.0),
        (rect.right() - 10.0, Align2::RIGHT_CENTER, "Ctrl+K", 11.0),
    ] {
        p.text(pos2(x, y), align, text, regular(size), t.muted);
    }
    if r.clicked() {
        s.toggle_palette();
    }
}

/// The messages of this session.
fn bell(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    let r = icon_button(ui, icon::BELL, "Messages");
    if s.unread {
        let at = r.rect.center() + vec2(6.0, -7.0);
        ui.painter().circle(at, 4.0, t.accent, (1.5, t.panel));
    }
    if Popup::menu(&r).is_open() {
        s.unread = false;
    }
    if r.clicked() {
        s.unread = false;
    }
    Popup::menu(&r).id(Id::unique("messages")).show(|ui| {
        ui.set_width(300.0);
        if s.recent.is_empty() {
            ui.label(RichText::new("No messages yet").color(t.muted));
            return;
        }
        ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for (text, at) in &s.recent {
                ui.label(text);
                let when = format::date_time(*at);
                ui.label(RichText::new(when).font(regular(11.5)).color(t.muted));
                ui.add_space(4.0);
            }
        });
    });
    // Keeps the line under the band in one place, whatever is in it.
    let band = ui.max_rect().expand2(vec2(16.0, 0.0));
    let line = Rect::from_x_y_ranges(band.x_range(), band.y_range());
    super::shell::hline(ui, line, line.bottom() - 0.5);
}
