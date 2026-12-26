//! Every rclone command, the search, comparing, disk usage and what Settings does with them.
mod common;
use common::{Real, Ui, until};
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use remotarium_app::{
    dialogs::Dialog,
    pane::{Listing, Side},
    screens::tools::View,
    state::{Phase, Screen},
};
use rt_core::{commands::RunState, handover::Receiver, location::Location};
use std::{path::PathBuf, sync::Arc};

fn sees(h: &Ui, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}
/// As a screen reader does, so it also works for what is scrolled out of view.
fn press(h: &mut Ui, label: &str) {
    h.get_all_by_label(label).last().unwrap().click_accesskit();
    h.run_steps(6);
}
fn fill(h: &mut Ui, label: &str, text: &str) {
    h.get_all_by_label(label).last().unwrap().focus();
    h.run_steps(2);
    h.get_all_by_label(label).last().unwrap().type_text(text);
    h.run_steps(3);
}
fn open(env: &Real) -> Ui {
    let mut h = env.app();
    until(&mut h, "start", |h| h.state().state.places.loaded);
    for (side, dir) in [(Side::Left, "left"), (Side::Right, "right")] {
        std::fs::create_dir_all(env.path(dir)).unwrap();
        let at = Location::local(&env.path(dir));
        h.state_mut().state.open(side, Some(at));
    }
    until(&mut h, "both folders", |h| {
        let s = &h.state().state;
        let ready = |side| s.pane(side).tab().listing == Listing::Ready;
        ready(Side::Left) && ready(Side::Right)
    });
    h
}
/// Opens the form of a command, and waits until rclone explained it.
fn form(h: &mut Ui, path: &str) {
    h.state_mut().state.open_command(path);
    until(h, "the form", |h| {
        let form = h.state().state.tools.forms.get(path);
        form.is_some_and(|f| matches!(f.help, Some(Ok(_))))
    });
}
fn ended(h: &mut Ui, n: u64) -> RunState {
    until(h, "the command", |h| {
        let run = h.state().state.core().unwrap().commands.get(n);
        run.is_some_and(|r| r.state != RunState::Running)
    });
    let core = h.state().state.core().unwrap();
    core.commands.get(n).unwrap().state
}

#[test]
fn a_tool_runs_and_shows_its_output() {
    let env = Real::new("");
    env.file("left/holiday plan.txt", "x");
    let mut h = open(&env);
    press(&mut h, "Tools");
    until(&mut h, "the list", |h| h.query_by_label("lsf").is_some());
    // What has no place in this app says why.
    press(&mut h, "gendocs");
    assert!(sees(&h, "does not offer this command"));
    fill(&mut h, "Search commands", "formatted");
    assert!(h.query_by_label("gendocs").is_none());
    press(&mut h, "lsf");
    until(&mut h, "the form", |h| h.query_by_label("Run").is_some());
    // The folder on screen is filled in, and flags are there to choose.
    assert!(sees(&h, "Recursive"));
    press(&mut h, "Run");
    assert_eq!(ended(&mut h, 1), RunState::Done);
    until(&mut h, "the output", |h| {
        h.query_by_label("holiday plan.txt").is_some()
    });
    assert!(sees(&h, "Finished") && sees(&h, "1 line"));
}

#[test]
fn a_tool_opens_from_its_large_button_and_shows_the_command() {
    let env = Real::new("");
    let mut h = open(&env);
    press(&mut h, "Tools");
    until(&mut h, "the list", |h| h.query_by_label("lsf").is_some());
    // Once in the list and once as a large button, which comes last.
    assert_eq!(h.get_all_by_label("Find duplicates").count(), 2);
    press(&mut h, "Find duplicates");
    until(&mut h, "the form", |h| h.query_by_label("Run…").is_some());
    assert_eq!(h.state().state.tools.view, View::Command("dedupe".into()));
    // The command grows with what is filled in.
    fill(&mut h, "Folder or file", "gdrive:Photos");
    press(&mut h, "By hash");
    let text = "rclone dedupe --dedupe-mode=… --by-hash=true gdrive:Photos";
    assert!(h.query_by_label(text).is_some());
    press(&mut h, text);
    assert!(sees(&h, "Copied the command."));
    // Nothing ran.
    assert!(h.state().state.core().unwrap().commands.list().is_empty());
}

