//! What was transferred on each day. The history is cleared now and then; this is not.
use crate::{
    jobs::{Job, JobSpec, JobState},
    store::{Store, StoreError},
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Day {
    pub date: Date,
    pub bytes: i64,
    /// Parts of `bytes` that left this computer or came to it. Both, from one cloud to another.
    pub sent: i64,
    pub received: i64,
    /// Part of `received` that was played or opened, and not copied.
    pub opened: i64,
    pub files: i64,
    pub done: i64,
    pub failed: i64,
}

impl Day {
    /// Adds the numbers of another day to this one.
    pub fn add(&mut self, other: &Self) {
        self.bytes += other.bytes;
        self.sent += other.sent;
        self.received += other.received;
        self.opened += other.opened;
        self.files += other.files;
        self.done += other.done;
        self.failed += other.failed;
    }

    /// What a job that ended adds to its day.
    pub fn of(job: &Job, zone: &TimeZone) -> Option<Self> {
        if !job.state.is_finished() || job.spec.dry_run {
            return None;
        }
        let at = Timestamp::from_second(job.finished_at? as i64).ok()?;
        // One that is soon tried again has not failed yet.
        let failed = matches!(job.state, JobState::Failed | JobState::Interrupted) && !job.again;
        Some(Self {
            date: at.to_zoned_datetime(zone.clone()).date(),
            files: job.stats.transfers.max(0),
            done: i64::from(job.state == JobState::Succeeded),
            failed: i64::from(failed),
            ..Self::so_far(job)
        })
    }

    /// The bytes of a job, which may still run.
    pub fn so_far(job: &Job) -> Self {
        let bytes = job.stats.bytes.max(0);
        let [up, down] = job.spec.directions();
        Self {
            bytes,
            sent: if up { bytes } else { 0 },
            received: if down { bytes } else { 0 },
            ..Self::default()
        }
    }

    /// Everything that happened, over the internet or not.
    pub fn moved(&self) -> i64 {
        (self.sent + self.received).max(self.bytes)
    }
}

impl JobSpec {
    /// Whether it sends something from this computer, and whether it brings something to it.
    pub fn directions(&self) -> [bool; 2] {
        match (self.from.is_local(), self.to.is_local()) {
            (true, false) => [true, false],
            (false, true) => [false, true],
            // From one service to another everything passes through this computer. Within one,
            // the service does it.
            (false, false) => [!self.from.same_drive(&self.to); 2],
            (true, true) => [false, false],
        }
    }
}

impl Store {
    /// Counts a job that just ended.
    pub fn count(&self, job: &Job) -> Result<(), StoreError> {
        let zone = TimeZone::try_system().unwrap_or(TimeZone::UTC);
        match Day::of(job, &zone) {
            Some(day) => self.add_day(&day),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jobs::JobKind, location::Location};
    use jiff::civil::date;

    fn job(from: &str, to: &str, state: JobState, bytes: i64) -> Job {
        let place = |t: &str| match t {
            "disk" => Location {
                fs: "D:/".into(),
                path: "Backup".into(),
            },
            name => Location::remote(name),
        };
        let spec = JobSpec::new(JobKind::Copy, place(from), vec![], place(to));
        let mut job: Job = serde_json::from_value(serde_json::json!({
            "id": 1, "spec": spec, "state": state, "stats": {}, "failures": [], "error": null,
            // 25 December 2026, 23:30 in UTC.
            "finished_at": 1_798_241_400_u64,
        }))
        .unwrap();
        job.stats.bytes = bytes;
        job.stats.transfers = 3;
        job
    }

    #[test]
    fn a_job_counts_on_the_day_it_ended_where_the_person_is() {
        let up = job("disk", "a", JobState::Succeeded, 100);
        let day = Day::of(&up, &TimeZone::UTC).unwrap();
        assert_eq!(day.date, date(2026, 12, 25));
        assert_eq!((day.bytes, day.sent, day.received), (100, 100, 0));
        assert_eq!((day.files, day.done, day.failed), (3, 1, 0));
        let east = TimeZone::fixed(jiff::tz::offset(2));
        assert_eq!(Day::of(&up, &east).unwrap().date, date(2026, 12, 26));
    }

    #[test]
    fn directions_follow_the_places() {
        for (from, to, sent, received) in [
            ("disk", "a", 5, 0),
            ("a", "disk", 0, 5),
            ("a", "b", 5, 5),
            ("a", "a", 0, 0),
            ("disk", "disk", 0, 0),
        ] {
            let day = Day::of(&job(from, to, JobState::Succeeded, 5), &TimeZone::UTC).unwrap();
            assert_eq!((day.bytes, day.sent, day.received), (5, sent, received));
        }
    }

    #[test]
    fn only_what_really_ended_counts_as_done_or_failed() {
        let of = |job: &Job| Day::of(job, &TimeZone::UTC).map(|d| (d.bytes, d.done, d.failed));
        let mut j = job("disk", "a", JobState::Failed, 7);
        assert_eq!(of(&j), Some((7, 0, 1)));
        j.again = true;
        assert_eq!(of(&j), Some((7, 0, 0)));
        assert_eq!(
            of(&job("disk", "a", JobState::Cancelled, 7)),
            Some((7, 0, 0))
        );
        assert_eq!(of(&job("disk", "a", JobState::Running, 7)), None);
        j.spec.dry_run = true;
        assert_eq!(of(&j), None);
    }

    #[test]
    fn days_add_up_and_start_with_the_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remotarium.db");
        let done = job("disk", "a", JobState::Succeeded, 100);
        let zone = TimeZone::try_system().unwrap_or(TimeZone::UTC);
        let on = Day::of(&done, &zone).unwrap().date;
        // As saved by a version that did not count yet.
        let store = Store::open(&path).unwrap();
        store.save_job(&done).unwrap();
        drop(store);
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute("DROP TABLE days", []).unwrap();
        drop(old);

        let store = Store::open(&path).unwrap();
        assert_eq!(store.days(on).unwrap().len(), 1);
        store.count(&done).unwrap();
        store.forget_old_jobs(0).unwrap();
        drop(store);
        // Not counted again at the next start.
        let store = Store::open(&path).unwrap();
        let days = store.days(on).unwrap();
        assert_eq!((days.len(), days[0].bytes, days[0].done), (1, 200, 2));
        assert_eq!(store.days(on.tomorrow().unwrap()).unwrap(), []);
    }

    #[test]
    fn what_was_opened_is_added_to_the_copies() {
        let store = Store::in_memory().unwrap();
        let (one, two) = (date(2026, 12, 25), date(2026, 12, 26));
        let done = job("a", "disk", JobState::Succeeded, 100);
        let mut day = Day::of(&done, &TimeZone::UTC).unwrap();
        store.add_day(&day).unwrap();
        store.add_traffic(one, 5, 20).unwrap();
        store.add_traffic(one, 0, 3).unwrap();
        store.add_traffic(two, 0, 7).unwrap();
        (day.sent, day.received, day.opened) = (5, 123, 23);
        let next = Day {
            date: two,
            received: 7,
            opened: 7,
            ..Day::default()
        };
        assert_eq!(store.days(one).unwrap(), [day, next]);
    }
}
