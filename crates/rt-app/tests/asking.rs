//! Syncs that start by themselves: what is told, and what is asked before files are lost.
mod common;
use common::{Real, Ui, moment, texts, told, until};
use eframe::egui::{Key, Theme};
use egui_kittest::{SnapshotResults, kittest::Queryable};
use remotarium_app::{
    desktop::notify::{Answer, Kind, News},
    dialogs::{Dialog, asking::Asking},
    state::{Screen, State},
};
use rt_core::{
    jobs::{JobId, JobKind, JobSpec, JobState},
    location::Location,
    preview::{Conflict, Preview},
    schedule::{Schedule, Scheduler},
    tasks::Task,
};
use std::sync::{Arc, Mutex};

fn sees(h: &Ui, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}
fn press(h: &mut Ui, label: &str) {
    h.get_all_by_label(label).last().unwrap().click_accesskit();
    h.run_steps(6);
}

fn close(h: &mut Ui) {
    h.key_press(Key::Escape);
    h.run_steps(3);
}

/// Two folders that are kept the same, and one file in each of them besides.
fn start(env: &Real, kind: JobKind) -> Ui {
    env.file("left/kept.txt", "kept");
    env.file("right/kept.txt", "kept");
    let mut h = env.app();
    until(&mut h, "start", |h| h.state().state.places.loaded);
    let s = &mut h.state_mut().state;
    s.core().unwrap().clock.stop();
    s.core().unwrap().watcher.stop();
    let at = |p: &str| Location::local(&env.path(p));
    let spec = JobSpec::new(kind, at("left"), vec![], at("right"));
    let agreed = spec.sync_action(Preview::default()).approve("").unwrap();
    let schedule = Schedule::new("0 20 * * *", &spec, String::new(), Some(&agreed), &s.now());
    let task = Task {
        id: 0,
        name: "Work".into(),
        spec,
        last_run: None,
        schedule: Some(schedule.unwrap()),
    };
    s.store.save_task(&task).unwrap();
    s.load_tasks();
    s.screen = Screen::Tasks;
    h.run_steps(3);
    h
}

/// Looks at the clock as if it was some days later.
fn look(h: &Ui, days: i64) {
    let s = &h.state().state;
    let later = s.now().checked_add(jiff::Span::new().days(days)).unwrap();
    let jobs = s.core().unwrap().jobs.clone();
    Scheduler::new(s.store.clone(), jobs).look(&later);
}
/// Agrees, once the button may be pressed.
fn agree(h: &mut Ui) {
    h.run_steps(4);
    press(h, "Sync");
}
/// The latest job, once it is in this state.
fn job(h: &mut Ui, state: JobState) -> JobId {
    let latest = |h: &Ui| h.state().state.core().unwrap().jobs.jobs().first().cloned();
    until(h, "the job", |h| {
        latest(h).is_some_and(|j| j.state == state)
    });
    latest(h).unwrap().id
}
fn asked(h: &Ui) -> Option<JobId> {
    match &h.state().state.dialog {
        Some(Dialog::Asking(d)) => Some(d.job),
        _ => None,
    }
}
fn last(told: &Arc<Mutex<Vec<News>>>) -> News {
    told.lock().unwrap().last().unwrap().clone()
}

#[test]
fn only_new_files_are_told_and_go_on_their_way() {
    let env = Real::new("");
    let mut h = start(&env, JobKind::Sync);
    let told = told(&mut h);
    env.file("left/a.txt", "x");
    h.state_mut().state.hidden = true;
    look(&h, 1);
    job(&mut h, JobState::Succeeded);
    let right = Location::local(&env.path("right")).display();
    assert_eq!(texts(&told), [format!("Syncing Work: 1 new in {right}")]);
    // It is no reason to come up.
    assert!(h.state().state.hidden && h.state().state.dialog.is_none());

    // Files that keep arriving are no news each time.
    env.file("left/b.txt", "x");
    look(&h, 2);
    until(&mut h, "the next run", |_| env.path("right/b.txt").exists());
    job(&mut h, JobState::Succeeded);
    assert_eq!(texts(&told).len(), 1);
}

#[test]
fn nothing_is_said_if_there_is_nothing_to_do() {
    let env = Real::new("");
    let mut h = start(&env, JobKind::Sync);
    let told = told(&mut h);
    look(&h, 1);
    job(&mut h, JobState::Succeeded);
    assert_eq!(texts(&told).len(), 0);
}

