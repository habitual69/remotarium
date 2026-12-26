//! Two-way syncs, schedules, filters and shares.
mod common;
use common::{Fake, Real, Ui, fake, ready, until};
use eframe::egui::Theme;
use egui_kittest::kittest::Queryable;
use remotarium_app::{
    dialogs::Dialog,
    pane::{Listing, Side},
    state::{NOTIFY_KEY, Screen, State},
};
use rt_core::{
    jobs::{JobKind, JobSpec, JobState},
    location::Location,
    schedule::{Schedule, Scheduler},
    tasks::Task,
};
use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::{Arc, Mutex},
    time::Duration,
};

fn sees(h: &Ui, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}
/// As a screen reader does, so it also works for what is scrolled out of view.
fn press(h: &mut Ui, label: &str) {
    h.get_all_by_label(label).last().unwrap().click_accesskit();
    h.run_steps(6);
}
fn fill(h: &mut Ui, label: &str, text: &str) {
    let field = h.get_all_by_label(label).last().unwrap();
    field.focus();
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
fn read(env: &Real, p: &str) -> String {
    std::fs::read_to_string(env.path(p)).unwrap_or_default()
}
fn spec(env: &Real, kind: JobKind) -> JobSpec {
    let at = |p: &str| Location::local(&env.path(p));
    let mut s = JobSpec::new(kind, at("left"), vec![], at("right"));
    s.whole = !kind.is_sync();
    s
}
fn save(s: &mut State, spec: JobSpec) -> i64 {
    let task = Task {
        id: 0,
        name: "Work".into(),
        spec,
        last_run: None,
        schedule: None,
    };
    let id = s.store.save_task(&task).unwrap();
    s.load_tasks();
    s.screen = Screen::Tasks;
    id
}
fn ended(h: &mut Ui, n: usize) -> JobState {
    until(h, "the job", |h| {
        let jobs = h.state().state.core().unwrap().jobs.jobs();
        jobs.len() == n && jobs.iter().all(|j| j.state.is_finished())
    });
    h.state().state.core().unwrap().jobs.jobs()[0].state
}

#[test]
fn two_way_from_the_files_menu() {
    let env = Real::new("");
    env.file("left/a.txt", "from the left");
    env.file("right/b.txt", "from the right");
    let mut h = open(&env);
    h.get_all_by_label("More actions").next().unwrap().click();
    h.run_steps(6);
    press(&mut h, "Keep both panes the same…");
    until(&mut h, "the first preview", |h| {
        sees(h, "This is the first run")
    });
    assert!(sees(&h, "a.txt") && sees(&h, "b.txt"));
    // The first run keeps no second version.
    assert!(sees(&h, "This time the other version is replaced"));
    press(&mut h, "Sync");
    assert_eq!(ended(&mut h, 1), JobState::Succeeded);
    assert_eq!(read(&env, "right/a.txt"), "from the left");
    assert_eq!(read(&env, "left/b.txt"), "from the right");

    // From then on, deletes are carried over too, and named first.
    std::fs::remove_file(env.path("right/a.txt")).unwrap();
    for i in 0..5 {
        env.file(&format!("left/more {i}.txt"), "x");
    }
    h.state_mut().state.sync(Side::Left, JobKind::TwoWay);
    until(&mut h, "the next preview", |h| sees(h, "Delete 1 item"));
    assert!(!sees(&h, "This is the first run"));
    press(&mut h, "Sync");
    assert_eq!(ended(&mut h, 2), JobState::Succeeded);
    assert!(!env.path("left/a.txt").exists() && env.path("right/more 4.txt").exists());
}

#[test]
fn a_schedule_is_agreed_to_and_runs() {
    let env = Real::new("");
    env.file("left/new.txt", "new");
    env.file("right/old.txt", "old");
    for f in ["left/kept.txt", "right/kept.txt"] {
        env.file(f, "kept");
    }
    let mut h = open(&env);
    let told = Arc::new(Mutex::new(vec![]));
    let list = told.clone();
    let note = move |title: &str, body: &str| list.lock().unwrap().push(format!("{title}: {body}"));
    h.state_mut().state.desktop.notify = Some(Box::new(note));
    let id = save(&mut h.state_mut().state, spec(&env, JobKind::Sync));
    h.state_mut().state.ask_schedule(id);
    h.run_steps(3);
    // Nothing can be agreed to before it was shown.
    press(&mut h, "Save");
    assert!(h.state().state.saved[0].schedule.is_none());
    until(&mut h, "what it does", |h| sees(h, "Delete 1 item"));
    press(&mut h, "Save");
    let schedule = h.state().state.saved[0].schedule.clone().unwrap();
    assert_eq!(
        (schedule.when.as_str(), schedule.max_delete),
        ("0 20 * * *", 50)
    );
    h.run_steps(3);
    assert!(sees(&h, "Every day at 20:00"));

    let look = |h: &Ui, days: i64| {
        let s = &h.state().state;
        let later = s.now().checked_add(jiff::Span::new().days(days)).unwrap();
        let jobs = s.core().unwrap().jobs.clone();
        Scheduler::new(s.store.clone(), jobs).look(&later);
    };
    h.state_mut().state.hidden = true;
    look(&h, 1);
    assert_eq!(ended(&mut h, 1), JobState::Succeeded);
    // Every few minutes would be too often to hear that all is well.
    assert_eq!(told.lock().unwrap().len(), 0);
    assert!(env.path("right/new.txt").exists() && !env.path("right/old.txt").exists());

    // An edited task waits until somebody agrees again. A failure is told.
    let mut task = h.state().state.saved[0].clone();
    task.spec.to = Location::local(&env.path("elsewhere"));
    let s = &mut h.state_mut().state;
    s.store.save_task(&task).unwrap();
    s.load_tasks();
    // Backups that stopped working are told even so.
    s.set_flag(NOTIFY_KEY, false);
    h.run_steps(3);
    assert!(sees(&h, "it was changed"));
    look(&h, 2);
    assert_eq!(ended(&mut h, 2), JobState::Failed);
    let told = told.lock().unwrap().join("\n");
    assert!(told.contains("Not finished: Sync left"), "{told}");
}

#[test]
fn a_first_two_way_run_can_not_be_scheduled() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    let mut h = open(&env);
    let id = save(&mut h.state_mut().state, spec(&env, JobKind::TwoWay));
    h.state_mut().state.ask_schedule(id);
    until(&mut h, "the reason", |h| {
        sees(h, "Run this task once yourself")
    });
    press(&mut h, "Save");
    assert!(h.state().state.saved[0].schedule.is_none());
}

