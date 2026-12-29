//! The real mpv, silent. `MPV_LIB` is the path of its library. Without that the tests use what is
//! on this computer, or do nothing.
mod common;
use common::Env;
use rt_core::{
    location::Location,
    mpv::{Frame, Mpv, Open, Player, Playing},
    peek::Turn,
    streams::Streams,
};
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

fn mpv() -> Option<Mpv> {
    let places = match std::env::var_os("MPV_LIB") {
        Some(p) => vec![p.into()],
        None => rt_core::mpv::places("nowhere".as_ref()),
    };
    match Mpv::load(&places) {
        Ok(m) => Some(m),
        Err(e) if std::env::var_os("MPV_LIB").is_some() => panic!("{e}"),
        Err(e) => {
            eprintln!("skipped: {e}");
            None
        }
    }
}

fn media(name: &str) -> String {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/media");
    dir.join(name).to_string_lossy().into_owned()
}

struct Trial {
    player: Player,
    told: mpsc::Receiver<()>,
    last: Option<Frame>,
}

fn open(mpv: &Mpv, address: String, photo: bool) -> Trial {
    let (tell, told) = mpsc::channel();
    let open = Open {
        address,
        photo,
        silent: true,
        volume: 50.0,
        paused: false,
        room: [1000, 1000],
    };
    let player = Player::open(mpv, open, move || {
        let _ = tell.send(());
    });
    Trial {
        player,
        told,
        last: None,
    }
}

impl Trial {
    /// Waits until this is so, woken only by what the player tells.
    fn until(&mut self, what: &str, ok: impl Fn(&Playing, Option<&Frame>) -> bool) -> Playing {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(f) = self.player.frame() {
                self.last = Some(f);
            }
            let now = self.player.now();
            if ok(&now, self.last.as_ref()) {
                return now;
            }
            let left = end.saturating_duration_since(Instant::now());
            assert!(self.told.recv_timeout(left).is_ok(), "{what}: {now:?}");
        }
    }
    /// The color at a place, from 0 to 1 in both directions.
    fn color(&self, x: f64, y: f64) -> [u8; 4] {
        let f = self.last.as_ref().unwrap();
        let [w, h] = f.size;
        let at = |n: usize, by: f64| ((n as f64 * by) as usize).min(n - 1);
        let i = (at(h, y) * w + at(w, x)) * 4;
        f.pixels[i..i + 4].try_into().unwrap()
    }
}

fn is(color: [u8; 4], wanted: [u8; 3]) -> bool {
    let close = |(a, b): (&u8, &u8)| a.abs_diff(*b) < 12;
    color[3] == 255 && color.iter().zip(&wanted).all(close)
}

#[test]
fn a_large_film_is_drawn_in_every_size() {
    let Some(mpv) = mpv() else { return };
    let mut t = open(&mpv, media("large.mp4"), false);
    t.until("a picture", |_, f| f.is_some());
    // One scaler of mpv ended the whole program at some of these.
    for w in (320..600).step_by(7) {
        t.player.set_room([w, 1000]);
        t.until("another size", |_, f| f.is_some_and(|f| f.size[0] == w));
    }
}

#[test]
fn a_film_plays_pauses_seeks_and_ends() {
    let Some(mpv) = mpv() else { return };
    let mut t = open(&mpv, media("film.mp4"), false);
    let now = t.until("a picture", |p, f| f.is_some() && p.at > 0.2);
    assert_eq!(now.size, Some([160, 90]));
    assert!(now.length.is_some_and(|n| (3.9..4.2).contains(&n)));
    assert!(
        is(t.color(0.2, 0.5), [254, 0, 0]),
        "{:?}",
        t.color(0.2, 0.5)
    );
    assert!(
        is(t.color(0.8, 0.5), [0, 0, 254]),
        "{:?}",
        t.color(0.8, 0.5)
    );

    t.player.pause(true);
    let at = t.until("a pause", |p, _| p.paused).at;
    std::thread::sleep(Duration::from_millis(300));
    assert!((t.player.now().at - at).abs() < 0.15);
    // Also a paused film is drawn anew in another size.
    t.last = None;
    t.player.set_room([80, 80]);
    t.until("a smaller picture", |_, f| {
        f.is_some_and(|f| f.size == [80, 45])
    });

    t.player.seek(3.0);
    t.until("a jump", |p, _| (2.9..3.2).contains(&p.at));
    t.player.skip(-2.0);
    t.until("a step back", |p, _| (0.8..1.2).contains(&p.at));
    t.player.seek(3.5);
    t.player.pause(false);
    let now = t.until("the end", |p, _| p.ended);
    assert_eq!(now.error, None);
    // Playing again starts from the beginning.
    t.player.pause(false);
    t.until("a new start", |p, _| {
        !p.ended && !p.paused && p.at < 1.0 && p.at > 0.1
    });
    t.player.close();
}

#[test]
fn a_song_plays_without_a_picture() {
    let Some(mpv) = mpv() else { return };
    let mut t = open(&mpv, media("song.mp3"), false);
    let now = t.until("sound", |p, _| p.at > 0.3);
    assert!(now.opened && now.length.is_some_and(|n| (2.8..3.3).contains(&n)));
    assert!(t.last.is_none() && now.size.is_none());
}

