//! Pictures of every screen, in both themes. Update with `UPDATE_SNAPSHOTS=1`.
mod common;
use common::{Fake, Ui, fake, harness, ready, until};
use eframe::egui::{self, Key, Modifiers, Theme};
use egui_kittest::{SnapshotResults, kittest::Queryable};
use remotarium_app::{
    App,
    dialogs::{
        Dialog, Handover, Question,
        schedule::Plan,
        transfer::{Edit, Sync},
    },
    pane::{Listing, Side},
    state::{Phase, Screen, State},
    widgets::command_form::Form,
};
use rt_core::{
    activity::{Use, Way},
    commands::{Command, Help},
    compare::{Comparison, What},
    daemon::DaemonState,
    files::Failure,
    handover::Remotes,
    jobs::{Existing, Job, JobKind, JobSpec, JobState},
    live::Live,
    location::Location,
    mounts::{MountSpec, Preset, Target},
    options::Options,
    preview::{Conflict, Preview},
    rc::types::Stats,
    safety::Item,
    schedule::Schedule,
    shares::{Kind, Reach, ShareSpec},
    tally::Day,
    tasks::{LastRun, Task},
    usage::Tree,
};

/// An hour of a day in December. The same picture in every time zone.
fn at(day: i8, hour: i8) -> u64 {
    let at = jiff::civil::date(2026, 12, day).at(hour, 30, 0, 0);
    let at = jiff::tz::TimeZone::system().to_timestamp(at).unwrap();
    at.as_second() as u64
}

fn job(
    id: i64,
    state: JobState,
    name: &str,
    error: Option<&str>,
    failures: &[(&str, &str)],
) -> Job {
    let to = Location {
        fs: "D:/".into(),
        path: "Backup".into(),
    };
    Job {
        id,
        state,
        spec: JobSpec {
            existing: Existing::Overwrite,
            per_file_limit: (id == 5).then(|| "5M".into()),
            ..JobSpec::new(
                JobKind::Copy,
                Location::remote("gdrive").join("Photos"),
                vec![Item {
                    name: name.into(),
                    is_dir: true,
                    size: -1,
                }],
                to,
            )
        },
        stats: Stats {
            transfers: 31,
            bytes: 3_865_470_566,
            ..Default::default()
        },
        failures: failures
            .iter()
            .map(|(n, e)| Failure {
                name: n.to_string(),
                error: e.to_string(),
            })
            .collect(),
        error: error.map(Into::into),
        left: vec![],
        finished_at: Some(at(24, 10) + id as u64 * 3600),
        tries: 0,
        again: false,
        plan: None,
    }
}

fn history() -> Vec<Job> {
    vec![
        job(1, JobState::Succeeded, "Music", None, &[]),
        job(
            2,
            JobState::Failed,
            "Documents",
            Some("googleapi: Error 403: storageQuotaExceeded"),
            &[("a.pdf", "quota"), ("b.pdf", "quota")],
        ),
        job(3, JobState::Cancelled, "Films", None, &[]),
        job(
            4,
            JobState::Interrupted,
            "Recordings",
            Some("rclone stopped before this finished."),
            &[],
        ),
        job(
            5,
            JobState::Failed,
            "Scans",
            Some("something odd happened"),
            &[],
        ),
    ]
}

fn app(theme: Theme) -> Ui {
    let mut h = fake(
        theme,
        Fake {
            remotes: true,
            huge: false,
        },
        ready(),
        history(),
    );
    until(&mut h, "both panes", |h| {
        let s = &h.state().state;
        [Side::Left, Side::Right].iter().all(|&p| {
            let t = s.pane(p).tab();
            t.listing == Listing::Ready && t.about.is_some()
        })
    });
    // `gdrive` has the interesting files.
    h.state_mut()
        .state
        .open(Side::Left, Some(Location::remote("gdrive")));
    until(&mut h, "gdrive", |h| h.query_by_label("Goa trip").is_some());
    h
}

fn pick(h: &mut Ui) {
    h.get_by_label("Goa trip").click();
    h.step();
    h.get_all_by_label("cover.jpg")
        .next()
        .unwrap()
        .click_modifiers(Modifiers::COMMAND);
    h.run_steps(3);
}