#[test]
fn a_loss_comes_up_and_waits_for_the_answer() {
    let env = Real::new("");
    let mut h = start(&env, JobKind::Sync);
    let told = told(&mut h);
    env.file("left/a.txt", "x");
    env.file("right/old/film.mp4", "x");
    h.state_mut().state.hidden = true;
    look(&h, 1);
    let id = job(&mut h, JobState::Asking);
    assert_eq!((h.state().state.hidden, asked(&h)), (false, Some(id)));
    let News::Show(m) = last(&told) else {
        panic!("a message");
    };
    assert_eq!((m.kind, m.about), (Kind::Asks, Some(id)));
    assert_eq!(m.title, "Work is waiting for your OK");
    assert!(m.body.starts_with("1 new, 1 deleted in "), "{}", m.body);
    let buttons = [
        ("See changes".into(), Answer::Question(id)),
        ("Not now".into(), Answer::NotNow(id)),
    ];
    assert_eq!(m.buttons, buttons);

    // Each file with what happens to it, and where.
    let right = Location::local(&env.path("right"));
    let gone = format!(
        "Deleted: old/film.mp4, from {}",
        right.join("old").display()
    );
    assert!(sees(&h, &gone));
    assert!(sees(&h, "New: a.txt, "));
    press(&mut h, "Deleted 1");
    assert!(sees(&h, &gone) && !sees(&h, "New: a.txt, "));
    assert!(env.path("right/old/film.mp4").exists() && !env.path("right/a.txt").exists());

    agree(&mut h);
    job(&mut h, JobState::Succeeded);
    assert!(!env.path("right/old/film.mp4").exists() && env.path("right/a.txt").exists());
    assert!(told.lock().unwrap().contains(&News::Over(id)));
}

#[test]
fn not_now_changes_nothing() {
    let env = Real::new("");
    let mut h = start(&env, JobKind::Sync);
    env.file("right/old.txt", "x");
    look(&h, 1);
    job(&mut h, JobState::Asking);
    press(&mut h, "Not now");
    job(&mut h, JobState::Cancelled);
    assert!(h.state().state.dialog.is_none() && env.path("right/old.txt").exists());

    // Later it is asked anew.
    look(&h, 2);
    let id = job(&mut h, JobState::Asking);
    // Closing the window only puts it off. It can be found in several places.
    close(&mut h);
    assert_eq!(asked(&h), None);
    assert!(sees(&h, "Waits for your OK. 1 change: 1 deleted"));
    press(&mut h, "See changes");
    assert_eq!(asked(&h), Some(id));
    close(&mut h);
    h.state_mut().state.screen = Screen::Transfers;
    h.run_steps(3);
    assert!(sees(&h, "Waiting for your OK"));
    press(&mut h, "See changes");
    assert_eq!(asked(&h), Some(id));
    close(&mut h);
    press(&mut h, "Notifications");
    press(&mut h, "See changes");
    assert_eq!(asked(&h), Some(id));
}

#[test]
fn a_click_on_a_message_is_an_answer() {
    let env = Real::new("");
    let mut h = start(&env, JobKind::Sync);
    env.file("right/old.txt", "x");
    look(&h, 1);
    let id = job(&mut h, JobState::Asking);
    let click = |h: &mut Ui, answer| {
        h.state_mut().state.answered(answer);
        h.run_steps(3);
    };
    close(&mut h);
    h.state_mut().state.hidden = true;
    click(&mut h, Answer::Question(id));
    assert_eq!((h.state().state.hidden, asked(&h)), (false, Some(id)));
    click(&mut h, Answer::NotNow(id));
    job(&mut h, JobState::Cancelled);
    assert_eq!(asked(&h), None);

    // An old message, which the system still shows, does nothing to what was decided.
    click(&mut h, Answer::Question(id));
    click(&mut h, Answer::NotNow(id));
    assert_eq!(asked(&h), None);
    assert!(env.path("right/old.txt").exists());
    click(&mut h, Answer::Show(Screen::Downloads));
    assert_eq!(h.state().state.screen, Screen::Downloads);
}

#[test]
fn another_dialog_is_finished_first() {
    let env = Real::new("");
    let mut h = start(&env, JobKind::Sync);
    env.file("right/old.txt", "x");
    h.state_mut().state.show(Dialog::Stay);
    look(&h, 1);
    let id = job(&mut h, JobState::Asking);
    assert!(matches!(h.state().state.dialog, Some(Dialog::Stay)));
    // Not even a click throws away what is filled in there.
    h.state_mut().state.answered(Answer::Question(id));
    h.run_steps(3);
    assert!(matches!(h.state().state.dialog, Some(Dialog::Stay)));
    close(&mut h);
    assert_eq!(asked(&h), Some(id));
}

#[test]
fn it_does_not_cover_a_film() {
    let env = Real::new("");
    let mut h = start(&env, JobKind::Sync);
    let told = told(&mut h);
    env.file("right/old.txt", "x");
    let s = &mut h.state_mut().state;
    s.hidden = true;
    s.desktop.busy = Some(|| true);
    look(&h, 1);
    let id = job(&mut h, JobState::Asking);
    assert_eq!((h.state().state.hidden, texts(&told).len()), (true, 1));
    // It is there as soon as somebody opens the window.
    h.state_mut().state.show_window();
    h.run_steps(3);
    assert_eq!(asked(&h), Some(id));
}

