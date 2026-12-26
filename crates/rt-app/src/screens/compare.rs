//! Whether two places hold the same files.
use super::{
    shell::{hline, primary_button},
    tools::View,
};
use crate::widgets::glass::{check, radio};
use crate::{
    dialogs::{fold, waiting},
    format,
    pane::Side,
    state::{Screen, State, sentence},
    theme::{Tokens, regular, semibold},
    widgets::{
        command_form::place,
        option_form::{error_text, labelled},
    },
};
use eframe::egui::{self, Color32, ComboBox, Frame, Label, Margin, RichText, ScrollArea, Ui, vec2};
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

const KINDS: [(Kind, &str); 3] = [
    (Kind::Files, "Two folders"),
    (Kind::Crypt, "A folder and its encrypted copy"),
    (Kind::Sums, "A list of checksums and a folder"),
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
    /// Compares what both panes show.
    pub fn compare_panes(&mut self) {
        let place = |s: &Self, side| s.pane(side).tab().at.as_ref().map(|l| l.full());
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
    let open = s.open_places();
    let mut start = false;
    egui::CentralPanel::no_frame().show(ui, |ui| {
        Frame::new()
            .inner_margin(Margin::symmetric(24, 18))
            .show(ui, |ui| {
                ui.set_max_width(760.0);
                start = fields(ui, &mut s.tools.compare, &open);
                results(ui, &mut s.tools.compare);
            });
    });
    if start {
        s.start_compare();
    }
}

fn fields(ui: &mut Ui, f: &mut Form, open: &[(String, String)]) -> bool {
    let t = Tokens::of(ui);
    ui.label(RichText::new("Compare").font(semibold(18.0)));
    ui.label(RichText::new("Nothing is changed on either side.").color(t.muted));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        for (kind, text) in KINDS {
            radio(ui, &mut f.kind, kind, text);
        }
    });
    ui.add_space(6.0);
    let (one, two) = match f.kind {
        Kind::Files => ("First folder", "Second folder"),
        Kind::Crypt => ("Folder", "Encrypted copy"),
        Kind::Sums => ("File with the checksums", "Folder"),
    };
    ui.columns(2, |ui| {
        labelled(&mut ui[0], one, "", "", None, |ui| {
            place(ui, "one", &mut f.one, "gdrive:Photos", open)
        });
        labelled(&mut ui[1], two, "", "", None, |ui| {
            place(ui, "two", &mut f.two, "gdrive:Photos", open)
        });
    });
    match f.kind {
        Kind::Files => {
            let text = "Download everything and compare the contents (slow)";
            check(ui, &mut f.download, text);
        }
        Kind::Sums => {
            ui.horizontal(|ui| {
                let label = ui.label("Kind of checksum");
                let text = match f.hash.as_str() {
                    "" => "Choose…",
                    h => h,
                };
                ComboBox::from_id_salt("hash")
                    .selected_text(text)
                    .show_ui(ui, |ui| {
                        for h in HASHES {
                            ui.selectable_value(&mut f.hash, h.to_owned(), h);
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
        }
        Kind::Crypt => {}
    }
    check(
        ui,
        &mut f.one_way,
        "Leave out files that are only in the second",
    );
    ui.add_space(8.0);
    if let Some(e) = f.error {
        error_text(ui, e);
    }
    let running = f
        .live
        .as_ref()
        .is_some_and(|l| !l.get().done && l.is_running());
    let mut start = false;
    ui.horizontal(|ui| {
        if running {
            if ui.button("Stop").clicked()
                && let Some(l) = &mut f.live
            {
                l.stop();
            }
        } else {
            start = primary_button(ui, "Compare").clicked();
        }
    });
    start
}

fn results(ui: &mut Ui, f: &mut Form) {
    let t = Tokens::of(ui);
    let Some(live) = &f.live else { return };
    let c = live.get();
    ui.add_space(10.0);
    let y = ui.cursor().top();
    hline(ui, ui.max_rect(), y);
    ui.add_space(10.0);
    let same = format::count(c.same, "file");
    if !c.done && !live.is_running() {
        ui.label(format!(
            "Stopped before the end. {same} the same until then."
        ));
    } else if !c.done {
        waiting(ui, &format!("Comparing. {same} the same so far."));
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
        .auto_shrink([false, false])
        .show_rows(ui, 22.0, shown.len(), |ui, range| {
            for i in range {
                let (what, path) = shown[i];
                let size = vec2(ui.available_width(), 22.0);
                let left = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(size, left, |ui| {
                    ui.allocate_ui_with_layout(vec2(140.0, 22.0), left, |ui| {
                        ui.set_min_width(140.0);
                        let text = RichText::new(name(*what)).font(regular(13.0));
                        ui.label(text.color(color(*what, t)));
                    });
                    ui.add(Label::new(RichText::new(path).font(regular(13.5))).truncate());
                });
            }
        });
}