fn sync_dialog(h: &mut Ui) {
    let c = |path: &str, old: &str| Conflict {
        path: path.into(),
        new_size: 48_211,
        old_size: 51_900,
        new_time: "2026-12-01T09:00:00Z".into(),
        old_time: old.into(),
    };
    let preview = Preview {
        copies: (0..14).map(|i| format!("{i}")).collect(),
        copy_bytes: 31_000_000,
        replaces: vec![
            c("notes.txt", "2026-11-02T09:00:00Z"),
            c("Budget 2026.xlsx", "2026-12-20T09:00:00Z"),
        ],
        deletes: vec!["Old/plan.docx".into(), "Old".into()],
        ..Preview::default()
    };
    let s = &mut h.state_mut().state;
    let task = s.tasks.run(async { |_: &mut State| {} });
    let mut d = Sync::new(
        JobSpec::new(
            JobKind::Sync,
            Location::remote("gdrive").join("Work"),
            vec![],
            Location {
                fs: "D:/".into(),
                path: "Backup".into(),
            },
        ),
        task,
    );
    d.preview = Some(Ok(preview.into()));
    s.show(Dialog::Sync(Box::new(d)));
}

fn noon() -> jiff::ZonedDateTime {
    let noon = jiff::civil::date(2026, 12, 25).at(12, 0, 0, 0);
    noon.to_zoned_datetime(jiff::tz::TimeZone::system())
        .unwrap()
}

/// A film that plays, a file that a mounted drive uploads, and a document that was read.
fn in_use() -> Vec<Use> {
    let of = |name: &str, way, bytes, speed| Use {
        at: Location::remote("gdrive"),
        name: name.into(),
        way,
        bytes,
        size: bytes * 2,
        speed,
        active: speed > 0.0,
        last: at(25, 11) as i64,
        ..Use::default()
    };
    vec![
        of(
            "Goa trip/beach-walk.mov",
            Way::Received,
            1_288_490_188,
            3_565_158.0,
        ),
        of("Scans/lease.pdf", Way::Sent, 2_097_152, 1_153_433.0),
        of("tax receipt.pdf", Way::Received, 4_299_161, 0.0),
    ]
}

/// The preview of a two-way sync that did not run before, or did.
fn two_way(h: &mut Ui) {
    let s = &mut h.state_mut().state;
    let task = s.tasks.run(async { |_: &mut State| {} });
    let work = Location::remote("gdrive").join("Work");
    let disk = Location {
        fs: "D:/".into(),
        path: "Backup".into(),
    };
    let mut d = Sync::new(JobSpec::new(JobKind::TwoWay, work, vec![], disk), task);
    d.preview = Some(Ok(Preview {
        copies: vec!["plan.docx".into(), "Budget 2026.xlsx".into()],
        deletes: vec!["Old/plan.docx".into()],
        back: vec!["notes.txt".into()],
        both: vec!["Budget 2026.xlsx".into()],
        ..Preview::default()
    }
    .into()));
    s.show(Dialog::Sync(Box::new(d)));
}

fn schedule(h: &mut Ui) {
    let s = &mut h.state_mut().state;
    // It would run what is due by now.
    s.core().unwrap().clock.stop();
    s.core().unwrap().watcher.stop();
    s.pretend_now = Some(noon());
    for (i, when) in [(0, "0 20 * * 1,3,5"), (1, "30 2 L * *")] {
        let mut task = s.saved[i].clone();
        let action = task.spec.sync_action(Preview::default());
        let agreed = action.approve("").unwrap();
        let schedule = Schedule::new(when, &task.spec, String::new(), Some(&agreed), &noon());
        task.schedule = Some(schedule.unwrap());
        if i == 1 {
            task.spec.per_file_limit = None;
            task.spec.existing = Existing::Skip;
        }
        s.store.save_task(&task).unwrap();
    }
    s.load_tasks();
    let task = s.saved[0].clone();
    let mut plan = Plan::new(task, None, &noon());
    plan.places = Some(Ok(String::new()));
    plan.preview = Some(Ok(Preview {
        copies: vec!["plan.docx".into()],
        copy_bytes: 48_211,
        deletes: vec!["Old/plan.docx".into(), "Old".into()],
        ..Preview::default()
    }
    .into()));
    s.show(Dialog::Schedule(Box::new(plan)));
}

fn shares(h: &mut Ui) {
    let shares = h.state().state.core().unwrap().shares.clone();
    let add = |name: &str, kind, reach, user: &str, password: &str| {
        let spec = ShareSpec {
            id: 0,
            from: Location::remote("gdrive").join(name),
            kind,
            reach,
            port: Some(47_611),
            user: user.into(),
            read_only: true,
            at_start: false,
            places: None,
        };
        shares.save(spec, Some(password), true).unwrap()
    };
    let films = add("Films", Kind::Web, Reach::ThisComputer, "me", "secret");
    add("Music", Kind::Dlna, Reach::Network, "", "");
    h.state_mut().state.start_share(films);
    until(h, "the share", |_| shares.list()[0].state.is_on());
}

