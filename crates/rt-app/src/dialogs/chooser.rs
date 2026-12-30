//! Chooses a file or a folder on a computer without a window, where the system has no dialog
//! for that.
use super::{RADIUS, Tokens, buttons, title};
use crate::{
    desktop::pick::Then,
    screens::shell::primary_button,
    state::State,
    widgets::option_form::{error_text, input},
};
use eframe::egui::{
    Context, Frame, Id, Key, Label, Margin, Modal, RichText, ScrollArea, Sense, Ui,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};

pub struct Chooser {
    title: String,
    folder: bool,
    /// The folder that is shown.
    at: PathBuf,
    /// As it is typed. It may lead anywhere.
    typed: String,
    items: Vec<(String, bool)>,
    error: Option<String>,
    then: Then,
}

/// Folders first, then files, by name.
fn list(at: &Path, folders_only: bool) -> std::io::Result<Vec<(String, bool)>> {
    let mut all = vec![];
    for e in std::fs::read_dir(at)? {
        let e = e?;
        let is_dir = e.path().is_dir();
        if is_dir || !folders_only {
            all.push((e.file_name().to_string_lossy().into_owned(), is_dir));
        }
    }
    all.sort_by_key(|(name, is_dir)| (!is_dir, name.to_lowercase()));
    Ok(all)
}

impl Chooser {
    fn go(&mut self, to: PathBuf) {
        match list(&to, self.folder) {
            Ok(items) => {
                (self.items, self.error) = (items, None);
                self.typed = to.display().to_string();
                self.at = to;
            }
            Err(e) => self.error = Some(format!("{} can't be opened: {e}", to.display())),
        }
    }
}

impl State {
    pub(crate) fn open_chooser(&mut self, title: &str, folder: bool, then: Then) {
        let mut new = Chooser {
            title: title.into(),
            folder,
            at: PathBuf::new(),
            typed: String::new(),
            items: vec![],
            error: None,
            then,
        };
        let start = if cfg!(windows) { "C:\\" } else { "/" };
        new.go(start.into());
        self.chooser = Some(new);
    }
}

pub fn show(ctx: &Context, s: &mut State) {
    let Some(mut c) = s.chooser.take() else {
        return;
    };
    let modal = Modal::new(Id::unique("chooser")).frame(super::sheet(ctx));
    let shown = modal.show(ctx, |ui| {
        ui.set_width(540.0);
        body(ui, &mut c)
    });
    let closes = ctx.input(|i| i.key_pressed(Key::Escape));
    match shown.inner {
        End::Chose(path) => (c.then)(s, path),
        End::Open if !closes => s.chooser = Some(c),
        _ => {}
    }
}

enum End {
    Open,
    Closed,
    Chose(PathBuf),
}

fn body(ui: &mut Ui, c: &mut Chooser) -> End {
    let t = Tokens::of(ui);
    title(ui, &c.title.clone());
    ui.label(RichText::new("On the computer that Remotarium runs on.").color(t.muted));
    ui.add_space(6.0);
    let edit = input(ui, &mut c.typed, "", false);
    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let mut chose = None;
    if enter {
        let to = PathBuf::from(c.typed.trim());
        match to.is_file() && !c.folder {
            true => chose = Some(to),
            false => c.go(to),
        }
    }
    let mut to = None;
    let list = Frame::new()
        .fill(t.bg)
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(12, 8));
    list.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let row = |ui: &mut Ui, glyph: &str, name: &str| {
                let text = Label::new(format!("{glyph}  {name}"));
                ui.add(text.sense(Sense::click()).truncate()).clicked()
            };
            if let Some(up) = c.at.parent()
                && row(ui, icon::ARROW_UP, "Up")
            {
                to = Some(up.to_path_buf());
            }
            for (name, is_dir) in &c.items {
                let glyph = if *is_dir { icon::FOLDER } else { icon::FILE };
                if row(ui, glyph, name) {
                    let path = c.at.join(name);
                    match is_dir {
                        true => to = Some(path),
                        false => chose = Some(path),
                    }
                }
            }
        });
    });
    if let Some(to) = to {
        c.go(to);
    }
    if let Some(e) = &c.error {
        error_text(ui, e);
    }
    let folder = c.folder;
    let done = buttons(ui, |ui| {
        folder && primary_button(ui, "Choose this folder").clicked()
    });
    match (chose, done) {
        (Some(path), _) => End::Chose(path),
        (_, Some(true)) => End::Chose(c.at.clone()),
        (_, None) => End::Closed,
        _ => End::Open,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn folders_come_first() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "").unwrap();
        std::fs::create_dir(dir.path().join("B")).unwrap();
        std::fs::create_dir(dir.path().join("c")).unwrap();
        let names = |only| {
            let all = super::list(dir.path(), only).unwrap();
            all.into_iter().map(|(n, _)| n).collect::<Vec<_>>()
        };
        assert_eq!(names(false), ["B", "c", "a.txt"]);
        assert_eq!(names(true), ["B", "c"]);
    }
}