#[test]
fn a_deleting_command_asks_first() {
    let env = Real::new("");
    env.file("left/old/a.txt", "x");
    let mut h = open(&env);
    form(&mut h, "delete");
    // Nothing is filled in for a command that changes things.
    press(&mut h, "Run…");
    assert!(h.state().state.dialog.is_none());
    assert!(sees(&h, "Fill in"));
    let old = Location::local(&env.path("left/old"));
    h.state_mut()
        .state
        .tools
        .forms
        .get_mut("delete")
        .unwrap()
        .fill_place(&old.full());
    h.run_steps(3);
    press(&mut h, "Run…");
    assert!(matches!(h.state().state.dialog, Some(Dialog::Command(_))));
    assert!(sees(&h, "rclone delete") && sees(&h, &old.full()));
    press(&mut h, "Try without changes");
    assert_eq!(ended(&mut h, 1), RunState::Done);
    until(&mut h, "the trial", |h| sees(h, "Nothing was changed"));
    assert!(env.path("left/old/a.txt").exists());

    let left = Location::local(&env.path("left/old"));
    h.state_mut().state.open(Side::Left, Some(left));
    until(&mut h, "the folder", |h| {
        h.state().state.pane(Side::Left).tab().rows.len() == 1
    });
    press(&mut h, "Run…");
    press(&mut h, "Cancel");
    assert!(env.path("left/old/a.txt").exists());
    press(&mut h, "Run…");
    press(&mut h, "Run");
    assert_eq!(ended(&mut h, 2), RunState::Done);
    assert!(!env.path("left/old/a.txt").exists());
    // The pane notices.
    until(&mut h, "the pane", |h| {
        h.state().state.pane(Side::Left).tab().rows.is_empty()
    });
}

#[test]
fn the_palette_finds_and_opens() {
    let env = Real::new("");
    let photos = env.path("photos").to_string_lossy().replace('\\', "/");
    env.file("photos/a.jpg", "x");
    std::fs::write(
        env.path("rclone.conf"),
        format!("[album]\ntype = alias\nremote = {photos}\n"),
    )
    .unwrap();
    let mut h = open(&env);
    let ask = |h: &mut Ui, text: &str| {
        h.key_press_modifiers(Modifiers::COMMAND, Key::K);
        h.run_steps(4);
        h.get_by_label("Search everything").type_text(text);
        h.run_steps(4);
    };
    ask(&mut h, "transf");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().state.screen, Screen::Transfers);

    ask(&mut h, "album");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().state.screen, Screen::Files);
    until(&mut h, "the remote", |h| sees(h, "a.jpg"));

    // Not started from here, only opened.
    ask(&mut h, "empty folders");
    h.key_press(Key::Enter);
    h.run_steps(4);
    let rmdirs = View::Command("rmdirs".into());
    assert_eq!(h.state().state.tools.view, rmdirs);
    assert!(h.state().state.core().unwrap().commands.list().is_empty());

    ask(&mut h, "zzz");
    assert!(sees(&h, "Nothing has this name"));
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().state.palette.is_none());
    ask(&mut h, "s");
    for _ in 0..2 {
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
    }
    h.key_press(Key::ArrowUp);
    h.key_press(Key::Enter);
    h.run_steps(4);
    // Shares, then Settings.
    assert_eq!(h.state().state.screen, Screen::Settings);
}

#[test]
fn quitting_asks_while_a_command_runs() {
    let env = Real::new("");
    env.file("left/big.txt", &"x".repeat(5000));
    let mut h = open(&env);
    form(&mut h, "cat");
    fill(&mut h, "Further options", "--bwlimit 1B");
    press(&mut h, "Run");
    assert_eq!(h.state().state.commands(), 1);
    assert!(h.state().state.engine_in_use());
    h.state_mut().state.ask_quit();
    until(&mut h, "the question", |h| {
        matches!(
            h.state().state.dialog,
            Some(Dialog::Quit { commands: 1, .. })
        )
    });
    assert!(sees(&h, "Still running in Tools: 1 command"));
    press(&mut h, "Cancel");
    press(&mut h, "Stop");
    assert_eq!(ended(&mut h, 1), RunState::Stopped);
    until(&mut h, "the end", |h| sees(h, "Stopped"));
}

