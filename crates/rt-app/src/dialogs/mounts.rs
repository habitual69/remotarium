//! The form for a drive.
use super::{Done, buttons, choose, title};
use crate::widgets::glass::{check, radio};
use crate::{
    screens::shell::primary_button,
    theme::{Tokens, semibold},
    widgets::option_form::{error_text, input},
};
use eframe::egui::{RichText, Ui};
use rt_core::{
    location::Location,
    mounts::{MountSpec, Preset, Target},
};

pub struct Form {
    spec: MountSpec,
    from: String,
    /// Empty to choose automatically.
    at: String,
    /// It is mounted right now.
    on: bool,
    pub error: Option<String>,
}

impl Form {
    pub fn new(spec: MountSpec, on: bool) -> Self {
        Self {
            from: spec.from.display(),
            at: match &spec.target {
                Target::Auto => String::new(),
                Target::Path(p) => p.clone(),
            },
            spec,
            on,
            error: None,
        }
    }

    pub fn finish(&self) -> Result<MountSpec, String> {
        let mut spec = self.spec.clone();
        spec.from = Location::parse(&self.from)
            .ok_or("From must be a remote with a folder, such as gdrive:Photos.")?;
        let at = self.at.trim();
        let letter = at.trim_end_matches(['\\', '/']).trim_end_matches(':');
        spec.target = match at {
            "" => Target::Auto,
            _ if cfg!(windows) && letter.len() == 1 => {
                if !letter.starts_with(|c: char| c.is_ascii_alphabetic()) {
                    return Err("A drive has a letter from A to Z.".into());
                }
                Target::Path(format!("{}:", letter.to_uppercase()))
            }
            _ if std::path::Path::new(at).is_absolute() => Target::Path(at.into()),
            _ => return Err("Enter a full path, or leave it empty.".into()),
        };
        Ok(spec)
    }
}

pub(super) fn form(ui: &mut Ui, d: &mut Form, first: bool) -> Done {
    let t = Tokens::of(ui);
    let new = d.spec.id == 0;
    title(ui, if new { "Mount a folder" } else { "Edit mount" });
    ui.label("Its files appear on this computer, for use in every program.");
    ui.add_space(6.0);
    let field = |ui: &mut Ui, name: &str, value: &mut String, example: &str| {
        let label = ui.label(RichText::new(name).font(semibold(14.0)));
        let r = input(ui, value, example, false).labelled_by(label.id);
        ui.add_space(4.0);
        r
    };
    let from = field(ui, "From", &mut d.from, "gdrive:Photos");
    if first && d.from.is_empty() {
        from.request_focus();
    }
    let (name, example) = match cfg!(windows) {
        true => ("Drive", "Any free letter, or X:"),
        false => ("Folder", "Chosen automatically, or /home/me/Cloud"),
    };
    field(ui, name, &mut d.at, example);
    ui.label(RichText::new("What for").font(semibold(14.0)));
    for (preset, text) in [
        (Preset::Browse, "Look at files and copy them"),
        (Preset::Stream, "Play videos and music"),
        (Preset::Edit, "Work on files in other programs"),
    ] {
        radio(ui, &mut d.spec.preset, preset, text);
    }
    ui.add_space(4.0);
    check(ui, &mut d.spec.read_only, "Read only");
    check(ui, &mut d.spec.at_start, "Mount when Remotarium starts");
    if d.on {
        let text = "It is mounted now. Changes apply the next time you mount it.";
        ui.label(RichText::new(text).color(t.muted));
    }
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let verb = if new { "Mount" } else { "Save" };
    let done = buttons(ui, |ui| primary_button(ui, verb).clicked());
    choose(done, Done::SaveMount)
}
