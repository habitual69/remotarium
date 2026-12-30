//! Two-way syncs, schedules, filters and shares.
mod common;
use common::{Fake, Real, Ui, fake, ready, texts, told, until};
use eframe::egui::{Key, Modifiers, Theme};
use egui_kittest::kittest::Queryable;
use remotarium_app::{
    dialogs::Dialog,
    pane::{Listing, Side},
    state::{NOTIFY_KEY, Screen, State},
};
use rt_core::{
    jobs::{JobKind, JobSpec, JobState},
    location::Location,
    schedule::{Look, Schedule, Scheduler},
    tasks::Task,
};
use std::{
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

const ASK: &str = "Ask me before it deletes or replaces files";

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
    press(&mut h, "Two-way sync with the other pane…");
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
    until(&mut h, "the next preview", |h| sees(h, "Deleted 1"));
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
    let told = told(&mut h);
    let id = save(&mut h.state_mut().state, spec(&env, JobKind::Sync));
    h.state_mut().state.ask_schedule(id, None);
    h.run_steps(3);
    // Nothing can be agreed to before it was shown.
    press(&mut h, "Save");
    assert!(h.state().state.saved[0].schedule.is_none());
    until(&mut h, "what it does", |h| sees(h, "Deleted 1"));
    // For a computer where nobody sits.
    press(&mut h, ASK);
    assert!(sees(&h, "Do nothing if more files than this"));
    press(&mut h, "Save");
    let schedule = h.state().state.saved[0].schedule.clone().unwrap();
    assert_eq!(
        (schedule.when.as_str(), schedule.max_delete, schedule.ask),
        ("0 20 * * *", 50, false)
    );
    h.run_steps(3);
    assert!(sees(&h, "Every day at 20:00"));

    h.state_mut().state.hidden = true;
    look(&h, 1);
    assert_eq!(ended(&mut h, 1), JobState::Succeeded);
    // Every few minutes would be too often to hear that all is well.
    let right = Location::local(&env.path("right")).display();
    let before = format!("Syncing Work: 1 new, 1 deleted in {right}");
    assert_eq!(texts(&told), [before]);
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
    let told = texts(&told).join("\n");
    assert!(told.contains("Not finished: Sync left"), "{told}");
}

#[test]
fn a_first_two_way_run_starts_with_its_schedule() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    env.file("right/b.txt", "y");
    let mut h = open(&env);
    let id = save(&mut h.state_mut().state, spec(&env, JobKind::TwoWay));
    h.state_mut().state.ask_schedule(id, None);
    until(&mut h, "what it does", |h| sees(h, "never synced"));
    assert!(sees(&h, "a.txt") && sees(&h, "b.txt"));
    press(&mut h, "Sync now and schedule");
    assert!(h.state().state.saved[0].schedule.is_some());
    assert_eq!(ended(&mut h, 1), JobState::Succeeded);
    assert!(env.path("left/b.txt").exists() && env.path("right/a.txt").exists());

    // From then on it runs by itself.
    env.file("right/c.txt", "z");
    look(&h, 1);
    assert_eq!(ended(&mut h, 2), JobState::Succeeded);
    assert_eq!(read(&env, "left/c.txt"), "z");
}

/// Looks at the clock as if it was some days later.
fn look(h: &Ui, days: i64) {
    let s = &h.state().state;
    let later = s.now().checked_add(jiff::Span::new().days(days)).unwrap();
    let jobs = s.core().unwrap().jobs.clone();
    Scheduler::new(s.store.clone(), jobs).look(&later);
}

/// The dashboard on a Friday, 25 December 2026, at noon.
fn calendar(env: &Real) -> Ui {
    let mut h = open(env);
    let s = &mut h.state_mut().state;
    // It would start what is due by now.
    s.core().unwrap().clock.stop();
    s.core().unwrap().watcher.stop();
    let noon = jiff::civil::date(2026, 12, 25).at(12, 0, 0, 0);
    let noon = noon.to_zoned_datetime(jiff::tz::TimeZone::system());
    s.pretend_now = Some(noon.unwrap());
    s.screen = Screen::Dashboard;
    h.run_steps(3);
    h
}
fn places(env: &Real, h: &mut Ui) {
    for (label, dir) in [("From", "left"), ("To", "right")] {
        let at = env.path(dir).to_string_lossy().into_owned();
        fill(h, label, &at);
    }
}
fn retype(h: &mut Ui, label: &str, text: &str) {
    h.get_all_by_label(label).last().unwrap().focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.get_all_by_label(label).last().unwrap().type_text(text);
    h.run_steps(3);
}
fn planned(h: &Ui) -> Schedule {
    h.state().state.saved[0].schedule.clone().unwrap()
}

