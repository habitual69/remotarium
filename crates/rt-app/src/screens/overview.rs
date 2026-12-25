//! The column beside the panes: how fast transfers go and how much space is left.
use super::shell::{card, icon_text};
use crate::{
    format,
    pane::Side,
    screens::files::kind_name,
    state::{Screen, State},
    theme::{RADIUS, Tokens, regular, semibold},
    widgets::charts::{self, part, percent},
};
use eframe::egui::{
    Align, Button, Color32, Frame, Layout, Margin, RichText, ScrollArea, Sense, Ui, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::rc::types::About;

pub fn show(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    card(ui, t.line, |ui| {
        let inside = Frame::new().inner_margin(Margin::same(12));
        ScrollArea::vertical()
            .id_salt("overview")
            .auto_shrink([false, false])
            .show(ui, |ui| inside.show(ui, |ui| parts(ui, s)));
    });
}

fn parts(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    ui.label(RichText::new("SYNC & TRANSFER OVERVIEW").font(semibold(12.5)));
    ui.add_space(6.0);
    section(ui, "NETWORK TRAFFIC", |ui| {
        charts::traffic(ui, &s.traffic.samples, 112.0);
        ui.add_space(6.0);
        let [up, down] = s.speeds();
        speed(ui, icon::ARROW_UP, t.up, up, "upload");
        speed(ui, icon::ARROW_DOWN, t.down, down, "download");
        let jobs = format::count(s.active_jobs(), "active job");
        icon_text(ui, icon::CLOCK, t.muted, &jobs);
    });
    ui.add_space(8.0);
    storage(ui, s);
    ui.add_space(8.0);
    let text = format!("{}  Open transfer report", icon::LIST_MAGNIFYING_GLASS);
    let b = Button::new(RichText::new(text).size(13.0)).min_size(vec2(ui.available_width(), 32.0));
    if ui.add(b).clicked() {
        s.screen = Screen::Transfers;
    }
}

fn section(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let t = Tokens::of(ui);
    Frame::new()
        .fill(t.raised.gamma_multiply(0.45))
        .stroke((1.0, t.line))
        .corner_radius(RADIUS + 2)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 5.0;
            ui.spacing_mut().interact_size.y = 18.0;
            ui.label(RichText::new(title).font(semibold(12.0)).color(t.muted));
            ui.add_space(3.0);
            add(ui);
        });
}

fn speed(ui: &mut Ui, glyph: &str, tint: Color32, value: f64, what: &str) {
    let t = Tokens::of(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).size(14.0).color(tint));
        ui.label(RichText::new(format::speed(value)).size(13.0));
        ui.label(RichText::new(what).size(13.0).color(t.muted));
    });
}

fn storage(ui: &mut Ui, s: &State) {
    let t = Tokens::of(ui);
    let mut drives: Vec<(String, i64, i64, Color32)> = vec![];
    let mut seen: Vec<&rt_core::location::Location> = vec![];
    for (side, color) in [(Side::Left, t.up), (Side::Right, t.down)] {
        let tab = s.pane(side).tab();
        let Some(at) = &tab.at else { continue };
        let Some(About {
            free: Some(free),
            total: Some(total),
            ..
        }) = tab.about
        else {
            continue;
        };
        if seen.iter().any(|l| l.same_drive(at)) {
            continue;
        }
        seen.push(at);
        let (kind, name) = (kind_name(s, at), at.root_name());
        let name = match at.is_local() {
            true => format!("Local ({name})"),
            false if kind == name => kind,
            false => format!("{kind} ({name})"),
        };
        drives.push((name, free, total, color));
    }
    if drives.is_empty() {
        return;
    }
    section(ui, "FREE SPACE", |ui| {
        let total: i64 = drives.iter().map(|d| d.2).sum();
        let free: i64 = drives.iter().map(|d| d.1).sum();
        let parts: Vec<_> = drives.iter().map(|d| (part(d.1, total), d.3)).collect();
        ui.vertical_centered(|ui| {
            let text = percent(part(free, total));
            let r = charts::ring(ui, 104.0, 9.0, &parts, &format!("{text} free in all"));
            charts::in_ring(ui, r.rect, &text, "Free", 21.0);
        });
        ui.add_space(4.0);
        for (name, free, total, color) in &drives {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, *color);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format::size(*free)).font(regular(12.5)));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let name = RichText::new(name).font(regular(12.5)).color(t.muted);
                        let of = format!("{} in all", format::size(*total));
                        ui.add(eframe::egui::Label::new(name).truncate())
                            .on_hover_text(of);
                    });
                });
            });
        }
    });
}
