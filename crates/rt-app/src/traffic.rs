//! How fast transfers went during the last minute, for the chart above the transfers.
use crate::state::State;
use rt_core::activity::{Use, Way};
use rt_core::jobs::{JobSpec, JobState};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// One sample a second.
pub const KEPT: usize = 60;

/// Bytes a second: sent, then received.
pub type Speeds = [f64; 2];

#[derive(Default)]
pub struct Traffic {
    /// Oldest first.
    pub samples: VecDeque<Speeds>,
    last: Option<Instant>,
    /// For pictures of the app, which must not change by themselves.
    pub frozen: bool,
    /// For them too: files in use, and the bytes sent and received that are not saved yet.
    pub pretend: Option<(Vec<Use>, [i64; 2])>,
}

impl Traffic {
    pub fn note(&mut self, now: Speeds, at: Instant) {
        if self.frozen {
            return;
        }
        let gap = self.last.map(|l| at.saturating_duration_since(l));
        match gap {
            Some(g) if g < Duration::from_millis(950) => return,
            // Nobody looked meanwhile, so what happened then is unknown.
            Some(g) if g > Duration::from_secs(4) => self.samples.clear(),
            _ => {}
        }
        self.last = Some(at);
        self.samples.push_back(now);
        while self.samples.len() > KEPT {
            self.samples.pop_front();
        }
    }

    /// Whether the picture still changes.
    pub fn is_moving(&self) -> bool {
        !self.frozen && self.samples.iter().flatten().any(|s| *s > 0.0)
    }
}

fn speeds<'a>(jobs: impl Iterator<Item = (&'a JobSpec, f64)>) -> Speeds {
    jobs.fold([0.0; 2], |sum, (spec, speed)| {
        let part = |goes| if goes { speed } else { 0.0 };
        let [up, down] = spec.directions();
        [sum[0] + part(up), sum[1] + part(down)]
    })
}

impl State {
    /// What all running transfers send and receive now.
    pub fn speeds(&self) -> Speeds {
        let jobs = self.core().map(|c| c.jobs.jobs()).unwrap_or_default();
        let running = jobs.iter().filter(|j| j.state == JobState::Running);
        let jobs = speeds(running.map(|j| (&j.spec, j.stats.speed)));
        let other = match &self.traffic.pretend {
            Some((uses, _)) => uses.iter().fold([0.0; 2], |sum, u| match u.way {
                Way::Sent => [sum[0] + u.speed, sum[1]],
                Way::Received => [sum[0], sum[1] + u.speed],
                Way::Local => sum,
            }),
            None => self.core().map(|c| c.activity.speeds()).unwrap_or_default(),
        };
        let files = self.core().map(|c| c.downloads.speeds());
        let files = files.unwrap_or_default();
        [jobs[0] + other[0] + files[0], jobs[1] + other[1] + files[1]]
    }

    /// Files that are played, opened or saved on a drive now, then those that were.
    pub fn uses(&self) -> Vec<Use> {
        match &self.traffic.pretend {
            Some((uses, _)) => uses.clone(),
            None => self.core().map(|c| c.activity.list()).unwrap_or_default(),
        }
    }
    /// How often such traffic was saved, and what was sent and received since then.
    pub(crate) fn unsaved(&self) -> (u64, [i64; 2]) {
        match &self.traffic.pretend {
            Some((_, new)) => (0, *new),
            None => self
                .core()
                .map(|c| c.activity.unsaved())
                .unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_minute_and_forgets_after_a_gap() {
        let mut t = Traffic::default();
        let start = Instant::now();
        let at = |s: f64| start + Duration::from_secs_f64(s);
        for i in 0..100 {
            t.note([i as f64, 0.0], at(i as f64));
            t.note([999.0, 0.0], at(i as f64 + 0.3));
        }
        assert_eq!((t.samples.len(), t.samples[59]), (KEPT, [99.0, 0.0]));
        assert!(t.is_moving());
        t.note([0.0; 2], at(200.0));
        assert_eq!(t.samples, [[0.0; 2]]);
        assert!(!t.is_moving());
    }
}
