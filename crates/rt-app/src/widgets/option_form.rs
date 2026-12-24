//! Draws an rclone option as the control that suits it.
use crate::theme::{Tokens, regular, semibold};
use eframe::egui::{self, ComboBox, Margin, Response, RichText, TextEdit, Ui};
use rt_forms::{Field, FieldKind, Values};

/// Draws a field with its label, help and problem.
/// `stored` marks a saved password, which is never shown.
pub fn field(ui: &mut Ui, f: &Field, values: &mut Values, problem: Option<&str>, stored: bool) {
    let mut label = f.label();
    if !f.option.required && !matches!(f.kind, FieldKind::Toggle) {
        label.push_str(" (optional)");
    }
    let hint = if stored {
        "Saved. Leave blank to keep it.".to_owned()
    } else {
        f.option.default_str.clone()
    };
    ui.push_id(&f.option.name, |ui| {
        labelled(ui, &label, &f.summary, &f.details, problem, |ui| {
            control(ui, f, values, &hint)
        });
    });
}

pub fn labelled(
    ui: &mut Ui,
    label: &str,
    help: &str,
    details: &str,
    problem: Option<&str>,
    add: impl FnOnce(&mut Ui) -> Response,
) {
    let t = Tokens::of(ui);
    let label = ui.label(RichText::new(label).font(semibold(14.0)));
    add(ui).labelled_by(label.id);
    if let Some(p) = problem {
        error_text(ui, p);
    }
    if !help.is_empty() {
        help_text(ui, help);
    }
    if !details.is_empty() {
        ui.spacing_mut().interact_size.y = 20.0;
        egui::CollapsingHeader::new(RichText::new("More").font(regular(12.5)).color(t.muted))
            .id_salt("more")
            .show(ui, |ui| help_text(ui, details));
    }
    ui.add_space(12.0);
}

/// Help text with its web addresses as links.
pub fn help_text(ui: &mut Ui, text: &str) {
    let t = Tokens::of(ui);
    for line in text.lines() {
        ui.add(egui::Label::new(RichText::new(line).font(regular(12.5)).color(t.muted)).wrap());
        for word in line.split_whitespace() {
            let url = word.trim_matches(['(', ')', '.', ',', '"', '<', '>']);
            if url.starts_with("https://") {
                ui.hyperlink_to(RichText::new(url).font(regular(12.5)), url);
            }
        }
    }
}

pub fn error_text(ui: &mut Ui, text: &str) {
    let t = Tokens::of(ui);
    ui.add(egui::Label::new(RichText::new(text).font(regular(13.0)).color(t.danger)).wrap());
}

pub fn input(ui: &mut Ui, value: &mut String, hint: &str, password: bool) -> Response {
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .password(password)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(10, 7)),
    )
}

fn control(ui: &mut Ui, f: &Field, values: &mut Values, hint: &str) -> Response {
    let name = &f.option.name;
    let current = f.value(values).to_owned();
    let mut chosen = None;
    let choices: Vec<_> = match f.kind {
        FieldKind::Toggle => vec![("true".into(), "Yes".into()), ("false".into(), "No".into())],
        FieldKind::Tristate => vec![
            ("unset".into(), "Decide automatically".into()),
            ("true".into(), "Yes".into()),
            ("false".into(), "No".into()),
        ],
        _ => {
            let title = |help: &str| {
                help.lines()
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches('.')
                    .to_owned()
            };
            let examples = f.choices(values).into_iter();
            examples
                .map(|e| (e.value.clone(), title(&e.help)))
                .collect()
        }
    };
    let choices: Vec<(String, String)> = choices;
    let fixed = f.exclusive() || matches!(f.kind, FieldKind::Toggle | FieldKind::Tristate);
    let show = |(value, help): &(String, String)| match (value.as_str(), help.as_str()) {
        ("", "") => "Default".to_owned(),
        ("", help) => help.to_owned(),
        (value, "") => value.to_owned(),
        // Yes and No speak for themselves.
        ("true" | "false" | "unset", help) => help.to_owned(),
        (value, help) => format!("{help}  ({value})"),
    };
    let menu = |ui: &mut Ui, chosen: &mut Option<String>| {
        for c in &choices {
            if ui.selectable_label(c.0 == current, show(c)).clicked() {
                *chosen = Some(c.0.clone());
            }
        }
    };
    let response = if fixed && !choices.is_empty() {
        let known = choices.iter().find(|c| c.0 == current);
        let text = known.map_or_else(
            || {
                if current.is_empty() {
                    "Choose…".into()
                } else {
                    current.clone()
                }
            },
            show,
        );
        ComboBox::from_id_salt("choice")
            .selected_text(text)
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| menu(ui, &mut chosen))
            .response
    } else {
        let masked = matches!(f.kind, FieldKind::Password | FieldKind::Secret);
        let mut text = values.get(name).cloned().unwrap_or_default();
        let r = ui
            .horizontal(|ui| {
                let button = if choices.is_empty() { 0.0 } else { 120.0 };
                let width = ui.available_width() - button;
                let r = ui.allocate_ui(egui::vec2(width, 32.0), |ui| {
                    input(ui, &mut text, hint, masked)
                });
                if !choices.is_empty() {
                    ui.menu_button("Suggestions", |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(300.0)
                            .show(ui, |ui| menu(ui, &mut chosen));
                    });
                }
                r.inner
            })
            .inner;
        if r.changed() {
            chosen = Some(text);
        }
        r
    };
    if let Some(v) = chosen {
        values.insert(name.clone(), v);
    }
    response
}