fn mounts(h: &mut Ui) {
    let mounts = h.state().state.core().unwrap().mounts.clone();
    for (name, preset) in [("Films", Preset::Stream), ("Work", Preset::Edit)] {
        let from = Location::remote("gdrive").join(name);
        let target = Target::Path("X:".into());
        let spec = MountSpec {
            id: 0,
            from,
            target,
            preset,
            read_only: false,
            at_start: false,
        };
        mounts.save(spec).unwrap();
    }
    if cfg!(windows) {
        // This drive exists everywhere, so it does not look as if it still had to appear.
        let spec = MountSpec {
            target: Target::Path("C:".into()),
            ..mounts.list()[0].spec.clone()
        };
        let id = mounts.save(spec).unwrap();
        h.state_mut().state.mount(id);
        until(h, "the drive", |_| mounts.list()[0].state.is_on());
    }
}

fn tasks(h: &mut Ui) {
    let work = Location::remote("gdrive").join("Work");
    let disk = Location {
        fs: "D:/".into(),
        path: "Backup".into(),
    };
    let last = |state, error: Option<&str>| {
        let error = error.map(Into::into);
        Some(LastRun {
            at: at(24, 18),
            state,
            error,
        })
    };
    let options = "--exclude=*.tmp --exclude=Private/** --max-age=30d";
    let mut photos = JobSpec::new(JobKind::Copy, work.clone(), vec![], disk.clone());
    photos.whole = true;
    photos.options = Options::parse(options).unwrap();
    let s = &mut h.state_mut().state;
    for (name, spec, last_run) in [
        (
            "Work backup",
            JobSpec::new(JobKind::Sync, work, vec![], disk),
            last(JobState::Succeeded, None),
        ),
        (
            "Recent photos",
            photos.clone(),
            last(JobState::Failed, Some("no space left")),
        ),
        ("Music to the phone", photos, None),
    ] {
        let name = name.into();
        let task = Task {
            id: 0,
            name,
            spec,
            last_run,
            schedule: None,
        };
        s.store.save_task(&task).unwrap();
    }
    s.load_tasks();
    s.screen = Screen::Tasks;
}

/// Days with transfers, of which some went wrong.
fn days(s: &mut State) {
    let gb = |n: f64| (n * 1_073_741_824.0) as i64;
    let add = |month: i8, day: i8, sent: f64, received: f64, failed: i64| {
        let date = jiff::civil::date(2026, month, day);
        let day = Day {
            date,
            bytes: gb(sent + received),
            sent: gb(sent),
            received: gb(received),
            files: 40,
            done: 3,
            failed,
            // Films and documents.
            opened: gb(received / 2.0),
        };
        s.store.add_day(&day).unwrap();
    };
    for (day, sent, received, failed) in [
        (2, 3.0, 1.0, 0),
        (9, 9.5, 2.0, 1),
        (14, 6.0, 0.4, 0),
        (17, 8.0, 4.1, 0),
        (19, 2.0, 4.5, 0),
        (20, 7.0, 3.2, 0),
        (22, 1.5, 0.4, 2),
        (23, 11.0, 2.4, 0),
        (24, 4.0, 3.9, 0),
        (25, 6.5, 2.8, 0),
    ] {
        add(12, day, sent, received, failed);
    }
    for (month, n) in [(4, 40.0), (6, 75.0), (7, 20.0), (9, 96.0), (11, 62.0)] {
        add(month, 11, n * 0.7, n * 0.3, 0);
    }
}

