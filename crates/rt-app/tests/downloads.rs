//! The page for downloads, and its dialogs.
mod common;
use common::{Fake, Real, Ui, fake, ready, until};
use eframe::egui::{self, Key, Theme, accesskit::Role};
use egui_kittest::{SnapshotResults, kittest::Queryable};
use remotarium_app::{
    dialogs::{
        Dialog,
        download::{Form, Seen},
    },
    pane::Side,
    state::Screen,
};
use rt_core::{
    downloads::{Download, Settings, Source, Stage, look::LookError},
    location::Location,
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};

fn app(theme: Theme) -> Ui {
    let some = Fake {
        remotes: true,
        huge: false,
    };
    let mut h = fake(theme, some, ready(), vec![]);
    until(&mut h, "the panes", |h| {
        h.state().state.pane(Side::Left).tab().about.is_some()
    });
    let s = &mut h.state_mut().state;
    s.traffic.frozen = true;
    s.screen = Screen::Downloads;
    // Not whichever one this computer has.
    let all = s.core().unwrap().downloads.clone();
    let settings = Settings {
        aria2: Some("none".into()),
        ..all.settings()
    };
    all.set_settings(settings).unwrap();
    until(&mut h, "no aria2", |_| all.lacks_program());
    h
}

fn download(id: i64, name: &str, stage: &str, more: Value) -> Download {
    let link = json!({ "Link": format!("https://files.example/{name}") });
    let mut d = json!({
        "id": id, "source": link, "to": { "fs": "gdrive:", "path": "Films" },
        "browser": { "agent": "", "referer": "" }, "private": false, "direct": false,
        "choose": true, "name": name, "size": null, "files": [], "stage": stage, "done": 0,
        "error": null, "finished_at": null, "fetched": false,
    });
    for (k, v) in more.as_object().unwrap() {
        d[k] = v.clone();
    }
    serde_json::from_value(d).unwrap()
}

/// One of everything.
fn several() -> Vec<Download> {
    const GB: i64 = 1 << 30;
    let when = jiff::civil::date(2026, 12, 24).at(10, 30, 0, 0);
    let when = jiff::tz::TimeZone::system().to_timestamp(when).unwrap();
    let when = when.as_second();
    let needs = |n: &str| json!({ "Needs": n });
    let files: Vec<_> = (1..=6)
        .map(|i| json!({ "path": format!("Holiday/part {i}.mkv"), "size": GB, "take": true }))
        .collect();
    let set = json!({
        "stage": needs("Files"), "files": files, "size": 6 * GB,
        "source": { "Torrent": "" },
    });
    let refused = json!({ "stage": needs("SignIn"), "error": "the server refused it (403)" });
    let mut all = vec![
        download(
            1,
            "ubuntu-26.04-desktop.iso",
            "Downloading",
            json!({ "size": 6 * GB, "done": 4 * GB }),
        ),
        download(
            2,
            "backup-2026.tar",
            "Downloading",
            json!({ "size": 2 * GB, "done": GB / 3, "direct": true }),
        ),
        download(
            3,
            "lecture.mp4",
            "Uploading",
            json!({ "size": GB, "done": GB, "fetched": true }),
        ),
        download(
            4,
            "Open film collection",
            "Sharing",
            json!({ "size": 3 * GB, "source": { "Torrent": "" } }),
        ),
        download(5, "Holiday", "Paused", set),
        download(6, "report.pdf", "Paused", refused),
        download(
            7,
            "archive.zip",
            "Paused",
            json!({ "size": 5 * GB, "done": GB }),
        ),
        download(8, "next.zip", "Waiting", json!({})),
        download(
            9,
            "old.zip",
            "Failed",
            json!({ "error": "the server has no such file (404)", "finished_at": when }),
        ),
        download(
            10,
            "photos.zip",
            "Done",
            json!({ "size": GB / 2, "finished_at": when }),
        ),
        download(11, "wrong.bin", "Cancelled", json!({ "finished_at": when })),
    ];
    all[0].speed = 18.4e6;
    all[1].speed = 4.2e6;
    all
}