#[test]
fn filters_show_what_they_match() {
    let env = Real::new("");
    env.file("left/a.jpg", "x");
    env.file("left/D/b.jpg", "x");
    env.file("left/D/c.tmp", "x");
    let mut h = open(&env);
    h.state_mut().state.sync(Side::Left, JobKind::Sync);
    until(&mut h, "the preview", |h| sees(h, "Copy 3 files"));
    press(&mut h, "More options");
    fill(&mut h, "Skip files like", "*.tmp");
    press(&mut h, "Show which files match");
    until(&mut h, "the files", |h| sees(h, "2 files taken"));
    assert!(sees(&h, "1 file skipped") && sees(&h, "D/c.tmp"));
    // It no longer fits once the rules change.
    fill(&mut h, "Skip files like", "x");
    assert!(!sees(&h, "2 files taken"));
}

fn ask(url: &str, login: &str) -> String {
    let at = url.trim_start_matches("http://").trim_end_matches('/');
    let mut reply = String::new();
    // Windows sometimes loses the end of a connection, and then all of a short reply.
    for _ in 0..5 {
        let mut s = TcpStream::connect(at).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            s,
            "GET /a.txt HTTP/1.1\r\nHost: x\r\n{login}Connection: close\r\n\r\n"
        )
        .unwrap();
        let _ = s.read_to_string(&mut reply);
        if !reply.is_empty() {
            break;
        }
    }
    reply
}

