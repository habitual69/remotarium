//! Whole tasks, done by clicking and typing, against the real rclone.
mod common;
use common::{Real, Ui, until};
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::kittest::Queryable;
use remotarium_app::{
    pane::{Listing, Side},
    state::Screen,
};
use rt_core::{
    daemon::DaemonState,
    jobs::{Consent, JobKind, JobSpec, JobState},
    location::Location,
    safety::{Action, Item},
};

use std::time::{Duration, Instant};

/// rclone always signs in through the same port, so only one test can at a time.
static SIGN_IN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The app with `left` and `right` of the test folder open.
fn open(env: &Real) -> Ui {
    for side in ["left", "right"] {
        std::fs::create_dir_all(env.path(side)).unwrap();
    }
    let mut h = env.app();
    until(&mut h, "start", |h| h.state().state.places.loaded);
    for (side, name) in [(Side::Left, "left"), (Side::Right, "right")] {
        let at = Location::local(&env.path(name));
        h.state_mut().state.open(side, Some(at));
    }
    settle(&mut h);
    h
}
fn settle(h: &mut Ui) {
    until(h, "folders", |h| {
        let s = &h.state().state;
        [Side::Left, Side::Right]
            .iter()
            .all(|&p| s.pane(p).tab().listing != Listing::Loading)
    });
}
fn names(h: &Ui, side: Side) -> Vec<String> {
    let t = h.state().state.pane(side).tab();
    t.shown
        .iter()
        .map(|&i| t.rows[i].entry.name.clone())
        .collect()
}
fn sees(h: &Ui, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}
/// Dialog buttons come last, after those behind it.
fn press(h: &mut Ui, label: &str) {
    h.get_all_by_label(label).last().unwrap().click();
    // A dialog needs some frames to find its place.
    h.run_steps(6);
}

#[test]
fn f5_copies_to_other_pane() {
    let env = Real::new("");
    env.file("left/Trip é/a #1.txt", "hello");
    let mut h = open(&env);
    h.get_by_label("Trip é").click();
    h.step();
    h.key_press(Key::F5);
    until(&mut h, "the copy to appear", |h| {
        names(h, Side::Right) == ["Trip é"]
    });
    assert!(env.path("right/Trip é/a #1.txt").exists() && env.path("left/Trip é").exists());

    // Tab switches panes, Enter opens, Backspace goes back up.
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert_eq!(h.state().state.active, Side::Right);
    h.key_press(Key::ArrowDown);
    h.key_press(Key::Enter);
    until(&mut h, "the folder", |h| {
        names(h, Side::Right) == ["a #1.txt"]
    });
    h.key_press(Key::Backspace);
    until(&mut h, "the parent", |h| {
        names(h, Side::Right) == ["Trip é"]
    });
}

#[test]
fn replacing_a_file_asks_first() {
    let env = Real::new("");
    env.file("left/f.txt", "new text");
    env.file("right/f.txt", "old");
    let mut h = open(&env);
    h.get_all_by_label("f.txt").next().unwrap().click();
    h.step();
    h.key_press(Key::F5);
    until(&mut h, "the question", |h| {
        sees(h, "1 file already there with different contents")
    });
    assert_eq!(
        std::fs::read_to_string(env.path("right/f.txt")).unwrap(),
        "old"
    );
    h.get_by_label("Keep them and leave these files where they are")
        .click();
    h.step();
    press(&mut h, "Copy");
    until(&mut h, "the job", |h| {
        let core = h.state().state.core().unwrap();
        core.jobs
            .jobs()
            .first()
            .is_some_and(|j| j.state.is_finished())
    });
    assert_eq!(
        std::fs::read_to_string(env.path("right/f.txt")).unwrap(),
        "old"
    );
}

