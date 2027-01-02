//! Remotarium without a window, and an ordinary one that shows it, over a real connection.
mod common;
use common::{Fake, Real, fake, rclone, ready, until};
use eframe::egui::{DroppedFile, Event, Modifiers, PointerButton, Pos2, Theme, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use remotarium_app::{
    backend::Core,
    desktop::notify::{Answer, Kind, Message, News},
    dialogs::Dialog,
    pane::Side,
    peek::{Found, Shown},
    remote::{
        client::Session,
        server::{Handle, INCOMING, Options, Server},
        window,
    },
    state::{Screen, State},
};
use rt_core::{jobs::JobState, link::Peer, location::Location, mpv::Mpv, store::Store};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc::channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

type Ui = common::Ui;

/// A program without a window, in a thread of this one.
struct Running {
    handle: Handle,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    /// The same way as `remotarium-cli run` starts it.
    fn start(env: &Real) -> Self {
        Self::start_at(env, 0)
    }
    fn start_at(env: &Real, port: u16) -> Self {
        let data = env.path("server");
        std::fs::create_dir_all(&data).unwrap();
        {
            let store = Store::open(&data.join("remotarium.db")).unwrap();
            let path = rclone();
            store
                .set_setting("rclone_path", Some(&path.to_string_lossy()))
                .unwrap();
            // Tests ask nobody outside.
            store.set_setting("check_updates", Some("no")).unwrap();
        }
        let (tx, rx) = channel();
        let thread = std::thread::spawn(move || {
            let options = Options {
                data,
                port,
                announce: false,
                mounts: None,
            };
            let server = Server::start(options, None).unwrap();
            tx.send(server.handle()).unwrap();
            server.run();
        });
        let me = Self {
            handle: rx.recv().unwrap(),
            thread: Some(thread),
        };
        me.wait("rclone", |s| s.core().is_some() && s.places.loaded);
        me.handle.with(|app| {
            app.state.decoder = env!("CARGO_BIN_EXE_remotarium").into();
        });
        me
    }

    fn ask<T: Send + 'static>(&self, what: impl FnOnce(&mut State) -> T + Send + 'static) -> T {
        self.handle.ask(what).expect("it runs")
    }

    fn wait(&self, what: &str, ok: impl Fn(&mut State) -> bool + Send + Sync + 'static) {
        let (begun, ok) = (Instant::now(), Arc::new(ok));
        loop {
            let ok = ok.clone();
            if self.ask(move |s| ok(s)) {
                return;
            }
            assert!(begun.elapsed() < Duration::from_secs(20), "waited: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn address(&self) -> String {
        format!("127.0.0.1:{}", self.handle.host.port())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.handle.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The app on somebody's desk, and its window with the other computer.
struct Desk {
    app: Ui,
    window: Harness<'static, Option<Arc<Session>>>,
    told: Arc<Mutex<Vec<News>>>,
    _env: Real,
}

impl Desk {
    fn new() -> Self {
        Self::with("")
    }
    fn with(config: &str) -> Self {
        let env = Real::new(config);
        let mut app = env.app();
        let told = common::told(&mut app);
        app.state_mut().state.data = env.path("data");
        std::fs::create_dir_all(env.path("data")).unwrap();
        Self {
            app,
            window: window(),
            told,
            _env: env,
        }
    }

    /// As a person does it.
    fn pair(&mut self, with: &Running) {
        let code = with.handle.host.let_in().unwrap();
        self.pair_with(with.address(), &code);
    }
    fn pair_with(&mut self, address: String, code: &str) {
        let h = &mut self.app;
        h.state_mut().state.ask_connect();
        h.run_steps(4);
        for (label, text) in [("Name or address", address), ("Code", code.to_lowercase())] {
            let field = h
                .get_all_by_label(label)
                .find(|n| n.accesskit_node().is_text_input());
            field.unwrap().focus();
            h.step();
            h.get_all_by_label(label)
                .find(|n| n.accesskit_node().is_text_input())
                .unwrap()
                .type_text(&text);
            h.run_steps(2);
        }
        h.get_by_label("Pair and open").click();
        until(h, "the pairing", |h| {
            h.state().state.links.open.len() == 1 && h.state().state.dialog.is_none()
        });
        self.show();
    }

    fn show(&mut self) {
        // What the other computer shows is drawn by itself, so both can be used at once.
        self.app.state_mut().state.links.shown = None;
        let session = self.app.state().state.links.open[0].clone();
        *self.window.state_mut() = Some(session);
        self.until("its picture", |d| d.is_on());
    }

    fn is_on(&self) -> bool {
        let session = self.window.state().as_ref().unwrap();
        session.is_shown()
    }

    fn step(&mut self) {
        self.app.step();
        self.window.step();
    }
    fn until(&mut self, what: &str, ok: impl Fn(&Self) -> bool) {
        let begun = Instant::now();
        while !ok(self) {
            assert!(begun.elapsed() < Duration::from_secs(20), "waited: {what}");
            std::thread::sleep(Duration::from_millis(3));
            self.step();
        }
    }
    fn rest(&mut self) {
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(5));
            self.step();
        }
    }
    fn click(&mut self, pos: Pos2) {
        for pressed in [true, false] {
            let events = &mut self.window.input_mut().events;
            events.push(Event::PointerMoved(pos));
            events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            self.window.step();
        }
    }
    fn sees(&self, text: &str) -> bool {
        self.window.query_by_label_contains(text).is_some()
    }
}

fn window() -> Harness<'static, Option<Arc<Session>>> {
    let mut ready = false;
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_theme(Theme::Dark)
        .with_step_dt(1.0 / 60.0)
        .allow_missing_glyphs()
        .build_ui_state(
            move |ui, session: &mut Option<Arc<Session>>| {
                if !std::mem::replace(&mut ready, true) {
                    remotarium_app::theme::install(ui.ctx());
                }
                if let Some(s) = session {
                    window::page(ui, s, false);
                }
            },
            None,
        )
}

/// Where something is in a window of this size.
fn place(label: &str) -> Pos2 {
    let all = Fake {
        remotes: true,
        huge: false,
    };
    let mut h = fake(Theme::Dark, all, ready(), vec![]);
    h.run_steps(4);
    h.get_all_by_label(label).next().unwrap().rect().center()
}

fn core(s: &State) -> &Core {
    s.core().expect("it runs")
}

#[test]
fn a_paired_device_uses_the_other_computer() {
    let env = Real::new("");
    let server = Running::start(&env);
    let mut desk = Desk::new();
    desk.pair(&server);
    assert_eq!(server.handle.host.devices().len(), 1);

    let at = place("Tasks");
    desk.rest();
    desk.click(at);
    desk.rest();
    server.wait("the click", |s| s.screen == Screen::Tasks);

    // How long a click takes until something else is seen.
    let mut times = vec![];
    for label in ["Tools", "Tasks", "Tools", "Tasks", "Tools", "Tasks"] {
        let at = place(label);
        desk.rest();
        let before = desk.window.state().as_ref().unwrap().pictures();
        let begun = Instant::now();
        desk.click(at);
        while desk.window.state().as_ref().unwrap().pictures() < before + 2 {
            assert!(begun.elapsed() < Duration::from_secs(5));
            desk.window.step();
        }
        times.push(begun.elapsed());
    }
    times.sort();
    println!("from a click to the next picture: {times:?}");
}

#[test]
fn a_second_device_sees_everything_that_the_first_one_set_up() {
    let env = Real::new("");
    env.file("films/a.txt", "x");
    let mut server = Running::start(&env);
    let mut first = Desk::new();
    first.pair(&server);
    let films = env.path("films");
    server.ask(move |s| {
        s.screen = Screen::Files;
        s.open(Side::Left, Some(Location::local(&films)));
        s.store.set_setting("theme", Some("light")).unwrap();
    });
    let key = first.app.state().state.links.open[0].key.clone();

    let mut second = Desk::new();
    second.pair(&server);
    assert_eq!(server.handle.host.devices().len(), 2);
    let films = env.path("films");
    server.wait("the same folder", move |s| {
        s.screen == Screen::Files
            && s.pane(Side::Left).tab().at == Some(Location::local(&films))
            && s.core().is_some()
    });
    first.until("the news", |d| d.sees("Opened on"));
    // It can have it back.
    first.window.get_by_label("Use it here").click();
    first.until("the window", |d| d.is_on());
    second.until("the news", |d| d.sees("Opened on"));

    // The lost device stays out, also after a restart. The other one needs no code for that.
    let lost = server.handle.host.devices();
    let lost: Vec<Peer> = lost.into_iter().take(1).collect();
    let keys: Vec<String> = lost.iter().map(|p| p.key.clone()).collect();
    server
        .handle
        .host
        .forget(|k| keys.iter().any(|l| l == k))
        .unwrap();
    first.until("the end", |d| d.sees("can't be shown"));
    second.window.get_by_label("Use it here").click();
    second.until("the window", |d| d.is_on());
    let port = server.handle.host.port();
    drop(server);
    second.until("the break", |d| d.sees("No connection to"));
    server = Running::start_at(&env, port);
    second.until("the window again", |d| d.is_on());
    assert_eq!(server.handle.host.devices().len(), 1);
    assert_eq!(server.handle.host.key(), key);
    let theme = server.ask(|s| s.store.setting("theme").unwrap());
    assert_eq!(theme.as_deref(), Some("light"));
}

#[test]
fn remotes_of_this_computer_are_brought_to_the_server() {
    let env = Real::new("");
    let server = Running::start(&env);
    // Not a real password, but in the form that rclone keeps them in.
    let ours = "[nas]\ntype = webdav\nurl = https://nas.invalid\n\
                pass = JHNHB2vP7pxZPhyLvc4HaEtTsUPbCw\n\
                [drive]\ntype = drive\ntoken = {\"access_token\":\"a\",\"expiry\":\"2020-01-01T00:00:00Z\"}\n\
                [films]\ntype = crypt\nremote = drive:enc\npassword = JHNHB2vP7pxZPhyLvc4HaEtTsUPbCw\n";
    let mut desk = Desk::with(ours);
    until(&mut desk.app, "rclone", |h| {
        h.state().state.places.remotes.len() == 3
    });
    desk.pair(&server);
    let send = |desk: &mut Desk| {
        let h = &mut desk.app;
        h.state_mut().state.ask_handover();
        until(h, "the dialog", |h| {
            matches!(h.state().state.dialog, Some(Dialog::Handover(_)))
        });
        let Some(Dialog::Handover(d)) = &mut h.state_mut().state.dialog else {
            unreachable!()
        };
        assert_eq!(d.servers.len(), 1);
        d.to = Some(d.servers[0].0.clone());
        for r in &mut d.remotes {
            r.chosen = r.name != "drive";
        }
        h.run_steps(2);
        h.get_by_label("Send").click();
        h.step();
    };
    send(&mut desk);
    until(&mut desk.app, "the end", |h| {
        h.state().state.dialog.is_none()
    });
    server.wait("the remotes", |s| s.places.remotes.len() == 3);
    let config = |s: &State| {
        let client = core(s).client.clone();
        s.tasks
            .wait(async move { client.dump_config().await.unwrap() })
    };
    let here = config(&desk.app.state().state);
    let there = server.ask(move |s| config(s));
    assert_eq!(here, there, "the secrets are as they were");

    // Again changes nothing. One with the same name but other settings is not replaced.
    send(&mut desk);
    until(&mut desk.app, "the end", |h| {
        h.state().state.dialog.is_none()
    });
    let url = [("url".to_owned(), "https://other.invalid".to_owned())].into();
    let state = &desk.app.state().state;
    let changed = core(state).client.update_remote("nas", &url);
    state.tasks.wait(changed).unwrap();
    send(&mut desk);
    until(&mut desk.app, "the refusal", |h| {
        let text = "A remote named nas already exists.";
        h.query_by_label_contains(text).is_some()
    });
    assert_eq!(server.ask(move |s| config(s)), there);
}

#[derive(Debug)]
struct Dropped(PathBuf);
impl DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn dropped_files_end_up_there_and_leave_nothing_behind() {
    let env = Real::new("");
    env.file("to/x.txt", "x");
    let server = Running::start(&env);
    let mut desk = Desk::new();
    desk.pair(&server);
    let to = env.path("to");
    server.ask(move |s| {
        s.screen = Screen::Files;
        s.open(Side::Left, Some(Location::local(&to)));
    });
    desk.rest();
    let mine = Real::new("");
    mine.file("Trip é/deep/a #1.txt", "hello");
    mine.file("big.bin", &"0123456789".repeat(400_000));
    // Over the middle of the left pane.
    let over = vec2(450.0, 450.0).to_pos2();
    desk.window
        .input_mut()
        .events
        .push(Event::PointerMoved(over));
    desk.step();
    for f in ["Trip é", "big.bin"] {
        let f = Arc::new(Dropped(mine.path(f)));
        desk.window.input_mut().dropped_files.push(f);
    }
    desk.step();
    // It asks first, like for files of the same computer.
    server.wait("the question", |s| {
        matches!(s.dialog, Some(Dialog::Transfer(_)))
    });
    desk.rest();
    server.ask(|s| s.start_transfer());
    server.wait("the copy", |s| {
        let jobs = core(s).jobs.jobs();
        jobs.first().is_some_and(|j| j.state == JobState::Succeeded)
    });
    let text = std::fs::read_to_string(env.path("to/Trip é/deep/a #1.txt")).unwrap();
    assert_eq!(text, "hello");
    assert_eq!(
        std::fs::metadata(env.path("to/big.bin")).unwrap().len(),
        4_000_000
    );
    assert!(mine.path("big.bin").exists(), "the own file stays");
    drop(desk);
    let left = env.path("server").join(INCOMING);
    let begun = Instant::now();
    while left.exists() {
        assert!(begun.elapsed() < Duration::from_secs(15), "still there");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn messages_and_pages_come_to_the_person() {
    let env = Real::new("");
    let server = Running::start(&env);
    let mut desk = Desk::new();
    desk.pair(&server);
    desk.rest();

    // Nobody looks at that window now.
    server.ask(|s| {
        s.in_front = false;
        s.announce(News::Show(Message {
            kind: Kind::Done,
            title: "Copied".into(),
            body: "3 files".into(),
            buttons: vec![],
            open: Answer::Show(Screen::Tasks),
            about: None,
        }));
    });
    let told = desk.told.clone();
    desk.until("the message", |_| !told.lock().unwrap().is_empty());
    let News::Show(m) = told.lock().unwrap()[0].clone() else {
        panic!("a message")
    };
    assert!(m.title.ends_with(": Copied"), "{}", m.title);
    let Answer::There(_) = m.open else {
        panic!("it leads there")
    };
    desk.app.state_mut().state.answered(m.open);
    server.wait("the way there", |s| s.screen == Screen::Tasks);

    // The click allows one page. One of the other computer itself is led through a port here.
    let open = |url: &str| {
        let url = url.to_owned();
        server.ask(move |s| s.tasks.open_url(url));
    };
    let opened = |d: &Desk| {
        let all = &d.app.output().platform_output.commands;
        all.iter().find_map(|c| match c {
            eframe::egui::OutputCommand::OpenUrl(o) => Some(o.url.clone()),
            _ => None,
        })
    };
    let next = |desk: &mut Desk| {
        let found = Mutex::new(None);
        desk.until("the page", |d| {
            let mut found = found.lock().unwrap();
            *found = found.take().or_else(|| opened(d));
            found.is_some()
        });
        found.into_inner().unwrap().unwrap()
    };
    open("http://127.0.0.1:9/share?a=b");
    let url = next(&mut desk);
    assert!(
        url.starts_with("http://127.0.0.1:") && url.ends_with("/share?a=b"),
        "{url}"
    );
    assert_ne!(url, "http://127.0.0.1:9/share?a=b");
    // Another one has to wait for the next click.
    desk.step();
    open("https://example.invalid/");
    desk.until("the refusal", |d| {
        assert_eq!(opened(d), None);
        let mut all = d.app.state().state.recent.iter();
        all.any(|n| n.text.contains("by itself"))
    });

    // rclone's sign-in comes back to exactly this port, also after one that was given up.
    if std::net::TcpListener::bind(("127.0.0.1", 53682)).is_ok() {
        for _ in 0..2 {
            desk.step();
            desk.window.state().as_ref().unwrap().touch();
            open("http://127.0.0.1:53682/auth?state=x");
            assert_eq!(next(&mut desk), "http://127.0.0.1:53682/auth?state=x");
        }
    }
}

/// The mpv is that of the computer that the person sits at.
/// Needs `MPV_LIB`, and `ffmpeg` for the film.
#[test]
fn films_play_where_the_person_sits() {
    let Some(library) = std::env::var_os("MPV_LIB") else {
        return;
    };
    let mpv = Mpv::load(&[library.into()]).unwrap();
    let env = Real::new("");
    env.file("films/x", "");
    let film = env.path("films/film.mp4");
    let made = std::process::Command::new("ffmpeg")
        .args(["-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("testsrc=size=320x180:rate=25:duration=20")
        .args(["-pix_fmt", "yuv420p"])
        .arg(&film)
        .status();
    assert!(made.unwrap().success());
    std::fs::remove_file(env.path("films/x")).unwrap();
    let server = Running::start(&env);
    let mut desk = Desk::new();
    desk.app.state_mut().state.mpv = Found::Ready(mpv);
    desk.pair(&server);
    let to = env.path("films");
    server.ask(move |s| {
        s.screen = Screen::Files;
        s.open(Side::Left, Some(Location::local(&to)));
    });
    server.wait("the film", |s| !s.pane(Side::Left).tab().rows.is_empty());
    server.ask(|s| {
        s.active = Side::Left;
        s.pane_mut(Side::Left).tab_mut().click(0, false, false);
        s.peek(Side::Left);
    });
    let playing = |s: &mut State| match s.peek.as_ref().map(|p| &p.shown) {
        Some(Shown::Film(f)) => f.now.at,
        _ => 0.0,
    };
    let begun = Instant::now();
    while server.ask(playing) < 0.3 {
        assert!(begun.elapsed() < Duration::from_secs(20), "it plays");
        desk.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    desk.rest();
    assert!(desk.window.state().as_ref().unwrap().plays());
    // Its picture is on this screen, and never went over the network.
    let image = desk.window.render().unwrap();
    let colors: std::collections::HashSet<_> = image
        .pixels()
        .filter(|p| p.0.iter().take(3).max() > Some(&180) && p.0[0].abs_diff(p.0[2]) > 100)
        .map(|p| p.0)
        .collect();
    assert!(colors.len() > 3, "the test picture has strong colors");
}

#[test]
fn quitting_there_only_leads_back() {
    let env = Real::new("");
    let server = Running::start(&env);
    let mut desk = Desk::new();
    desk.pair(&server);
    let links = &mut desk.app.state_mut().state.links;
    links.shown = Some(links.open[0].id);
    server.ask(|s| s.ask_quit());
    desk.until("this computer", |d| {
        d.app.state().state.links.shown.is_none()
    });
    assert!(server.ask(|s| s.visitor().is_some() && !s.leaving));
}

/// Pictures to look at.
/// Remotarium that is installed as a service, at `SERVICE_ADDRESS` with `SERVICE_CODE`. Sends it
/// the remote `trial`, a WebDAV server at `SERVICE_TRIAL`.
#[test]
#[ignore = "needs an installed service"]
fn an_installed_service_is_set_up_from_here() {
    let env = |name| std::env::var(name).unwrap();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let ours = format!("[trial]\ntype = webdav\nurl = {}\n", env("SERVICE_TRIAL"));
    let mut desk = Desk::with(&ours);
    until(&mut desk.app, "rclone", |h| {
        h.state().state.places.remotes.len() == 1
    });
    desk.pair_with(env("SERVICE_ADDRESS"), &env("SERVICE_CODE"));
    desk.rest();
    let save = |desk: &mut Desk, name: &str| {
        let picture = desk.window.render().unwrap();
        picture.save(dir.join(name)).unwrap();
    };
    save(&mut desk, "service-first.png");

    let h = &mut desk.app;
    h.state_mut().state.ask_handover();
    until(h, "the dialog", |h| {
        matches!(h.state().state.dialog, Some(Dialog::Handover(_)))
    });
    let Some(Dialog::Handover(d)) = &mut h.state_mut().state.dialog else {
        unreachable!()
    };
    d.to = Some(d.servers[0].0.clone());
    d.remotes[0].chosen = true;
    h.run_steps(2);
    h.get_by_label("Send").click();
    h.step();
    until(h, "the end", |h| h.state().state.dialog.is_none());
    desk.rest();
    desk.click(place("Remotes"));
    for _ in 0..5 {
        desk.rest();
    }
    save(&mut desk, "service-remotes.png");
}

#[test]
#[ignore = "only makes pictures"]
fn pictures() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let env = Real::new("");
    let server = Running::start(&env);
    let mut desk = Desk::new();
    desk.pair(&server);
    server.ask(|s| {
        s.screen = Screen::Settings;
        s.ask_path("Choose the rclone program", false, |_, _| {});
    });
    desk.rest();
    desk.window
        .render()
        .unwrap()
        .save(dir.join("chooser.png"))
        .unwrap();
    server.ask(|s| s.chooser = None);
    desk.rest();
    desk.window.input_mut().events.push(Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Point,
        source: eframe::egui::MouseWheelSource::Wheel,
        delta: vec2(0.0, -3000.0),
        phase: eframe::egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    desk.rest();
    desk.rest();
    desk.window
        .render()
        .unwrap()
        .save(dir.join("settings.png"))
        .unwrap();
    desk.app.state_mut().state.ask_connect();
    desk.rest();
    desk.app
        .render()
        .unwrap()
        .save(dir.join("connect.png"))
        .unwrap();
    let session = desk.window.state().clone();
    drop(server);
    desk.until("the break", |d| d.sees("No connection to"));
    assert!(session.is_some());
    desk.window
        .render()
        .unwrap()
        .save(dir.join("lost.png"))
        .unwrap();
}
