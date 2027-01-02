//! Hiding the window, and quitting without leaving anything behind or half done.
use crate::{
    backend::Core,
    desktop::notify::News,
    dialogs::Dialog,
    remote::talk::Say,
    screens::remotes::Editor,
    state::{Phase, State},
};
use eframe::egui::ViewportCommand::{CancelClose, Close, Focus, Minimized, Visible};
use rt_core::{mounts::MountState, remotes::RemoteWizard};
use std::{sync::atomic::Ordering, time::Duration};
use tokio::time::timeout;

/// Set once the person knows that closing the window does not quit.
const TOLD_KEY: &str = "told_about_tray";

impl State {
    pub fn show_window(&mut self) {
        if self.leaving {
            return;
        }
        self.hidden = false;
        self.widget.unseen(false);
        self.tasks.window([Visible(true), Minimized(false), Focus]);
    }
    pub fn hide_window(&mut self) {
        self.hidden = true;
        // Nobody could stop its sound.
        self.peek = None;
        self.tasks.window([Visible(false)]);
    }

    /// The person closed the window.
    pub fn window_closed(&mut self) {
        self.tasks.window([CancelClose]);
        if !self.desktop.tray {
            self.ask_quit();
        } else if self.store.setting(TOLD_KEY).ok().flatten().is_some() {
            self.hide_window();
        } else {
            self.show(Dialog::Stay);
        }
    }
    pub fn stay_in_tray(&mut self) {
        self.dialog = None;
        if let Err(e) = self.store.set_setting(TOLD_KEY, Some("yes")) {
            self.complain(e.to_string());
        }
        self.hide_window();
    }

    /// Quits, or asks first if something would be cut off.
    pub fn ask_quit(&mut self) {
        self.quit_when_done = false;
        if self.leaving {
            return;
        }
        if self.is_headless() {
            // It goes on. The person sees their own computer again.
            if let Some(v) = self.visitor() {
                v.say(&Say::Back);
            }
            return;
        }
        let core = self.core().cloned();
        let transfers = self.changing > 0 || self.active_jobs() > 0;
        let all = self.downloads();
        let open = all.iter().filter(|d| d.stage.is_running());
        let straight = open.clone().filter(|d| d.direct).count();
        let downloads = (self.active_downloads(), straight);
        let commands = self.commands();
        self.tasks.run(async move {
            let uploads = match &core {
                Some(c) => uploads(c).await,
                None => Some(0),
            };
            move |s: &mut Self| {
                let shares = s.shared();
                let now = s.now();
                let on = |t: &&rt_core::tasks::Task| {
                    let schedule = t.schedule.as_ref();
                    schedule.is_some_and(|s| s.is_live(&now))
                };
                let schedules = s.saved.iter().filter(on).count();
                let busy = transfers || downloads.0 > 0;
                if busy || uploads != Some(0) || commands + shares + schedules > 0 {
                    s.show_window();
                    s.show(Dialog::Quit {
                        transfers,
                        uploads,
                        downloads,
                        commands,
                        shares,
                        schedules,
                    });
                } else {
                    s.leave();
                }
            }
        });
    }

    /// Called on every frame.
    pub fn quit_if_done(&mut self) {
        let waits = |s: &MountState| match s {
            MountState::On { pending, .. } => pending.is_some_and(|n| n > 0),
            MountState::Unmounting { .. } | MountState::Mounting => true,
            _ => false,
        };
        if !self.quit_when_done || self.looking || self.is_busy() {
            return;
        }
        let Some(core) = self.core().cloned() else {
            return self.leave();
        };
        if core.mounts.list().iter().any(|m| waits(&m.state)) {
            return;
        }
        // The list may be some seconds behind, so ask rclone itself.
        self.looking = true;
        self.tasks.run(async move {
            let uploads = uploads(&core).await;
            if uploads.is_some_and(|n| n > 0) {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            move |s: &mut Self| {
                s.looking = false;
                match uploads {
                    _ if !s.quit_when_done || s.is_busy() => {}
                    Some(0) => s.leave(),
                    Some(_) => {}
                    // Waiting could take forever, so the person has to decide.
                    None => s.ask_quit(),
                }
            }
        });
    }

    /// Quits. The window goes at once, the rest is tidied up behind it.
    pub fn leave(&mut self) {
        if std::mem::replace(&mut self.leaving, true) {
            return;
        }
        self.gone.store(true, Ordering::Relaxed);
        self.announce(News::Bye);
        self.dialog = None;
        let preview = self.end_preview();
        self.hide_window();
        let wizard = self.editor.take().and_then(Editor::into_wizard);
        let core = match std::mem::replace(&mut self.phase, Phase::Locating) {
            Phase::Running(core) => Some(*core),
            _ => None,
        };
        self.tasks.run(async move {
            preview.await;
            let _ = timeout(Duration::from_secs(40), tidy(core, wizard)).await;
            |s: &mut Self| {
                s.quitting = true;
                s.tasks.window([Close]);
            }
        });
    }
}

/// How many files wait to be uploaded from mounted drives. `None` if rclone can't tell.
async fn uploads(core: &Core) -> Option<u64> {
    let count = async || {
        let all = core.mounts.list();
        // Its files wait in the cache while rclone starts again, and nobody can count them.
        if all.iter().any(|m| m.state == MountState::Mounting) {
            return None;
        }
        let mut sum = Some(0);
        for m in all.iter().filter(|m| m.state.is_on()) {
            let n = timeout(Duration::from_secs(5), core.mounts.pending(m.spec.id));
            sum = sum.zip(n.await.unwrap_or(None)).map(|(a, b)| a + b);
        }
        sum
    };
    match count().await {
        // rclone can't tell while a player has the same folder open.
        None if !core.streams.is_empty().await => {
            core.streams.stop_all().await;
            count().await
        }
        n => n,
    }
}

/// Leaves neither a half-made remote, nor a drive, nor an rclone process behind.
pub async fn tidy(core: Option<Core>, wizard: Option<RemoteWizard>) {
    if let Some(w) = wizard {
        let _ = w.cancel().await;
    }
    let Some(core) = core else { return };
    core.clock.stop();
    core.watcher.stop();
    core.commands.stop_all().await;
    core.downloads.close().await;
    core.streams.stop_all().await;
    core.shares.stop_all().await;
    // A drive that does not go by itself goes with rclone.
    core.mounts.unmount_all().await;
    let _ = timeout(Duration::from_secs(3), core.activity.flush()).await;
    if let Some(d) = core.daemon {
        d.shutdown().await;
    }
}