/// Drags what has this label to a place on the screen, with keys held down at the end.
fn drag(h: &mut Ui, label: &str, to: egui::Pos2, keys: Modifiers) {
    let from = h.get_all_by_label(label).next().unwrap().rect().center();
    h.drag_at(from);
    h.step();
    for i in 1..=10 {
        h.hover_at(from + (to - from) * (i as f32 / 10.0));
        h.step();
    }
    h.event(egui::Event::ModifiersChanged(keys));
    h.step();
    h.drop_at(to);
    h.step();
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
}
/// An empty spot in the list of this pane.
fn spot(h: &Ui, side: Side) -> egui::Pos2 {
    let width = h.ctx.content_rect().width();
    egui::pos2(width * if side == Side::Left { 0.3 } else { 0.7 }, 480.0)
}
/// `box:` is the folder `right`, but another drive to the app.
fn two_drives() -> (Real, Ui) {
    let env = Real::new("");
    let root = env.path("right").to_string_lossy().replace('\\', "/");
    let config = format!("[box]\ntype = alias\nremote = {root}\n");
    std::fs::write(env.path("rclone.conf"), config).unwrap();
    env.file("left/f.txt", "x");
    env.file("left/Sub/old.txt", "x");
    env.file("right/Trip/old.txt", "x");
    let mut h = open(&env);
    let at = Some(Location::remote("box"));
    h.state_mut().state.open(Side::Right, at);
    until(&mut h, "both", |h| {
        names(h, Side::Left) == ["Sub", "f.txt"] && names(h, Side::Right) == ["Trip"]
    });
    (env, h)
}

#[test]
fn dragging_within_a_drive_moves() {
    let env = Real::new("");
    env.file("left/f.txt", "x");
    env.file("left/g.txt", "x");
    env.file("left/Sub/old.txt", "x");
    let mut h = open(&env);
    // Onto a folder in the same list.
    let sub = h.get_by_label("Sub").rect().center();
    drag(&mut h, "f.txt", sub, Modifiers::NONE);
    until(&mut h, "the move", |h| {
        names(h, Side::Left) == ["Sub", "g.txt"]
    });
    assert!(env.path("left/Sub/f.txt").exists());
    // Into the other pane, which shows the same drive.
    let to = spot(&h, Side::Right);
    drag(&mut h, "g.txt", to, Modifiers::NONE);
    until(&mut h, "the other move", |h| {
        names(h, Side::Right) == ["g.txt"] && names(h, Side::Left) == ["Sub"]
    });
    assert!(!env.path("left/g.txt").exists());
    // With Ctrl it is a copy.
    let sub = h.get_by_label("Sub").rect().center();
    drag(&mut h, "g.txt", sub, Modifiers::COMMAND);
    let copy = env.path("left/Sub/g.txt");
    until(&mut h, "the copy", |_| copy.exists());
    assert!(env.path("right/g.txt").exists());
}

#[test]
fn dragging_to_another_drive_copies_and_shift_moves() {
    let (env, mut h) = two_drives();
    let to = spot(&h, Side::Right);
    drag(&mut h, "f.txt", to, Modifiers::NONE);
    until(&mut h, "the copy", |h| {
        names(h, Side::Right) == ["Trip", "f.txt"]
    });
    assert!(env.path("left/f.txt").exists());
    // Into a folder there.
    let trip = h.get_by_label("Trip").rect().center();
    drag(&mut h, "f.txt", trip, Modifiers::SHIFT);
    until(&mut h, "the move", |h| names(h, Side::Left) == ["Sub"]);
    assert!(env.path("right/Trip/f.txt").exists());
}

#[test]
fn dragging_asks_before_it_replaces_and_never_into_itself() {
    let env = Real::new("");
    env.file("left/f.txt", "new");
    env.file("left/Sub/f.txt", "older");
    let mut h = open(&env);
    let sub = h.get_by_label("Sub").rect().center();
    drag(&mut h, "Sub", sub + egui::vec2(20.0, 3.0), Modifiers::NONE);
    let own = spot(&h, Side::Left);
    drag(&mut h, "Sub", own, Modifiers::SHIFT);
    assert!(h.state().state.dialog.is_none());
    drag(&mut h, "f.txt", sub, Modifiers::NONE);
    until(&mut h, "the question", |h| sees(h, "Replace them"));
    let text = std::fs::read_to_string(env.path("left/Sub/f.txt")).unwrap();
    assert_eq!(
        (text.as_str(), env.path("left/f.txt").exists()),
        ("older", true)
    );
}

#[test]
fn list_error_shows_message_and_retry() {
    let env = Real::new("");
    let mut h = open(&env);
    let missing = Location::local(&env.path("later"));
    h.state_mut().state.open(Side::Left, Some(missing));
    until(&mut h, "the message", |h| {
        sees(h, "This folder could not be opened")
    });
    assert!(sees(&h, "It is no longer there."));
    env.file("later/x.txt", "");
    press(&mut h, "Try again");
    until(&mut h, "the folder", |h| names(h, Side::Left) == ["x.txt"]);
}

