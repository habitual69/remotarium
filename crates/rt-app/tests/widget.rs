//! The desktop widget: what can be clicked, and pictures of every size and look.
mod common;
use common::{Fake, fake, ready, until};
use eframe::egui::{
    self, Color32, Frame, Mesh, PointerButton, Pos2, Rect, Shape, Theme, Ui, pos2, vec2,
};
use egui_kittest::{Harness, SnapshotResults, kittest::Queryable};
use egui_phosphor::regular as icon;
use remotarium_app::{
    state::Screen,
    theme,
    widget::{
        Action,
        board::{Board, Doing, Row, Tone},
        face,
        look::Ink,
        menu,
        options::{Gauge, Look, Options, Size},
    },
};
use rt_core::{location::Location, network::Network};

struct Desk {
    board: Board,
    o: Options,
    menu: bool,
    dark_paper: bool,
    did: Vec<Action>,
    ready: bool,
}
type Test = Harness<'static, Desk>;

fn row(name: &str, glyph: &'static str, full: Option<f32>, tone: Tone) -> Row {
    Row {
        at: Some(Location::remote(name)),
        name: name.into(),
        glyph,
        full,
        tone,
        said: tone,
        note: "Nothing planned".into(),
        ..Row::default()
    }
}

fn board() -> Board {
    let mut photos = row("photos", icon::GOOGLE_PHOTOS_LOGO, Some(0.98), Tone::Bad);
    photos.status = "Full, only 310 MB free".into();
    photos.brief = "310 MB free".into();
    photos.note = "14.7 GB of 15.0 GB".into();
    let mut gdrive = row("gdrive", icon::GOOGLE_DRIVE_LOGO, Some(0.73), Tone::Good);
    gdrive.said = Tone::Busy;
    gdrive.status = "Copy Photos · 42%, 3 min left".into();
    gdrive.brief = "42% done".into();
    gdrive.note = "550 GB of 750 GB · next run 22:00 today".into();
    gdrive.speeds = [Some("3.4 MB/s".into()), None];
    let mut dropbox = row("dropbox", icon::DROPBOX_LOGO, Some(0.21), Tone::Good);
    dropbox.status = "1.6 TB free".into();
    dropbox.brief = dropbox.status.clone();
    dropbox.note = "430 GB of 2.0 TB · next run 06:00 tomorrow".into();
    let mut backup = row("backup", icon::DATABASE, None, Tone::Quiet);
    backup.status = "Doesn't say how full it is".into();
    backup.brief = "Size unknown".into();
    let doing = |glyph, text: &str, more: &str| Doing {
        glyph,
        text: text.into(),
        more: more.into(),
    };
    let mut all = row("All storage", icon::CLOUD, Some(0.35), Tone::Good);
    all.at = None;
    all.status = "1.8 TB free".into();
    all.brief = all.status.clone();
    all.note = all.status.clone();
    let wave = |i: u32| {
        let i = f64::from(i);
        let down = 1.2e6 * (1.0 + (i / 7.0).sin() * 0.4);
        [3.4e6 * (1.0 + (i / 5.0).sin() * 0.3), down]
    };
    Board {
        rows: vec![photos, gdrive, dropbox, backup],
        all,
        message: None,
        network: Network::Online,
        speeds: [3.4e6, 1.2e6],
        samples: (0..60).map(wave).collect(),
        paused: false,
        running: 1,
        doing: vec![
            doing(icon::ARROW_UP, "Copy Photos", "42% · 3.4 MB/s"),
            doing(icon::CLOCK, "Documents", "22:00 today"),
            doing(icon::CLOCK, "Whole computer", "06:00 tomorrow"),
        ],
    }
}

/// Something colorful, like most wallpapers.
fn wallpaper(ui: &Ui, rect: Rect, dark: bool) {
    let hex = |h: u32| Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8);
    let colors = match dark {
        true => [0x5B2A86, 0x1B2A6B, 0x2E1650, 0x0E1430],
        false => [0xF7C9A8, 0xBFE0F5, 0xF4E3D0, 0xDCEBD8],
    };
    let mut mesh = Mesh::default();
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ];
    for (at, c) in corners.into_iter().zip(colors) {
        mesh.colored_vertex(at, hex(c));
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    ui.painter().add(Shape::mesh(mesh));
    for (x, y, r, c) in [(0.2, 0.3, 90.0, 0), (0.8, 0.75, 130.0, 1)] {
        let at = rect.min + rect.size() * vec2(x, y);
        ui.painter()
            .circle_filled(at, r, hex(colors[c]).gamma_multiply(0.6));
    }
}