#[test]
fn a_sync_that_would_delete_can_go_both_ways() {
    let env = Real::new("");
    let mut h = start(&env, JobKind::Sync);
    env.file("right/from the cloud.txt", "x");
    look(&h, 1);
    job(&mut h, JobState::Asking);
    assert!(sees(&h, "To keep what is only in"));
    press(&mut h, "Make this a two-way sync…");
    assert!(matches!(&h.state().state.dialog, Some(Dialog::Task(_))));
    press(&mut h, "Save");
    until(&mut h, "the preview", |h| sees(h, "never synced"));
    // It is no longer deleted, but comes over.
    assert!(sees(&h, "New: from the cloud.txt, "));
    press(&mut h, "Sync now and schedule");
    job(&mut h, JobState::Succeeded);
    assert!(env.path("left/from the cloud.txt").exists());
    assert_eq!(h.state().state.saved[0].spec.kind, JobKind::TwoWay);
    // The old question is void.
    let jobs = h.state().state.core().unwrap().jobs.jobs();
    assert!(jobs.iter().all(|j| j.state != JobState::Asking));
}

// Pictures

fn shown(preview: Preview, kind: JobKind) -> Asking {
    let cloud = Location::remote("gdrive").join("Work");
    let disk = Location {
        fs: "D:/".into(),
        path: "Backup".into(),
    };
    Asking {
        job: 1,
        name: "Work papers".into(),
        spec: JobSpec::new(kind, disk, vec![], cloud),
        shown: preview.into(),
        warning: None,
        at: moment(),
        since: Some(-1.0),
        typed: String::new(),
    }
}

fn many() -> Preview {
    let old = |path: &str, new, before, time: &str| Conflict {
        path: path.into(),
        new_size: new,
        old_size: before,
        new_time: "2026-12-30T09:00:00Z".into(),
        old_time: time.into(),
    };
    let long = "Trips/The whole family by the sea/2026/A very long name for a film that nobody \
                can read to its end because there is no room for it.mkv";
    let sizes = [
        ("beach.jpg", 2_201_000),
        ("notes/plan.pdf", 348_000),
        ("old.mp4", 83_886_080),
        (long, 4_294_967_296),
        ("Budget 2026.xlsx", 18_900),
    ];
    Preview {
        copies: vec!["Budget 2026.xlsx".into(), "report.docx".into(), long.into()],
        back: vec!["beach.jpg".into(), "notes/plan.pdf".into()],
        deletes: vec!["old.mp4".into()],
        back_deletes: vec!["Songs/first.mp3".into()],
        replaces: vec![old(
            "Budget 2026.xlsx",
            18_900,
            17_400,
            "2026-12-28T09:00:00Z",
        )],
        both: vec!["report.docx".into()],
        copy_bytes: 4_297_534_196,
        sizes: sizes.map(|(p, n)| (p.to_owned(), n)).into(),
        ..Preview::default()
    }
}

#[test]
fn questions_match_their_pictures() {
    let mut results = SnapshotResults::new();
    for (theme, mode) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        let fake = common::Fake {
            remotes: true,
            huge: false,
        };
        let mut h = common::fake(theme, fake, common::ready(), vec![]);
        until(&mut h, "start", |h| h.state().state.places.loaded);
        h.state_mut().state.traffic.frozen = true;
        h.state_mut().state.screen = Screen::Shares;
        let mut shot = |h: &mut Ui, name: &str, d: Asking| {
            let s: &mut State = &mut h.state_mut().state;
            s.show(Dialog::Asking(Box::new(d)));
            h.remove_cursor();
            h.run_steps(4);
            results.add(h.try_snapshot(format!("{name}_{mode}")));
        };
        shot(&mut h, "asking", shown(many(), JobKind::TwoWay));
        h.set_size(eframe::egui::vec2(900.0, 560.0));
        shot(&mut h, "asking_small", shown(many(), JobKind::TwoWay));
        h.set_size(eframe::egui::vec2(1280.0, 800.0));
        h.run_steps(4);
        let every = Preview {
            deletes: (0..100_000).map(|i| format!("photo {i:06}.jpg")).collect(),
            drastic: true,
            ..Preview::default()
        };
        let mut d = shown(every, JobKind::Sync);
        d.warning = Some("This would delete more files than the 50 you allowed.".into());
        shot(&mut h, "asking_many", d);
    }
}

#[test]
fn a_click_that_was_on_its_way_agrees_to_nothing() {
    common::STEP.set(0.02);
    let env = Real::new("");
    let mut h = start(&env, JobKind::Sync);
    env.file("right/old.txt", "x");
    look(&h, 1);
    let id = job(&mut h, JobState::Asking);
    h.get_by_label("Sync").click();
    h.run_steps(3);
    assert_eq!(asked(&h), Some(id));
    h.run_steps(35);
    h.get_by_label("Sync").click();
    h.run_steps(3);
    assert_eq!(asked(&h), None);
    job(&mut h, JobState::Succeeded);
    assert!(!env.path("right/old.txt").exists());
}
