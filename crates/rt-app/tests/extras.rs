//! Drives, hidden files, shared files, lists and players.
mod common;
use common::{Fake, Real, Ui, fake, ready, until};
use eframe::egui::Theme;
use egui_kittest::kittest::Queryable;
use remotarium_app::{
    desktop::pick::Place,
    pane::{Listing, Side},
    state::{Screen, State},
};
use rt_core::{
    export::Format,
    jobs::{Consent, JobKind, JobSpec},
    location::Location,
    mounts::folder,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn sees(h: &Ui, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}
fn press(h: &mut Ui, label: &str) {
    h.get_all_by_label(label).last().unwrap().click();
    h.run_steps(6);
}
/// The menu of the left pane.
fn more(h: &mut Ui) {
    h.get_all_by_label("More actions").next().unwrap().click();
    h.run_steps(6);
}
fn open(h: &mut Ui, at: Location) {
    until(h, "start", |h| h.state().state.places.loaded);
    h.state_mut().state.open(Side::Left, Some(at));
    until(h, "the folder", |h| {
        let s = &h.state().state;
        s.pane(Side::Left).tab().listing == Listing::Ready
            && s.pane(Side::Right).tab().listing != Listing::Loading
    });
}
/// A remote named `al` that shows the folder `cloud`.
fn alias() -> Real {
    let env = Real::new("");
    let cloud = env.path("cloud");
    std::fs::create_dir(&cloud).unwrap();
    let cloud = cloud.to_string_lossy().replace('\\', "/");
    let config = format!("[al]\ntype = alias\nremote = {cloud}\n");
    std::fs::write(env.path("rclone.conf"), config).unwrap();
    env
}

#[test]
fn mount_from_the_files_menu() {
    let base = std::env::var("ProgramFiles(x86)").unwrap_or_default();
    if !Path::new(&base).join("WinFsp/bin").exists() {
        return println!("SKIPPED: there is no mount driver");
    }
    let env = alias();
    env.file("cloud/Films/a.txt", "hello");
    let mut h = env.app();
    open(&mut h, Location::remote("al"));
    h.get_by_label("Films").click_secondary();
    h.run_steps(6);
    press(&mut h, "Mount as a drive…");
    assert!(sees(&h, "Mount a folder"));
    press(&mut h, "Mount");
    until(&mut h, "the drive", |h| sees(h, "Everything is uploaded"));
    let mounts = h.state().state.core().unwrap().mounts.clone();
    let root = folder(mounts.list()[0].state.at().unwrap());
    let text = std::fs::read_to_string(root.join("a.txt")).unwrap();
    assert_eq!(text, "hello");
    press(&mut h, "Unmount");
    until(&mut h, "the end", |h| sees(h, "Not mounted"));
    assert!(std::fs::read_dir(&root).is_err());
    press(&mut h, "Remove");
    press(&mut h, "Remove");
    assert!(sees(&h, "Nothing is mounted"));
}

#[test]
fn hidden_files_are_counted() {
    let env = Real::new("");
    env.file("left/.git/x", "x");
    env.file("left/.env", "x");
    env.file("left/a.txt", "x");
    let mut h = env.app();
    open(&mut h, Location::local(&env.path("left")));
    assert!(sees(&h, "1 item, 2 hidden") && !sees(&h, ".env"));
    // What can't be seen is not selected either.
    let tab = h.state_mut().state.pane_mut(Side::Left).tab_mut();
    tab.select_all();
    assert_eq!(tab.selection().len(), 1);
    tab.selected.clear();
    more(&mut h);
    press(&mut h, "Show hidden files");
    assert!(sees(&h, "3 items") && sees(&h, ".env"));
    // New tabs do the same.
    h.state_mut().state.new_tab(Side::Left);
    until(&mut h, "the new tab", |h| sees(h, "3 items"));
}

#[test]
fn shared_with_me_is_per_tab() {
    let kind = Fake {
        remotes: true,
        huge: false,
    };
    let mut h = fake(Theme::Dark, kind, ready(), vec![]);
    open(&mut h, Location::remote("gdrive").join("Family"));
    h.state_mut()
        .state
        .open(Side::Right, Some(Location::remote("gdrive")));
    h.run_steps(6);
    more(&mut h);
    press(&mut h, "Shared with me");
    let at = |h: &Ui, side| h.state().state.pane(side).tab().at.clone().unwrap().full();
    assert_eq!(at(&h, Side::Left), "gdrive,shared_with_me=true:");
    assert_eq!(at(&h, Side::Right), "gdrive:");
    assert!(sees(&h, "gdrive, shared with me"));
    more(&mut h);
    press(&mut h, "Shared with me");
    assert_eq!(at(&h, Side::Left), "gdrive:");

    // Only Google Drive has this.
    h.state_mut()
        .state
        .open(Side::Left, Some(Location::remote("backup")));
    h.run_steps(6);
    more(&mut h);
    assert!(sees(&h, "Export the list") && !sees(&h, "Shared with me"));
}

#[test]
fn a_list_of_files_is_saved() {
    let env = Real::new("");
    env.file("left/b, c/=d.txt", "12345");
    env.file("left/a.txt", "");
    let mut h = env.app();
    let left = Location::local(&env.path("left"));
    open(&mut h, left.clone());
    let to = env.path("list.csv");
    let s = &mut h.state_mut().state;
    let place = Place::Here(to.clone());
    s.write_list(left.clone(), true, Format::Csv, place);
    until(&mut h, "the list", |h| sees(h, "Saved a list of 3 items"));
    let text = std::fs::read_to_string(&to).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert!(lines[1].starts_with("a.txt,file,0,20"), "{text}");
    assert!(lines[2].starts_with("\"b, c\",folder,,20"), "{text}");
    assert!(lines[3].starts_with("\"b, c/=d.txt\",file,5,20"), "{text}");
}

#[test]
fn what_is_played_counts_on_the_dashboard() {
    let env = alias();
    // rclone knows an alias by its folder, which is on this computer.
    let config = env
        .config()
        .replace("[al]\ntype = alias", "[box]\ntype = chunker");
    std::fs::write(env.path("rclone.conf"), config).unwrap();
    env.file("cloud/film.mkv", &"x".repeat(300_000));
    let mut h = env.app();
    open(&mut h, Location::remote("box"));
    let streams = h.state().state.core().unwrap().streams.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    h.state().state.tasks.run(async move {
        let url = streams.url(&Location::remote("box"), "film.mkv").await;
        let _ = tx.send(url.unwrap());
        |_: &mut State| {}
    });
    let url = rx.recv_timeout(Duration::from_secs(15)).unwrap();
    let got = get(&url);
    assert!(got > 300_000, "{got}");
    h.state_mut().state.screen = Screen::Dashboard;
    // 293 KB, once, before and after they are saved.
    until(&mut h, "the bytes", |h| {
        sees(h, "Down: 293 KB") && sees(h, "Playing from box:, 293 KB")
    });
    assert!(sees(&h, "Downloads and uploads: 293 KB in all"));
    let core = h.state().state.core().unwrap().activity.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    h.state().state.tasks.run(async move {
        core.flush().await;
        let _ = tx.send(());
        |_: &mut State| {}
    });
    rx.recv_timeout(Duration::from_secs(15)).unwrap();
    until(&mut h, "the end", |h| sees(h, "Played"));
    assert!(sees(&h, "Down: 293 KB") && !sees(&h, "Playing"));
}

#[test]
fn a_running_download_counts_and_only_once() {
    const SIZE: usize = 3 << 20;
    let env = alias();
    env.file("cloud/big.bin", &"x".repeat(SIZE));
    let mut h = env.app();
    open(&mut h, Location::remote("al"));
    let jobs = h.state().state.core().unwrap().jobs.clone();
    let (slow, (tx, rx)) = (jobs.clone(), std::sync::mpsc::channel());
    h.state().state.tasks.run(async move {
        let _ = tx.send(slow.set_total_limit(Some("1M")).await.is_ok());
        |_: &mut State| {}
    });
    assert!(rx.recv_timeout(Duration::from_secs(15)).unwrap());
    let item = rt_core::safety::Item {
        name: "big.bin".into(),
        is_dir: false,
        size: SIZE as i64,
    };
    let to = Location::local(&env.path("to"));
    let spec = JobSpec::new(JobKind::Copy, Location::remote("al"), vec![item], to);
    let id = jobs.submit(spec, Consent::Unchecked).unwrap();
    let mut seen = vec![];
    let start = Instant::now();
    let mut after = 0;
    while after < 20 {
        assert!(start.elapsed() < Duration::from_secs(30), "{seen:?}");
        std::thread::sleep(Duration::from_millis(20));
        h.step();
        let days = h.state_mut().state.days();
        seen.push(days.iter().map(|d| d.received).sum::<i64>());
        let all = jobs.jobs();
        let job = all.iter().find(|j| j.id == id).unwrap();
        after += usize::from(job.state.is_finished());
    }
    assert!(seen.is_sorted(), "{seen:?}");
    assert!(
        seen.iter().any(|n| (1..SIZE as i64).contains(n)),
        "{seen:?}"
    );
    assert_eq!(*seen.last().unwrap(), SIZE as i64);
}

/// Reads all of a page as a player does.
fn get(url: &str) -> usize {
    use std::io::{Read, Write};
    let (host, path) = url["http://".len()..].split_once('/').unwrap();
    let host = host.rsplit('@').next().unwrap();
    let mut stream = std::net::TcpStream::connect(host).unwrap();
    let ask = format!("GET /{path} HTTP/1.0\r\nHost: {host}\r\n\r\n");
    stream.write_all(ask.as_bytes()).unwrap();
    let mut all = vec![];
    // Windows sometimes loses the end of a connection, or makes an error of it.
    let patience = Some(Duration::from_secs(5));
    stream.set_read_timeout(patience).unwrap();
    let _ = stream.read_to_end(&mut all);
    all.len()
}

#[test]
fn films_open_in_the_player() {
    let env = alias();
    env.file("cloud/film.mkv", "x");
    let mut h = env.app();
    open(&mut h, Location::remote("al"));
    // Stands in for a player, and ends at once.
    let player = std::env::var_os("RCLONE_BIN").unwrap_or("rclone".into());
    h.state_mut().state.use_player(Path::new(&player));
    h.get_by_label("film.mkv").click_secondary();
    h.run_steps(6);
    press(&mut h, "Play Enter");
    let streams = h.state().state.core().unwrap().streams.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    until(&mut h, "the stream", |h| {
        let (streams, tx) = (streams.clone(), tx.clone());
        h.state().state.tasks.run(async move {
            let _ = tx.send(streams.is_empty().await);
            |_: &mut State| {}
        });
        rx.try_iter().any(|empty| !empty)
    });
    assert!(h.state().state.dialog.is_none());
}