#[test]
fn a_share_starts_and_stops() {
    let env = Real::new("");
    env.file("left/a.txt", "hello");
    let mut h = open(&env);
    h.get_all_by_label("More actions").next().unwrap().click();
    h.run_steps(6);
    press(&mut h, "Share this folder…");
    fill(&mut h, "Name", "me");
    fill(&mut h, "Password", "secret");
    press(&mut h, "Share");
    until(&mut h, "the address", |h| sees(h, "Only on this computer"));
    let shares = h.state().state.core().unwrap().shares.clone();
    let url = match &shares.list()[0].state {
        rt_core::shares::ShareState::On { url, .. } => url.clone().unwrap(),
        s => panic!("{s:?}"),
    };
    assert!(sees(&h, &url));
    assert!(ask(&url, "").contains("401"));
    let good = "Authorization: Basic bWU6c2VjcmV0\r\n";
    assert!(ask(&url, good).ends_with("hello"));

    // Someone may be using it, so quitting asks.
    h.state_mut().state.ask_quit();
    until(&mut h, "the question", |h| {
        let shares = |d: &Dialog| matches!(d, Dialog::Quit { shares: 1, .. });
        h.state().state.dialog.as_ref().is_some_and(shares)
    });
    assert!(sees(&h, "1 folder that you share") && !sees(&h, "Quit when finished"));
    press(&mut h, "Cancel");

    press(&mut h, "Stop");
    until(&mut h, "the end", |h| sees(h, "Not shared"));
    assert!(TcpStream::connect(url.trim_start_matches("http://").trim_end_matches('/')).is_err());
    press(&mut h, "Remove");
    press(&mut h, "Remove");
    until(&mut h, "it to go", |h| sees(h, "Nothing is shared"));
}

#[test]
fn sharing_without_a_login_warns() {
    let env = Real::new("");
    let mut h = open(&env);
    h.state_mut()
        .state
        .ask_share(Location::local(&env.path("left")));
    h.run_steps(3);
    press(&mut h, "Every device in my network");
    press(&mut h, "Share");
    assert!(sees(&h, "or tick that everyone may use it"));
    let shares = h.state().state.core().unwrap().shares.clone();
    assert!(shares.list().is_empty());
    // Half a login is refused by the engine.
    fill(&mut h, "Name", "me");
    press(&mut h, "Share");
    until(&mut h, "the reason", |h| {
        sees(h, "both a name and a password")
    });
    assert!(shares.list().is_empty());
}

#[test]
fn quitting_mentions_schedules() {
    let env = Real::new("");
    let mut h = open(&env);
    let s = &mut h.state_mut().state;
    let spec = spec(&env, JobKind::Copy);
    let schedule = Schedule::new("0 20 * * *", &spec, String::new(), None, &s.now()).unwrap();
    save(s, spec);
    let mut task = s.saved[0].clone();
    task.schedule = Some(schedule);
    s.store.save_task(&task).unwrap();
    s.load_tasks();
    s.ask_quit();
    until(&mut h, "the question", |h| {
        sees(h, "1 task with a schedule")
    });
    press(&mut h, "Quit");
    until(&mut h, "the end", |h| h.state().state.quitting);
}

#[test]
fn a_schedule_for_a_whole_remote_needs_its_name() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    env.file("cloud/keep/b.txt", "x");
    let to = env.path("cloud").to_string_lossy().replace('\\', "/");
    env.file(
        "rclone.conf",
        &format!("[box]\ntype = alias\nremote = {to}\n"),
    );
    let mut h = open(&env);
    let mut spec = spec(&env, JobKind::Sync);
    spec.to = Location::remote("box");
    let id = save(&mut h.state_mut().state, spec);
    h.state_mut().state.ask_schedule(id);
    until(&mut h, "what it does", |h| sees(h, "Type box to continue"));
    assert!(sees(&h, "will be made identical to") && sees(&h, "replaces files that differ"));
    press(&mut h, "Save");
    assert!(h.state().state.saved[0].schedule.is_none());
    fill(&mut h, "Type box to continue", "box");
    press(&mut h, "Save");
    assert!(h.state().state.saved[0].schedule.is_some());
}

/// Such as after the battery ran out at night.
#[test]
fn a_scheduled_run_that_was_cut_off_is_told() {
    let copy = JobSpec::new(
        JobKind::Copy,
        Location::remote("gdrive").join("Work"),
        vec![],
        Location::remote("backup"),
    );
    for (scheduled, told) in [(true, true), (false, false)] {
        let mut spec = copy.clone();
        (spec.whole, spec.scheduled) = (true, scheduled);
        let job = serde_json::json!({ "id": 1, "spec": spec, "state": "Running", "stats": {},
            "failures": [], "error": null, "finished_at": null });
        let history = vec![serde_json::from_value(job).unwrap()];
        let engine = Fake {
            remotes: true,
            huge: false,
        };
        let mut h = fake(Theme::Dark, engine, ready(), history);
        until(&mut h, "start", |h| h.state().state.places.loaded);
        assert_eq!(sees(&h, "Not finished: Copy"), told);
    }
}