fn dashboard(h: &mut Ui, shot: &mut impl FnMut(&mut Ui, &str)) {
    let s = &mut h.state_mut().state;
    days(s);
    s.pretend_now = Some(noon());
    s.screen = Screen::Dashboard;
    until(h, "storage", |h| {
        h.state().state.dashboard.spaces.len() == 4
    });
    shot(h, "dashboard");
    let traffic = &mut h.state_mut().state.traffic;
    traffic.pretend = Some((in_use(), [0, 0]));
    traffic.pretend.as_mut().unwrap().0[0].at = Location::remote("gdrive").join("Films");
    traffic.samples.clear();
    // Up and down, as they go for a minute.
    for i in 0..60 {
        let wave = |a: f64, b: f64| (1.0 + (f64::from(i) / a).sin() * b).max(0.0);
        let sample = [1.1e6 * wave(4.0, 0.5), 3.4e6 * wave(7.0, 0.3)];
        traffic.samples.push_back(sample);
    }
    h.get_by_label("Live").click();
    h.run_steps(3);
    shot(h, "dashboard_live");
    h.state_mut().state.screen = Screen::Transfers;
    shot(h, "transfers_in_use");
    let s = &mut h.state_mut().state;
    s.traffic.pretend = None;
    s.traffic.samples.clear();
    s.screen = Screen::Dashboard;
    h.run_steps(3);
    h.get_by_label("Week").click();
    h.state_mut().state.widen(true);
    h.run_steps(20);
    shot(h, "sidebar");
    h.state_mut().state.screen = Screen::Files;
    h.set_size(egui::vec2(900.0, 560.0));
    shot(h, "sidebar_small");
    h.set_size(egui::vec2(1280.0, 800.0));
    h.state_mut().state.widen(false);
    h.state_mut().state.screen = Screen::Dashboard;
    h.run_steps(20);
    h.get_by_label("Year").click();
    h.get_by_label("Free").click();
    h.get_by_label("22 December").click();
    h.run_steps(3);
    // The smallest window there can be.
    h.set_size(egui::vec2(900.0, 560.0));
    shot(h, "dashboard_small");
    h.state_mut().state.screen = Screen::Settings;
    shot(h, "settings_small");
    h.state_mut().state.screen = Screen::Tools;
    h.state_mut().state.open_command("dedupe");
    shot(h, "command_small");
    h.state_mut().state.open_command("check");
    shot(h, "compare_small");
    let task = h.state().state.saved[1].clone();
    let edit = Box::new(Edit::new(task, &noon()));
    h.state_mut().state.show(Dialog::Task(edit));
    shot(h, "edit_task_small");
    // The other way out of a dialog.
    h.get_by_label("Close this window").click();
    h.run_steps(3);
    assert!(h.state().state.dialog.is_none());
    h.state_mut().state.screen = Screen::Dashboard;
    h.set_size(egui::vec2(1280.0, 800.0));
    h.run_steps(4);
    plans(h, shot);
}

/// What a click on a day of the calendar leads to.
fn plans(h: &mut Ui, shot: &mut impl FnMut(&mut Ui, &str)) {
    h.get_by_label_contains("31 December").click();
    h.run_steps(3);
    for (label, text) in [("From", "gdrive:Photos"), ("To", "D:/Backup")] {
        h.get_by_label(label).focus();
        h.run_steps(2);
        h.get_by_label(label).type_text(text);
        h.run_steps(2);
        h.key_press(Key::Tab);
        h.run_steps(3);
    }
    shot(h, "plan_once");
    h.set_size(egui::vec2(900.0, 560.0));
    shot(h, "plan_small");
    h.set_size(egui::vec2(1280.0, 800.0));
    h.run_steps(4);
    h.get_by_label("On changes").click();
    h.run_steps(3);
    shot(h, "plan_changes");
    h.get_by_label("Repeat").click();
    h.run_steps(3);
    h.get_by_label("Two-way sync").click();
    h.run_steps(3);
    h.get_by_label("Weekly").click();
    h.run_steps(3);
    h.get_by_label("Starting").click();
    h.run_steps(3);
    shot(h, "plan_repeat");
    h.key_press(Key::Escape);
    h.run_steps(3);

    let s = &mut h.state_mut().state;
    let mut task = s.saved[0].clone();
    (task.id, task.schedule, task.name) = (0, None, "Sync Work both ways".into());
    task.spec.kind = JobKind::TwoWay;
    let mut plan = Plan::new(task, None, &noon());
    plan.back = Some(Box::new(Edit::blank(&noon())));
    plan.places = Some(Ok(String::new()));
    plan.preview = Some(Ok(Preview {
        copies: vec!["plan.docx".into()],
        back: vec!["notes.txt".into(), "Scans/lease.pdf".into()],
        first: true,
        ..Preview::default()
    }
    .into()));
    s.show(Dialog::Schedule(Box::new(plan)));
    shot(h, "plan_first_sync");
    h.key_press(Key::Escape);
    h.run_steps(3);
}

