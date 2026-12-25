mod common;
use common::Env;
use rt_core::{
    daemon::Daemon,
    jobs::*,
    location::Location,
    options::Options,
    preview::{self, Preview},
    store::Store,
    two_way::Prefer,
};
use std::{path::Path, sync::Arc, time::Duration};

struct Pair {
    env: Env,
    d: Daemon,
    m: JobManager,
    spec: JobSpec,
}

impl Pair {
    async fn new() -> Self {
        let env = Env::new();
        for side in ["a", "b"] {
            std::fs::create_dir(env.dir.path().join(side)).unwrap();
        }
        let d = env.daemon().await;
        let store = Arc::new(Store::in_memory().unwrap());
        let m = JobManager::new(d.client(), env.rclone.clone(), d.state(), store).unwrap();
        let root = Location::local(env.dir.path());
        let spec = JobSpec::new(JobKind::TwoWay, root.join("a"), vec![], root.join("b"));
        Self { env, d, m, spec }
    }
    fn write(&self, path: &str, text: &str) {
        self.env.file(path, text.as_bytes());
    }
    fn delete(&self, path: &str) {
        std::fs::remove_file(self.env.dir.path().join(path)).unwrap();
    }
    async fn look(&self) -> Result<Preview, String> {
        let r = preview::dry_run(&self.env.rclone, &self.d.client(), &self.spec).await;
        r.map_err(|e| e.to_string())
    }
    fn submit(&self, shown: Preview) -> JobId {
        let action = self.spec.sync_action(shown);
        let consent = Consent::Sync(action.approve("").unwrap());
        self.m.submit(self.spec.clone(), consent).unwrap()
    }
    async fn end(&self, id: JobId) -> Job {
        let mut changes = self.m.changes();
        let done = async {
            loop {
                let job = self.m.job(id).unwrap();
                if job.state.is_finished() {
                    return job;
                }
                changes.changed().await.unwrap();
            }
        };
        tokio::time::timeout(Duration::from_secs(60), done)
            .await
            .unwrap()
    }
    /// Looks, agrees and runs.
    async fn run(&self) -> Job {
        let shown = self.look().await.unwrap();
        self.end(self.submit(shown)).await
    }
    /// Makes the remote `box` lead to this folder.
    async fn lead(&self, to: &str) {
        let to = self.env.dir.path().join(to);
        let to = to.to_string_lossy().replace('\\', "/");
        let body = serde_json::json!({ "name": "box", "type": "alias",
            "parameters": { "remote": to } });
        self.d.client().raw("config/create", body).await.unwrap();
    }
    async fn ok_typed(&self, name: &str) {
        let shown = self.look().await.unwrap();
        let consent = Consent::Sync(self.spec.sync_action(shown).approve(name).unwrap());
        let job = self
            .end(self.m.submit(self.spec.clone(), consent).unwrap())
            .await;
        assert_eq!((job.state, job.error), (JobState::Succeeded, None));
    }
    async fn ok(&self) {
        let job = self.run().await;
        assert_eq!((job.state, job.error), (JobState::Succeeded, None));
    }
    /// Names and contents, which must be the same on both sides.
    fn both(&self) -> Vec<(String, String)> {
        let (a, b) = (self.side("a"), self.side("b"));
        assert_eq!(names(&a), names(&b));
        for (a, b) in a.iter().zip(&b) {
            assert!(
                a == b,
                "{} differs: {} and {} bytes",
                a.0,
                a.1.len(),
                b.1.len()
            );
        }
        a
    }
    fn side(&self, side: &str) -> Vec<(String, String)> {
        fn walk(dir: &Path, top: &Path, out: &mut Vec<(String, String)>) {
            for f in std::fs::read_dir(dir).unwrap().flatten() {
                if f.path().is_dir() {
                    walk(&f.path(), top, out);
                    continue;
                }
                let name = f
                    .path()
                    .strip_prefix(top)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((name, std::fs::read_to_string(f.path()).unwrap()));
            }
        }
        let top = self.env.dir.path().join(side);
        let mut out = vec![];
        walk(&top, &top, &mut out);
        out.sort();
        out
    }
}