#[test]
fn comparing_from_the_files_menu() {
    let env = Real::new("");
    for (path, text) in [
        ("left/same.txt", "1"),
        ("right/same.txt", "1"),
        ("left/changed.txt", "one"),
        ("right/changed.txt", "three"),
        ("left/new.txt", "1"),
    ] {
        env.file(path, text);
    }
    let mut h = open(&env);
    h.get_all_by_label("More actions").next().unwrap().click();
    h.run_steps(6);
    press(&mut h, "Compare with the other pane");
    until(&mut h, "the result", |h| sees(h, "1 file the same."));
    assert!(sees(&h, "changed.txt") && sees(&h, "new.txt"));
    press(&mut h, "Only in the first: 1 file");
    assert!(!sees(&h, "changed.txt") && sees(&h, "new.txt"));
}

#[test]
fn usage_opens_folders() {
    let env = Real::new("");
    env.file("left/films/long.mkv", &"x".repeat(3000));
    env.file("left/films/old/short.mkv", &"x".repeat(500));
    env.file("left/note.txt", "x");
    let mut h = open(&env);
    h.get_all_by_label("More actions").next().unwrap().click();
    h.run_steps(6);
    press(&mut h, "What takes up space");
    // The line about adding up goes at the end, and moves what is below.
    until(&mut h, "the sizes", |h| {
        sees(h, "in 3 files") && !sees(h, "Adding up")
    });
    h.get_by_label_contains("films, 3.4 KB").click_accesskit();
    h.run_steps(4);
    assert!(sees(&h, "in 2 files") && sees(&h, "long.mkv"));
    press(&mut h, "Open in Files");
    assert_eq!(h.state().state.screen, Screen::Files);
    let at = h.state().state.pane(Side::Left).tab().at.clone().unwrap();
    assert_eq!(at, Location::local(&env.path("left/films")));
}

#[test]
fn tools_keep_a_space_at_the_end_of_a_name() {
    let env = Real::new("");
    // rclone's way to write it on Windows, which has no such names.
    let spaced = if cfg!(windows) {
        "Trip\u{2420}"
    } else {
        "Trip "
    };
    env.file("left/Trip/one.txt", "1");
    env.file(&format!("left/{spaced}/two.txt"), "1");
    env.file(&format!("left/{spaced}/three.txt"), "1");
    let mut h = open(&env);
    let at = Location::local(&env.path("left")).join("Trip ");
    h.state_mut().state.show_usage(&at);
    until(&mut h, "the sizes", |h| {
        sees(h, "in 2 files") || sees(h, "in 1 file")
    });
    assert!(sees(&h, "in 2 files"));
    let other = Location::local(&env.path("left/Trip"));
    h.state_mut().state.open(Side::Left, Some(at));
    h.state_mut().state.open(Side::Right, Some(other));
    h.state_mut().state.compare_panes();
    until(&mut h, "the result", |h| sees(h, "Only in the first: "));
    assert!(sees(&h, "Only in the first: 2 files"));
}

/// Settings that start rclone again, which has to find the same files as before.
fn restartable(env: &Real) -> Ui {
    let mut h = open(env);
    let s = &mut h.state_mut().state;
    let rclone = PathBuf::from(std::env::var_os("RCLONE_BIN").expect("RCLONE_BIN is set"));
    // Keeps the cache away from the user's own.
    s.portable = true;
    for (key, path) in [
        ("rclone_path", rclone),
        ("config_path", env.path("rclone.conf")),
    ] {
        let path = path.to_string_lossy();
        s.store.set_setting(key, Some(&path)).unwrap();
    }
    s.screen = Screen::Settings;
    h.run_steps(3);
    h
}
fn restarted(h: &mut Ui) {
    until(h, "another rclone", |h| {
        let s = &h.state().state;
        matches!(s.phase, Phase::Running(_)) && s.places.loaded && s.dialog.is_none()
    });
}

