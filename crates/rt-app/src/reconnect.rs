//! Shows storage again after the network was away, without a click.
use crate::{
    pane::{Listing, Load},
    state::State,
};
use rt_core::rc::{RcError, types::Entry};
use std::time::Duration;

/// Seconds until a folder that could not be reached is tried again, by how often it was.
const WAITS: [u64; 5] = [5, 10, 20, 40, 60];

#[derive(Default)]
pub struct Connection {
    /// How many returns of the network were dealt with.
    seen: u64,
    /// When it last returned, in seconds since 1970.
    pub since: i64,
    tries: usize,
    /// The next try has its time already.
    waiting: bool,
}

impl State {
    /// Once a frame. Reads again what could not be read without a network.
    pub(crate) fn follow_network(&mut self) {
        let Some(last) = self.core().map(|c| *c.returns.borrow()) else {
            return;
        };
        if last.count == self.connection.seen {
            return;
        }
        self.connection.seen = last.count;
        self.connection.since = last.at;
        self.connection.tries = 0;
        self.folders.forget_failed();
        self.forget_space();
        let tabs = self.panes.iter_mut().flat_map(|p| &mut p.tabs);
        let silent = tabs.filter(|t| {
            let far = t.at.as_ref().is_some_and(|a| !a.is_local());
            t.lost || far && t.listing == Listing::Loading
        });
        for load in silent.map(|t| t.reopen()).collect::<Vec<_>>() {
            self.load(load);
        }
    }

    /// What rclone said about a folder.
    pub(crate) fn listed(&mut self, load: &Load, result: Result<Vec<Entry>, RcError>) {
        let Some(tab) = self.tab(load.tab) else {
            return;
        };
        let before = tab.lost;
        tab.loaded(load.request, result.map_err(|e| e.to_string()));
        match (before, tab.lost) {
            (_, true) => self.try_later(),
            // It was the first to notice, so tell the others.
            (true, false) if tab.listing == Listing::Ready => {
                if let Some(net) = self.core().map(|c| c.network.clone()) {
                    self.tasks.run(async move {
                        net.back().await;
                        |_: &mut Self| {}
                    });
                }
            }
            _ => {}
        }
    }

    /// Tries what is on the screen again after a while.
    fn try_later(&mut self) {
        let c = &mut self.connection;
        if std::mem::replace(&mut c.waiting, true) {
            return;
        }
        let wait = WAITS[c.tries.min(WAITS.len() - 1)];
        c.tries += 1;
        self.tasks.run(async move {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            |s: &mut Self| {
                s.connection.waiting = false;
                let open = s.panes.iter_mut().map(|p| p.tab_mut());
                let lost = open.filter(|t| t.lost && t.listing != Listing::Loading);
                let loads: Vec<_> = lost.map(|t| t.try_again()).collect();
                // Someone may come back to a tab in the background.
                if loads.is_empty() && s.panes.iter().any(|p| p.tabs.iter().any(|t| t.lost)) {
                    s.try_later();
                }
                for load in loads {
                    s.load(load);
                }
            }
        });
    }
}
