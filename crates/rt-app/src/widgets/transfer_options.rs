//! rclone's options for one transfer: fields for the common ones, text for all others.
use super::option_form::input;
use crate::widgets::glass::check;
use crate::{
    dialogs::{list, problem, waiting},
    format,
};
use eframe::egui::{ComboBox, Grid, Margin, Response, TextEdit, Ui};
use rt_core::{
    jobs::JobKind,
    options::{OptionError, Options},
    preview::Matches,
};
use tokio::task::AbortHandle;

/// Options with one value, and what an example looks like.
const SINGLE: [(&str, &str, &str); 5] = [
    ("max-age", "Changed in the last", "30d"),
    ("min-age", "Not changed in the last", "1h"),
    ("min-size", "At least this big", "10M"),
    ("max-size", "At most this big", "2G"),
    ("transfers", "Files at the same time", "4"),
];
/// Ends a list of rules that name what to take.
const NOTHING_ELSE: &str = "- *";

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Compare {
    #[default]
    Time,
    Checksum,
    Size,
}

impl Compare {
    const ALL: [Self; 3] = [Self::Time, Self::Checksum, Self::Size];

    fn flag(self) -> Option<&'static str> {
        match self {
            Self::Time => None,
            Self::Checksum => Some("checksum"),
            Self::Size => Some("size-only"),
        }
    }
    fn text(self) -> &'static str {
        match self {
            Self::Time => "Size and time",
            Self::Checksum => "Size and checksum",
            Self::Size => "Size only",
        }
    }
}

/// Which files the filters take, once somebody asked.
#[derive(Debug, Clone)]
pub struct Matching {
    /// What this is about.
    pub options: Options,
    pub task: AbortHandle,
    pub found: Option<Result<Matches, String>>,
}

/// Options while they are being edited.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    /// One pattern per line.
    skip: String,
    only: String,
    single: [String; 5],
    compare: Compare,
    delete_excluded: bool,
    /// Everything the fields can't express, as flags.
    other: String,
    pub matching: Option<Matching>,
    /// The button for that was pressed.
    pub asked: bool,
}

impl Draft {
    pub fn new(options: &Options) -> Self {
        let mut d = Self::default();
        let mut rest = options.clone();
        let simple = |v: &str| !v.is_empty() && v.trim() == v && !v.contains('\n');
        for (field, (name, ..)) in d.single.iter_mut().zip(SINGLE) {
            if let [v] = rest.all(name)[..]
                && simple(v)
            {
                *field = v.to_owned();
                rest.set(name, []);
            }
        }
        let compare = |c: &&Compare| c.flag().is_some_and(|f| rest.all(f) == ["true"]);
        if let Some(c) = Compare::ALL.iter().find(compare) {
            d.compare = *c;
            rest.set(c.flag().unwrap_or_default(), []);
        }
        if rest.all("delete-excluded") == ["true"] {
            d.delete_excluded = true;
            rest.set("delete-excluded", []);
        }
        let (skip, only) = (rest.all("exclude"), rest.all("include"));
        let rules = rest.all("filter");
        if let Some((skip, only)) = both(&rules).filter(|_| skip.is_empty() && only.is_empty()) {
            (d.skip, d.only) = (skip.join("\n"), only.join("\n"));
            rest.set("filter", []);
        } else if skip.iter().chain(&only).all(|v| simple(v))
            // rclone takes what matches both, which these two fields don't mean.
            && (skip.is_empty() || only.is_empty())
        {
            (d.skip, d.only) = (skip.join("\n"), only.join("\n"));
            rest.set("exclude", []);
            rest.set("include", []);
        }
        d.other = match rest.iter().next() {
            // Text that could not be read stays as it is, so that it can be corrected.
            Some((name, _)) if name.contains(char::is_whitespace) => name.to_owned(),
            _ => rest.to_string(),
        };
        d
    }

    pub fn options(&self) -> Result<Options, OptionError> {
        let mut all = Options::parse(&self.other)?;
        let lines = |text: &str| -> Vec<String> {
            let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
            lines.map(str::to_owned).collect()
        };
        let mut add = |name: &str, new: Vec<String>| {
            if !new.is_empty() {
                let old: Vec<_> = all.all(name).into_iter().map(str::to_owned).collect();
                all.set(name, old.into_iter().chain(new));
            }
        };
        let (skip, only) = (lines(&self.skip), lines(&self.only));
        if skip.is_empty() || only.is_empty() {
            add("exclude", skip);
            add("include", only);
        } else {
            // The first rule that matches wins, so whatever to skip comes first.
            let rules = skip.iter().map(|p| format!("- {p}"));
            let rules = rules.chain(only.iter().map(|p| format!("+ {p}")));
            add("filter", rules.chain([NOTHING_ELSE.into()]).collect());
        }
        for (value, (name, ..)) in self.single.iter().zip(SINGLE) {
            add(name, lines(value));
        }
        if let Some(flag) = self.compare.flag() {
            add(flag, vec!["true".into()]);
        }
        if self.delete_excluded {
            add("delete-excluded", vec!["true".into()]);
        }
        Ok(all)
    }