#[test]
fn the_config_gets_a_password_and_loses_it() {
    let env = Real::new("[album]\ntype = memory\n");
    let mut h = restartable(&env);
    let remotes = |h: &Ui| h.state().state.places.remotes.len();
    assert!(sees(&h, "This file has no password"));
    press(&mut h, "Protect with a password…");
    fill(&mut h, "New password", "first secret");
    fill(&mut h, "The same again", "other");
    assert!(sees(&h, "The two passwords are different"));
    fill(&mut h, "The same again", "x");
    if let Some(Dialog::Encrypt(d)) = &mut h.state_mut().state.dialog {
        d.again = d.new.clone();
    }
    h.run_steps(2);
    press(&mut h, "Protect");
    until(&mut h, "the new state", |h| h.state().state.encrypted);
    restarted(&mut h);
    assert!(!env.config().contains("album"));
    assert_eq!(remotes(&h), 1);
    let kept = std::fs::read_dir(env.path("data/backups")).unwrap();
    assert_eq!(kept.count(), 1);

    h.state_mut().state.screen = Screen::Settings;
    h.run_steps(3);
    press(&mut h, "Remove the password…");
    press(&mut h, "Remove");
    until(&mut h, "the old state", |h| !h.state().state.encrypted);
    restarted(&mut h);
    assert!(env.config().contains("album"));
}

#[test]
fn options_for_everything_reach_rclone() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    let mut h = restartable(&env);
    let label = "Options for everything that rclone does";
    fill(&mut h, label, "--no-such-thing");
    press(&mut h, "Save options");
    until(&mut h, "the answer", |h| {
        h.state().state.options_error.is_some()
    });
    assert!(sees(&h, "unknown flag"));
    press(&mut h, "Undo");
    fill(&mut h, label, "--max-depth 1 --tpslimit 7");
    press(&mut h, "Save options");
    let given = |h: &Ui| {
        let core = h.state().state.core();
        core.map(|c| c.rclone.env.clone()).unwrap_or_default()
    };
    let limit = ("RCLONE_TPSLIMIT".to_owned(), "7".to_owned());
    until(&mut h, "the restart", |h| given(h).contains(&limit));
    restarted(&mut h);
    assert!(given(&h).contains(&("RCLONE_MAX_DEPTH".into(), "1".into())));
}

#[test]
fn a_newer_release_is_announced() {
    let env = Real::new("");
    let mut h = open(&env);
    h.state_mut().state.screen = Screen::Settings;
    let page = "https://example.com/release".to_owned();
    h.state_mut().state.newer_app = Some(("v9.1.0".into(), page));
    h.run_steps(3);
    assert!(sees(&h, "Remotarium 9.1.0 is available"));
    assert!(h.query_by_label("Open its page").is_some());
}

#[test]
fn remotes_are_sent_to_another_device() {
    let env = Real::new("");
    let conf = "[cloud]\ntype = memory\n\n[films]\ntype = crypt\nremote = cloud:x\n\n\
                [here]\ntype = alias\nremote = /srv/films\n\n[other]\ntype = memory\n";
    std::fs::write(env.path("rclone.conf"), conf).unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let receiver = Arc::new(runtime.block_on(Receiver::open()).unwrap());
    let port = receiver.port();
    let waiting = receiver.clone();
    let got = runtime.spawn(async move { waiting.receive().await });

    let mut h = open(&env);
    press(&mut h, "Remotes");
    press(&mut h, "Send to a TV or phone…");
    until(&mut h, "the dialog", |h| {
        h.query_by_label("Address").is_some()
    });
    assert!(sees(&h, "“here” leads to a folder of this computer"));
    press(&mut h, "here");
    press(&mut h, "films");
    fill(&mut h, "Address", &format!("127.0.0.1:{port}"));
    fill(&mut h, "Code", "AAAA-AAAA-AAAA");
    press(&mut h, "Send");
    until(&mut h, "the answer", |h| sees(h, "The code is wrong."));

    let Some(Dialog::Handover(d)) = &mut h.state_mut().state.dialog else {
        panic!("the dialog is gone");
    };
    d.code.clear();
    h.run_steps(2);
    fill(&mut h, "Code", &receiver.code());
    press(&mut h, "Send");
    until(&mut h, "the end", |h| h.state().state.dialog.is_none());
    assert!(sees(&h, "Sent 2 remotes."));
    let got = runtime.block_on(got).unwrap().unwrap();
    assert_eq!(got.keys().collect::<Vec<_>>(), ["cloud", "films"]);
}
