//! What the app says, for a moment and behind the bell. In a file of its own, because the drawing
//! program of Windows that tests use crashes if two of them draw at once.
mod common;
use common::{Fake, fake, moment, ready, until};
use eframe::egui::{self, Theme};
use egui_kittest::{SnapshotResults, kittest::Queryable};

#[test]
fn messages_match_their_pictures() {
    let mut results = SnapshotResults::new();
    for (theme, mode) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        let fake_app = Fake {
            remotes: true,
            huge: false,
        };
        let mut h = fake(theme, fake_app, ready(), vec![]);
        until(&mut h, "the places", |h| h.state().state.places.loaded);
        h.get_by_label("Notifications").click();
        h.run_steps(4);
        h.get_by_label("No notifications yet");
        results.add(h.try_snapshot(format!("messages_none_{mode}")));
        h.key_press(egui::Key::Escape);
        h.run_steps(4);

        let s = &mut h.state_mut().state;
        s.notify("Copied the address.");
        s.complain("The mounted drive T: did not start. Another drive uses this letter.");
        let film = "Holiday.2026.2160p.4K.WEB.x265.10bit.AAC5.1-[the whole family by the sea].mkv";
        s.notify(format!("Opening {film}…"));
        // The same moment in every picture.
        for (i, n) in s.recent.iter_mut().enumerate() {
            n.at = moment() - 4000 * i as i64;
        }
        h.run_steps(4);
        results.add(h.try_snapshot(format!("message_{mode}")));
        h.get_by_label("Notifications").click();
        h.run_steps(4);
        results.add(h.try_snapshot(format!("messages_{mode}")));
        h.get_by_label("Clear all").click();
        h.run_steps(4);
        assert!(h.state().state.recent.is_empty());
        h.get_by_label("No notifications yet");
    }
}
