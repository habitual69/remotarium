//! The app without a window, shown somewhere else.
mod common;
use common::{Fake, fake, fake_app, ready};
use eframe::egui::{
    Event, Modifiers, MouseWheelUnit, RawInput, Rect, Theme, TouchPhase, Vec2, pos2, vec2,
};
use egui_kittest::Harness;
use remotarium_app::{
    peek::Found,
    remote::{
        stage::Stage,
        viewer::Viewer,
        wire::{Ask, Known, Picture},
    },
    state::Screen,
};
use std::time::{Duration, Instant};

const SIZE: Vec2 = vec2(1280.0, 800.0);

fn input(time: f64, events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), SIZE)),
        time: Some(time),
        focused: true,
        events,
        ..Default::default()
    }
}

struct Both {
    stage: Stage,
    there: Known,
    time: f64,
}

/// What one picture cost.
#[derive(Clone, Copy)]
struct Cost {
    bytes: usize,
    here: Duration,
    there: Duration,
}

impl Both {
    fn new(huge: bool) -> Self {
        let remotes = true;
        let stage = Stage::new(|ctx| {
            let all = Fake { remotes, huge };
            Ok::<_, ()>(fake_app(ctx, all, ready(), vec![]))
        });
        let mut both = Self {
            stage: stage.unwrap(),
            there: Known::default(),
            time: 0.0,
        };
        both.draw(vec![], true);
        both.rest();
        both
    }

    fn draw(&mut self, events: Vec<Event>, whole: bool) -> (Cost, Picture) {
        self.time += 1.0 / 60.0;
        let input = input(self.time, events);
        let sent = Ask::Input(Box::new(input)).send();
        let begun = Instant::now();
        let Ok(Ask::Input(input)) = Ask::receive(&sent) else {
            panic!("the input got lost");
        };
        let shown = self.stage.draw(*input, whole);
        let here = begun.elapsed();
        if whole {
            self.there = Known::default();
        }
        let begun = Instant::now();
        let (picture, mut textures, _) = self.there.receive(&shown.message).unwrap();
        let cost = Cost {
            bytes: shown.message.len(),
            here,
            there: begun.elapsed(),
        };
        textures.clear();
        (cost, picture)
    }

    /// Lets answers come in and movements end.
    fn rest(&mut self) {
        for _ in 0..90 {
            std::thread::sleep(Duration::from_millis(2));
            self.draw(vec![], false);
        }
    }
}

fn tell(what: &str, all: &[Cost]) {
    let mean = |f: &dyn Fn(&Cost) -> f64| all.iter().map(f).sum::<f64>() / all.len() as f64;
    let most = all.iter().map(|c| c.here + c.there).max().unwrap();
    println!(
        "{what:<34} {:>7.1} KB, {:>5.1} ms to draw and pack, {:>4.1} ms to unpack, at most {:.1} ms",
        mean(&|c| c.bytes as f64 / 1024.0),
        mean(&|c| c.here.as_secs_f64() * 1000.0),
        mean(&|c| c.there.as_secs_f64() * 1000.0),
        most.as_secs_f64() * 1000.0
    );
}

/// The same screens as in a window, down to every pixel.
#[test]
fn the_picture_is_exactly_the_same_there() {
    let all = || Fake {
        remotes: true,
        huge: false,
    };
    let now: jiff::ZonedDateTime = "2026-12-20T14:30:00[Europe/Tallinn]".parse().unwrap();
    let mut window = fake(Theme::Dark, all(), ready(), vec![]);
    window.state_mut().state.pretend_now = Some(now.clone());

    let stage = Stage::new(|ctx| {
        ctx.set_theme(Theme::Dark);
        let mut app = fake_app(ctx, all(), ready(), vec![]);
        app.state.mpv = Found::Missing(None);
        app.state.pretend_now = Some(now);
        Ok::<_, ()>(app)
    });
    let mut stage = stage.unwrap();
    let viewer = (Viewer::default(), Vec::<Vec<u8>>::new());
    let mut far = Harness::builder()
        .with_size(SIZE)
        .with_theme(Theme::Dark)
        .build_ui_state(
            |ui, (viewer, arrived)| {
                for message in arrived.drain(..) {
                    viewer.receive(ui.ctx(), &message).unwrap();
                }
                viewer.paint(ui, None);
            },
            viewer,
        );
    let mut time = 0.0;
    for screen in [
        Screen::Dashboard,
        Screen::Files,
        Screen::Remotes,
        Screen::Tools,
        Screen::Settings,
    ] {
        window.state_mut().state.screen = screen;
        stage.app.state.screen = screen;
        for i in 0..40 {
            std::thread::sleep(Duration::from_millis(3));
            window.step();
            time += 0.25;
            // Somebody who comes in the middle gets everything as well.
            let whole = time < 0.3 || screen == Screen::Tools && i == 39;
            let shown = stage.draw(input(time, vec![]), whole);
            if whole {
                far.state_mut().0 = Viewer::default();
            }
            far.state_mut().1.push(shown.message);
            far.step();
        }
        let (here, there) = (window.render().unwrap(), far.render().unwrap());
        assert_eq!(here.dimensions(), there.dimensions());
        let differs = |(a, b): &(&u8, &u8)| a.abs_diff(**b) > 1;
        let wrong = here.as_raw().iter().zip(there.as_raw()).filter(differs);
        let wrong = wrong.count();
        if wrong > 0 {
            let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
            here.save(dir.join("here.png")).unwrap();
            there.save(dir.join("there.png")).unwrap();
            panic!(
                "{screen:?} differs in {wrong} values, see {}",
                dir.display()
            );
        }
    }
}

/// Prints how much is sent, and how long it takes.
/// `cargo test --release -p rt-app --test remote measure -- --ignored --nocapture`
#[test]
#[ignore = "only prints numbers"]
fn measure() {
    let mut b = Both::new(true);
    for screen in [Screen::Dashboard, Screen::Files, Screen::Settings] {
        b.stage.app.state.screen = screen;
        tell(
            &format!("{screen:?}: page moves in"),
            &frames(&mut b, 20, |_| vec![]),
        );
        b.rest();
        tell(
            "  first picture for somebody new",
            &[b.draw(vec![], true).0],
        );
        tell("  nothing happens", &frames(&mut b, 20, |_| vec![]));
        let over = |i: usize| vec![Event::PointerMoved(pos2(300.0, 150.0 + 8.0 * i as f32))];
        tell("  mouse moves", &frames(&mut b, 60, over));
        let scroll = |_: usize| {
            vec![Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                source: egui::MouseWheelSource::Wheel,
                delta: vec2(0.0, -37.0),
                phase: TouchPhase::Move,
                modifiers: Modifiers::NONE,
            }]
        };
        tell("  scrolling", &frames(&mut b, 60, scroll));
    }
}

fn frames(b: &mut Both, count: usize, events: impl Fn(usize) -> Vec<Event>) -> Vec<Cost> {
    (0..count).map(|i| b.draw(events(i), false).0).collect()
}