/// Like a computer without a network: nobody answers until the server starts.
#[test]
fn a_folder_opens_by_itself_once_it_can_be_reached() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = free.local_addr().unwrap().to_string();
    drop(free);
    let env = Real::new(&format!(
        "[far]\ntype = webdav\nvendor = other\nurl = http://{at}\n"
    ));
    env.file("far/x.txt", "");
    let mut h = open(&env);
    let returns = h.state().state.core().unwrap().network.returns();
    let far = Some(Location::remote("far"));
    h.state_mut().state.open(Side::Left, far);
    let begun = Instant::now();
    let slow = |h: &mut Ui, what: &str, ok: &dyn Fn(&Ui) -> bool| {
        while !ok(h) {
            assert!(begun.elapsed() < Duration::from_secs(90), "never {what}");
            std::thread::sleep(Duration::from_millis(20));
            h.step();
        }
    };
    slow(&mut h, "the message", &|h| {
        sees(h, "opens by itself as soon as there is a connection")
    });
    let mut server = std::process::Command::new(common::rclone())
        .args(["serve", "webdav", "--addr", &at])
        .arg(env.path("far"))
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    slow(&mut h, "the folder", &|h| names(h, Side::Left) == ["x.txt"]);
    // Everything else was told, too.
    slow(&mut h, "the news", &|_| returns.borrow().count > 0);
    server.kill().unwrap();
    server.wait().unwrap();
}