fn found(name: &str, size: Option<i64>) -> Seen {
    Seen::Known(Ok((name.into(), size)))
}

/// A form that nobody has to ask a server about.
fn form() -> Form {
    let films = Location::remote("gdrive").join("Films");
    let mut d = Form::new(Some(&films), String::new());
    d.links = "https://files.example/ubuntu.iso\nhttps://files.example/get?id=7\n\
               https://files.example/stream\nmagnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a"
        .into();
    let refused = Seen::Known(Err(LookError::Page));
    d.found = [
        (
            "https://files.example/ubuntu.iso",
            found("ubuntu.iso", Some(6 << 30)),
        ),
        ("https://files.example/get?id=7", refused),
        ("https://files.example/stream", found("stream", None)),
    ]
    .map(|(k, v)| (k.to_owned(), v))
    .into();
    d
}

#[test]
fn downloads_match_their_pictures() {
    // The pictures were made there.
    if !cfg!(windows) {
        return;
    }
    let mut results = SnapshotResults::new();
    for (theme, mode) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        let mut h = app(theme);
        let mut shot = |h: &mut Ui, name: &str| {
            h.remove_cursor();
            // A dialog needs a few to find its height.
            h.run_steps(8);
            results.add(h.try_snapshot(format!("{name}_{mode}")));
        };
        shot(&mut h, "downloads_empty");
        let all = h.state().state.core().unwrap().downloads.clone();
        all.pretend_program();
        h.state_mut().state.pretend_downloads = Some(several());
        shot(&mut h, "downloads");
        h.set_size(egui::vec2(900.0, 560.0));
        shot(&mut h, "downloads_small");
        h.set_size(egui::vec2(1280.0, 800.0));

        h.state_mut().state.show(Dialog::Download(Box::new(form())));
        shot(&mut h, "download");
        h.get_by_label("This link needs a browser or a sign-in")
            .click();
        h.run_steps(20);
        assert!(h.query_by_label("Cookies").is_some());
        shot(&mut h, "download_browser");
        h.set_size(egui::vec2(900.0, 560.0));
        shot(&mut h, "download_small");
        h.set_size(egui::vec2(1280.0, 800.0));
        h.key_press(Key::Escape);
        h.run_steps(3);
        h.get_by_label("Choose files…").click();
        shot(&mut h, "download_files");
        h.key_press(Key::Escape);
        h.run_steps(3);
        h.get_by_label("Sign in…").click();
        h.run_steps(20);
        shot(&mut h, "download_help");
        h.key_press(Key::Escape);
        h.run_steps(3);

        h.state_mut().state.screen = Screen::Settings;
        h.run_steps(3);
        h.get_by_label("Share torrents").scroll_to_me();
        h.run_steps(20);
        shot(&mut h, "settings_downloads");
    }
}

/// Answers every request with these bytes.
fn server(body: &'static [u8]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { return };
            std::thread::spawn(move || {
                let _ = s.read(&mut [0; 4096]);
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(body);
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = s.read(&mut [0; 1]);
            });
        }
    });
    format!("http://{at}/")
}