fn names(all: &[(String, String)]) -> Vec<&str> {
    all.iter().map(|(n, _)| n.as_str()).collect()
}
/// Files saved within the same moment can't be told apart by age.
async fn later() {
    tokio::time::sleep(Duration::from_millis(1100)).await;
}

#[tokio::test]
async fn the_first_run_joins_both_sides() {
    let p = Pair::new().await;
    p.write("a/only a.txt", "1");
    p.write("a/same.txt", "older");
    later().await;
    p.write("b/same.txt", "newer!");
    p.write("b/sub/only b.txt", "2");
    let shown = p.look().await.unwrap();
    assert!(shown.first && shown.deletes.is_empty() && shown.back_deletes.is_empty());
    assert_eq!(shown.copies, ["only a.txt"]);
    let mut back = shown.back.clone();
    back.sort();
    assert_eq!(back, ["same.txt", "sub/only b.txt"]);
    // Nobody compared these before, so the person must see that one is lost.
    let lost: Vec<_> = shown.replaces.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(lost, ["same.txt"]);
    assert_eq!(p.side("a").len(), 2);
    let job = p.end(p.submit(shown)).await;
    assert_eq!((job.state, job.stats.transfers), (JobState::Succeeded, 3));
    let all = p.both();
    assert_eq!(names(&all), ["only a.txt", "same.txt", "sub/only b.txt"]);
    assert_eq!(all[1].1, "newer!");
}

#[tokio::test]
async fn later_runs_carry_changes_both_ways() {
    let p = Pair::new().await;
    for n in 0..6 {
        p.write(&format!("a/{n}.txt"), "x");
    }
    p.ok().await;
    p.delete("a/0.txt");
    p.delete("b/1.txt");
    p.write("a/2.txt", "changed in a");
    p.write("b/new.txt", "new in b");
    let shown = p.look().await.unwrap();
    assert!(!shown.first && !shown.drastic);
    assert_eq!(
        (&*shown.deletes, &*shown.back_deletes),
        (&["0.txt".into()][..], &["1.txt".into()][..])
    );
    assert_eq!(
        (&*shown.copies, &*shown.back),
        (&["2.txt".into()][..], &["new.txt".into()][..])
    );
    p.ok().await;
    let all = p.both();
    assert_eq!(names(&all), ["2.txt", "3.txt", "4.txt", "5.txt", "new.txt"]);
    assert_eq!(all[0].1, "changed in a");
}

#[tokio::test]
async fn both_changed_keeps_both_versions() {
    for (prefer, winner) in [(Prefer::Newer, "newer in b"), (Prefer::From, "older in a")] {
        let mut p = Pair::new().await;
        p.spec.prefer = prefer;
        for n in ["f", "g", "h"] {
            p.write(&format!("a/{n}"), "x");
        }
        p.ok().await;
        p.write("a/f", "older in a");
        later().await;
        p.write("b/f", "newer in b");
        assert_eq!(p.look().await.unwrap().both, ["f"]);
        p.ok().await;
        let all = p.both();
        assert_eq!(names(&all), ["f", "f.conflict1", "g", "h"]);
        assert_eq!(all[0].1, winner);
    }
}

#[tokio::test]
async fn changed_filters_need_a_new_first_run() {
    let mut p = Pair::new().await;
    p.write("a/keep.txt", "x");
    p.write("a/skip.tmp", "x");
    p.ok().await;
    // rclone would take the files that are now left out for deleted ones.
    p.spec.options = Options::parse("--exclude *.tmp").unwrap();
    assert!(p.look().await.unwrap().first);
    p.ok().await;
    assert_eq!(names(&p.both()), ["keep.txt", "skip.tmp"]);
    // Other options may change.
    p.spec.options = Options::parse("--exclude *.tmp --transfers 2").unwrap();
    assert!(!p.look().await.unwrap().first);
}

#[tokio::test]
async fn more_deletes_than_shown_stop_it() {
    let p = Pair::new().await;
    for n in 0..5 {
        p.write(&format!("a/{n}"), "x");
    }
    p.ok().await;
    p.delete("a/0");
    let shown = p.look().await.unwrap();
    for n in 1..4 {
        p.delete(&format!("a/{n}"));
    }
    let job = p.end(p.submit(shown)).await;
    assert_eq!(job.state, JobState::Failed);
    assert!(job.error.unwrap().contains("changed after you checked"));
    assert_eq!(p.side("b").len(), 5);
    // Someone who saw all of them may go on, though rclone alone would refuse.
    let shown = p.look().await.unwrap();
    assert!(shown.drastic && shown.deletes.len() == 4);
    p.ok().await;
    assert_eq!(names(&p.both()), ["4"]);
}

