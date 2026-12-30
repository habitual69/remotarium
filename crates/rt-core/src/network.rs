//! Whether storage on the internet can be reached. Learned from this computer and from what
//! our own transfers met. Nobody else is asked.
use crate::{
    jobs::{Job, JobState, is_offline},
    shares::own_address,
};
use std::{
    net::IpAddr,
    time::{Duration, Instant, SystemTime},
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

/// What tells that the network was away.
#[derive(Clone, Copy)]
pub(crate) struct Now {
    address: Option<IpAddr>,
    clock: SystemTime,
    /// Stands still in some systems while they sleep.
    steady: Instant,
}

pub(crate) fn now() -> Now {
    Now {
        address: own_address(),
        clock: SystemTime::now(),
        steady: Instant::now(),
    }
}

/// Looks are seconds apart, so after a longer gap the computer has slept.
const SLEPT: Duration = Duration::from_secs(30);

/// Notices when the network is there again, or is another one.
#[derive(Default)]
pub(crate) struct Trace {
    before: Option<Now>,
    /// The computer slept, and had no network since.
    slept: bool,
}

impl Trace {
    /// Whether connections from before are probably dead, and new ones may work.
    pub fn note(&mut self, now: Now) -> bool {
        let Some(old) = self.before.replace(now) else {
            return false;
        };
        let clock = now.clock.duration_since(old.clock).unwrap_or_default();
        self.slept |= clock.max(now.steady - old.steady) > SLEPT;
        let there = now.address.is_some();
        there && (std::mem::take(&mut self.slept) || now.address != old.address)
    }
}

/// `now` in seconds since 1970. The network was last seen to return at `since`, and what
/// failed before says nothing any more.
pub fn state(has_route: bool, jobs: &[Job], now: i64, since: i64) -> Network {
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
        let recent = |t: u64| now - (t as i64) < RECENT && t as i64 > since;
        let recent = j.finished_at.is_some_and(recent);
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
        assert_eq!(state(false, &[], NOW, 0), Network::Off);
        assert_eq!(state(true, &[], NOW, 0), Network::Online);
    }

    #[test]
    fn a_return_of_the_network_is_noticed() {
        let home = Some(IpAddr::from([192, 168, 1, 5]));
        let cafe = Some(IpAddr::from([10, 0, 0, 7]));
        let start = now();
        let at = |address, clock, steady| Now {
            address,
            clock: start.clock + Duration::from_secs(clock),
            steady: start.steady + Duration::from_secs(steady),
        };
        let returns = |all: &[Now]| {
            let mut trace = Trace::default();
            all.iter().map(|n| trace.note(*n)).collect::<Vec<_>>()
        };
        // Started without a network, which comes, stays, goes and comes back.
        let looks = [None, home, home, None, home].into_iter().zip(0..);
        let looks: Vec<_> = looks.map(|(a, i)| at(a, i * 3, i * 3)).collect();
        assert_eq!(returns(&looks), [false, true, false, false, true]);
        assert_eq!(returns(&[at(home, 0, 0), at(cafe, 3, 3)]), [false, true]);
        // Asleep. The steady clock may stand still then, and the network may need a moment.
        assert_eq!(returns(&[at(home, 0, 0), at(home, 900, 3)]), [false, true]);
        assert_eq!(
            returns(&[at(home, 0, 0), at(home, 900, 900)]),
            [false, true]
        );
        let looks = [
            at(home, 0, 0),
            at(None, 900, 3),
            at(home, 903, 6),
            at(home, 906, 9),
        ];
        assert_eq!(returns(&looks), [false, false, true, false]);
    }

    #[test]
    fn only_the_latest_transfer_counts() {
        let lost = job(JobState::Failed, Some(60), LOST);
        let good = job(JobState::Succeeded, Some(30), "");
        let only = std::slice::from_ref(&lost);
        assert_eq!(state(true, only, NOW, 0), Network::NoAnswer);
        assert_eq!(state(true, only, NOW, NOW - 90), Network::NoAnswer);
        // The network returned after it.
        assert_eq!(state(true, only, NOW, NOW - 10), Network::Online);
        assert_eq!(state(true, &[good, lost.clone()], NOW, 0), Network::Online);
        let mut old = lost.clone();
        old.finished_at = Some((NOW - RECENT) as u64);
        assert_eq!(state(true, &[old], NOW, 0), Network::Online);
        let mut runs = job(JobState::Running, None, "");
        runs.stats.speed = 5.0;
        assert_eq!(state(true, &[runs, lost], NOW, 0), Network::Online);
    }

    #[test]
    fn other_failures_say_nothing_about_the_network() {
        let full = job(JobState::Failed, Some(60), "quota exceeded");
        assert_eq!(state(true, &[full], NOW, 0), Network::Online);
        // Neither does a copy between two folders of this computer.
        let mut near = job(JobState::Failed, Some(60), LOST);
        near.spec.from = Location::local(&std::env::temp_dir());
        near.spec.to = near.spec.from.join("x");
        assert_eq!(state(true, &[near], NOW, 0), Network::Online);
    }
}
