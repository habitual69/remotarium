//! Opening the Remotarium of another computer, which has no window of its own.
use super::{Done, RADIUS, Tokens, buttons, choose, title};
use crate::{
    screens::shell::primary_button,
    widgets::{
        loader,
        option_form::{error_text, input},
    },
};
use eframe::egui::{Align, Frame, Layout, Margin, RichText, ScrollArea, Ui};
use rt_core::link::{Found, Peer};

#[derive(Default)]
pub struct Connect {
    /// Paired already.
    pub known: Vec<Peer>,
    /// The keys of those that may use the drives of this computer.
    pub lent: Vec<String>,
    /// In this network now.
    pub found: Vec<Found>,
    pub address: String,
    pub code: String,
    pub busy: bool,
    pub error: Option<String>,
    /// The key of the one that a click was for.
    pub picked: Option<String>,
}

impl Connect {
    pub fn is_near(&self, key: &str) -> bool {
        self.found.iter().any(|f| f.is(key))
    }
    /// Found, but not paired yet.
    fn new_ones(&self) -> Vec<Found> {
        let known = |f: &&Found| self.known.iter().any(|p| f.is(&p.key));
        self.found.iter().filter(|f| !known(f)).cloned().collect()
    }
    /// The one whose name stands in the field.
    pub fn chosen(&self) -> Option<&Found> {
        let name = self.address.trim();
        self.found.iter().find(|f| f.name == name)
    }
    fn is_complete(&self) -> bool {
        let code = self.code.chars().filter(char::is_ascii_alphanumeric);
        code.count() == 12 && !self.address.trim().is_empty()
    }
}

pub(super) fn show(ui: &mut Ui, d: &mut Connect, first: bool) -> Done {
    let t = Tokens::of(ui);
    title(ui, "Connect to another Remotarium");
    let mut done = Done::No;
    let new = d.new_ones();
    if !d.known.is_empty() || !new.is_empty() {
        let list = Frame::new()
            .fill(t.bg)
            .corner_radius(RADIUS)
            .inner_margin(Margin::symmetric(12, 8));
        list.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for p in d.known.clone() {
                    let lent = d.lent.contains(&p.key);
                    let where_ = match (d.is_near(&p.key), &p.address) {
                        _ if lent => "Uses the drives here".to_owned(),
                        (true, _) => "In this network".to_owned(),
                        (_, Some(a)) => format!("Last at {}", a.trim_end_matches(":47621")),
                        _ => "Paired".to_owned(),
                    };
                    row(ui, t, &p.name, &where_, |ui| {
                        if primary_button(ui, "Open").clicked() {
                            d.picked = Some(p.key.clone());
                            done = Done::OpenServer;
                        }
                        if ui.button("Remove").clicked() {
                            d.picked = Some(p.key.clone());
                            done = Done::ForgetServer;
                        }
                        if lent && ui.button("Stop sharing drives").clicked() {
                            d.picked = Some(p.key.clone());
                            done = Done::StopLending;
                        }
                    });
                }
                for f in new {
                    row(ui, t, &f.name, "Found. Not paired yet", |ui| {
                        if ui.button("Pair…").clicked() {
                            d.address.clone_from(&f.name);
                        }
                    });
                }
            });
        });
        ui.add_space(8.0);
    }
    ui.label(
        "To pair with one, run this on that computer. It shows a code. If Remotarium is a \
         service there, use sudo or an administrator's terminal.",
    );
    ui.monospace("remotarium-cli --pair");
    ui.add_space(6.0);
    for (text, hint, value, focus) in [
        (
            "Name or address",
            "192.168.1.20",
            &mut d.address,
            first && d.known.is_empty(),
        ),
        ("Code", "ABCD-EFGH-JKLM", &mut d.code, false),
    ] {
        let label = ui.label(text);
        let edit = input(ui, value, hint, false).labelled_by(label.id);
        if focus {
            edit.request_focus();
        }
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new(
            "Whoever has the code can use everything there. This computer is remembered, so the \
             code is only needed once.",
        )
        .color(t.muted),
    );
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let ready = !d.busy && d.is_complete();
    let end = buttons(ui, |ui| {
        if d.busy {
            loader::small(ui, loader::Kind::Ring);
        }
        let main = |ui: &mut Ui| primary_button(ui, "Pair and open");
        ui.add_enabled_ui(ready, main).inner.clicked()
    });
    match done {
        Done::No => choose(end, Done::Pair),
        done => done,
    }
}

fn row(ui: &mut Ui, t: Tokens, name: &str, about: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(name);
            ui.label(RichText::new(about).color(t.muted).size(11.5));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

impl crate::state::State {
    pub fn ask_connect(&mut self) {
        let mut form = Connect::default();
        match self.known_servers() {
            Ok(known) => form.known = known,
            Err(e) => form.error = Some(crate::state::sentence(&e)),
        }
        self.show(super::Dialog::Connect(Box::new(form)));
    }

    /// Looks around in the network, but only while somebody wants to know.
    pub(super) fn update_connect(&mut self) {
        let open = matches!(self.dialog, Some(super::Dialog::Connect(_)));
        self.look_around(open);
        if !open {
            return;
        }
        let (known, found) = (self.links.known(), self.links.found());
        let lent = self.lends_to();
        if let Some(super::Dialog::Connect(d)) = &mut self.dialog {
            (d.known, d.found, d.lent) = (known, found, lent);
        }
    }

    pub(super) fn pair(&mut self) {
        let Some(super::Dialog::Connect(d)) = &mut self.dialog else {
            return;
        };
        if d.busy {
            return;
        }
        (d.busy, d.error) = (true, None);
        let at = d.chosen().map(|f| f.addresses.clone());
        let (address, code) = (d.address.clone(), d.code.clone());
        let id = self.dialog_id;
        self.pair_with(at, address, code, move |s, r| {
            let open = s.dialog_for(id).is_some();
            match r {
                Ok(()) if open => s.close_dialog(),
                Ok(()) => {}
                Err(e) => match s.dialog_for(id) {
                    Some(super::Dialog::Connect(d)) => (d.busy, d.error) = (false, Some(e)),
                    _ => s.complain(e),
                },
            }
        });
    }

    pub(super) fn take_back_drives(&mut self) {
        if let Some(super::Dialog::Connect(d)) = &mut self.dialog
            && let Some(key) = d.picked.take()
        {
            self.stop_lending(&key);
        }
    }

    pub(super) fn use_server(&mut self, open: bool) {
        let Some(super::Dialog::Connect(d)) = &mut self.dialog else {
            return;
        };
        let Some(key) = d.picked.take() else { return };
        if open {
            self.close_dialog();
            self.connect_to(&key);
        } else {
            self.forget_server(&key);
        }
    }
}