    pub fn show(&mut self, ui: &mut Ui, kind: JobKind) {
        Grid::new("options")
            .num_columns(2)
            .spacing([14.0, 8.0])
            .show(ui, |ui| self.fields(ui, kind));
        self.matches(ui);
    }

    fn matches(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        self.asked = ui.button("Show which files match").clicked();
        let options = self.options().ok();
        let about = |m: &&Matching| options.as_ref() == Some(&m.options);
        let Some(m) = self.matching.as_ref().filter(about) else {
            return;
        };
        match &m.found {
            None => waiting(ui, "Looking at the files…"),
            Some(Err(e)) => problem(ui, "The files could not be listed.", e),
            Some(Ok(m)) => {
                for (id, files, text) in [
                    ("taken", &m.taken, "taken"),
                    ("skipped", &m.skipped, "skipped"),
                ] {
                    ui.label(format!("{} {text}", format::count(files.len(), "file")));
                    if !files.is_empty() {
                        list(ui, id, files.len(), |i| files[i].clone());
                    }
                }
            }
        }
    }

    fn fields(&mut self, ui: &mut Ui, kind: JobKind) {
        let line = |ui: &mut Ui, text: &str, add: &mut dyn FnMut(&mut Ui) -> Response| {
            let label = ui.label(text);
            add(ui).labelled_by(label.id);
            ui.end_row();
        };
        let lines = |ui: &mut Ui, value: &mut String, hint: &str| {
            ui.add(
                TextEdit::multiline(value)
                    .hint_text(hint)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(10, 7)),
            )
        };
        line(ui, "Skip files like", &mut |ui| {
            lines(ui, &mut self.skip, "*.tmp\nPrivate/**")
        });
        line(ui, "Only files like", &mut |ui| {
            lines(ui, &mut self.only, "*.jpg")
        });
        for (value, (_, label, example)) in self.single.iter_mut().zip(SINGLE) {
            line(ui, label, &mut |ui| input(ui, value, example, false));
        }
        // rclone would delete the source of a file that only looks the same.
        if kind != JobKind::Move || self.compare != Compare::Time {
            line(ui, "Compare files by", &mut |ui| {
                ComboBox::from_id_salt("compare")
                    .selected_text(self.compare.text())
                    .show_ui(ui, |ui| {
                        for c in Compare::ALL {
                            ui.selectable_value(&mut self.compare, c, c.text());
                        }
                    })
                    .response
            });
        }
        if kind == JobKind::Sync || self.delete_excluded {
            ui.label("");
            let text = "Delete skipped files at the destination";
            check(ui, &mut self.delete_excluded, text);
            ui.end_row();
        }
        line(ui, "Other rclone options", &mut |ui| {
            input(ui, &mut self.other, "--max-depth=2 --fast-list", false)
        });
    }
}

/// Reads the rules that [`Draft::options`] writes when there are both kinds of patterns.
fn both<'a>(rules: &[&'a str]) -> Option<(Vec<&'a str>, Vec<&'a str>)> {
    let (last, rules) = rules.split_last()?;
    let skips = rules.iter().take_while(|r| r.starts_with("- ")).count();
    let (skip, only) = rules.split_at(skips);
    let simple = |v: &&str| !v.is_empty() && v.trim() == *v && !v.contains('\n');
    let strip = |all: &[&'a str], sign| -> Option<Vec<&'a str>> {
        let patterns = all.iter().map(|r| r.strip_prefix(sign).filter(simple));
        patterns.collect()
    };
    let (skip, only) = (strip(skip, "- ")?, strip(only, "+ ")?);
    let ok = *last == NOTHING_ELSE && !skip.is_empty() && !only.is_empty();
    ok.then_some((skip, only))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_survive_editing() {
        for text in [
            "",
            "--exclude=*.tmp --exclude=\"a b/**\"",
            "--include=*.jpg --max-age=30d --checksum=true --fast-list=true",
            "--include=*.jpg --exclude=secret.jpg",
            "--filter=\"- a\" --filter=\"+ b\" --filter=\"- *\"",
            "--filter=\"+ b\" --filter=\"- a\"",
            "--filter=\"+ b\" --exclude=c --max-age=1d --max-age=2d --size-only=false",
            "--delete-excluded=true --exclude=\" x\" --transfers=\"\"",
        ] {
            let options = Options::parse(text).unwrap();
            let again = Draft::new(&options).options().unwrap();
            for (name, _) in options.iter().chain(again.iter()) {
                assert_eq!(options.all(name), again.all(name), "{text}");
            }
            // Only then can the dialogs tell whether anything changed.
            assert_eq!(Draft::new(&again).options().unwrap(), again, "{text}");
        }
    }

    #[test]
    fn skipping_wins_over_taking() {
        let d = Draft {
            skip: "secret*\n\n".into(),
            only: "*.jpg".into(),
            ..Default::default()
        };
        let all = d.options().unwrap();
        assert_eq!(all.all("filter"), ["- secret*", "+ *.jpg", "- *"]);
        assert_eq!(Draft::new(&all).skip, "secret*");
    }

    #[test]
    fn unreadable_text_can_be_corrected() {
        let mut d = Draft::new(&Options::unreadable("--exclude \"a b"));
        assert!(d.options().is_err());
        d.other.push('"');
        assert_eq!(d.options().unwrap().all("exclude"), ["a b"]);
    }
}