#[test]
fn a_click_on_a_day_plans_a_copy() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    let mut h = calendar(&env);
    // What is over can only be looked at.
    h.get_by_label("22 December").click();
    h.run_steps(3);
    assert!(h.state().state.dialog.is_none());

    h.get_by_label("30 December").click();
    h.run_steps(3);
    assert!(sees(&h, "Schedule a task"));
    press(&mut h, "Schedule");
    assert!(sees(&h, "From must be"));
    places(&env, &mut h);
    assert!(sees(&h, "without asking"));
    retype(&mut h, "At", "25:00");
    press(&mut h, "Schedule");
    assert!(sees(&h, "Enter a time") && h.state().state.saved.is_empty());
    retype(&mut h, "At", "9:15 pm");
    assert!(sees(&h, "It runs once, 30 Dec 2026, 21:15."));
    press(&mut h, "Schedule");
    until(&mut h, "it to be saved", |h| {
        h.state().state.dialog.is_none()
    });
    assert_eq!(planned(&h).when, "2026-12-30T21:15");
    assert_eq!(h.state().state.saved[0].name, "Copy everything in left");
    h.run_steps(3);
    assert!(sees(&h, "30 December, 1 task planned"));

    look(&h, 5);
    assert_eq!(h.state().state.core().unwrap().jobs.jobs().len(), 0);
    look(&h, 6);
    assert_eq!(ended(&mut h, 1), JobState::Succeeded);
    assert!(env.path("right/a.txt").exists() && env.path("left/a.txt").exists());
    look(&h, 7);
    look(&h, 370);
    assert_eq!(h.state().state.core().unwrap().jobs.jobs().len(), 1);
}

#[test]
fn a_click_on_a_day_plans_what_repeats() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    let mut h = calendar(&env);
    h.get_by_label("30 December").click();
    h.run_steps(3);
    places(&env, &mut h);
    press(&mut h, "Move");
    press(&mut h, "Repeat");
    press(&mut h, "Monthly");
    assert!(sees(&h, "Months without a day 30 are left out"));
    press(&mut h, "Weekly");
    fill(&mut h, "Name", "Inbox");
    // Another first day, from the little calendar.
    press(&mut h, "Starting");
    press(&mut h, "Later");
    press(&mut h, "7 January 2027");
    assert!(sees(&h, "The next run is 13 Jan 2027, 20:00."));
    press(&mut h, "Schedule");
    until(&mut h, "it to be saved", |h| {
        h.state().state.dialog.is_none()
    });
    let plan = planned(&h);
    let starts = Some(jiff::civil::date(2027, 1, 7));
    assert_eq!((&plan.when[..], plan.starts()), ("0 20 * * 3", starts));
    h.run_steps(3);
    assert!(!sees(&h, "30 December, 1 task"));
    press(&mut h, "The next month");
    assert!(sees(&h, "13 January, 1 task planned"));

    // The day leads to what is planned for it, and to its schedule.
    h.get_by_label_contains("20 January").click();
    h.run_steps(3);
    assert!(sees(&h, "Planned for Wednesday, 20 January") && sees(&h, "20:00"));
    press(&mut h, "Inbox");
    assert!(sees(&h, "Schedule Inbox"));
    until(&mut h, "it to be checked", |h| {
        match &h.state().state.dialog {
            Some(Dialog::Schedule(d)) => d.places.is_some(),
            _ => false,
        }
    });
    press(&mut h, "Daily");
    press(&mut h, "Save");
    let plan = planned(&h);
    assert_eq!((&plan.when[..], plan.starts()), ("0 20 * * *", starts));
}