fn desk(o: Options, dark_paper: bool, menu: bool) -> Test {
    let board = board();
    let size = match menu {
        true => menu::size(&board, &o),
        false => face::size(&board, &o),
    };
    let state = Desk {
        board,
        o,
        menu,
        dark_paper,
        did: vec![],
        ready: false,
    };
    let around = 16.0;
    let mut h = Harness::builder()
        .with_size(size + egui::Vec2::splat(2.0 * around))
        .with_theme(Theme::Dark)
        .allow_missing_glyphs()
        .build_ui_state(
            move |ui, s: &mut Desk| {
                if !std::mem::replace(&mut s.ready, true) {
                    theme::install(ui.ctx());
                    // The fonts come with the next frame.
                    return;
                }
                let whole = ui.ctx().content_rect();
                wallpaper(ui, whole, s.dark_paper);
                let clear = s.o.look.is_clear();
                let ink = Ink::of(s.o.look, true, Some(!s.dark_paper));
                let place = egui::UiBuilder::new().max_rect(whole.shrink(around));
                ui.scope_builder(place, |ui| {
                    Frame::new().show(ui, |ui| match s.menu {
                        true => {
                            if let Some(chosen) = menu::show(ui, &s.board, &s.o, ink, clear) {
                                s.did.extend(chosen);
                                s.menu = false;
                            }
                        }
                        false => face::show(ui, &s.board, &s.o, ink, clear, &mut s.did),
                    });
                });
            },
            state,
        );
    // Rings grow to their size.
    h.run_steps(60);
    h
}

fn of(size: Size, look: Look) -> Options {
    Options {
        on: true,
        size,
        look,
        ..Options::default()
    }
}

fn did(h: &mut Test) -> Vec<Action> {
    h.run_steps(3);
    std::mem::take(&mut h.state_mut().did)
}
fn click(h: &mut Test, label: &str) -> Vec<Action> {
    h.get_by_label(label).click();
    did(h)
}
fn press(h: &mut Test, at: Pos2, button: PointerButton, pressed: bool) {
    h.event(egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: Default::default(),
    });
    h.step();
}

#[test]
fn everything_on_the_widget_can_be_used() {
    for size in [Size::Medium, Size::Large] {
        let mut h = desk(of(size, Look::Dark), true, false);
        let gdrive = "gdrive: 73% used, Copy Photos · 42%, 3 min left";
        let at = Some(Location::remote("gdrive"));
        assert_eq!(click(&mut h, gdrive), [Action::Open(at)]);
        if size == Size::Large {
            assert_eq!(click(&mut h, "Paused"), [Action::Pause(true)]);
            // It is what it is already.
            assert_eq!(click(&mut h, "Running"), []);
        } else {
            let label = "Pause waiting transfers";
            assert_eq!(click(&mut h, label), [Action::Pause(true)]);
            h.state_mut().board.paused = true;
            h.run_steps(3);
            let label = "Let waiting transfers run";
            assert_eq!(click(&mut h, label), [Action::Pause(false)]);
            let all = "All storage: 35% used, 1.8 TB free";
            assert_eq!(click(&mut h, all), [Action::Open(None)]);
        }
        let mut pinned = h.state().o.clone();
        pinned.pinned = true;
        assert_eq!(click(&mut h, "Keep on top"), [Action::Change(pinned)]);
        let did = click(&mut h, "Widget menu");
        assert!(matches!(did[..], [Action::Menu(_)]), "{did:?}");
    }
    let mut h = desk(of(Size::Small, Look::Dark), true, false);
    let all = "All storage: 35% used, 1.8 TB free";
    assert_eq!(click(&mut h, all), [Action::Open(None)]);
}

