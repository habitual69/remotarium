#![allow(dead_code)]
use eframe::egui::Theme;
use egui_kittest::Harness;
use remotarium_app::{App, backend::Core, desktop::notify::News, peek::Found};
use rt_core::{
    cli::Rclone,
    daemon::DaemonState,
    jobs::Job,
    mounts::MountFolder,
    rc::{CallFuture, Client, RcError, Transport},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio::sync::watch;

thread_local! {
    /// Seconds from one frame to the next.
    pub static STEP: std::cell::Cell<f32> = const { std::cell::Cell::new(0.25) };
}

pub type Ui = Harness<'static, App>;

pub fn harness(theme: Theme, app: impl FnOnce(&eframe::egui::Context) -> App + 'static) -> Ui {
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_theme(theme)
        .with_step_dt(STEP.get())
        .allow_missing_glyphs()
        .build_eframe(|cc| {
            let mut app = app(&cc.egui_ctx);
            // Not whichever one this computer has.
            app.state.mpv = Found::Missing(None);
            // This program is only the test.
            app.state.decoder = env!("CARGO_BIN_EXE_remotarium").into();
            app
        });
    h.step();
    h
}

/// What the system would show from now on.
pub fn told(h: &mut Ui) -> Arc<Mutex<Vec<News>>> {
    let told = Arc::new(Mutex::new(vec![]));
    let list = told.clone();
    let note = move |n| list.lock().unwrap().push(n);
    h.state_mut().state.desktop.notify = Some(Box::new(note));
    told
}
/// Those messages in one line each.
pub fn texts(told: &Arc<Mutex<Vec<News>>>) -> Vec<String> {
    let all = told.lock().unwrap();
    let line = |n: &News| match n {
        News::Show(m) => Some(format!("{}: {}", m.title, m.body)),
        _ => None,
    };
    all.iter().filter_map(line).collect()
}

/// The same time of day in every picture, wherever the computer is.
pub fn moment() -> i64 {
    let at = jiff::civil::date(2026, 12, 23).at(9, 56, 40, 0);
    let here = at.to_zoned_datetime(jiff::tz::TimeZone::system()).unwrap();
    here.timestamp().as_second()
}

/// Draws frames until `ok`, as background work comes in.
pub fn until(h: &mut Ui, what: &str, ok: impl Fn(&Ui) -> bool) {
    let start = Instant::now();
    while !ok(h) {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "gave up waiting: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
        h.step();
    }
    h.run_steps(3);
}

pub fn rclone() -> PathBuf {
    std::env::var_os("RCLONE_BIN").map_or("rclone".into(), PathBuf::from)
}

/// Real rclone with a temporary config.
pub struct Real {
    pub dir: TempDir,
}

impl Real {
    pub fn new(config: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("rclone.conf"), config).unwrap();
        Self { dir }
    }
    pub fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    pub fn file(&self, p: &str, text: &str) {
        let p = self.path(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    pub fn config(&self) -> String {
        // While rclone puts a new file in its place, there is none for a moment.
        let read = || std::fs::read_to_string(self.path("rclone.conf")).ok();
        let again = || {
            std::thread::sleep(Duration::from_millis(20));
            read()
        };
        let text = read().or_else(|| (0..100).find_map(|_| again()));
        text.expect("the config is there")
    }
    pub fn app(&self) -> Ui {
        let rclone = Rclone {
            memory: self.path("two-way"),
            binary: rclone(),
            config: Some(self.path("rclone.conf")),
            config_password: Default::default(),
            env: vec![
                // Mounts and streams must not touch the user's own cache.
                (
                    "RCLONE_CACHE_DIR".into(),
                    self.path("cache").to_string_lossy().into(),
                ),
                // macOS copies within a disk at once, too fast to be stopped halfway.
                ("RCLONE_LOCAL_NO_CLONE".into(), "true".into()),
            ],
        };
        let data = self.path("data");
        harness(Theme::Dark, move |ctx| {
            let at = data.clone();
            App::with_core(ctx, data, move |s| {
                let mounts = MountFolder::own(at.join("mounts"));
                Core::start(
                    &s.tasks,
                    rclone,
                    s.store.clone(),
                    s.secrets.clone(),
                    &at,
                    mounts,
                )
                .unwrap()
            })
            .unwrap()
        })
    }
}

/// Fixed replies, so pictures of the app never change by themselves.
pub struct Fake {
    pub remotes: bool,
    pub huge: bool,
}

impl Transport for Fake {
    fn call(&self, path: &str, body: Value) -> CallFuture<'_> {
        let r = reply(self, path, &body);
        Box::pin(async move { r })
    }
}

fn file(name: &str, size: i64, day: &str) -> Value {
    json!({ "Path": name, "Name": name, "Size": size, "IsDir": size < 0, "ModTime": format!("{day}T12:00:00Z") })
}

fn reply(f: &Fake, path: &str, body: &Value) -> Result<Value, RcError> {
    let fs = body["fs"].as_str().unwrap_or_default();
    Ok(match path {
        "config/dump" if !f.remotes => json!({}),
        "config/dump" => json!({
            "gdrive": { "type": "drive" }, "backup": { "type": "s3" }, "vault": { "type": "crypt" }
        }),
        "config/paths" => json!({ "config": "C:/rclone.conf" }),
        "config/listremotes" => json!({ "remotes": [] }),
        "core/disks" => json!({ "disks": ["D:/Backup", "C:/"] }),
        "config/providers" => serde_json::from_str(include_str!(
            "../../../rt-forms/tests/fixtures/providers.json"
        ))
        .unwrap(),
        // Most kinds of storage know what is used, and some know nothing.
        "operations/about" if fs == "backup:" => json!({ "used": 4_810_363_371_i64 }),
        "operations/about" if fs.starts_with("C:") => {
            json!({ "free": 1_288_490_188_i64, "total": 12_884_901_888_i64 })
        }
        "operations/about" => json!({ "free": 10_522_669_875_i64, "total": 16_106_127_360_i64 }),
        "operations/fsinfo" => json!({ "Features": { "PublicLink": true } }),
        "operations/size" => json!({ "count": 92, "bytes": 5_046_586_573_i64 }),
        "operations/list" if f.huge => {
            let all = (0..50_000).map(|i| file(&format!("photo {i:05}.jpg"), i, "2026-12-01"));
            json!({ "list": all.collect::<Vec<_>>() })
        }
        "operations/list" if fs == "gdrive:" => json!({ "list": [
            file("Family", -1, "2026-12-18"), file("Goa trip", -1, "2026-12-12"),
            file("Scans", -1, "2026-11-02"), file("birthday.mp4", 1_288_490_188, "2026-12-14"),
            file("cover.jpg", 4_299_161, "2026-12-12"), file("tax receipt.pdf", 243_712, "2026-11-30"),
            file("a very long file name that has to be cut off somewhere before the size.txt", 12, "2026-10-01"),
        ]}),
        "operations/list" => json!({ "list": [
            file("Old", -1, "2026-12-01"), file("notes.txt", 2048, "2026-12-01"),
            file("cover.jpg", 4_100_000, "2026-10-09"),
        ]}),
        // Only the pictures mount something, and there it stays.
        "mount/listmounts" => {
            json!({ "mountPoints": [{ "Fs": "gdrive:Films", "MountPoint": "C:" }] })
        }
        "serve/start" => json!({ "id": "web-1", "addr": "127.0.0.1:47611" }),
        "job/batch" => json!({ "jobid": 1, "executeId": "x" }),
        "job/status" => json!({ "finished": false, "executeId": "x" }),
        // Nobody plays anything, except where a picture pretends it.
        "core/stats" if body["group"] == "global_stats" => json!({}),
        "core/stats" => json!({
            "bytes": 3_543_348_019_i64, "totalBytes": 5_153_960_755_i64, "transfers": 61,
            "totalTransfers": 94, "speed": 13_002_342.4, "eta": 118,
            "transferring": [
                { "name": "birthday.mp4", "bytes": 82, "size": 100, "speedAvg": 7_444_889.6 },
                { "name": "Goa trip/beach-walk.mov", "bytes": 35, "size": 100, "speedAvg": 4_194_304.0 },
            ]
        }),
        _ => json!({}),
    })
}

pub fn fake(theme: Theme, fake: Fake, state: DaemonState, history: Vec<Job>) -> Ui {
    harness(theme, move |ctx| fake_app(ctx, fake, state, history))
}

pub fn fake_app(
    ctx: &eframe::egui::Context,
    fake: Fake,
    state: DaemonState,
    history: Vec<Job>,
) -> App {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = watch::channel(state);
    // The engine ends its background work when this is dropped.
    std::mem::forget(tx);
    App::with_core(ctx, PathBuf::from("data"), move |s| {
        for job in &history {
            s.store.save_job(job).unwrap();
        }
        let client = Client::new(Arc::new(fake));
        Core::connect(
            &s.tasks,
            Rclone::default(),
            client,
            rx,
            s.store.clone(),
            s.secrets.clone(),
            dir.path(),
            MountFolder::own(dir.path().join("mounts")),
            None,
        )
        .unwrap()
    })
    .unwrap()
}

pub fn ready() -> DaemonState {
    DaemonState::Ready {
        version: "v1.74.3".into(),
    }
}