#[test]
fn the_dashboard_answers_what_is_asked() {
    let mut h = app(Theme::Dark);
    let s = &mut h.state_mut().state;
    s.core().unwrap().clock.stop();
    s.core().unwrap().watcher.stop();
    days(s);
    s.pretend_now = Some(noon());
    h.get_by_label("Dashboard").click();
    until(&mut h, "storage", |h| {
        h.query_by_label_contains("Used space").is_some()
    });
    // What wraps another remote would count twice.
    let names = |h: &Ui| -> Vec<String> {
        let spaces = &h.state().state.dashboard.spaces;
        spaces.iter().map(|s| s.at.root_name().to_owned()).collect()
    };
    assert_eq!(names(&h).len(), 4);
    assert!(!names(&h).contains(&"vault".to_owned()));
    let sees = |h: &Ui, label: &str| h.query_by_label(label).is_some();
    assert!(sees(&h, "Downloads and uploads: 49.2 GB in all"));
    assert!(sees(&h, "Down: 17.2 GB") && sees(&h, "Up: 32.0 GB"));
    h.get_by_label("Choose what counts").click();
    h.run_steps(3);
    h.get_by_label("Only downloads").click();
    h.run_steps(3);
    assert!(sees(&h, "Downloads: 17.2 GB in all") && !sees(&h, "Up: 32.0 GB"));
    h.get_by_label("Month").click();
    h.run_steps(3);
    assert!(sees(&h, "Downloads: 24.7 GB in all"));

    // What is played now counts at once, and shows with its speed.
    h.state_mut().state.traffic.pretend = Some((in_use(), [1 << 30, 3 << 30]));
    h.run_steps(3);
    assert!(sees(&h, "Downloads: 27.7 GB in all"));
    let film = "beach-walk.mov, Read from gdrive:Goa trip, 1.2 GB, 3.4 MB/s";
    assert!(sees(&h, film));
    h.get_by_label("Live").click();
    h.run_steps(3);
    assert!(sees(&h, "Down: 3.4 MB/s") && sees(&h, "Up: 1.1 MB/s"));
    assert!(!sees(&h, "Choose what counts"));
    h.state_mut().state.traffic.pretend = None;
    h.get_by_label("Month").click();
    h.run_steps(3);

    h.get_by_label("The month before").click();
    h.run_steps(3);
    assert!(h.query_by_label("30 November").is_some());
    assert!(h.query_by_label("31 November").is_none());

    // The fields and tiles lead to other screens.
    h.get_by_label("Open transfers").click();
    h.run_steps(3);
    assert!(h.state().state.screen == Screen::Transfers);
}

#[test]
fn the_sidebar_opens_and_is_remembered() {
    let mut h = app(Theme::Dark);
    let width = |h: &Ui| h.get_by_label("Mounts").rect().width();
    let narrow = width(&h);
    h.get_by_label("Show names (Ctrl+B)").click();
    h.run_steps(20);
    assert!(width(&h) > narrow + 100.0, "{}", width(&h));
    let kept = |h: &Ui| {
        let s = &h.state().state;
        State::new(s.tasks.clone(), s.store.clone(), "data".into()).wide
    };
    assert!(kept(&h));
    // It still leads to the screens, along its whole width.
    let tasks = h.get_by_label("Tasks").rect();
    let end = tasks.right_center() - egui::vec2(8.0, 0.0);
    h.drag_at(end);
    h.step();
    h.drop_at(end);
    h.run_steps(3);
    assert!(h.state().state.screen == Screen::Tasks);

    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.run_steps(20);
    assert_eq!(width(&h), narrow);
    assert!(!kept(&h));
}