#[test]
fn it_can_be_dragged_and_has_a_menu_everywhere() {
    for size in [Size::Small, Size::Medium, Size::Large] {
        let mut h = desk(of(size, Look::Glass), true, false);
        // On a ring, which is a button too.
        let at = pos2(70.0, 60.0);
        h.event(egui::Event::PointerMoved(at));
        press(&mut h, at, PointerButton::Secondary, true);
        press(&mut h, at, PointerButton::Secondary, false);
        let d = did(&mut h);
        assert!(matches!(d[..], [Action::Menu(_)]), "{size:?} {d:?}");
        press(&mut h, at, PointerButton::Primary, true);
        h.event(egui::Event::PointerMoved(at + vec2(30.0, 20.0)));
        assert_eq!(did(&mut h), [Action::Drag], "{size:?}");
        press(&mut h, at, PointerButton::Primary, false);
        assert_eq!(did(&mut h), [], "a drag is not a click");
    }
}

#[test]
fn more_places_than_fit_have_pages() {
    let mut h = desk(of(Size::Medium, Look::Dark), true, false);
    let backup = "backup: Doesn't say how full it is";
    assert!(h.query_by_label(backup).is_none());
    assert_eq!(click(&mut h, "Show more places"), []);
    assert!(h.query_by_label(backup).is_some());
    // The first one makes room, and is there again after the last page.
    let photos = "photos: 98% used, Full, only 310 MB free";
    assert!(h.query_by_label(photos).is_none());
    click(&mut h, "Show more places");
    assert!(h.query_by_label(photos).is_some());
}

#[test]
fn the_menu_changes_one_thing_at_a_time() {
    let o = of(Size::Medium, Look::Frosted);
    let choose = |label: &str| {
        let mut h = desk(o.clone(), true, true);
        click(&mut h, label)
    };
    let change = |set: fn(&mut Options)| {
        let mut new = o.clone();
        set(&mut new);
        [Action::Change(new)]
    };
    assert_eq!(choose("Large"), change(|o| o.size = Size::Large));
    assert_eq!(choose("Glass"), change(|o| o.look = Look::Glass));
    assert_eq!(choose("Bars"), change(|o| o.gauge = Gauge::Bars));
    assert_eq!(choose("Keep on top"), change(|o| o.pinned = true));
    assert_eq!(choose("Open Remotarium"), [Action::Open(None)]);
    assert_eq!(choose("Remove widget"), [Action::Close]);
    // With the keyboard: the second one, then none.
    let mut h = desk(o.clone(), true, true);
    for key in [egui::Key::ArrowDown, egui::Key::Enter] {
        h.key_press(key);
        h.step();
    }
    assert_eq!(did(&mut h), change(|o| o.size = Size::Small));
    let mut h = desk(o.clone(), true, true);
    h.key_press(egui::Key::Escape);
    assert_eq!(did(&mut h), []);
    assert!(!h.state().menu);
}

#[test]
fn the_small_size_can_show_any_place() {
    let mut h = desk(of(Size::Small, Look::Dark), true, true);
    let did = click(&mut h, "dropbox");
    let [Action::Change(o)] = &did[..] else {
        panic!("{did:?}");
    };
    let h = desk(o.clone(), true, false);
    assert!(h.query_by_label("dropbox: 21% used, 1.6 TB free").is_some());
}

#[test]
fn without_anything_to_show_it_says_what_to_do() {
    for size in [Size::Small, Size::Medium, Size::Large] {
        let mut h = desk(of(size, Look::Dark), true, false);
        h.state_mut().board.message = Some("Open Remotarium to finish setting it up");
        h.run_steps(3);
        assert_eq!(click(&mut h, "Open Remotarium"), [Action::Open(None)]);
    }
}