#[tokio::test]
async fn an_empty_side_stops_it() {
    let p = Pair::new().await;
    p.write("a/1", "x");
    p.write("a/2", "x");
    p.ok().await;
    p.delete("a/1");
    p.delete("a/2");
    let e = p.look().await.unwrap_err();
    assert!(e.to_lowercase().contains("empty"), "{e}");
    assert_eq!(p.side("b").len(), 2);
}

#[tokio::test]
async fn a_killed_run_recovers() {
    let mut p = Pair::new().await;
    p.write("a/small", "x");
    p.write("a/other", "x");
    p.ok().await;
    p.write("b/back", "from b");
    p.write("a/big", &"y".repeat(4_000_000));
    p.spec.per_file_limit = Some("300k".into());
    let id = p.submit(p.look().await.unwrap());
    let begun = std::time::Instant::now();
    while p.m.job(id).unwrap().stats.bytes < 100_000 {
        assert!(
            begun.elapsed() < Duration::from_secs(30),
            "{:?}",
            p.m.job(id)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    p.m.stop(id);
    assert_eq!(p.end(id).await.state, JobState::Cancelled);
    p.spec.per_file_limit = None;
    p.ok().await;
    let all = p.both();
    assert_eq!(names(&all), ["back", "big", "other", "small"]);
    assert_eq!(all[1].1.len(), 4_000_000);
}

#[tokio::test]
async fn rules_from_files_are_refused() {
    let mut p = Pair::new().await;
    p.spec.options = Options::parse("--exclude-from rules.txt").unwrap();
    let e = p.spec.check().unwrap_err().to_string();
    assert!(e.contains("--exclude-from"), "{e}");
    // Nor without approval.
    p.spec.options = Options::default();
    let r = p.m.submit(p.spec.clone(), Consent::NOTHING_REPLACED);
    assert!(matches!(r, Err(SubmitError::NotApproved)));
}

#[tokio::test]
async fn filters_that_would_turn_into_deletes_are_refused() {
    let mut p = Pair::new().await;
    for flag in [
        "--exclude-if-present .no",
        "--metadata-exclude a=b",
        "--metadata-include a=b",
        "--metadata-filter=-a=b",
        "--max-age 1d",
    ] {
        p.spec.options = Options::parse(flag).unwrap();
        assert!(p.spec.check().is_err(), "{flag}");
    }
}

/// Otherwise nobody could ever sync these folders again.
#[tokio::test]
async fn damaged_memory_leads_to_a_new_first_run() {
    let p = Pair::new().await;
    p.write("a/1", "x");
    p.ok().await;
    assert!(!p.look().await.unwrap().first);
    for dir in std::fs::read_dir(&p.env.rclone.memory).unwrap().flatten() {
        for f in std::fs::read_dir(dir.path()).unwrap().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            std::fs::rename(f.path(), dir.path().join(format!("x{name}"))).unwrap();
        }
    }
    assert!(p.look().await.unwrap().first);
    p.ok().await;
    assert!(!p.look().await.unwrap().first);
}

/// Files that only the old place had would look deleted.
#[tokio::test]
async fn a_remote_that_leads_elsewhere_needs_a_new_first_run() {
    let mut p = Pair::new().await;
    p.lead("b").await;
    std::fs::create_dir(p.env.dir.path().join("c")).unwrap();
    p.write("a/1", "x");
    p.write("a/2", "x");
    p.write("c/2", "x");
    p.spec.to = Location::remote("box");
    p.ok_typed("box").await;
    assert!(!p.look().await.unwrap().first);
    p.lead("c").await;
    let shown = p.look().await.unwrap();
    assert!(shown.first && shown.back_deletes.is_empty());
    // For an alias rclone notices it too. What it knew of the old place stays for later.
    let known = std::fs::read_dir(&p.env.rclone.memory).unwrap().count();
    assert_eq!(known, 2);
}
