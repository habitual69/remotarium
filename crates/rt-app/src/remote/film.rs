//! Films that play on the computer with the window. Only what to do and how it goes travels, and
//! the file itself.
use super::talk::{Facts, Here, Mpv, Say};
use crate::{
    peek::{Found, player::Ask},
    screens::settings::GET_MPV,
    state::State,
};
use rt_core::{
    link::{Link, hear_as, say_as},
    mpv::{CAN_INSTALL, Open, Playing},
};
use std::{
    cell::Cell,
    sync::{Arc, Mutex},
};
use tokio::{sync::mpsc, task::AbortHandle};

/// One film that is open in the mpv of the other computer, until this is dropped.
pub struct FarPlayer {
    asks: mpsc::UnboundedSender<Ask>,
    now: Arc<Mutex<Playing>>,
    task: AbortHandle,
    room: Cell<[usize; 2]>,
}

impl FarPlayer {
    /// Needs tokio around it.
    pub fn open(link: Link, open: Open, tell: impl Fn() + Send + Sync + 'static) -> Self {
        let room = open.room;
        let now = Arc::new(Mutex::new(Playing::default()));
        let (asks, mut asked) = mpsc::unbounded_channel();
        let shared = now.clone();
        let task = tokio::spawn(async move {
            let set = |p: Playing| *shared.lock().unwrap_or_else(|e| e.into_inner()) = p;
            let talk = async {
                let (mut send, mut recv) = link.open(&Here::Film(open), 5).await?;
                let write = async {
                    while let Some(a) = asked.recv().await {
                        say_as(&mut send, &a).await?;
                    }
                    Ok(())
                };
                let read = async {
                    loop {
                        set(hear_as(&mut recv).await?);
                        tell();
                    }
                };
                tokio::select! { r = write => r, r = read => r }
            };
            let r: Result<(), rt_core::link::LinkError> = talk.await;
            if let Err(e) = r {
                set(Playing {
                    error: Some(e.to_string()),
                    ..Default::default()
                });
                tell();
            }
        });
        Self {
            room: Cell::new(room),
            asks,
            now,
            task: task.abort_handle(),
        }
    }

    pub fn now(&self) -> Playing {
        self.now.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn ask(&self, ask: Ask) {
        let _ = self.asks.send(ask);
    }
    /// Asked for on every picture, and told once.
    pub fn set_room(&self, room: [usize; 2]) {
        if self.room.replace(room) != room {
            self.ask(Ask::Room(room));
        }
    }
}

impl Drop for FarPlayer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl State {
    /// What the computer with the window has to play films.
    pub(super) fn use_mpv_there(&mut self, mpv: &Mpv) {
        if !matches!(mpv, Mpv::Unknown) {
            self.mpv_progress = None;
        }
        self.mpv = match mpv.clone() {
            Mpv::Unknown => Found::Looking,
            Mpv::Missing(why) => Found::Missing(why),
            Mpv::Ready { version, tiles } => Found::There { version, tiles },
        };
        self.peek_again();
    }

    /// Asks the computer with the window to get mpv.
    pub(crate) fn get_mpv_there(&mut self) {
        if let Some(v) = self.visitor() {
            v.say(&Say::GetMpv);
            self.mpv_progress = Some((0, None));
        }
    }

    /// What people type to get mpv, on the computer that they sit at. `None` if the app gets it.
    pub(crate) fn mpv_command(&self) -> Option<String> {
        match self.visitor() {
            Some(v) => v.facts.command.clone(),
            None => (!CAN_INSTALL).then(|| GET_MPV.into()),
        }
    }

    /// What to tell a program without a window about this computer.
    pub(super) fn facts(&self) -> Facts {
        let mpv = match &self.mpv {
            Found::Unknown | Found::Looking => Mpv::Unknown,
            Found::Missing(why) => Mpv::Missing(why.clone()),
            Found::Ready(m) => Mpv::Ready {
                version: m.version().into(),
                tiles: m.joins_tiles(),
            },
            Found::There { version, tiles } => Mpv::Ready {
                version: version.clone(),
                tiles: *tiles,
            },
        };
        Facts {
            command: (!CAN_INSTALL).then(|| GET_MPV.into()),
            system: std::env::consts::OS.into(),
            mpv,
        }
    }
}
