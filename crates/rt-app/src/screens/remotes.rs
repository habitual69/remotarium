//! Add a remote: pick a provider, fill in its form.
use super::shell::primary_button;
use crate::{
    mock::PROVIDERS,
    theme::{RADIUS, Tokens, regular, semibold},
};
use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, CornerRadius, Frame, Layout, Margin, Panel,
    RichText, ScrollArea, Sense, TextEdit, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;

pub struct State {
    search: String,
    name: String,
    client_id: String,
    client_secret: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            search: String::new(),
            name: "gdrive-work".into(),
            client_id: String::new(),
            client_secret: String::new(),
        }
    }
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let t = Tokens::of(ui);
    Panel::left("providers")
        .exact_size(300.0)
        .resizable(false)
        .frame(Frame::new().inner_margin(Margin::symmetric(14, 18)))
        .show(ui, |ui| {
            ui.heading("Add a remote");
            ui.add_space(6.0);
            ui.add(
                TextEdit::singleline(&mut s.search)
                    .hint_text("Search 69 storage types")
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(10, 7)),
            );
            ui.add_space(8.0);
            ScrollArea::vertical().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, (name, kind)) in PROVIDERS.iter().enumerate() {
                    provider(ui, name, kind, i == 0);
                }
            });
        });
    CentralPanel::no_frame().show(ui, |ui| {
        Panel::bottom("wizard_actions")
            .exact_size(60.0)
            .resizable(false)
            .frame(Frame::new().inner_margin(Margin::symmetric(28, 0)))
            .show(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    primary_button(
                        ui,
                        &format!("Sign in with Google  {}", icon::ARROW_SQUARE_OUT),
                    );
                    let _ = ui.button("Cancel");
                });
            });
        Frame::new()
            .inner_margin(Margin::symmetric(28, 18))
            .show(ui, |ui| form(ui, s, t));
    });
}

fn provider(ui: &mut Ui, name: &str, kind: &str, selected: bool) {
    let t = Tokens::of(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected, name)
    });
    let fill = if selected {
        t.selection
    } else if resp.hovered() {
        t.panel
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(RADIUS), fill);
    let y = rect.center().y;
    let font = if selected {
        semibold(14.0)
    } else {
        regular(14.0)
    };
    p.text(
        pos2(rect.left() + 10.0, y),
        Align2::LEFT_CENTER,
        name,
        font,
        t.text,
    );
    p.text(
        pos2(rect.right() - 10.0, y),
        Align2::RIGHT_CENTER,
        kind,
        regular(12.0),
        t.muted,
    );
}

fn form(ui: &mut Ui, s: &mut State, t: Tokens) {
    ui.set_max_width(520.0);
    ui.heading("Google Drive");
    ui.label(
        RichText::new(
            "Your browser will open so you can sign in. Remotarium never sees your password.",
        )
        .color(t.muted),
    );
    ui.add_space(12.0);
    field(
        ui,
        "Name",
        "Shown in Remotarium and used by rclone.",
        |ui| input(ui, &mut s.name, "", false),
    );
    field(ui, "Access", "What this remote is allowed to do.", |ui| {
        egui::ComboBox::from_id_salt("scope")
            .selected_text("Full access to all files")
            .width(ui.available_width())
            .show_ui(ui, |_| {})
            .response
    });
    field(
        ui,
        "Client ID (optional)",
        "Your own Google client ID avoids sharing rclone's rate limit.",
        |ui| input(ui, &mut s.client_id, "Leave blank to use rclone's", false),
    );
    field(ui, "Client secret (optional)", "", |ui| {
        input(ui, &mut s.client_secret, "", true)
    });
    ui.add_space(4.0);
    let _ = ui.button(format!("{}  Show advanced options", icon::CARET_RIGHT));
}

fn field(ui: &mut Ui, label: &str, help: &str, add: impl FnOnce(&mut Ui) -> egui::Response) {
    let t = Tokens::of(ui);
    let label = ui.label(RichText::new(label).font(semibold(14.0)));
    add(ui).labelled_by(label.id);
    if !help.is_empty() {
        ui.label(RichText::new(help).font(regular(12.5)).color(t.muted));
    }
    ui.add_space(12.0);
}

fn input(ui: &mut Ui, value: &mut String, hint: &str, password: bool) -> egui::Response {
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .password(password)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(10, 7)),
    )
}