#[test]
fn a_link_becomes_a_file_on_the_remote() {
    let at = server(b"what was asked for");
    let env = Real::new("");
    std::fs::create_dir_all(env.path("remote")).unwrap();
    let mut h = env.app();
    until(&mut h, "rclone", |h| h.state().state.places.loaded);
    // The list of files may show a folder of this name too.
    h.get_by_role_and_label(Role::Tab, "Downloads").click();
    h.run_steps(3);
    h.get_by_label("Add download").click();
    h.run_steps(3);
    let press = |h: &mut Ui| {
        h.get_by_label("Download").click();
        h.run_steps(3);
    };
    press(&mut h);
    assert!(h.query_by_label_contains("Save to must be").is_some());

    let links = "Links, one in each line";
    h.get_by_label(links).focus();
    h.run_steps(2);
    h.get_by_label(links)
        .type_text(&format!("{at}a%20file.txt"));
    until(&mut h, "the answer", |h| h.query_by_label("18 B").is_some());
    assert!(h.query_by_label("a file.txt").is_some());
    h.get_by_label("Save to").focus();
    h.run_steps(2);
    let to = env.path("remote").to_string_lossy().into_owned();
    h.get_by_label("Save to").type_text(&to);
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(3);
    h.get_by_label("Send straight to the remote").click();
    h.run_steps(3);
    press(&mut h);
    until(&mut h, "the end", |h| {
        h.query_by_label("Open folder").is_some()
    });
    let text = std::fs::read(env.path("remote/a file.txt")).unwrap();
    assert_eq!(text, b"what was asked for");
    let day = &h.state().state.store.days(jiff::civil::Date::MIN).unwrap()[0];
    assert_eq!((day.files, day.received), (1, 18));

    // The next one goes to the same place.
    h.get_by_label("Add download").click();
    h.run_steps(3);
    let Some(Dialog::Download(d)) = &h.state().state.dialog else {
        panic!("no form");
    };
    assert_eq!(Location::parse(&d.to), Location::parse(&to));
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.get_by_label("Clear finished").click();
    until(&mut h, "an empty list", |h| {
        h.query_by_label("No downloads yet").is_some()
    });
}

#[test]
fn quitting_asks_every_time() {
    let mut h = app(Theme::Dark);
    // Never answers, so the download is still being looked at.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut d = Form::new(Some(&Location::remote("gdrive")), String::new());
    d.links = format!("http://{}/a.zip", silent.local_addr().unwrap());
    d.direct = true;
    let known = Seen::Known(Ok(("a.zip".into(), Some(5))));
    d.found.insert(d.links.clone(), known);
    h.state_mut().state.show(Dialog::Download(Box::new(d)));
    h.run_steps(8);
    h.get_by_label("Download").click();
    h.run_steps(3);
    assert_eq!(h.state().state.active_downloads(), 1);
    // Until then the question would not say "from the start".
    until(&mut h, "its start", |h| {
        let all = h.state().state.core().unwrap().downloads.list();
        all[0].stage.is_running()
    });
    let text = "Not complete: 1 download. \
                It goes on the next time you open Remotarium, from the start.";
    for _ in 0..3 {
        h.get_by_label("Quit Remotarium").click();
        until(&mut h, "the question", |h| h.query_by_label(text).is_some());
        h.run_steps(8);
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(h.state().state.dialog.is_none());
    }
    // With nothing to lose, it ends without a question.
    let all = h.state().state.core().unwrap().downloads.clone();
    all.remove(all.list()[0].id);
    until(&mut h, "an empty list", |_| all.list().is_empty());
    h.get_by_label("Quit Remotarium").click();
    until(&mut h, "the end", |h| h.state().state.quitting);
}

#[test]
fn what_would_be_lost_is_asked_first() {
    let mut h = app(Theme::Dark);
    h.state_mut().state.pretend_downloads = Some(several());
    h.run_steps(3);
    h.get_all_by_label("Stop this download")
        .next()
        .unwrap()
        .click();
    h.run_steps(3);
    let dialog = &h.state().state.dialog;
    assert!(matches!(dialog, Some(Dialog::RemoveDownload { id: 1, .. })));
    // The page says what each of them needs.
    h.key_press(Key::Escape);
    h.run_steps(3);
    for text in [
        "Step 1 of 2: downloading to this computer",
        "Straight to gdrive",
        "The server refused it (403).",
        "It contains 6 files, 6.0 GB.",
    ] {
        assert!(h.query_by_label_contains(text).is_some(), "{text}");
    }
    let all = several();
    let help = all.iter().find(|d| d.id == 6).unwrap();
    assert!(matches!(&help.source, Source::Link(_)));
    assert!(!help.stage.is_finished() && help.stage != Stage::Paused);
}
