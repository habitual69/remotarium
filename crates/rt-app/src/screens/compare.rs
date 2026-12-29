//! Whether two places hold the same files.
use super::{
    shell::primary_button,
    tools::{View, back_to_tools, page},
};
use crate::widgets::loader;
use crate::{
    dialogs::fold,
    folders::Folders,
    format,
    pane::Side,
    state::{Screen, State, sentence},
    theme::{CONTROL, Tokens, regular, semibold},
    widgets::{
        command_form::choice,
        glass::{GAP, block, card, empty, grid, heading, picks, switch},
        option_form::{error_text, labelled},
        place_field::{Want, place, written},
    },
};
use eframe::egui::{self, Color32, Frame, Label, Margin, RichText, ScrollArea, Ui, vec2};
use egui_phosphor::regular as icon;
use rt_core::{
    commands::HASHES,
    compare::{Compare, Comparison, How, What},
    live::Live,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Files,
    Crypt,
    Sums,
}

const KINDS: [(Kind, &str, &str); 3] = [
    (Kind::Files, icon::FOLDERS, "Two folders"),
    (
        Kind::Crypt,
        icon::LOCK_KEY,
        "A folder and its encrypted copy",
    ),
    (
        Kind::Sums,
        icon::FINGERPRINT,
        "A list of checksums and a folder",
    ),
];

#[derive(Default)]
pub struct Form {
    kind: Kind,
    hash: String,
    pub one: String,
    pub two: String,
    one_way: bool,
    download: bool,
    /// Which differences to list. All if there is none.
    only: Option<What>,
    pub live: Option<Live<Comparison>>,
    error: Option<&'static str>,
}

impl Form {
    /// For the rclone command that does it.
    pub fn choose(&mut self, path: &str) {
        self.kind = match path {
            "cryptcheck" => Kind::Crypt,
            "checksum" => Kind::Sums,
            _ => Kind::Files,
        };
    }

    fn filled(&self) -> Result<Compare, &'static str> {
        let (one, two) = (self.one.trim_start(), self.two.trim_start());
        if one.is_empty() || two.is_empty() {
            return Err("Fill in both places.");
        }
        Ok(Compare {
            how: match self.kind {
                Kind::Files => How::Files {
                    download: self.download,
                },
                Kind::Crypt => How::Crypt,
                Kind::Sums if self.hash.is_empty() => return Err("Choose the kind of checksum."),
                Kind::Sums => How::Sums(self.hash.clone()),
            },
            one: one.into(),
            two: two.into(),
            one_way: self.one_way,
        })
    }
}

impl State {
    /// Starts with the folders that are open, where nothing is filled in.
    pub(super) fn fill_compare(&mut self) {
        let open = [Side::Left, Side::Right].map(|p| self.pane(p).tab().at.as_ref().map(written));
        let [one, two] = open.map(Option::unwrap_or_default);
        let f = &mut self.tools.compare;
        if f.kind == Kind::Files && f.one.is_empty() && f.two.is_empty() && one != two {
            (f.one, f.two) = (one, two);
        }
    }

    /// Compares what both panes show.
    pub fn compare_panes(&mut self) {
        let place = |s: &Self, side| s.pane(side).tab().at.as_ref().map(written);
        let (one, two) = (place(self, Side::Left), place(self, Side::Right));
        self.tools.compare = Form {
            one: one.unwrap_or_default(),
            two: two.unwrap_or_default(),
            ..Form::default()
        };
        (self.screen, self.tools.view) = (Screen::Tools, View::Compare);
        self.start_compare();
    }

    fn start_compare(&mut self) {
        let Some(rclone) = self.core().map(|c| c.rclone.clone()) else {
            return;
        };
        let f = &mut self.tools.compare;
        let compare = match f.filled() {
            Ok(c) => c,
            Err(e) => return f.error = Some(e),
        };
        (f.error, f.only) = (None, None);
        let live = {
            let _inside = self.tasks.enter();
            compare.start(rclone)
        };
        self.tasks.repaint_on(live.changes());
        f.live = Some(live);
    }
}

fn name(what: What) -> &'static str {
    match what {
        What::Differs => "Different",
        What::OnlyInOne => "Only in the first",
        What::OnlyInTwo => "Only in the second",
        What::Failed => "Not readable",
    }
}

fn color(what: What, t: Tokens) -> Color32 {
    match what {
        What::Differs => t.warn,
        What::Failed => t.danger,
        _ => t.muted,
    }
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let (f, from) = (&mut s.tools.compare, &s.folders);
    let mut all_tools = false;
    ui.spacing_mut().item_spacing.y = GAP;
    // The list of differences scrolls by itself, unless there is too little room for it.
    let start = if ui.available_height() > 560.0 {
        let start = block(ui, |ui| fields(ui, f, from, &mut all_tools));
        if f.live.is_some() {
            card(ui, false, |ui| {
                let inside = Frame::new().inner_margin(Margin::symmetric(20, 16));
                inside.show(ui, |ui| results(ui, f, f32::INFINITY));
            });
        } else {
            empty(ui, icon::FILES, "What differs appears here.");
        }
        start
    } else {
        page(ui, "compare", |ui| {
            let start = block(ui, |ui| fields(ui, f, from, &mut all_tools));
            if f.live.is_some() {
                block(ui, |ui| results(ui, f, 260.0));
            }
            start
        })
    };
    if start {
        s.start_compare();
    }
    if all_tools {
        s.tools.view = View::Nothing;
    }
}

