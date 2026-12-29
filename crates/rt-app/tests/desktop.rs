//! Tray, quitting and the single instance. Nothing here touches the real desktop.
mod common;
use common::{Real, Ui, until};
use egui_kittest::kittest::Queryable;
use remotarium_app::{
    desktop::instance::{Claim, Instance, claim, claim_within},
    dialogs::Dialog,
    state::State,
};
use rt_core::{
    jobs::{Consent, JobKind, JobSpec},
    location::Location,
    mounts::{MountSpec, MountState, Mounts, Preset, Target, folder},
};
use std::{
    io::Write,
    net::TcpStream,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::Duration,
};

fn first(data: &Path) -> Instance {
    match claim(data).unwrap() {
        Claim::First(i) => i,
        Claim::Second { .. } => panic!("something else holds the lock"),
    }
}

#[test]
fn a_second_start_shows_the_first() {
    let dir = tempfile::tempdir().unwrap();
    // Left behind by one that crashed.
    std::fs::write(dir.path().join("lock"), "").unwrap();
    std::fs::write(dir.path().join("instance"), "1 old").unwrap();
    let shown = Arc::new(AtomicU32::new(0));
    let count = shown.clone();
    first(dir.path()).serve(move || {
        count.fetch_add(1, Relaxed);
        true
    });

    // Another program that only found the port.
    let contact = std::fs::read_to_string(dir.path().join("instance")).unwrap();
    let port: u16 = contact.split(' ').next().unwrap().parse().unwrap();
    let mut stranger = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stranger.write_all(&[b'0'; 48]).unwrap();

    let second = claim(dir.path()).unwrap();
    assert!(matches!(second, Claim::Second { shown: true }));
    assert_eq!(shown.load(Relaxed), 1);
}

#[test]
fn the_lock_ends_with_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let one = first(dir.path());
    // It holds the lock but does not answer yet.
    assert!(matches!(
        claim_within(dir.path(), Duration::ZERO).unwrap(),
        Claim::Second { shown: false }
    ));
    drop(one);
    drop(first(dir.path()));
}

#[test]
fn a_start_waits_for_one_that_is_quitting() {
    let dir = tempfile::tempdir().unwrap();
    let one = first(dir.path());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        drop(one);
    });
    drop(first(dir.path()));
}

#[test]
fn one_that_is_quitting_shows_no_window() {
    let dir = tempfile::tempdir().unwrap();
    first(dir.path()).serve(|| false);
    let second = claim_within(dir.path(), Duration::ZERO).unwrap();
    assert!(matches!(second, Claim::Second { shown: false }));
}

fn open(env: &Real) -> Ui {
    std::fs::create_dir_all(env.path("cloud")).unwrap();
    let mut h = env.app();
    until(&mut h, "rclone", |h| h.state().state.places.loaded);
    h
}
fn sees(h: &Ui, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}
fn press(h: &mut Ui, label: &str) {
    h.get_all_by_label(label).last().unwrap().click();
    h.run_steps(6);
}

#[test]
fn closing_hides_only_if_there_is_a_tray() {
    let env = Real::new("");
    let mut h = open(&env);
    let s: &mut State = &mut h.state_mut().state;
    s.desktop.tray = true;
    s.window_closed();
    h.run_steps(3);
    // The first time, it says so.
    press(&mut h, "Close the window");
    let s = &mut h.state_mut().state;
    assert!(s.hidden && !s.leaving);
    s.show_window();
    s.window_closed();
    assert!(s.hidden && s.dialog.is_none());

    s.desktop.tray = false;
    s.show_window();
    s.window_closed();
    until(&mut h, "the end", |h| h.state().state.quitting);
}

// macOS has its own.
#[cfg(not(target_os = "macos"))]
#[test]
fn our_own_title_bar_controls_the_window() {
    use eframe::egui::{self, ViewportCommand as C};
    let env = Real::new("");
    let mut h = open(&env);
    fn frames(h: &mut Ui) -> Vec<C> {
        let mut all = vec![];
        for _ in 0..3 {
            h.step();
            let out = &h.output().viewport_output[&egui::ViewportId::ROOT];
            all.extend(out.commands.iter().cloned());
        }
        all
    }
    fn sent(h: &mut Ui, label: &str) -> Vec<C> {
        h.get_by_label(label).click();
        frames(h)
    }
    let press = |at, pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // Also while a question is open, as with the system's own title bar.
    for dialog in [false, true] {
        if dialog {
            h.state_mut().state.show(Dialog::Stay);
            h.run_steps(6);
        }
        assert!(sent(&mut h, "Minimize").contains(&C::Minimized(true)));
        assert!(sent(&mut h, "Maximize").contains(&C::Maximized(true)));
        for (at, way) in [
            (egui::pos2(400.0, 18.0), C::StartDrag),
            (
                egui::pos2(1.0, 400.0),
                C::BeginResize(egui::ResizeDirection::West),
            ),
        ] {
            h.hover_at(at);
            h.step();
            h.event(press(at, true));
            let mut all = frames(&mut h);
            h.hover_at(at + egui::vec2(20.0, 5.0));
            all.extend(frames(&mut h));
            h.event(press(at, false));
            h.step();
            assert!(all.contains(&way), "{way:?}, dialog: {dialog}");
        }
        // The same as the system's button, so the tray and the questions still work.
        assert!(sent(&mut h, "Close window").contains(&C::Close));
    }
}