#[test]
fn folders_are_created_renamed_and_deleted() {
    let env = Real::new("");
    env.file("left/taken.txt", "keep");
    let mut h = open(&env);
    let name_box = |h: &Ui| {
        h.query_all_by_role(eframe::egui::accesskit::Role::TextInput)
            .last()
            .is_some()
    };

    h.key_press(Key::F7);
    until(&mut h, "the box", |h| name_box(h));
    h.event(eframe::egui::Event::Text("Trip".into()));
    h.step();
    h.key_press(Key::Enter);
    until(&mut h, "the folder", |h| {
        names(h, Side::Left) == ["Trip", "taken.txt"]
    });

    // It is selected already, so it can be renamed at once.
    h.key_press(Key::F2);
    until(&mut h, "the box", |h| name_box(h));
    h.event(eframe::egui::Event::Text("taken.txt".into()));
    h.step();
    h.key_press(Key::Enter);
    until(&mut h, "the refusal", |h| sees(h, "already exists here"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    h.event(eframe::egui::Event::Text("Goa".into()));
    h.step();
    press(&mut h, "Rename");
    until(&mut h, "the new name", |h| {
        names(h, Side::Left) == ["Goa", "taken.txt"]
    });

    h.key_press(Key::Delete);
    until(&mut h, "the count", |h| sees(h, "0 files, 0 B"));
    assert!(env.path("left/Goa").exists());
    press(&mut h, "Delete");
    until(&mut h, "it to go", |h| {
        names(h, Side::Left) == ["taken.txt"]
    });
    assert!(!env.path("left/Goa").exists());
}

#[test]
fn sync_shows_deletions_before_doing_them() {
    let env = Real::new("");
    env.file("left/new.txt", "x");
    env.file("right/only here.txt", "x");
    let mut h = open(&env);
    h.state_mut().state.sync(Side::Left, JobKind::Sync);
    until(&mut h, "the preview", |h| sees(h, "Deleted 1"));
    assert!(env.path("right/only here.txt").exists());
    press(&mut h, "Sync");
    until(&mut h, "the sync", |h| names(h, Side::Right) == ["new.txt"]);
}

#[test]
fn a_remote_is_added_and_opened() {
    let env = Real::new("");
    env.file("cloud/hi.txt", "x");
    let mut h = open(&env);
    h.state_mut().state.screen = Screen::Remotes;
    h.run_steps(3);
    press(&mut h, "Add a remote");
    until(&mut h, "providers", |h| {
        h.query_by_label("Alias for an existing remote").is_some()
    });
    h.get_by_label("Alias for an existing remote").click();
    h.run_steps(3);

    // Leaving out a required value says so and changes nothing.
    press(&mut h, "Add remote");
    assert!(sees(&h, "Enter the remote"));
    h.get_by_label("Remote").focus();
    h.step();
    let path = env.path("cloud").to_string_lossy().replace('\\', "/");
    h.event(eframe::egui::Event::Text(path));
    h.step();
    press(&mut h, "Add remote");
    until(&mut h, "its files", |h| {
        h.state().state.screen == Screen::Files && names(h, Side::Left) == ["hi.txt"]
    });
    assert!(env.config().contains("[alias]"));
}

fn start_sign_in(h: &mut Ui) {
    h.state_mut().state.screen = Screen::Remotes;
    h.run_steps(3);
    press(h, "Add a remote");
    until(h, "providers", |h| h.query_by_label("Dropbox").is_some());
    h.get_by_label("Dropbox").click();
    h.run_steps(3);
    press(h, "Continue to sign in");
    until(h, "the page", |h| sees(h, "Open the page again"));
}

#[test]
fn a_second_add_returns_to_the_first() {
    let _turn = SIGN_IN.lock().unwrap_or_else(|e| e.into_inner());
    let env = Real::new("");
    let mut h = open(&env);
    start_sign_in(&mut h);
    h.state_mut().state.screen = Screen::Files;
    h.state_mut().state.open(Side::Left, None);
    h.run_steps(3);
    press(&mut h, "Add a remote");
    assert!(sees(&h, "Open the page again"));
    press(&mut h, "Cancel");
    until(&mut h, "the clean-up", |_| {
        !env.config().contains("[dropbox]")
    });
}

#[test]
fn files_dropped_from_two_folders_are_both_copied() {
    let env = Real::new("");
    env.file("one/a.pdf", "a");
    env.file("two/b.pdf", "b");
    let mut h = open(&env);
    let paths = ["one/a.pdf", "gone.pdf", "two/b.pdf"].map(|p| env.path(p));
    h.state_mut().state.dropped(Side::Right, paths.into());
    until(&mut h, "the warning", |h| {
        sees(h, "1 dropped item can't be read")
    });
    press(&mut h, "Close");
    for name in ["a.pdf", "b.pdf"] {
        until(&mut h, "the question", |h| {
            sees(h, &format!("Copy {name}?")) && sees(h, "Nothing at the destination")
        });
        press(&mut h, "Copy");
    }
    until(&mut h, "both", |h| {
        names(h, Side::Right) == ["a.pdf", "b.pdf"]
    });
}

#[test]
fn retrying_asks_about_files_that_appeared() {
    let env = Real::new("");
    env.file("left/f.txt", "from here");
    env.file("right/f.txt", "made since");
    let mut h = open(&env);
    let spec = JobSpec::new(
        JobKind::Copy,
        Location::local(&env.path("left")),
        vec![Item {
            name: "f.txt".into(),
            is_dir: false,
            size: 9,
        }],
        Location::local(&env.path("right")),
    );
    // As if the file appeared while the job was waiting.
    h.state_mut()
        .state
        .submit(spec, Consent::NOTHING_REPLACED, None);
    let jobs = h.state().state.core().unwrap().jobs.clone();
    until(&mut h, "it to stop", |_| {
        jobs.jobs()
            .first()
            .is_some_and(|j| j.state == JobState::Failed)
    });
    let read = || std::fs::read_to_string(env.path("right/f.txt")).unwrap();
    assert_eq!(read(), "made since");
    h.state_mut().state.screen = Screen::Transfers;
    h.run_steps(3);
    press(&mut h, "Retry");
    until(&mut h, "the question", |h| sees(h, "1 file already there"));
    press(&mut h, "Copy");
    until(&mut h, "the copy", |_| {
        jobs.jobs()[0].state == JobState::Succeeded
    });
    assert_eq!((read().as_str(), jobs.jobs().len()), ("from here", 1));
}

#[test]
fn a_running_delete_counts_as_work() {
    let env = Real::new("");
    env.file("left/f.txt", "x");
    let mut h = open(&env);
    h.get_by_label("f.txt").click();
    h.step();
    h.key_press(Key::Delete);
    until(&mut h, "the count", |h| sees(h, "1 file, 1 B"));
    assert!(!h.state().state.is_busy());
    let action = Action::Delete {
        from: Location::local(&env.path("left")),
        items: vec![Item {
            name: "f.txt".into(),
            is_dir: false,
            size: 1,
        }],
        everything: false,
    };
    h.state_mut().state.delete(action.approve("").unwrap());
    assert!(h.state().state.is_busy());
    until(&mut h, "the end", |h| !h.state().state.is_busy());
}

#[test]
fn abandoning_sign_in_leaves_no_remote() {
    let _turn = SIGN_IN.lock().unwrap_or_else(|e| e.into_inner());
    let env = Real::new("");
    let mut h = open(&env);
    start_sign_in(&mut h);
    assert!(env.config().contains("[dropbox]"));
    press(&mut h, "Cancel");
    until(&mut h, "the clean-up", |_| {
        !env.config().contains("[dropbox]")
    });
}

#[test]
fn an_encrypted_config_is_unlocked() {
    let _turn = SIGN_IN.lock().unwrap_or_else(|e| e.into_inner());
    let env = Real::new("[al]\ntype = alias\nremote = /\n");
    let rclone = std::env::var_os("RCLONE_BIN").unwrap_or("rclone".into());
    let echo = if cfg!(windows) {
        "cmd /c echo right"
    } else {
        "echo right"
    };
    let done = std::process::Command::new(rclone)
        .args(["config", "encryption", "set", "--config"])
        .arg(env.path("rclone.conf"))
        .env("RCLONE_PASSWORD_COMMAND", echo)
        .output()
        .unwrap();
    assert!(done.status.success());

    let mut h = env.app();
    until(&mut h, "the question", |h| {
        sees(h, "Unlock your rclone settings")
    });
    assert!(sees(&h, "Remember it on this computer"));
    h.state_mut().state.remember_password = true;
    for word in ["wrong", "right"] {
        h.event(eframe::egui::Event::Text(word.into()));
        h.step();
        h.key_press(Key::Enter);
        if word == "wrong" {
            until(&mut h, "the refusal", |h| {
                sees(h, "That password is not right")
            });
        }
    }
    until(&mut h, "the remote", |h| {
        h.state()
            .state
            .places
            .remotes
            .iter()
            .any(|r| r.name == "al")
    });

    // Whatever starts its own rclone must know the password too.
    env.file("left/new.txt", "x");
    std::fs::create_dir_all(env.path("right")).unwrap();
    for (side, name) in [(Side::Left, "left"), (Side::Right, "right")] {
        let at = Location::local(&env.path(name));
        h.state_mut().state.open(side, Some(at));
    }
    settle(&mut h);
    h.state_mut().state.sync(Side::Left, JobKind::Sync);
    until(&mut h, "the preview", |h| sees(h, "1 new file"));
    press(&mut h, "Cancel");
    start_sign_in(&mut h);
    press(&mut h, "Cancel");

    // A new start finds the remembered password.
    let program = std::env::var_os("RCLONE_BIN").unwrap_or("rclone".into());
    until(&mut h, "the password", |h| {
        h.state().state.remembers_password()
    });
    let s = &mut h.state_mut().state;
    s.store
        .set_setting("rclone_path", program.to_str())
        .unwrap();
    s.use_config(Some(env.path("rclone.conf")));
    let has_remote = |h: &Ui| {
        h.state()
            .state
            .places
            .remotes
            .iter()
            .any(|r| r.name == "al")
    };
    until(&mut h, "the remote again", has_remote);

    // And no longer once it is forgotten.
    h.state_mut().state.keep_password(false);
    until(&mut h, "it to be gone", |h| {
        !h.state().state.remembers_password()
    });
    h.state_mut().state.locate();
    until(&mut h, "the question again", |h| {
        sees(h, "Unlock your rclone settings")
    });
}

#[test]
fn remotes_of_another_config_never_come_late() {
    let env = Real::new("[old]\ntype = alias\nremote = /\n");
    std::fs::write(env.path("other.conf"), "[new]\ntype = alias\nremote = /\n").unwrap();
    let mut h = open(&env);
    let program = std::env::var_os("RCLONE_BIN").unwrap_or("rclone".into());
    let s = &mut h.state_mut().state;
    s.store
        .set_setting("rclone_path", program.to_str())
        .unwrap();
    // Its answer is still under way when the engine changes.
    s.load_places();
    s.use_config(Some(env.path("other.conf")));
    until(&mut h, "the remotes", |h| h.state().state.places.loaded);
    let names = |h: &Ui| -> Vec<String> {
        let all = &h.state().state.places.remotes;
        all.iter().map(|r| r.name.clone()).collect()
    };
    assert_eq!(names(&h), ["new"]);
}

#[test]
fn a_proxy_is_saved_without_its_login() {
    let env = Real::new("");
    let mut h = open(&env);
    let program = std::env::var_os("RCLONE_BIN").unwrap_or("rclone".into());
    let s = &mut h.state_mut().state;
    s.store
        .set_setting("rclone_path", program.to_str())
        .unwrap();
    s.store
        .set_setting("config_path", env.path("rclone.conf").to_str())
        .unwrap();
    s.screen = Screen::Settings;
    h.run_steps(3);
    let mut enter = |label: &str, text: &str| {
        h.get_by_label(label).scroll_to_me();
        h.run_steps(3);
        h.get_by_label(label).click();
        h.run_steps(2);
        h.event(eframe::egui::Event::Text(text.into()));
        h.run_steps(2);
    };
    enter("Address", "proxy.example:8080");
    enter("User name", "me");
    enter("Password", "hidden");
    assert!(sees(&h, "Start the address with http://"));
    h.get_by_label("Address").click();
    h.run_steps(2);
    h.key_press(Key::Home);
    h.event(eframe::egui::Event::Text("http://".into()));
    h.run_steps(3);
    press(&mut h, "Save proxy");
    until(&mut h, "rclone with a proxy", |h| {
        let s = &h.state().state;
        let env = s.core().map(|c| c.rclone.env.clone()).unwrap_or_default();
        env.iter()
            .any(|(_, v)| v == "http://me:hidden@proxy.example:8080")
            && s.daemon_state()
                .is_some_and(|d| matches!(d, DaemonState::Ready { .. }))
    });
    let s = &h.state().state;
    let saved = s.store.setting("proxy").unwrap().unwrap();
    assert!(saved.contains("proxy.example") && !saved.contains("hidden"));
}

#[test]
fn closing_the_app_leaves_no_rclone_running() {
    let env = Real::new("");
    let h = open(&env);
    let daemon = h.state().state.core().unwrap().daemon.clone().unwrap();
    assert!(daemon.pid().is_some());
    drop(h);
    assert_eq!(daemon.pid(), None);
}

/// Replaces what is in the field with this label.
fn enter(h: &mut Ui, label: &str, text: &str) {
    h.get_by_label(label).scroll_to_me();
    // Scrolling is animated.
    h.run_steps(30);
    h.get_by_label(label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text(text.into()));
    h.run_steps(3);
}

#[test]
fn options_apply_to_a_copy() {
    let env = Real::new("");
    for f in ["a.jpg", "b.tmp", "deep/c.jpg"] {
        env.file(&format!("left/Trip/{f}"), "x");
    }
    env.file("right/Trip/a.jpg", "older text");
    let mut h = open(&env);
    h.get_all_by_label("Trip").next().unwrap().click();
    h.step();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F5);
    until(&mut h, "the question", |h| sees(h, "1 file already there"));
    press(&mut h, "More options");
    enter(&mut h, "Skip files like", "*.tmp");
    enter(&mut h, "Other rclone options", "--max-dept=1");
    press(&mut h, "Copy");
    until(&mut h, "the refusal", |h| {
        sees(h, "can't do this with these options")
    });
    enter(&mut h, "Other rclone options", "--max-depth=1");
    press(&mut h, "Preview");
    until(&mut h, "the preview", |h| sees(h, "1 updated"));
    press(&mut h, "Copy");
    until(&mut h, "the copy", |_| {
        std::fs::read_to_string(env.path("right/Trip/a.jpg")).unwrap() == "x"
    });
    assert!(!env.path("right/Trip/b.tmp").exists());
    assert!(!env.path("right/Trip/deep/c.jpg").exists());
}

#[test]
fn changing_sync_options_needs_a_new_preview() {
    let env = Real::new("");
    env.file("left/new.txt", "x");
    env.file("right/keep.log", "x");
    env.file("right/old.txt", "x");
    let mut h = open(&env);
    h.state_mut().state.sync(Side::Left, JobKind::Sync);
    until(&mut h, "the preview", |h| sees(h, "Deleted 2"));
    press(&mut h, "More options");
    enter(&mut h, "Skip files like", "*.log");
    assert!(h.query_by_label("Sync").is_none() && !sees(&h, "Deleted 2"));
    press(&mut h, "Preview changes");
    until(&mut h, "the new preview", |h| sees(h, "Deleted 1"));
    press(&mut h, "Sync");
    until(&mut h, "the sync", |h| {
        names(h, Side::Right) == ["keep.log", "new.txt"]
    });
}

#[test]
fn a_saved_task_runs() {
    let env = Real::new("");
    env.file("left/Trip/a.txt", "x");
    let mut h = open(&env);
    h.get_by_label("Trip").click();
    h.step();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F5);
    until(&mut h, "the check", |h| {
        sees(h, "Nothing at the destination")
    });
    press(&mut h, "Save as task…");
    until(&mut h, "the form", |h| sees(h, "Only: Trip"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text("Holiday".into()));
    h.run_steps(3);
    press(&mut h, "Save");
    until(&mut h, "the task", |h| h.state().state.saved.len() == 1);
    assert!(!env.path("right/Trip").exists());

    press(&mut h, "Tasks");
    assert!(sees(&h, "Holiday") && sees(&h, "Has not run yet"));
    press(&mut h, "Run");
    until(&mut h, "the copy", |h| sees(h, "Finished "));
    assert!(env.path("right/Trip/a.txt").exists());

    // A new conflict is asked about, also for a task.
    env.file("left/Trip/a.txt", "longer");
    press(&mut h, "Run");
    until(&mut h, "the question", |h| sees(h, "1 file already there"));
    press(&mut h, "Cancel");

    press(&mut h, "More actions for Holiday");
    press(&mut h, "Delete…");
    press(&mut h, "Delete");
    assert!(sees(&h, "No tasks yet"));
}

/// A folder that is typed to its end leaves nothing to choose, and its list closes.
fn listed(h: &mut Ui) {
    until(h, "the list to close", |h| !sees(h, "Use this folder"));
}

#[test]
fn a_task_is_checked_before_it_is_saved() {
    let env = Real::new("");
    let mut h = open(&env);
    press(&mut h, "Tasks");
    press(&mut h, "New task");
    press(&mut h, "Save");
    assert!(sees(&h, "Give the task a name."));
    enter(&mut h, "Name", "Backup");
    enter(&mut h, "From", "left");
    press(&mut h, "Save");
    assert!(sees(&h, "From must be a remote with a folder"));
    enter(&mut h, "From", &env.path("left").to_string_lossy());
    listed(&mut h);
    enter(&mut h, "To", &env.path("right").to_string_lossy());
    listed(&mut h);
    h.get_by_label("More options").scroll_to_me();
    h.run_steps(30);
    press(&mut h, "More options");
    enter(&mut h, "Other rclone options", "--retries=5");
    press(&mut h, "Save");
    until(&mut h, "the refusal", |h| {
        sees(h, "--retries can't be used here")
    });
    assert!(h.state().state.saved.is_empty());
}

#[test]
fn import_shows_notes() {
    let env = Real::new("");
    let mut h = open(&env);
    let file = include_bytes!("../../rt-core/tests/fixtures/tasks.bin");
    h.state_mut().state.import(file);
    h.run_steps(3);
    assert!(sees(&h, "Import 2 tasks from RcloneBrowser?"));
    let notes = &["Does not start over 5 times", "Music is left out"];
    for note in notes {
        assert!(sees(&h, note), "{note}");
    }
    press(&mut h, "Import");
    assert_eq!(h.state().state.saved.len(), 2);
    h.state_mut().state.import(file);
    h.run_steps(3);
    assert!(sees(&h, "Import 0 tasks"));
}

/// A stick may have another drive letter on the next computer.
#[test]
fn paths_in_the_data_folder_move_with_it() {
    let env = Real::new("");
    let mut h = env.app();
    until(&mut h, "rclone", |h| h.state().state.places.loaded);
    let s = &mut h.state_mut().state;
    let own = s.data.join("rclone").join("rclone.exe");
    s.use_rclone(Some(own.clone()));
    assert_eq!(s.rclone_setting(), Some(own));
    let config = s.data.join("my.conf");
    s.use_config(Some(config.clone()));
    assert_eq!(s.config_file(), Some(config));
    let data = s.data.to_string_lossy().into_owned();
    for key in ["rclone_path", "config_path"] {
        let saved = s.store.setting(key).unwrap().unwrap();
        assert!(!saved.contains(&data), "{saved}");
    }
}
