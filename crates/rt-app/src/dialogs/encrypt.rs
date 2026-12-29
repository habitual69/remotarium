//! Protecting the rclone settings with a password.
use super::{Done, buttons, choose, title};
use crate::widgets::loader;
use crate::{
    screens::shell::{danger_button, primary_button},
    widgets::option_form::{error_text, input},
};
use eframe::egui::Ui;

#[derive(Default)]
pub struct Encrypt {
    /// Whether there is a password now.
    pub changes: bool,
    /// Take the protection away.
    pub remove: bool,
    pub new: String,
    pub again: String,
    /// Where the copy goes that is made first.
    pub backups: String,
    pub busy: bool,
    pub error: Option<String>,
}

pub(super) fn show(ui: &mut Ui, d: &mut Encrypt, first: bool) -> Done {
    let (heading, button) = match (d.remove, d.changes) {
        (true, _) => ("Remove the password?", "Remove"),
        (_, true) => ("Change the password", "Change"),
        (_, false) => ("Protect your rclone settings", "Protect"),
    };
    title(ui, heading);
    if d.remove {
        ui.label(
            "Anyone who can read your files can then use your remotes and their saved sign-ins.",
        );
    } else {
        ui.label(
            "rclone asks for this password whenever it starts, also outside Remotarium. \
             Nobody can recover it if you forget it.",
        );
        ui.add_space(6.0);
        for (text, value, focus) in [
            ("New password", &mut d.new, first),
            ("The same again", &mut d.again, false),
        ] {
            let label = ui.label(text);
            let edit = input(ui, value, "", true).labelled_by(label.id);
            if focus {
                edit.request_focus();
            }
        }
        ui.add_space(6.0);
        let old = if d.changes {
            "still has the old password"
        } else {
            "has no password"
        };
        ui.label(format!(
            "A copy of the settings is saved in {} first. It {old}, so delete it once you know \
             that the new password works.",
            d.backups
        ));
    }
    let same = d.new == d.again;
    if !same && !d.again.is_empty() {
        error_text(ui, "The two passwords are different.");
    }
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let ready = !d.busy && (d.remove || (same && !d.new.is_empty()));
    let done = buttons(ui, |ui| {
        if d.busy {
            loader::small(ui, loader::Kind::Ring);
        }
        let main = |ui: &mut Ui| match d.remove {
            true => danger_button(ui, button),
            false => primary_button(ui, button),
        };
        ui.add_enabled_ui(ready, main).inner.clicked()
    });
    choose(done, Done::Encrypt)
}
