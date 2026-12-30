//! Whether storage on the internet can be reached. Learned from this computer and from what
//! our own transfers met. Nobody else is asked.
use crate::{
    jobs::{Job, JobState, is_offline},
    shares::own_address,
};

/// An old failure says nothing about now.
const RECENT: i64 = 15 * 60;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Network {
    #[default]
    Online,
    /// This computer has no way out.
    Off,
    /// There is a network, but the last transfer could not reach its storage.
    NoAnswer,
}

/// Whether this computer has a way to other networks. Sends nothing.
pub fn has_route() -> bool {
    own_address().is_some()
}

/// `now` in seconds since 1970.
pub fn state(has_route: bool, jobs: &[Job], now: i64) -> Network {
    if !has_route {
        return Network::Off;
    }
    let moves = |j: &&Job| j.spec.directions() != [false; 2];
    let far = || jobs.iter().filter(moves);
    if far().any(|j| j.state == JobState::Running && j.stats.speed > 0.0) {
        return Network::Online;
    }
    let last = far()
        .filter(|j| j.finished_at.is_some())
        .max_by_key(|j| j.finished_at);
    let lost = last.is_some_and(|j| {
        let recent = j.finished_at.is_some_and(|t| now - (t as i64) < RECENT);
        let mut errors = j.error.iter().chain(j.failures.iter().map(|f| &f.error));
        recent && j.state == JobState::Failed && errors.any(|e| is_offline(e))
    });
    if lost {
        Network::NoAnswer
    } else {
        Network::Online
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        jobs::{JobKind, JobSpec},
        location::Location,
        rc::types::Stats,
    };

    const NOW: i64 = 1_800_000_000;

    fn job(state: JobState, ago: Option<i64>, error: &str) -> Job {
        let (a, b) = (Location::remote("a"), Location::remote("b"));
        Job {
            id: 1,
            spec: JobSpec::new(JobKind::Copy, a, vec![], b),
            state,
            stats: Stats::default(),
            failures: vec![],
            error: (!error.is_empty()).then(|| error.into()),
            left: vec![],
            finished_at: ago.map(|a| (NOW - a) as u64),
            tries: 0,
            again: false,
            plan: None,
        }
    }
    const LOST: &str = "Get https://x: dial tcp: lookup x: no such host";

    #[test]
    fn without_a_route_there_is_no_network() {
        assert_eq!(state(false, &[], NOW), Network::Off);
        assert_eq!(state(true, &[], NOW), Network::Online);
    }

    #[test]
    fn only_the_latest_transfer_counts() {
        let lost = job(JobState::Failed, Some(60), LOST);
        let good = job(JobState::Succeeded, Some(30), "");
        assert_eq!(
            state(true, std::slice::from_ref(&lost), NOW),
            Network::NoAnswer
        );
        assert_eq!(state(true, &[good, lost.clone()], NOW), Network::Online);
        let mut old = lost.clone();
        old.finished_at = Some((NOW - RECENT) as u64);
        assert_eq!(state(true, &[old], NOW), Network::Online);
        let mut runs = job(JobState::Running, None, "");
        runs.stats.speed = 5.0;
        assert_eq!(state(true, &[runs, lost], NOW), Network::Online);
    }

    #[test]
    fn other_failures_say_nothing_about_the_network() {
        let full = job(JobState::Failed, Some(60), "quota exceeded");
        assert_eq!(state(true, &[full], NOW), Network::Online);
        // Neither does a copy between two folders of this computer.
        let mut near = job(JobState::Failed, Some(60), LOST);
        near.spec.from = Location::local(&std::env::temp_dir());
        near.spec.to = near.spec.from.join("x");
        assert_eq!(state(true, &[near], NOW), Network::Online);
    }
}
