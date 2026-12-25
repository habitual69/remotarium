use rt_core::{
    import,
    jobs::{Existing, JobKind, JobSpec, JobState},
    location::Location,
    store::Store,
    tasks::{LastRun, Task},
};

/// Writes what RcloneBrowser's `QDataStream` writes.
#[derive(Clone)]
struct Old {
    version: u32,
    kind: u32,
    operation: u32,
    newer: bool,
    compare: Option<u32>,
    timing: Option<u32>,
    bandwidth: &'static str,
    retries: &'static str,
    excluded: &'static str,
    extra: &'static str,
    shared: bool,
    source: String,
    folder: bool,
}

impl Default for Old {
    fn default() -> Self {
        Self {
            version: 3,
            kind: 2,
            operation: 1,
            newer: false,
            compare: None,
            timing: None,
            bandwidth: "",
            retries: "3",
            excluded: "",
            extra: "",
            shared: false,
            source: "gdrive:Photos/2026".into(),
            folder: true,
        }
    }
}

fn text(out: &mut Vec<u8>, s: &str) {
    if s.is_empty() {
        return out.extend(u32::MAX.to_be_bytes());
    }
    let units: Vec<u16> = s.encode_utf16().collect();
    out.extend((units.len() as u32 * 2).to_be_bytes());
    out.extend(units.iter().flat_map(|u| u.to_be_bytes()));
}

impl Old {
    fn bytes(&self) -> Vec<u8> {
        let mut o = vec![];
        text(&mut o, "JobOptions");
        o.extend(self.version.to_be_bytes());
        text(&mut o, "Photos é");
        o.extend(self.kind.to_be_bytes());
        o.extend(self.operation.to_be_bytes());
        o.push(self.timing.is_some().into());
        o.extend(self.timing.unwrap_or(3).to_be_bytes());
        o.extend([self.newer.into(), 0, self.compare.is_some().into()]);
        o.extend(self.compare.unwrap_or(0).to_be_bytes());
        o.extend([1, 0, 1]);
        for s in ["8", "8", self.bandwidth, "1k", "", "30d"] {
            text(&mut o, s);
        }
        o.extend(5_u32.to_be_bytes());
        for s in ["60", "100", self.retries, "10"] {
            text(&mut o, s);
        }
        o.push(0);
        text(&mut o, self.excluded);
        text(&mut o, self.extra);
        o.push(self.shared.into());
        text(&mut o, &self.source);
        text(
            &mut o,
            if cfg!(windows) {
                r"D:\Backup"
            } else {
                "/Backup"
            },
        );
        if self.version >= 2 {
            o.push(self.folder.into());
        }
        if self.version >= 3 {
            o.extend([7; 16]);
        }
        o
    }
}

#[test]
fn imports_every_version() {
    let mut file = vec![];
    for version in 1..=3 {
        let excluded = "*.tmp\na b/**\n";
        let old = Old {
            version,
            excluded,
            extra: "--fast-list --exclude x",
            ..Old::default()
        };
        file.extend(old.bytes());
    }
    let got = import::read(&file);
    assert_eq!(
        (got.tasks.len(), got.skipped.len(), got.problem),
        (3, 0, None)
    );
    for t in &got.tasks {
        assert_eq!(t.task.name, "Photos é");
        // Its time limit of 100 seconds.
        assert_eq!(t.notes.len(), 1, "{:?}", t.notes);
        assert!(t.notes[0].contains("time limits"));
        let s = &t.task.spec;
        assert_eq!(
            (s.kind, s.whole, s.existing),
            (JobKind::Copy, true, Existing::Overwrite)
        );
        assert_eq!(s.from, Location::remote("gdrive").join("Photos/2026"));
        assert!(s.to.is_local() && s.to.name() == "Backup");
        assert_eq!(
            s.options.to_string(),
            "--fast-list=true --no-update-modtime=true --transfers=8 --min-size=1k --max-age=30d \
             --max-depth=5 --exclude=*.tmp --exclude=\"a b/**\" --exclude=x"
        );
        assert!(s.check().is_ok());
    }
}

#[test]
fn single_files_and_shared_files_keep_their_meaning() {
    let old = Old {
        folder: false,
        shared: true,
        operation: 3,
        ..Old::default()
    };
    let got = import::read(&old.bytes());
    let t = &got.tasks[0];
    assert_eq!(t.task.spec.from.full(), "gdrive,shared_with_me=true:Photos");
    assert_eq!(t.task.spec.items[0].name, "2026");
    assert_eq!((t.task.spec.kind, t.notes.len()), (JobKind::Copy, 2));
}

