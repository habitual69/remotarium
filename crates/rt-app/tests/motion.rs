//! How the app moves. The other tests see it with everything at its end at once.
mod common;
use common::{Fake, STEP, Ui, fake, ready, until};
use eframe::egui::{self, Frame, Theme, pos2, vec2};
use egui_kittest::{Harness, SnapshotResults, kittest::Queryable};
use remotarium_app::{
    motion::{self, Level},
    state::Screen,
    theme::{self, Tokens},
    widgets::loader::{self, Kind},
};

/// The app at 60 frames a second, with a folder open in both panes.
fn moving(level: Level) -> Ui {
    STEP.set(1.0 / 60.0);
    let options = Fake {
        remotes: true,
        huge: false,
    };
    let mut h = fake(Theme::Dark, options, ready(), vec![]);
    until(&mut h, "the places", |h| h.state().state.places.loaded);
    motion::set(&h.ctx, level);
    settle(&mut h);
    h
}

/// Runs until nothing moves anymore, and says how many frames that took.
fn settle(h: &mut Ui) -> usize {
    for i in 0..200 {
        h.step();
        if !h.ctx.has_requested_repaint() {
            return i;
        }
    }
    panic!("it never stops");
}

#[test]
fn the_sidebar_opens_smoothly_and_can_turn_around() {
    let mut h = moving(Level::Full);
    h.state_mut().state.widen(false);
    settle(&mut h);
    let wide = |h: &Ui| h.get_by_label("Quit Remotarium").rect().width();
    let narrow = wide(&h);
    h.state_mut().state.widen(true);
    h.run_steps(8);
    let halfway = wide(&h);
    h.step();
    let next = wide(&h);
    assert!(
        next > halfway && halfway > narrow,
        "{narrow} {halfway} {next}"
    );
    // It turns around from where it is, without a jump.
    h.state_mut().state.widen(false);
    h.step();
    let back = wide(&h);
    assert!((back - next).abs() < 20.0, "{next} to {back}");
    settle(&mut h);
    assert_eq!(wide(&h), narrow);
}

#[test]
fn calm_things_stay_in_their_place() {
    let mut h = moving(Level::Calm);
    h.state_mut().state.widen(false);
    settle(&mut h);
    let wide = |h: &Ui| h.get_by_label("Quit Remotarium").rect().width();
    h.state_mut().state.widen(true);
    h.step();
    let now = wide(&h);
    settle(&mut h);
    assert_eq!(wide(&h), now);
}

#[test]
fn pages_and_dialogs_come_to_rest() {
    let mut h = moving(Level::Full);
    for screen in [
        Screen::Remotes,
        Screen::Settings,
        Screen::Files,
        Screen::Tools,
    ] {
        h.state_mut().state.screen = screen;
        assert!(settle(&mut h) > 5, "{screen:?} does not move");
    }
    // A page that is still on its way can be left already.
    for screen in [Screen::Tasks, Screen::Shares, Screen::Mounts] {
        h.state_mut().state.screen = screen;
        h.run_steps(3);
    }
    settle(&mut h);
    h.get_by_label("Nothing is mounted");
    h.state_mut().state.ask_download(None);
    assert!(settle(&mut h) > 5);
    h.key_press(egui::Key::Escape);
    assert!(settle(&mut h) > 5, "a dialog does not fade away");
}

#[test]
fn a_card_goes_back_when_it_is_let_go_nowhere() {
    let mut h = moving(Level::Full);
    h.state_mut().state.screen = Screen::Files;
    until(&mut h, "the files", |h| {
        h.query_all_by_label("notes.txt").next().is_some()
    });
    settle(&mut h);
    let from = h.get_all_by_label("notes.txt").next().unwrap();
    let from = from.rect().center();
    h.drag_at(from);
    h.step();
    for i in 0..10 {
        h.hover_at(from + vec2(0.0, 4.0 * i as f32));
        h.step();
    }
    // Over its own folder, where nothing would happen.
    h.drop_at(from + vec2(0.0, 40.0));
    h.step();
    assert!(settle(&mut h) > 5, "it does not go back");
    assert_eq!(h.state().state.active_jobs(), 0);
}

/// All of them on one sheet, as they are at the start of a round.
#[test]
fn loaders() {
    let mut results = SnapshotResults::new();
    for (theme, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        let sheet = |ui: &mut egui::Ui| {
            let t = Tokens::of(ui);
            Frame::new().fill(t.panel).show(ui, |ui| {
                ui.set_min_size(vec2(760.0, 200.0));
                for (i, kind) in Kind::ALL.into_iter().enumerate() {
                    let x = 60.0 + 105.0 * i as f32;
                    loader::paint(ui, kind, pos2(x, 65.0), 72.0, t.text);
                    loader::paint(ui, kind, pos2(x, 140.0), 32.0, t.text);
                    loader::paint(ui, kind, pos2(x, 178.0), 20.0, t.text);
                }
            });
        };
        let mut h = Harness::builder()
            .with_size([760.0, 200.0])
            .with_theme(theme)
            .build_ui(sheet);
        theme::install(&h.ctx);
        h.run();
        results.add(h.try_snapshot(format!("loaders_{name}")));
    }
}

#[test]
fn esc_closes_a_menu_over_the_files() {
    let mut h = moving(Level::Full);
    h.state_mut().state.screen = Screen::Files;
    settle(&mut h);
    h.get_by_label("New remote or transfer").click();
    settle(&mut h);
    h.get_by_label("Create a task…");
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(h.query_by_label("Create a task…").is_none());
}
