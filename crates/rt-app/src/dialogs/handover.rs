//! Sending remotes to Remotarium on another device.
use super::{Done, buttons, choose, title};
use crate::widgets::loader;
use crate::{
    screens::shell::primary_button,
    state::sentence,
    theme::{RADIUS, Tokens},
    widgets::option_form::{error_text, input},
};
use eframe::egui::{Checkbox, Frame, Margin, RichText, ScrollArea, Ui};
use rt_core::handover::{Remotes, pack};

pub struct Choice {
    pub name: String,
    pub chosen: bool,
    /// Why it is of no use elsewhere.
    pub problem: Option<String>,
}

#[derive(Default)]
pub struct Handover {
    pub remotes: Vec<Choice>,
    /// Paired ones without a window, by key and name.
    pub servers: Vec<(String, String)>,
    /// The key of one of them. `None` for a TV or phone.
    pub to: Option<String>,
    pub address: String,
    pub code: String,
    pub busy: bool,
    pub error: Option<String>,
}

impl Handover {
    pub fn new(all: &Remotes) -> Self {
        let choice = |name: &String| Choice {
            name: name.clone(),
            chosen: false,
            problem: pack(all, std::slice::from_ref(name))
                .err()
                .map(|e| sentence(&e.to_string())),
        };
        Self {
            remotes: all.keys().map(choice).collect(),
            ..Self::default()
        }
    }

    pub fn chosen(&self) -> Vec<String> {
        let chosen = self.remotes.iter().filter(|r| r.chosen);
        chosen.map(|r| r.name.clone()).collect()
    }

    /// Letters and digits, however they are typed.
    fn is_complete(&self) -> bool {
        let code = self.code.chars().filter(char::is_ascii_alphanumeric);
        let known = self.to.is_some() || code.count() == 12 && !self.address.trim().is_empty();
        known && !self.chosen().is_empty()
    }
}

pub(super) fn show(ui: &mut Ui, d: &mut Handover, first: bool) -> Done {
    let t = Tokens::of(ui);
    title(ui, "Send remotes to another device");
    if !d.servers.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut d.to, None, "A TV or phone");
            for (key, name) in &d.servers {
                ui.radio_value(&mut d.to, Some(key.clone()), name);
            }
        });
        ui.add_space(4.0);
    }
    ui.label(match d.to {
        Some(_) => "They are added to the remotes there. Nothing there is replaced.",
        None => {
            "Open Remotarium there and choose “Add remotes”. It shows an address and a code. \
             Both devices must be in the same network."
        }
    });
    ui.add_space(8.0);
    Frame::new()
        .fill(t.bg)
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for r in &mut d.remotes {
                    let open = r.problem.is_none();
                    ui.add_enabled(open, Checkbox::new(&mut r.chosen, &r.name));
                    if let Some(p) = &r.problem {
                        ui.label(RichText::new(p).color(t.muted));
                    }
                }
            });
        });
    ui.add_space(6.0);
    let fields = [
        ("Address", "192.168.1.20:47620", &mut d.address, first),
        ("Code", "ABCD-EFGH-JKLM", &mut d.code, false),
    ];
    let shown = if d.to.is_none() { fields.len() } else { 0 };
    for (text, hint, value, focus) in fields.into_iter().take(shown) {
        let label = ui.label(text);
        let edit = input(ui, value, hint, false).labelled_by(label.id);
        if focus {
            edit.request_focus();
        }
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new(
            "Whoever uses that device can then open, change and delete the files in these remotes. \
             Remotes that they are built on go along. A few services, such as Box, accept a \
             sign-in on one device only. If a remote stops working here, sign in again.",
        )
        .color(t.muted),
    );
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let ready = !d.busy && d.is_complete();
    let done = buttons(ui, |ui| {
        if d.busy {
            loader::small(ui, loader::Kind::Ring);
        }
        let main = |ui: &mut Ui| primary_button(ui, "Send");
        ui.add_enabled_ui(ready, main).inner.clicked()
    });
    choose(done, Done::Handover)
}