#[test]
fn a_task_can_run_when_files_change() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    let mut h = calendar(&env);
    h.get_by_label("25 December").click();
    h.run_steps(3);
    press(&mut h, "On changes");
    places(&env, &mut h);
    assert!(sees(&h, "whenever a file is added or changed in “From”"));
    assert!(sees(&h, "The first run starts right away"));
    // This computer tells by itself, so there is nothing to choose.
    assert!(!sees(&h, "Look for changes in") && !sees(&h, "Cloud storage can't tell"));
    fill(&mut h, "Name", "Inbox");
    press(&mut h, "Schedule");
    until(&mut h, "it to be saved", |h| {
        h.state().state.dialog.is_none()
    });
    assert_eq!(planned(&h).when, "changes/auto");
    assert_eq!(planned(&h).watches(), Some(Look::Soon));

    h.state_mut().state.screen = Screen::Tasks;
    h.run_steps(3);
    assert!(sees(&h, "Runs whenever the folder changes."));
    // It is offered as it was saved, and can get a time instead.
    let id = h.state().state.saved[0].id;
    h.state_mut().state.ask_schedule(id, None);
    until(&mut h, "it to be checked", |h| {
        match &h.state().state.dialog {
            Some(Dialog::Schedule(d)) => d.places.is_some(),
            _ => false,
        }
    });
    assert!(sees(
        &h,
        "Also run for changes from while Remotarium was closed"
    ));
    assert!(!sees(&h, "The first run starts right away"));
    press(&mut h, "Repeat");
    press(&mut h, "Save");
    assert_eq!(planned(&h).when, "0 20 * * *");
}

fn edit(h: &mut Ui) {
    h.state_mut().state.screen = Screen::Tasks;
    h.run_steps(3);
    for label in ["More actions for Inbox", "Edit or rename…"] {
        h.get_by_label(label).click();
        h.run_steps(4);
    }
}
fn closed(h: &mut Ui) {
    until(h, "it to be saved", |h| h.state().state.dialog.is_none());
}

#[test]
fn a_task_gets_its_times_where_it_is_edited() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    let mut h = calendar(&env);
    h.state_mut().state.screen = Screen::Tasks;
    h.run_steps(3);
    press(&mut h, "New task");
    fill(&mut h, "Name", "Inbox");
    places(&env, &mut h);
    assert!(sees(&h, "It runs only when you press Run."));
    press(&mut h, "Save");
    closed(&mut h);
    assert!(h.state().state.saved[0].schedule.is_none());

    edit(&mut h);
    press(&mut h, "On changes");
    assert!(sees(&h, "whenever a file is added or changed"));
    press(&mut h, "Save");
    closed(&mut h);
    assert_eq!(planned(&h).watches(), Some(Look::Soon));
    let agreed = |h: &Ui| planned(h).covers(&h.state().state.saved[0].spec);
    assert!(agreed(&h));

    // A new name changes nothing else.
    let before = planned(&h);
    edit(&mut h);
    retype(&mut h, "Name", "Inbox");
    press(&mut h, "Save");
    closed(&mut h);
    assert_eq!(planned(&h), before);

    // Another kind of transfer goes on running by itself, as people see here that it does.
    edit(&mut h);
    press(&mut h, "Move");
    press(&mut h, "Save");
    closed(&mut h);
    assert_eq!(planned(&h).watches(), Some(Look::Soon));
    assert!(agreed(&h));

    edit(&mut h);
    press(&mut h, "By hand");
    press(&mut h, "Save");
    closed(&mut h);
    assert!(!planned(&h).on && planned(&h).when == "changes/auto");
    edit(&mut h);
    assert!(sees(&h, "It runs only when you press Run."));

    // A sync is seen before it may run by itself.
    press(&mut h, "One-way sync");
    press(&mut h, "Repeat");
    press(&mut h, "Save");
    assert!(sees(&h, "Schedule Inbox") && !sees(&h, "Remove schedule"));
    until(&mut h, "the preview", |h| match &h.state().state.dialog {
        Some(Dialog::Schedule(d)) => d.preview.is_some() && d.places.is_some(),
        _ => false,
    });
    h.run_steps(3);
    press(&mut h, "Schedule");
    closed(&mut h);
    assert!(planned(&h).on && planned(&h).when == "0 20 * * *");
    assert!(agreed(&h));
    assert_eq!(h.state().state.saved[0].spec.kind, JobKind::Sync);
}