fn tools(h: &mut Ui, shot: &mut impl FnMut(&mut Ui, &str)) {
    let s = &mut h.state_mut().state;
    let command = |(path, about): &(&str, &str)| Command {
        path: (*path).into(),
        about: (*about).into(),
    };
    let all = [
        ("about", "Get quota information from the remote."),
        ("archive create", "Archive source file(s) to destination."),
        ("archive extract", "Extract archives."),
        ("check", "Checks the files match."),
        ("cleanup", "Clean up the remote if possible."),
        ("dedupe", "Interactively find duplicate files."),
        ("delete", "Remove the files in path."),
        ("hashsum", "Produces a hashsum file for all the objects."),
        ("ncdu", "Explore a remote with a text based user interface."),
        ("size", "Prints the total size and number of objects."),
    ];
    s.tools.all = Some(Ok(all.iter().map(command).collect()));
    s.screen = Screen::Tools;
    shot(h, "tools");

    let s = &mut h.state_mut().state;
    let mut form = Form::new("dedupe", "Interactively find duplicate files.");
    form.loaded(Ok(Help::parse(include_str!("dedupe.txt"))));
    form.fill_place(Location::parse("gdrive:Photos").as_ref(), &[]);
    s.tools.forms.insert("dedupe".into(), form);
    s.open_command("dedupe");
    shot(h, "command");

    let s = &mut h.state_mut().state;
    let mut call = s.tools.forms["dedupe"].call();
    call.flags = vec![("dedupe-mode".into(), "newest".into())];
    s.show(Dialog::Command(Box::new(Question::new(call, true))));
    shot(h, "command_question");
    h.key_press(Key::Escape);
    h.run_steps(3);

    let set = |all: &[(&str, &str)]| {
        let one = |(k, v): &(&str, &str)| (k.to_string(), v.to_string());
        all.iter().map(one).collect()
    };
    let mut d = Handover::new(&Remotes::from([
        ("gdrive".into(), set(&[("type", "drive")])),
        (
            "films".into(),
            set(&[("type", "crypt"), ("remote", "gdrive:enc")]),
        ),
        (
            "nas".into(),
            set(&[("type", "alias"), ("remote", "D:/Media")]),
        ),
    ]));
    d.remotes[0].chosen = true;
    d.address = "192.168.1.20:47620".into();
    d.code = "ABCD-EFGH-JKLM".into();
    d.error = Some("The code is wrong.".into());
    h.state_mut().state.show(Dialog::Handover(Box::new(d)));
    shot(h, "handover");
    h.key_press(Key::Escape);
    h.run_steps(3);

    let s = &mut h.state_mut().state;
    s.open_command("check");
    let mut c = Comparison {
        same: 1204,
        done: true,
        ..Comparison::default()
    };
    for (what, path) in [
        (What::Differs, "Budget 2026.xlsx"),
        (What::OnlyInOne, "Goa trip/beach-walk.mov"),
        (What::OnlyInOne, "Goa trip/market.jpg"),
        (What::OnlyInTwo, "Old/plan.docx"),
    ] {
        c.found.push((what, path.into()));
    }
    shot(h, "compare_empty");
    let s = &mut h.state_mut().state;
    s.open_command("ncdu");
    shot(h, "usage_empty");
    let s = &mut h.state_mut().state;
    s.open_command("check");
    let inside = s.tasks.enter();
    let mut tree = Tree::default();
    for (path, size) in [
        ("Films/Holiday.mkv", 5_400_000_000),
        ("Films/Wedding.mp4", 2_100_000_000),
        ("Goa trip/beach-walk.mov", 1_900_000_000),
        ("Scans/passport.pdf", 2_400_000),
        ("birthday.mp4", 1_288_490_188),
        ("notes.txt", 2048),
    ] {
        tree.add(path, size);
    }
    tree.done = true;
    let live = (Live::of(c), Live::of(tree));
    drop(inside);
    s.tools.compare.one = "gdrive:Work".into();
    s.tools.compare.two = "D:/Backup".into();
    s.tools.compare.live = Some(live.0);
    shot(h, "compare");
    let s = &mut h.state_mut().state;
    s.tools.usage.place = "gdrive:".into();
    s.tools.usage.top = "gdrive:".into();
    s.tools.usage.live = Some(live.1);
    s.open_command("ncdu");
    shot(h, "usage");

    // Choosing a place, and in a small window.
    let form = Form::new("size", "Prints the total size and number of objects.");
    let s = &mut h.state_mut().state;
    s.tools.forms.insert("size".into(), form);
    let help = Help::parse(
        "Usage:\n  rclone size remote:path [flags]\n\nFlags:\n      --json   Format output as JSON\n",
    );
    s.tools.forms.get_mut("size").unwrap().loaded(Ok(help));
    s.open_command("size");
    h.run_steps(3);
    h.get_by_label("Show places").click();
    shot(h, "places");
    h.get_all_by_label("gdrive:").last().unwrap().click();
    until(h, "the folder", |h| h.query_by_label("Goa trip").is_some());
    h.set_size(egui::vec2(900.0, 560.0));
    shot(h, "places_small");
    h.set_size(egui::vec2(1280.0, 800.0));
    h.key_press(Key::Escape);
    h.run_steps(3);

    h.state_mut().state.toggle_palette();
    h.run_steps(3);
    h.get_by_label("Search everything").type_text("back");
    h.run_steps(3);
    shot(h, "palette");
    h.key_press(Key::Escape);
    h.run_steps(3);
}

