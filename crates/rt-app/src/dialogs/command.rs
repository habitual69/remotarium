//! The question before a command that changes things.
use super::{Done, buttons, choose, list, title};
use crate::{
    screens::shell::danger_button,
    theme::{Tokens, semibold},
    widgets::option_form::input,
};
use eframe::egui::{Label, RichText, Ui};
use rt_core::commands::Call;

pub struct Question {
    pub call: Call,
    /// rclone can show what it would do.
    pub can_try: bool,
    pub typed: String,
}

impl Question {
    pub fn new(call: Call, can_try: bool) -> Self {
        Self {
            call,
            can_try,
            typed: String::new(),
        }
    }
}

pub(super) fn show(ui: &mut Ui, q: &mut Question, first: bool) -> Done {
    let t = Tokens::of(ui);
    title(ui, &format!("Run rclone {}?", q.call.path));
    let places: Vec<_> = q.call.places().collect();
    if !places.is_empty() {
        list(ui, "places", places.len(), |i| places[i].to_owned());
    }
    ui.label(match q.call.path.as_str() {
        "delete" => "Every file there that fits the options is deleted. This can't be undone on most storage.",
        "cleanup" => "The trash and old versions are deleted for good.",
        "dedupe" => "Of files with the same name or contents, all but one are deleted or renamed, as chosen.",
        _ => "This command can change or delete things.",
    });
    ui.add_space(6.0);
    let text = RichText::new(q.call.text()).monospace().size(12.5);
    ui.add(Label::new(text.color(t.muted)).wrap());
    let mut ready = true;
    if let Some(name) = q.call.name_to_type() {
        ui.add_space(6.0);
        let label = RichText::new(format!("Type {name} to continue")).font(semibold(14.0));
        let label = ui.label(label);
        let edit = input(ui, &mut q.typed, "", false);
        if first {
            edit.request_focus();
        }
        edit.labelled_by(label.id);
        ready = q.typed == name;
    }
    let mut dry = false;
    let done = buttons(ui, |ui| {
        let run = ui.add_enabled_ui(ready, |ui| danger_button(ui, "Run"));
        dry = q.can_try && ui.button("Try without changes").clicked();
        run.inner.clicked()
    });
    if dry {
        return Done::Run { dry };
    }
    choose(done, Done::Run { dry })
}