#[test]
fn upright_films_say_so() {
    let Some(mpv) = mpv() else { return };
    let mut t = open(&mpv, media("upright.mp4"), false);
    let turned = |quarters| Turn {
        quarters,
        mirrored: false,
    };
    t.until("a turn", |p, f| f.is_some() && p.turn == turned(1));
}

/// Six tiles of 128, of which the photo is 300 by 200: each corner has its own color.
#[test]
fn photos_of_phones_are_whole_and_have_true_colors() {
    let Some(mpv) = mpv() else { return };
    if !mpv.joins_tiles() {
        eprintln!("skipped: mpv {} is too old", mpv.version());
        return;
    }
    let mut t = open(&mpv, media("tiles.heic"), true);
    let now = t.until("a photo", |_, f| f.is_some());
    assert_eq!(now.size, Some([300, 200]));
    let corners = [(0.02, 0.02), (0.98, 0.02), (0.02, 0.98), (0.98, 0.98)];
    let wanted = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
    for ((x, y), wanted) in corners.into_iter().zip(wanted) {
        assert!(is(t.color(x, y), wanted), "{x} {y}: {:?}", t.color(x, y));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn films_play_from_a_remote_and_missing_ones_say_so() {
    let Some(mpv) = mpv() else { return };
    let env = Env::new();
    let film = std::fs::read(media("film.mp4")).unwrap();
    env.file("in/a b #1 100% é.mp4", &film);
    env.file("in/broken.mp4", &film[..200]);
    let root = env.dir.path().to_string_lossy().replace('\\', "/");
    let config = format!("[mine]\ntype = alias\nremote = {root}\n");
    std::fs::write(env.rclone.config.as_ref().unwrap(), config).unwrap();
    let daemon = env.daemon().await;
    let streams = Streams::new(daemon.client());
    let folder = Location::remote("mine").join("in");
    let url = streams.url(&folder, "a b #1 100% é.mp4").await.unwrap();
    let mut t = open(&mpv, url, false);
    t.until("a picture", |p, f| f.is_some() && p.at > 0.2);
    t.player.seek(3.0);
    t.until("a jump", |p, _| p.at >= 2.9);

    for (name, why) in [("missing.mp4", "opened"), ("broken.mp4", "damaged")] {
        let url = streams.url(&folder, name).await.unwrap();
        let mut t = open(&mpv, url, false);
        let now = t.until("an error", |p, _| p.error.is_some());
        let error = now.error.unwrap();
        assert!(error.contains(why), "{name}: {error}");
    }
}

/// A list of films is a text, and may name any address. Opened from a film, it could tell a
/// stranger who looks at the file, or read others on this computer.
#[test]
fn files_never_open_other_files() {
    let Some(mpv) = mpv() else { return };
    let asked = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    asked.set_nonblocking(true).unwrap();
    let there = format!("http://{}/x.mp4", asked.local_addr().unwrap());
    let here = media("film.mp4");
    let dir = tempfile::tempdir().unwrap();
    for to in [&there, &here] {
        let hls = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\n{to}\n#EXT-X-ENDLIST\n"
        );
        let texts = [
            hls,
            format!("#EXTM3U\n{to}\n"),
            format!("# mpv EDL v0\n%{}%{to},0,3\n", to.len()),
            format!("ffconcat version 1.0\nfile '{to}'\n"),
            format!("[playlist]\nFile1={to}\nNumberOfEntries=1\n"),
            // Describes a broadcast, and would open a port to wait for it.
            "v=0\no=- 0 0 IN IP4 127.0.0.1\ns=x\nc=IN IP4 127.0.0.1\nt=0 0\n\
             m=video 50040 RTP/AVP 96\na=rtpmap:96 H264/90000\n"
                .into(),
        ];
        for (i, text) in texts.iter().enumerate() {
            for end in ["mp4", "mp3", "heic"] {
                let path = dir.path().join(format!("{i}.{end}"));
                std::fs::write(&path, text).unwrap();
                let mut t = open(&mpv, path.to_string_lossy().into_owned(), end == "heic");
                let now = t.until("a refusal", |p, f| p.error.is_some() || f.is_some());
                assert!(t.last.is_none() && now.error.is_some(), "{i}.{end} to {to}");
                t.player.close();
            }
        }
    }
    assert!(asked.accept().is_err(), "an address was opened");
}

/// Such as a photo that was uploaded only by half.
#[test]
fn photos_without_a_picture_end() {
    let Some(mpv) = mpv() else { return };
    let whole = std::fs::read(media("tiles.heic")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("half.heic");
    let at = whole.windows(4).position(|w| w == b"mdat").unwrap();
    std::fs::write(&path, &whole[..at + 40]).unwrap();
    let mut t = open(&mpv, path.to_string_lossy().into_owned(), true);
    t.until("an end", |p, _| p.ended || p.error.is_some());
    assert!(t.last.is_none());
}

#[test]
fn many_can_come_and_go() {
    let Some(mpv) = mpv() else { return };
    for i in 0..40 {
        let name = ["film.mp4", "song.mp3", "tiles.heic", "none.mp4"][i % 4];
        let t = open(&mpv, media(name), false);
        std::thread::sleep(Duration::from_millis(i as u64 * 7 % 60));
        t.player.set_room([10 + i, 20]);
        match i % 3 {
            0 => t.player.close(),
            _ => drop(t.player),
        }
    }
}