fn fields(ui: &mut Ui, f: &mut Form, from: &Folders, all_tools: &mut bool) -> bool {
    let about = "Nothing is changed on either side.";
    heading(ui, icon::SCALES, "Compare two folders", about, |ui| {
        *all_tools = back_to_tools(ui);
    });
    ui.add_space(12.0);
    let on = KINDS.iter().position(|k| k.0 == f.kind);
    let texts = KINDS.map(|(_, glyph, text)| (glyph, text));
    if let Some(i) = picks(ui, &texts, on.unwrap_or_default()) {
        f.kind = KINDS[i].0;
    }
    ui.add_space(10.0);
    let names = match f.kind {
        Kind::Files => ["First folder", "Second folder"],
        Kind::Crypt => ["Folder", "Encrypted copy"],
        Kind::Sums => ["File with the checksums", "Folder"],
    };
    let sums = f.kind == Kind::Sums;
    grid(ui, 2, 280.0, |ui, i| {
        let (id, value) = match i {
            0 => ("one", &mut f.one),
            _ => ("two", &mut f.two),
        };
        labelled(ui, names[i], "", "", None, |ui| {
            let want = if sums && i == 0 {
                Want::Any
            } else {
                Want::Folder
            };
            place(ui, id, value, want, from)
        });
    });
    grid(
        ui,
        if f.kind == Kind::Crypt { 1 } else { 2 },
        280.0,
        |ui, i| {
            if i == 0 {
                let text = "Leave out files that are only in the second";
                switch(ui, &mut f.one_way, text);
            } else if sums {
                labelled(ui, "Kind of checksum", "", "", None, |ui| {
                    choice(ui, "hash", &mut f.hash, &HASHES, "Choose…")
                });
            } else {
                let text = "Download everything and compare the contents (slow)";
                switch(ui, &mut f.download, text);
            }
        },
    );
    ui.add_space(8.0);
    if let Some(e) = f.error {
        error_text(ui, e);
    }
    let live = f.live.as_ref();
    let running = live.is_some_and(|l| !l.get().done && l.is_running());
    let size = vec2(ui.available_width(), CONTROL);
    let from_right = egui::Layout::right_to_left(egui::Align::Center);
    let clicked = ui.allocate_ui_with_layout(size, from_right, |ui| match running {
        true => ui.button("Stop").clicked(),
        false => primary_button(ui, "Compare").clicked(),
    });
    if running && clicked.inner {
        if let Some(l) = &mut f.live {
            l.stop();
        }
        return false;
    }
    clicked.inner
}

/// `most` is how high the list may be.
fn results(ui: &mut Ui, f: &mut Form, most: f32) {
    let t = Tokens::of(ui);
    let Some(live) = &f.live else { return };
    let c = live.get();
    let same = format::count(c.same, "file");
    if !c.done && !live.is_running() {
        ui.label(format!(
            "Stopped before the end. {same} the same until then."
        ));
    } else if !c.done {
        loader::line(
            ui,
            loader::Kind::Chase,
            &format!("Comparing. {same} the same so far."),
        );
    } else if c.found.is_empty() && c.problems.is_empty() {
        let text = format!("No differences. {same} the same.");
        ui.label(RichText::new(text).font(semibold(14.0)));
        return;
    } else {
        ui.label(RichText::new(format!("{same} the same.")).color(t.muted));
    }
    if !c.problems.is_empty() {
        let text = "Not everything could be compared.";
        ui.label(RichText::new(text).font(semibold(14.0)).color(t.danger));
        let first = c.problems.first().map(|p| sentence(p));
        error_text(ui, &first.unwrap_or_default());
        if c.problems.len() > 1 {
            fold(ui, &c.problems.join("\n"));
        }
    }
    if c.found.is_empty() {
        return;
    }
    let all = [
        What::Differs,
        What::OnlyInOne,
        What::OnlyInTwo,
        What::Failed,
    ];
    ui.horizontal(|ui| {
        for what in all {
            let n = c.found.iter().filter(|(w, _)| *w == what).count();
            if n == 0 {
                continue;
            }
            let text = format!("{}: {}", name(what), format::count(n, "file"));
            let on = f.only == Some(what);
            if ui.selectable_label(on, text).clicked() {
                f.only = (!on).then_some(what);
            }
        }
        if ui.button("Copy the list").clicked() {
            let lines = c
                .found
                .iter()
                .filter(|(w, _)| f.only.is_none_or(|o| o == *w));
            let lines = lines.map(|(w, p)| format!("{}\t{p}", name(*w)));
            ui.copy_text(lines.collect::<Vec<_>>().join("\n"));
        }
    });
    ui.add_space(4.0);
    let shown: Vec<_> = match f.only {
        None => c.found.iter().collect(),
        Some(o) => c.found.iter().filter(|(w, _)| *w == o).collect(),
    };
    ScrollArea::vertical()
        .id_salt("differences")
        .max_height(most)
        .auto_shrink([false, false])
        .show_rows(ui, 30.0, shown.len(), |ui, range| {
            for i in range {
                let (what, path) = shown[i];
                let size = vec2(ui.available_width(), 30.0);
                let left = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(size, left, |ui| {
                    ui.allocate_ui_with_layout(vec2(150.0, 30.0), left, |ui| {
                        ui.set_min_width(150.0);
                        let text = RichText::new(name(*what)).font(regular(13.0));
                        ui.label(text.color(color(*what, t)));
                    });
                    ui.add(Label::new(RichText::new(path).font(regular(13.5))).truncate());
                });
            }
        });
}