#[test]
fn it_is_turned_on_in_the_app() {
    let engine = Fake {
        remotes: true,
        huge: false,
    };
    let mut h = fake(Theme::Dark, engine, ready(), vec![]);
    until(&mut h, "places", |h| h.state().state.places.loaded);
    h.state_mut().state.screen = Screen::Dashboard;
    h.run_steps(3);
    h.get_by_label("Show this on the desktop").click();
    h.run_steps(3);
    let saved = |h: &common::Ui| Options::saved(&h.state().state.store);
    assert!(saved(&h).on);
    // Tests have no second window, so it is drawn inside of the first.
    let gdrive = "gdrive: 34% used, 9.8 GB free";
    until(&mut h, "the widget", |h| h.query_by_label(gdrive).is_some());
    h.get_by_label("Hide the desktop widget").click();
    h.run_steps(3);
    assert!(!saved(&h).on && h.query_by_label(gdrive).is_none());
    // Everything about it is in the settings, too.
    h.state_mut().state.screen = Screen::Settings;
    h.run_steps(3);
    h.get_by_label("Show the widget").click();
    h.run_steps(3);
    let mut o = saved(&h);
    assert!(o.on);
    for (label, set) in [
        ("Large", (|o| o.size = Size::Large) as fn(&mut Options)),
        ("Glass", |o| o.look = Look::Glass),
        ("Bars", |o| o.gauge = Gauge::Bars),
        ("Keep it above other windows", |o| o.pinned = true),
        ("Show the drives of this computer, too", |o| o.drives = true),
    ] {
        // Without the mouse, as the widget may be in front of it here.
        h.get_by_label(label).click_accesskit();
        h.run_steps(3);
        set(&mut o);
        assert_eq!(saved(&h), o, "{label}");
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "text looks a little different there")]
fn pictures() {
    let mut results = SnapshotResults::new();
    let mut shot = |h: &mut Test, name: &str| {
        results.add(h.try_snapshot(format!("widget_{name}")));
    };
    let sizes = [
        (Size::Small, "small"),
        (Size::Medium, "medium"),
        (Size::Large, "large"),
    ];
    for (size, name) in sizes {
        for (look, dark_paper, kind) in [
            (Look::Glass, true, "glass"),
            (Look::Glass, false, "glass_bright"),
            (Look::Dark, true, "dark"),
            (Look::Light, true, "light"),
        ] {
            let mut h = desk(of(size, look), dark_paper, false);
            shot(&mut h, &format!("{name}_{kind}"));
        }
        let mut o = of(size, Look::Dark);
        o.gauge = Gauge::Bars;
        shot(&mut desk(o, true, false), &format!("{name}_bars"));
    }
    // With fewer places, with more, and while the pointer is there.
    let mut h = desk(of(Size::Medium, Look::Glass), true, false);
    h.state_mut().board.rows.truncate(2);
    h.run_steps(3);
    shot(&mut h, "medium_two");
    for (gauge, name) in [
        (Gauge::Rings, "medium_one"),
        (Gauge::Bars, "medium_one_bars"),
    ] {
        let mut o = of(Size::Medium, Look::Dark);
        o.gauge = gauge;
        let mut h = desk(o, true, false);
        h.state_mut().board.rows.drain(..1);
        h.state_mut().board.rows.truncate(1);
        h.run_steps(60);
        shot(&mut h, name);
    }
    // Nothing goes on, and nothing is known.
    let mut h = desk(of(Size::Medium, Look::Dark), true, false);
    let board = &mut h.state_mut().board;
    board.rows.drain(..3);
    board.samples.clear();
    board.speeds = [0.0; 2];
    board.doing = vec![Doing {
        glyph: icon::CHECK,
        text: "Nothing is being transferred.".into(),
        more: String::new(),
    }];
    h.run_steps(3);
    shot(&mut h, "medium_idle");
    let mut h = desk(of(Size::Medium, Look::Dark), true, false);
    click(&mut h, "Show more places");
    h.state_mut().board.paused = true;
    h.state_mut().board.speeds = [0.0; 2];
    h.run_steps(60);
    shot(&mut h, "medium_pointed");
    let mut h = desk(of(Size::Medium, Look::Glass), true, true);
    shot(&mut h, "menu");
    let mut h = desk(of(Size::Medium, Look::Light), true, true);
    shot(&mut h, "menu_light");
    let mut h = desk(of(Size::Small, Look::Dark), true, false);
    h.state_mut().board.message = Some("Open Remotarium to finish setting it up");
    h.run_steps(3);
    shot(&mut h, "message");
}