/// With everything as the app itself starts it.
#[test]
fn a_new_file_starts_a_saved_task() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    let mut h = open(&env);
    let today = h.state().state.now().date();
    h.state_mut().state.plan_day(today);
    h.run_steps(3);
    press(&mut h, "On changes");
    places(&env, &mut h);
    press(&mut h, "Schedule");
    let copied = |file: &str| {
        let path = env.path(file);
        move |_: &Ui| path.exists()
    };
    until(&mut h, "the first run", copied("right/a.txt"));
    assert_eq!(ended(&mut h, 1), JobState::Succeeded);
    env.file("left/b.txt", "y");
    until(&mut h, "the second run", copied("right/b.txt"));
    assert_eq!(ended(&mut h, 2), JobState::Succeeded);
}

#[test]
fn a_planned_sync_repeats_and_is_seen_first() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    env.file("left/kept.txt", "x");
    env.file("right/kept.txt", "x");
    env.file("right/old.txt", "x");
    let mut h = calendar(&env);
    h.get_by_label("25 December").click();
    h.run_steps(3);
    places(&env, &mut h);
    assert!(sees(&h, "It runs once"));
    // To keep folders the same takes more than one run.
    press(&mut h, "One-way sync");
    assert!(sees(&h, "The next run is 25 Dec 2026, 20:00."));
    press(&mut h, "Preview changes");
    assert!(h.state().state.saved.is_empty());
    until(&mut h, "what it does", |h| sees(h, "Deleted 1"));
    assert!(sees(&h, "Every day at 20:00"));
    press(&mut h, "Back");
    // Nothing that was filled in is lost.
    assert!(sees(&h, "Schedule a task"));
    press(&mut h, "Preview changes");
    until(&mut h, "what it does", |h| sees(h, "Deleted 1"));
    press(&mut h, ASK);
    press(&mut h, "Schedule");
    assert!(h.state().state.dialog.is_none());
    let plan = planned(&h);
    assert_eq!((&plan.when[..], plan.starts()), ("0 20 * * *", None));
    look(&h, 1);
    assert_eq!(ended(&mut h, 1), JobState::Succeeded);
    assert!(env.path("right/a.txt").exists() && !env.path("right/old.txt").exists());
}

#[test]
fn a_saved_task_can_be_planned_for_a_day() {
    let env = Real::new("");
    env.file("left/a.txt", "x");
    let mut h = calendar(&env);
    save(&mut h.state_mut().state, spec(&env, JobKind::Copy));
    h.state_mut().state.screen = Screen::Dashboard;
    h.run_steps(3);
    h.get_by_label("31 December").click();
    h.run_steps(3);
    press(&mut h, "Task");
    press(&mut h, "Work");
    assert!(sees(&h, "Schedule Work"));
    assert!(sees(&h, "It runs once, 31 Dec 2026, 20:00."));
    until(&mut h, "it to be checked", |h| {
        match &h.state().state.dialog {
            Some(Dialog::Schedule(d)) => d.places.is_some(),
            _ => false,
        }
    });
    press(&mut h, "Save");
    assert_eq!(planned(&h).when, "2026-12-31T20:00");
    assert_eq!(h.state().state.saved.len(), 1);
    h.state_mut().state.screen = Screen::Tasks;
    h.run_steps(3);
    assert!(sees(&h, "Runs once, 31 Dec 2026, 20:00."));
}

#[test]
fn filters_show_what_they_match() {
    let env = Real::new("");
    env.file("left/a.jpg", "x");
    env.file("left/D/b.jpg", "x");
    env.file("left/D/c.tmp", "x");
    let mut h = open(&env);
    h.state_mut().state.sync(Side::Left, JobKind::Sync);
    until(&mut h, "the preview", |h| sees(h, "3 new files"));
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
    h.state_mut().state.ask_schedule(id, None);
    until(&mut h, "what it does", |h| sees(h, "Type box to continue"));
    assert!(sees(&h, "will be made identical to") && sees(&h, ASK));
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