#[test]
fn screens_match_their_pictures() {
    let mut results = SnapshotResults::new();
    for (theme, mode) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        let mut h = app(theme);
        // The clock would add to it while the pictures are taken.
        h.state_mut().state.traffic.frozen = true;
        h.state_mut().state.traffic.samples.clear();
        let mut shot = |h: &mut Ui, name: &str| {
            h.remove_cursor();
            h.run_steps(4);
            results.add(h.try_snapshot(format!("{name}_{mode}")));
        };
        pick(&mut h);
        shot(&mut h, "files");

        h.key_press(Key::Delete);
        until(&mut h, "sizes", |h| {
            h.query_by_label("93 files, 4.7 GB").is_some()
        });
        shot(&mut h, "delete");
        h.key_press(Key::Escape);
        h.run_steps(3);

        h.key_press(Key::F6);
        until(&mut h, "conflicts", |h| {
            h.query_by_label("Replace them").is_some()
        });
        shot(&mut h, "conflicts");
        h.key_press(Key::Escape);
        h.run_steps(3);
        sync_dialog(&mut h);
        shot(&mut h, "sync");
        h.key_press(Key::Escape);
        h.run_steps(3);
        h.key_press(Key::F6);
        until(&mut h, "conflicts", |h| {
            h.query_by_label("Replace them").is_some()
        });
        h.get_all_by_label("Move").last().unwrap().click();
        until(&mut h, "progress", |h| h.query_by_label("68%").is_some());
        let wave = |i: i32| 9e6 + 4e6 * (f64::from(i) / 5.0).sin();
        h.state_mut().state.traffic.samples = (0..42).map(|i| [0.0, wave(i)]).collect();
        shot(&mut h, "files_copying");
        // The smallest window there can be.
        h.set_size(egui::vec2(900.0, 560.0));
        shot(&mut h, "files_small");
        h.set_size(egui::vec2(1280.0, 800.0));
        h.run_steps(4);

        h.state_mut().state.screen = Screen::Transfers;
        h.state_mut().state.expanded_job = Some(2);
        h.state_mut().state.notice = None;
        shot(&mut h, "transfers");

        tasks(&mut h);
        shot(&mut h, "tasks");
        let task = h.state().state.saved[1].clone();
        h.state_mut()
            .state
            .show(Dialog::Task(Box::new(Edit::new(task, &noon()))));
        h.run_steps(3);
        h.get_by_label("More options (3 set)").click();
        shot(&mut h, "edit_task");
        h.get_by_label("More options (3 set)").click();
        h.get_by_label("On changes").click();
        h.run_steps(3);
        shot(&mut h, "edit_task_changes");
        h.key_press(Key::Escape);
        h.run_steps(3);
        two_way(&mut h);
        shot(&mut h, "two_way");
        schedule(&mut h);
        shot(&mut h, "schedule");
        h.key_press(Key::Escape);
        h.run_steps(3);
        shot(&mut h, "scheduled");

        h.state_mut().state.screen = Screen::Shares;
        let photos = Location::remote("gdrive").join("Photos");
        h.state_mut().state.ask_share(photos);
        h.run_steps(3);
        h.get_by_label("Every device in my network").click();
        shot(&mut h, "share");
        h.key_press(Key::Escape);
        shares(&mut h);
        shot(&mut h, "shares");

        h.state_mut().state.screen = Screen::Mounts;
        let photos = Location::remote("gdrive").join("Photos");
        h.state_mut().state.ask_mount(photos);
        shot(&mut h, "mount");
        h.key_press(Key::Escape);
        mounts(&mut h);
        shot(&mut h, "mounts");

        h.state_mut().state.screen = Screen::Remotes;
        shot(&mut h, "remotes");
        h.get_by_label("Add a remote").click();
        until(&mut h, "providers", |h| {
            h.query_by_label("Google Drive").is_some()
        });
        h.get_by_label("Google Drive").click();
        until(&mut h, "form", |h| {
            h.query_by_label("Client ID (optional)").is_some()
        });
        shot(&mut h, "add_remote");
        h.get_by_label("Encrypt/Decrypt a remote").click();
        h.run_steps(4);
        h.get_by_label("Show places").click();
        until(&mut h, "the remotes", |h| {
            h.query_by_label("vault:").is_some()
        });
        shot(&mut h, "add_crypt");
        h.key_press(Key::Escape);
        h.run_steps(3);

        tools(&mut h, &mut shot);

        h.state_mut().state.screen = Screen::Settings;
        // Not whichever one this computer has.
        h.state_mut().state.use_player("vlc".as_ref());
        shot(&mut h, "settings");
        dashboard(&mut h, &mut shot);

        let mut h = fake(
            theme,
            Fake {
                remotes: false,
                huge: false,
            },
            ready(),
            vec![],
        );
        until(&mut h, "places", |h| {
            let right = h.state().state.pane(Side::Right).tab();
            let done = right.about.is_some() && right.listing == Listing::Ready;
            done && h.query_by_label("Add a remote").is_some()
        });
        shot(&mut h, "first_run");

        let locked = DaemonState::NeedsConfigPassword { wrong: true };
        let mut h = fake(
            theme,
            Fake {
                remotes: true,
                huge: false,
            },
            locked,
            vec![],
        );
        shot(&mut h, "unlock");

        let mut h = harness(theme, |ctx| {
            let mut app = App::with_core(ctx, "data".into(), |s| {
                let (_, rx) = tokio::sync::watch::channel(ready());
                let client = rt_core::rc::Client::new(std::sync::Arc::new(Fake {
                    remotes: false,
                    huge: false,
                }));
                remotarium_app::backend::Core::connect(
                    &s.tasks,
                    Default::default(),
                    client,
                    rx,
                    s.store.clone(),
                    s.secrets.clone(),
                    "data".as_ref(),
                    rt_core::mounts::MountFolder::own("data/mounts".into()),
                    None,
                )
                .unwrap()
            })
            .unwrap();
            app.state.phase = Phase::NeedRclone("Remotarium uses rclone to reach your storage, and could not find it on this computer.".into());
            app
        });
        shot(&mut h, "need_rclone");
    }
}

