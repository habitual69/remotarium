//! How fast transfers went during the last minute, for the picture in the overview.
use crate::state::State;
use rt_core::{
    jobs::{JobSpec, JobState},
    location::Location,
};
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

/// What a job of this speed sends and receives.
fn split(from: &Location, to: &Location, speed: f64) -> Speeds {
    match (from.is_local(), to.is_local()) {
        (true, false) => [speed, 0.0],
        (false, true) => [0.0, speed],
        // From one service to another everything passes through this computer. Within one,
        // the service does it.
        (false, false) if !from.same_drive(to) => [speed, speed],
        _ => [0.0, 0.0],
    }
}

fn speeds<'a>(jobs: impl Iterator<Item = (&'a JobSpec, f64)>) -> Speeds {
    jobs.fold([0.0; 2], |sum, (spec, speed)| {
        let [up, down] = split(&spec.from, &spec.to, speed);
        [sum[0] + up, sum[1] + down]
    })
}

impl State {
    /// What all running transfers send and receive now.
    pub fn speeds(&self) -> Speeds {
        let jobs = self.core().map(|c| c.jobs.jobs()).unwrap_or_default();
        let running = jobs.iter().filter(|j| j.state == JobState::Running);
        speeds(running.map(|j| (&j.spec, j.stats.speed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_follow_the_places() {
        let disk = Location {
            fs: "D:/".into(),
            path: "Backup".into(),
        };
        let (one, two) = (Location::remote("a"), Location::remote("b"));
        assert_eq!(split(&disk, &one, 5.0), [5.0, 0.0]);
        assert_eq!(split(&one, &disk, 5.0), [0.0, 5.0]);
        assert_eq!(split(&one, &two, 5.0), [5.0, 5.0]);
        assert_eq!(split(&one, &one.join("x"), 5.0), [0.0, 0.0]);
        assert_eq!(split(&disk, &disk, 5.0), [0.0, 0.0]);
    }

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