#[test]
fn changed_meaning_is_noted() {
    let old = Old {
        operation: 2,
        newer: true,
        compare: Some(3),
        bandwidth: "5M",
        retries: "9",
        ..Old::default()
    };
    let got = import::read(&old.bytes());
    let t = &got.tasks[0];
    assert_eq!(t.notes.len(), 5, "{:?}", t.notes);
    assert_eq!(t.task.spec.existing, Existing::Skip);
    assert_eq!(t.task.spec.per_file_limit.as_deref(), Some("5M"));
    assert!(t.task.spec.check().is_ok());

    // Between some places these compare sizes only.
    for compare in 1..=4 {
        let old = Old {
            operation: 2,
            compare: Some(compare),
            ..Old::default()
        };
        let got = import::read(&old.bytes());
        assert!(got.tasks[0].task.spec.check().is_ok(), "{compare}");
        assert_eq!(got.tasks[0].notes.len(), 2, "{compare}");
    }

    let sync = Old {
        operation: 3,
        newer: true,
        timing: Some(2),
        ..Old::default()
    };
    let got = import::read(&sync.bytes());
    assert_eq!(got.tasks[0].notes.len(), 2);
    assert_eq!(got.tasks[0].task.spec.existing, Existing::ReplaceOlder);

    // Never run without options that could not be read, such as a dry run.
    let odd = Old {
        extra: "-n --checksum",
        ..Old::default()
    };
    let got = import::read(&odd.bytes());
    assert_eq!(got.tasks[0].notes.len(), 2);
    assert_eq!(
        got.tasks[0].task.spec.options.get("-n --checksum"),
        Some("true")
    );
}

#[test]
fn damaged_files_keep_what_is_readable() {
    let good = Old::default().bytes();
    let relative = Old {
        source: "folder".into(),
        ..Old::default()
    }
    .bytes();
    let all = [good.clone(), relative, good.clone()].concat();
    let got = import::read(&all);
    assert_eq!((got.tasks.len(), got.skipped.len()), (2, 1));
    // Cut anywhere, it neither crashes nor invents tasks.
    for n in 0..good.len() {
        let got = import::read(&[&good[..], &good[..n]].concat());
        assert_eq!((got.tasks.len(), got.problem.is_some()), (1, n > 0), "{n}");
    }
    let mut huge = good.clone();
    huge[0..4].copy_from_slice(&0xFFFF_FFF0_u32.to_be_bytes());
    assert!(import::read(&huge).problem.is_some());
    let mut later = good;
    later[27] = 9;
    assert!(import::read(&later).problem.unwrap().contains("version"));
}

fn task(name: &str) -> Task {
    let to = Location::remote("mine");
    let mut spec = JobSpec::new(JobKind::Copy, to.join("a"), vec![], to.join("b"));
    spec.whole = true;
    Task {
        id: 0,
        name: name.into(),
        spec,
        last_run: None,
        schedule: None,
    }
}

#[test]
fn tasks_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("remotarium.db");
    let store = Store::open(&path).unwrap();
    let (a, b) = (
        store.save_task(&task("a")).unwrap(),
        store.save_task(&task("b")).unwrap(),
    );
    let run = LastRun {
        at: 5,
        state: JobState::Failed,
        error: Some("it's \"full\"".into()),
    };
    store.task_ran(a, &run).unwrap();
    store.delete_task(b).unwrap();
    store.task_ran(b, &run).unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    let mut expected = Task {
        id: a,
        last_run: Some(run),
        schedule: None,
        ..task("a")
    };
    assert_eq!(store.tasks().unwrap(), [expected.clone()]);
    expected.name = "renamed".into();
    assert_eq!(store.save_task(&expected).unwrap(), a);
    assert_eq!(store.tasks().unwrap(), [expected]);
}

#[test]
fn old_database_is_copied_before_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("remotarium.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE jobs (id INTEGER PRIMARY KEY AUTOINCREMENT, data TEXT NOT NULL);
         CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO settings VALUES ('theme', 'dark');
         PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(db);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.setting("theme").unwrap().as_deref(), Some("dark"));
    assert!(store.tasks().unwrap().is_empty());
    let old = rusqlite::Connection::open(dir.path().join("remotarium-v1.db")).unwrap();
    let theme: String = old
        .query_row("SELECT value FROM settings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(theme, "dark");
}