#[test]
fn job_row_shows_each_state() {
    let mut h = app(Theme::Dark);
    h.state_mut().state.screen = Screen::Transfers;
    h.run_steps(3);
    for text in [
        "2 items failed. The destination is out of space. Free some up, then retry.",
        "Something odd happened.",
        "rclone stopped before this finished. 31 files, 3.6 GB finished.",
        "Retry what failed",
        "Copy Music",
        "Copy Films",
    ] {
        assert!(
            h.query_all_by_label_contains(text).next().is_some(),
            "{text}"
        );
    }
    assert_eq!(h.get_all_by_label("Resume").count(), 2);
}

#[test]
fn job_limit_is_labelled_per_file() {
    let mut h = app(Theme::Dark);
    pick(&mut h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F5);
    until(&mut h, "dialog", |h| {
        h.query_by_label("Replace them").is_some()
    });
    assert!(
        h.query_all_by_label("Speed limit for each file")
            .next()
            .is_some()
    );
    h.key_press(Key::Escape);
    h.state_mut().state.screen = Screen::Transfers;
    h.run_steps(3);
    assert!(h.query_all_by_label("Total speed limit").next().is_some());
    assert!(
        h.query_all_by_label_contains("5 MB/s for each file")
            .next()
            .is_some()
    );
}

fn huge() -> Ui {
    let mut h = fake(
        Theme::Dark,
        Fake {
            remotes: true,
            huge: true,
        },
        ready(),
        vec![],
    );
    until(&mut h, "50,000 files", |h| {
        h.state().state.pane(Side::Left).tab().rows.len() == 50_000
    });
    h
}

#[test]
fn only_visible_rows_are_laid_out() {
    let mut h = huge();
    let rows = |h: &Ui| h.get_all_by_label_contains("photo ").count();
    assert!((20..120).contains(&rows(&h)), "{}", rows(&h));
    h.key_press(Key::End);
    h.run_steps(5);
    let tab = h.state().state.pane(Side::Left).tab();
    assert_eq!(
        tab.cursor,
        Some(49_999),
        "{:?}",
        h.ctx.memory(|m| m.focused())
    );
    let seen: Vec<_> = h
        .query_all_by_label_contains("photo ")
        .map(|n| format!("{:?}", n.rect().top()))
        .collect();
    assert!(
        h.query_all_by_label("photo 49999.jpg").next().is_some(),
        "{seen:?}"
    );
    assert!(rows(&h) < 120);
}

#[test]
fn a_list_scrolls_while_files_are_dragged_to_its_end() {
    let mut h = huge();
    let name = "photo 00003.jpg";
    let from = h.get_all_by_label(name).next().unwrap().rect().center();
    let end = egui::pos2(from.x, 775.0);
    h.drag_at(from);
    h.step();
    for i in 1..=5 {
        h.hover_at(from + (end - from) * (i as f32 / 5.0));
        h.step();
    }
    h.run_steps(60);
    let left = |h: &Ui| h.query_all_by_label(name).count();
    // The other pane shows the same list, and stays where it is.
    assert_eq!(left(&h), 1);
    // Still being dragged, though its row is out of view.
    assert!(egui::DragAndDrop::has_any_payload(&h.ctx));
    h.drop_at(end);
    h.run_steps(3);
    assert!(!egui::DragAndDrop::has_any_payload(&h.ctx));
    assert!(h.state().state.dialog.is_none());
}

/// Run with `cargo test --release -p rt-app -- --ignored --nocapture frame_time`.
#[test]
#[ignore]
fn frame_time_with_50_000_files() {
    let mut h = huge();
    h.run_steps(5);
    let start = std::time::Instant::now();
    for i in 0..200 {
        h.key_press(if i % 2 == 0 {
            Key::PageDown
        } else {
            Key::ArrowDown
        });
        h.step();
    }
    let frame = start.elapsed() / 200;
    println!("frame: {frame:?}");
    assert!(frame.as_millis() < 16);
    let start = std::time::Instant::now();
    h.state_mut().state.pane_mut(Side::Left).tab_mut().arrange();
    println!("sort: {:?}", start.elapsed());
}