#[test]
fn only_those_who_look_away_are_told() {
    let env = Real::new("");
    env.file("a/f.txt", "x");
    let mut h = open(&env);
    let told = Arc::new(Mutex::new(vec![]));
    let list = told.clone();
    let note = move |title: &str, body: &str| list.lock().unwrap().push(format!("{title}: {body}"));
    h.state_mut().state.desktop.notify = Some(Box::new(note));
    for hidden in [false, true] {
        let s = &mut h.state_mut().state;
        s.hidden = hidden;
        let place = |p: &str| Location::local(&env.path(p));
        let mut spec = JobSpec::new(JobKind::Copy, place("a"), vec![], place("cloud"));
        spec.whole = true;
        s.submit(spec, Consent::Unchecked, None);
        let n = usize::from(hidden) + 1;
        until(&mut h, "the copy", |h| {
            let jobs = h.state().state.core().unwrap().jobs.jobs();
            jobs.len() == n && jobs.iter().all(|j| j.state.is_finished())
        });
    }
    assert_eq!(*told.lock().unwrap(), ["Finished: Copy everything in a"]);
}

/// Two apps at once could choose the same drive letter.
static TURN: Mutex<()> = Mutex::new(());

/// Shows the folder `cloud` as a drive.
fn mount(env: &Real, h: &mut Ui, mounts: &Mounts) {
    let id = mounts
        .save(MountSpec {
            id: 0,
            from: Location::local(&env.path("cloud")),
            target: Target::Auto,
            preset: Preset::Edit,
            read_only: false,
            at_start: false,
        })
        .unwrap();
    let m = mounts.clone();
    h.state().state.tasks.run(async move {
        m.mount(id).await;
        |_: &mut State| {}
    });
    until(h, "the drive", |_| mounts.list()[0].state.is_on());
}

#[test]
fn quitting_waits_for_uploads_and_leaves_no_drive() {
    let base = std::env::var("ProgramFiles(x86)").unwrap_or_default();
    if !Path::new(&base).join("WinFsp/bin").exists() {
        return println!("SKIPPED: there is no mount driver");
    }
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let env = Real::new("");
    let mut h = open(&env);
    let mounts = h.state().state.core().unwrap().mounts.clone();
    mount(&env, &mut h, &mounts);
    let root = folder(mounts.list()[0].state.at().unwrap());
    std::fs::write(root.join("f.txt"), "written").unwrap();

    h.state_mut().state.ask_quit();
    until(&mut h, "the question", |h| sees(h, "1 file that you saved"));
    assert!(!env.path("cloud/f.txt").exists());
    press(&mut h, "Quit when finished");
    assert!(sees(&h, "quits when everything is finished"));
    until(&mut h, "the end", |h| h.state().state.quitting);
    assert!(env.path("cloud/f.txt").exists());
    assert!(std::fs::read_dir(&root).is_err());
}

#[test]
fn quitting_during_a_transfer_asks() {
    let env = Real::new("");
    let mut h = open(&env);
    let s = &mut h.state_mut().state;
    s.changing = 1;
    s.ask_quit();
    until(&mut h, "the question", |h| {
        matches!(
            h.state().state.dialog,
            Some(Dialog::Quit {
                transfers: true,
                ..
            })
        )
    });
    press(&mut h, "Cancel");
    std::thread::sleep(Duration::from_millis(50));
    h.run_steps(3);
    assert!(!h.state().state.leaving);
}

/// The first time the window closes, people can also choose to quit. That asks as well.
#[test]
fn quitting_from_the_first_close_asks_too() {
    let env = Real::new("");
    let mut h = open(&env);
    let s = &mut h.state_mut().state;
    s.changing = 1;
    s.show(remotarium_app::dialogs::Dialog::Stay);
    h.run_steps(6);
    press(&mut h, "Quit");
    until(&mut h, "the question", |h| sees(h, "Quit before this"));
    h.state_mut().state.changing = 0;
}

#[test]
fn quitting_while_rclone_restarts_asks() {
    let base = std::env::var("ProgramFiles(x86)").unwrap_or_default();
    if !Path::new(&base).join("WinFsp/bin").exists() {
        return println!("SKIPPED: there is no mount driver");
    }
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let env = Real::new("");
    let mut h = open(&env);
    let core = h.state().state.core().unwrap().clone();
    mount(&env, &mut h, &core.mounts);
    let root = folder(core.mounts.list()[0].state.at().unwrap());
    std::fs::write(root.join("f.txt"), "written").unwrap();
    let client = core.client.clone();
    h.state().state.tasks.run(async move {
        let _ = client.quit().await;
        |_: &mut State| {}
    });
    until(&mut h, "the loss", |_| {
        core.mounts.list()[0].state == MountState::Mounting
    });
    h.state_mut().state.ask_quit();
    until(&mut h, "the question", |h| {
        assert!(!h.state().state.leaving, "it quit without a word");
        sees(h, "can't tell whether everything")
    });
}
