//! The form for a share.
use super::{Done, buttons, choose, title};
use crate::widgets::glass::{check, radio};
use crate::widgets::loader;
use crate::{
    folders::Folders,
    screens::shell::primary_button,
    theme::{Tokens, semibold},
    widgets::{
        option_form::{dropdown, error_text, input},
        place_field::{Want, place},
    },
};
use eframe::egui::{RichText, Ui};
use rt_core::{
    location::Location,
    shares::{Kind, Reach, ShareSpec},
};

pub struct Form {
    spec: ShareSpec,
    from: String,
    password: String,
    /// It has a password already, which is never shown.
    had_password: bool,
    /// Empty for any free one.
    port: String,
    /// The person knows that everyone can use it.
    open: bool,
    /// It is shared right now.
    on: bool,
    pub error: Option<String>,
    pub busy: bool,
}

impl Form {
    pub fn new(spec: ShareSpec, on: bool) -> Self {
        Self {
            from: spec.from.display(),
            password: String::new(),
            had_password: !spec.user.is_empty(),
            port: spec.port.map_or(String::new(), |p| p.to_string()),
            open: false,
            spec,
            on,
            error: None,
            busy: false,
        }
    }

    /// The share, its password if it changes, and whether it may be open to everyone.
    pub fn finish(&self) -> Result<(ShareSpec, Option<String>, bool), String> {
        let mut spec = self.spec.clone();
        spec.from = Location::parse(&self.from).ok_or(
            "Folder must be a remote with a folder, such as gdrive:Photos, or a full path on this computer.",
        )?;
        spec.user = spec.user.trim().to_owned();
        spec.port = match self.port.trim() {
            "" => None,
            p => {
                let port = p.parse().ok().filter(|p| *p > 0);
                Some(port.ok_or("A port is a number from 1 to 65535, or empty for any.")?)
            }
        };
        let keep = self.password.is_empty() && self.had_password && !spec.user.is_empty();
        let password = (!keep).then(|| self.password.clone());
        if self.is_open() && !self.open {
            return Err("Enter a name and a password, or tick that everyone may use it.".into());
        }
        Ok((spec, password, self.open))
    }

    /// Everyone in the network could use it as it is filled in now.
    fn is_open(&self) -> bool {
        let network = self.spec.reach == Reach::Network || !self.spec.kind.has_login();
        network && (self.spec.user.trim().is_empty() || !self.spec.kind.has_login())
    }
}

pub(super) fn form(ui: &mut Ui, d: &mut Form, from: &Folders, first: bool) -> Done {
    let new = d.spec.id == 0;
    title(ui, if new { "Share a folder" } else { "Edit share" });
    super::transfer::scrolled(ui, 30.0, |ui| fields(ui, d, from, first));
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let verb = if new { "Share" } else { "Save" };
    let done = buttons(ui, |ui| {
        if d.busy {
            loader::small(ui, loader::Kind::Ring);
        }
        ui.add_enabled_ui(!d.busy, |ui| primary_button(ui, verb))
            .inner
            .clicked()
    });
    choose(done, Done::SaveShare)
}

fn fields(ui: &mut Ui, d: &mut Form, folders: &Folders, first: bool) {
    let t = Tokens::of(ui);
    let head = |ui: &mut Ui, text: &str| ui.label(RichText::new(text).font(semibold(14.0)));
    let field = |ui: &mut Ui, name: &str, value: &mut String, example: &str, secret: bool| {
        let label = head(ui, name);
        let r = input(ui, value, example, secret).labelled_by(label.id);
        ui.add_space(4.0);
        r
    };
    let label = head(ui, "Folder");
    let from = place(ui, "from", &mut d.from, Want::Folder, folders).labelled_by(label.id);
    ui.add_space(4.0);
    if first && d.from.is_empty() {
        from.request_focus();
    }
    let label = head(ui, "How others reach it");
    let text = |k: Kind| match k {
        Kind::Web => "Web page, to look and download in a browser",
        Kind::WebDav => "WebDAV, for file managers and many apps",
        Kind::Sftp => "SFTP, encrypted, for file transfer programs",
        Kind::Ftp => "FTP, for older devices and scanners",
        Kind::Dlna => "DLNA, for TVs and media players",
        Kind::S3 => "S3, for programs that use Amazon's storage",
        Kind::Restic => "restic, for its backups",
    };
    dropdown("kind", text(d.spec.kind))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for kind in Kind::ALL {
                ui.selectable_value(&mut d.spec.kind, kind, text(kind));
            }
        })
        .response
        .labelled_by(label.id);
    ui.add_space(4.0);
    let kind = d.spec.kind;
    if kind.has_login() {
        head(ui, "Who can reach it");
        for (reach, text) in [
            (Reach::ThisComputer, "Programs on this computer"),
            (Reach::Network, "Every device in my network"),
        ] {
            radio(ui, &mut d.spec.reach, reach, text);
        }
        ui.add_space(4.0);
        let (name, secret) = match kind {
            Kind::S3 => ("Access key", "Secret key"),
            _ => ("Name", "Password"),
        };
        field(ui, name, &mut d.spec.user, "Empty for no login", false);
        let hint = match d.had_password {
            true => "Saved. Leave blank to keep it.",
            false => "",
        };
        field(ui, secret, &mut d.password, hint, true);
        if d.spec.reach == Reach::Network && !kind.is_encrypted() {
            let text =
                "Files and passwords cross your network unencrypted. Only SFTP encrypts them.";
            ui.label(RichText::new(text).color(t.muted));
        }
    }
    if d.is_open() {
        let text = "Everyone in my network may use it without a password";
        check(ui, &mut d.open, RichText::new(text).color(t.warn));
    }
    if kind != Kind::Dlna {
        field(ui, "Port", &mut d.port, "Any that is free", false);
    }
    if !kind.only_reads() && !kind.always_writes() {
        check(ui, &mut d.spec.read_only, "Read only");
    } else {
        // Otherwise a choice that is no longer shown would refuse to work.
        d.spec.read_only = kind.only_reads();
    }
    check(ui, &mut d.spec.at_start, "Share when Remotarium starts");
    if d.on {
        let text = "It is shared now. Saving changes ends it for a moment, and whoever uses it is cut off.";
        ui.label(RichText::new(text).color(t.muted));
    }
}
