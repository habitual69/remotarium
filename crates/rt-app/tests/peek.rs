//! The quick preview of a file. Films and new kinds of photos are tried with the real mpv, if
//! `MPV_LIB` tells where its library is.
mod common;
use common::{Fake, Real, Ui, fake, ready, until};
use eframe::egui::{self, Color32, ColorImage, Key, Theme, vec2};
use egui_kittest::{SnapshotResults, kittest::Queryable};
use remotarium_app::{
    canvas::Canvas,
    pane::{Listing, Side},
    peek::{
        Found, Shown,
        film::{Film, Plays},
        page::Pages,
        picture::Picture,
        worker::Book,
    },
    state::{Screen, State},
};
use rt_core::{
    location::Location,
    mpv::{Mpv, Playing},
};
use std::path::PathBuf;

fn media(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.join("../rt-core/tests/media").join(name)
}

fn mpv() -> Option<Mpv> {
    let path = std::env::var_os("MPV_LIB")?;
    Some(Mpv::load(&[path.into()]).unwrap())
}

fn state(h: &Ui) -> &State {
    &h.state().state
}
fn name(h: &Ui) -> Option<&str> {
    Some(state(h).peek.as_ref()?.name.as_str())
}
fn film(h: &Ui) -> Option<&Film> {
    match &state(h).peek.as_ref()?.shown {
        Shown::Film(f) => Some(f),
        _ => None,
    }
}
fn why(h: &Ui) -> Option<&str> {
    match &state(h).peek.as_ref()?.shown {
        Shown::Nothing(text) => Some(text),
        _ => None,
    }
}

/// A PDF with this many empty pages.
fn pdf(pages: usize) -> Vec<u8> {
    let kids: String = (0..pages).map(|i| format!("{} 0 R ", i + 3)).collect();
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
        format!("<</Type/Pages/Kids[{kids}]/Count {pages}>>"),
    ];
    let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>>";
    objects.extend((0..pages).map(|_| page.to_owned()));
    build(&objects)
}

fn build(objects: &[String]) -> Vec<u8> {
    let mut out = "%PDF-1.4\n".to_owned();
    let mut table = String::new();
    for (i, o) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let (n, start) = (objects.len() + 1, out.len());
    out += &format!("xref\n0 {n}\n0000000000 65535 f \n{table}");
    out += &format!("trailer<</Size {n}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF");
    out.into_bytes()
}

/// Folder `in` with one file of each kind, seen here or through a remote.
fn folder(env: &Real, remote: bool) -> Ui {
    env.file("in/0 sub/x.txt", "");
    env.file("in/1 notes.txt", "Milk, bread and déjà vu");
    std::fs::write(env.path("in/2 letter.pdf"), pdf(3)).unwrap();
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbImage::from_pixel(40, 30, image::Rgb([200, 30, 30]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(env.path("in/3 photo.png"), png.into_inner()).unwrap();
    env.file("in/4 table.xlsx", "PK");
    env.file("in/5 what.xyz", "\0\x01");
    for (from, to) in [
        ("film.mp4", "6 film.mp4"),
        ("song.mp3", "7 song.mp3"),
        ("tiles.heic", "8 tiles.heic"),
    ] {
        std::fs::copy(media(from), env.path("in").join(to)).unwrap();
    }
    let mut h = env.app();
    until(&mut h, "rclone", |h| state(h).places.loaded);
    let at = match remote {
        true => Location::remote("mine").join("in"),
        false => Location::local(&env.path("in")),
    };
    let s = &mut h.state_mut().state;
    s.silent = true;
    s.mpv = Found::Missing(None);
    s.screen = Screen::Files;
    s.open(Side::Left, Some(at));
    until(&mut h, "the folder", |h| {
        state(h).pane(Side::Left).tab().listing == Listing::Ready
    });
    h
}

fn env() -> Real {
    let env = Real::new("");
    let root = env.path("").to_string_lossy().replace('\\', "/");
    let config = format!("[mine]\ntype = alias\nremote = {root}\n");
    env.file("rclone.conf", &config);
    env
}

/// Puts the cursor on the file with this number, and opens or changes the preview.
fn look(h: &mut Ui, n: usize) {
    let s = &mut h.state_mut().state;
    s.peek = None;
    s.pane_mut(Side::Left).tab_mut().click(n, false, false);
    h.key_press(Key::Space);
    h.run_steps(2);
}

#[test]
fn space_shows_files_from_here_and_from_a_remote() {
    let env = env();
    for remote in [false, true] {
        let mut h = folder(&env, remote);
        // The first press of an arrow lands on the folder.
        h.key_press(Key::ArrowDown);
        h.key_press(Key::Space);
        h.run_steps(2);
        assert_eq!(why(&h), Some("This is a folder. Enter opens it."));

        h.key_press(Key::ArrowDown);
        until(&mut h, "the text", |h| {
            h.query_by_label("Milk, bread and déjà vu").is_some()
        });
        assert!(h.query_by_label("2 of 9").is_some());
        let tab = state(&h).pane(Side::Left).tab();
        assert!(tab.selected.contains("1 notes.txt") && tab.selected.len() == 1);

        h.key_press(Key::ArrowDown);
        until(&mut h, "a page", |h| {
            h.query_by_label("Page 1 of 3").is_some() && h.query_by_label("Page").is_some()
        });
        h.key_press(Key::ArrowRight);
        h.key_press(Key::ArrowRight);
        h.key_press(Key::ArrowRight);
        until(&mut h, "the last page", |h| {
            h.query_by_label("Page 3 of 3").is_some() && h.query_by_label("Page").is_some()
        });
        h.key_press(Key::ArrowLeft);
        h.run_steps(2);
        assert!(h.query_by_label("Page 2 of 3").is_some());

        h.key_press(Key::ArrowDown);
        until(&mut h, "the photo", |h| {
            h.query_by_label("Picture").is_some()
        });
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
        let none = "There is no preview for this kind of file.";
        assert_eq!(why(&h), Some(none));
        h.key_press(Key::ArrowDown);
        until(&mut h, "an answer", |h| {
            name(h) == Some("5 what.xyz") && why(h).is_some()
        });
        assert_eq!((name(&h), why(&h)), (Some("5 what.xyz"), Some(none)));

        h.key_press(Key::ArrowDown);
        until(&mut h, "the hint", |h| {
            h.query_by_label("This needs mpv").is_some()
        });
        h.key_press(Key::Space);
        h.run_steps(2);
        assert!(state(&h).peek.is_none() && h.query_by_label("This needs mpv").is_none());
    }
}

#[test]
fn holding_an_arrow_ends_at_the_right_file() {
    let env = env();
    let mut h = folder(&env, true);
    look(&mut h, 1);
    for _ in 0..3 {
        for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowUp, Key::ArrowUp] {
            h.key_press(key);
            h.step();
        }
    }
    h.key_press(Key::ArrowDown);
    h.key_press(Key::ArrowDown);
    until(&mut h, "the photo", |h| {
        h.query_by_label("Picture").is_some()
    });
    assert_eq!(name(&h), Some("3 photo.png"));
    // What was asked for earlier must not come up later.
    std::thread::sleep(std::time::Duration::from_millis(400));
    h.run_steps(5);
    assert!(h.query_by_label("Picture").is_some());
}

#[test]
fn space_types_a_space_in_a_text_field_and_escape_closes() {
    let env = env();
    let mut h = folder(&env, false);
    h.state_mut()
        .state
        .pane_mut(Side::Left)
        .tab_mut()
        .click(1, false, false);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
    h.run_steps(3);
    h.key_press(Key::Space);
    h.run_steps(2);
    assert!(state(&h).peek.is_none());
    h.state_mut()
        .state
        .pane_mut(Side::Left)
        .tab_mut()
        .filter_open = false;
    h.run_steps(3);

    look(&mut h, 1);
    assert!(name(&h).is_some());
    // The list behind it does not answer to keys.
    h.key_press(Key::Delete);
    h.key_press(Key::F2);
    h.run_steps(2);
    assert!(state(&h).dialog.is_none() && name(&h).is_some());
    h.key_press(Key::Escape);
    h.run_steps(2);
    let tab = state(&h).pane(Side::Left).tab();
    assert!(state(&h).peek.is_none() && !tab.selected.is_empty());
}

#[test]
fn the_menu_and_the_buttons_do_the_same() {
    let env = env();
    let mut h = folder(&env, false);
    h.get_by_label_contains("1 notes.txt").click_secondary();
    h.run_steps(5);
    h.get_by_label_contains("Preview").click();
    h.run_steps(5);
    assert_eq!(name(&h), Some("1 notes.txt"));
    h.get_by_label("Close").click();
    h.run_steps(5);
    assert!(state(&h).peek.is_none());

    look(&mut h, 2);
    until(&mut h, "a page", |h| {
        h.query_by_label("Next page").is_some()
    });
    h.get_by_label("Next page").click();
    h.run_steps(5);
    assert!(h.query_by_label("Page 2 of 3").is_some());
}

#[test]
fn files_that_are_too_large_are_not_loaded() {
    let env = env();
    env.file("in/9 huge.pdf", "");
    let huge = std::fs::File::options()
        .write(true)
        .open(env.path("in/9 huge.pdf"));
    huge.unwrap().set_len(101 << 20).unwrap();
    let mut h = folder(&env, false);
    look(&mut h, 9);
    let text = "Files over 100 MB are not loaded for a preview.";
    assert_eq!(why(&h), Some(text));
}

/// A small file can ask for more memory than there is, which ends a program written in Rust.
/// Here it may only end the helper that reads it.
#[test]
fn files_that_ask_for_too_much_do_not_end_the_app() {
    let env = env();
    let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]/Contents 5 0 R\
                /Resources<</XObject<</X 4 0 R>>>>>>";
    let bomb = build(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R 6 0 R]/Count 2>>".into(),
        page.into(),
        "<</Type/XObject/Subtype/Image/Width 1000000/Height 1000000/BitsPerComponent 1\
         /ColorSpace/DeviceGray/Length 4>>stream\nabcd\nendstream"
            .into(),
        "<</Length 25>>stream\n200 0 0 300 0 0 cm /X Do \nendstream".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]>>".into(),
    ]);
    let mut h = folder(&env, false);
    std::fs::write(env.path("in/2 letter.pdf"), bomb).unwrap();
    look(&mut h, 2);
    until(&mut h, "an answer", |h| {
        h.query_by_label_contains("too much memory").is_some()
    });
    // The page after it is fine.
    h.key_press(Key::ArrowRight);
    until(&mut h, "a page", |h| h.query_by_label("Page").is_some());
    h.key_press(Key::ArrowDown);
    until(&mut h, "the photo", |h| {
        h.query_by_label("Picture").is_some()
    });
}

/// Files can come and go while one is looked at.
#[test]
fn the_shown_file_counts_and_not_its_place() {
    let env = env();
    let mut h = folder(&env, false);
    look(&mut h, 3);
    until(&mut h, "the photo", |h| {
        h.query_by_label("Picture").is_some()
    });
    assert!(h.query_by_label("4 of 9").is_some());
    env.file("in/0 sub 2/x.txt", "");
    env.file("in/1 more.txt", "");
    h.state_mut().state.refresh(Side::Left);
    until(&mut h, "the new files", |h| {
        h.query_by_label("6 of 11").is_some()
    });
    assert_eq!(name(&h), Some("3 photo.png"));
    h.key_press(Key::ArrowUp);
    h.run_steps(2);
    assert_eq!(name(&h), Some("2 letter.pdf"));
    // This is only for files that play.
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert!(name(&h).is_some() && state(&h).dialog.is_none());
}

fn kill(process: u32) {
    let id = process.to_string();
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("taskkill");
        c.args(["/F", "/PID", &id]);
        c
    } else {
        let mut c = std::process::Command::new("kill");
        c.args(["-9", &id]);
        c
    };
    assert!(c.output().unwrap().status.success());
}

#[test]
fn films_songs_and_new_photos_are_shown_by_mpv() {
    let Some(mpv) = mpv() else { return };
    let env = env();
    for remote in [false, true] {
        let mut h = folder(&env, remote);
        look(&mut h, 6);
        until(&mut h, "the hint", |h| {
            h.query_by_label("This needs mpv").is_some()
        });
        h.state_mut().state.mpv = Found::Ready(mpv.clone());
        look(&mut h, 6);
        until(&mut h, "a film", |h| {
            film(h).is_some_and(|f| f.texture.is_some() && f.now.at > 0.2)
        });
        assert!(h.query_by_label("Film").is_some());
        h.key_press(Key::P);
        until(&mut h, "a pause", |h| film(h).is_some_and(|f| f.now.paused));
        h.key_press(Key::ArrowRight);
        until(&mut h, "a jump", |h| {
            film(h).is_some_and(|f| f.now.at > 3.0)
        });
        h.key_press(Key::ArrowLeft);
        until(&mut h, "a jump back", |h| {
            film(h).is_some_and(|f| f.now.at < 0.5)
        });
        h.get_by_label("Play").click();
        until(&mut h, "the end of the pause", |h| {
            film(h).is_some_and(Film::is_playing)
        });

        // mpv may end its own process. The app goes on, and so does the next file.
        let Some(Plays::Here(player)) = &film(&h).unwrap().player else {
            panic!("it plays here");
        };
        kill(player.process());
        until(&mut h, "words about it", |h| {
            h.query_by_label_contains("mpv stopped working").is_some()
        });

        h.key_press(Key::ArrowDown);
        until(&mut h, "a song", |h| {
            film(h).is_some_and(|f| f.now.at > 0.2 && f.texture.is_none())
        });
        assert_eq!(name(&h), Some("7 song.mp3"));

        if mpv.joins_tiles() {
            h.key_press(Key::ArrowDown);
            until(&mut h, "a photo", |h| h.query_by_label("Picture").is_some());
            // It lies on its side in the file.
            assert_eq!(film(&h).unwrap().size(), Some(vec2(200.0, 300.0)));
            assert!(h.query_by_label("Pause").is_none());
        }
        // Nobody could stop a film behind a hidden window.
        h.state_mut().state.hide_window();
        assert!(state(&h).peek.is_none());
    }
}

/// Hills in the evening. Nobody has to have taken it.
fn landscape(w: usize, h: usize) -> ColorImage {
    let mix = |a: [f32; 3], b: [f32; 3], by: f32| {
        let by = by.clamp(0.0, 1.0);
        std::array::from_fn::<f32, 3, _>(|i| a[i] + (b[i] - a[i]) * by)
    };
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = mix([38.0, 44.0, 92.0], [250.0, 158.0, 94.0], v * 1.55);
            let sun = ((u - 0.66) * w as f32 / h as f32).hypot(v - 0.5);
            c = mix([255.0, 236.0, 190.0], c, (sun - 0.065) * 60.0);
            for (i, (base, high, wide)) in [(0.6, 0.07, 5.0), (0.7, 0.08, 7.5), (0.83, 0.06, 4.0)]
                .into_iter()
                .enumerate()
            {
                let top = base
                    + high * ((u * wide + i as f32 * 1.7).sin() + (u * wide * 2.3).cos() * 0.4);
                let hill = [[116.0, 78.0, 112.0], [66.0, 52.0, 88.0], [26.0, 26.0, 48.0]][i];
                c = mix(c, hill, (v - top) * h as f32 * 0.7);
            }
            pixels.push(Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8));
        }
    }
    ColorImage::new([w, h], pixels)
}

/// A letter with a heading and lines of text.
fn letter() -> Vec<u8> {
    let mut text = "BT /F1 26 Tf 64 760 Td (Trip to Goa) Tj /F1 12 Tf 0 -34 Td 18 TL ".to_owned();
    for line in [
        "Day 1: Train at 7:40, platform 3. The tickets are in this folder.",
        "Day 2: Old town and the market. Lunch at the harbour.",
        "Day 3: Boat to the island, if the weather is good.",
        "",
        "Bring: sun cream, chargers, the small camera and two memory cards.",
    ] {
        text += &format!("({line}) Tj T* ");
    }
    text += "ET 0.16 0.44 0.84 rg 64 560 467 3 re f";
    let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 5 0 R\
                /Resources<</Font<</F1 4 0 R>>>>>>";
    build(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R 6 0 R]/Count 2>>".into(),
        page.into(),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
        format!("<</Length {}>>stream\n{text}\nendstream", text.len()),
        page.into(),
    ])
}

const NOTES: &str = "\
# Goa, December

- [x] Book the train
- [x] Ask Mira for the big tent
- [ ] Charge the camera, and take both cards
- [ ] Print the tickets

## Money

    train      2 x 1,240
    boat       2 x   600
    rooms      3 x 2,100

The room has breakfast from 8. If the boat does not go, there is a bus to the old fort every \
hour from the market, and the last one back leaves at 18:30. Mira knows the way from there.
";

/// Opens the preview of a file on the pretended remote, and shows this in it.
fn pretend(h: &mut Ui, file: &str, shown: impl FnOnce(&egui::Context) -> Shown) {
    let s = &mut h.state_mut().state;
    s.peek = None;
    let tab = s.pane_mut(Side::Left).tab_mut();
    let at = tab
        .shown
        .iter()
        .position(|&i| tab.rows[i].entry.name == file);
    tab.click(at.unwrap(), false, false);
    s.peek(Side::Left);
    // Nobody answers where this file is said to be.
    until(h, "an answer", |h| {
        let shown = &state(h).peek.as_ref().unwrap().shown;
        !matches!(shown, Shown::Loading)
    });
    let shown = shown(&h.ctx);
    h.state_mut().state.peek.as_mut().unwrap().shown = shown;
}

#[test]
fn previews_match_their_pictures() {
    // The pictures were made there.
    if !cfg!(windows) {
        return;
    }
    let waits = tokio::runtime::Runtime::new().unwrap();
    let mut results = SnapshotResults::new();
    for (theme, mode) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        let some = Fake {
            remotes: true,
            huge: false,
        };
        let mut h = fake(theme, some, ready(), vec![]);
        until(&mut h, "the panes", |h| {
            let there = |side| state(h).pane(side).tab().about.is_some();
            there(Side::Left) && there(Side::Right)
        });
        let s = &mut h.state_mut().state;
        s.traffic.frozen = true;
        s.open(Side::Left, Some(Location::remote("gdrive")));
        until(&mut h, "gdrive", |h| h.query_by_label("Goa trip").is_some());
        let mut shot = |h: &mut Ui, name: &str| {
            h.remove_cursor();
            h.run_steps(8);
            results.add(h.try_snapshot(format!("{name}_{mode}")));
        };
        let texture = |ctx: &egui::Context, w, h| Canvas::new(ctx, landscape(w, h));
        pretend(&mut h, "cover.jpg", |ctx| {
            Shown::Picture(Picture::new(ctx, landscape(900, 600)))
        });
        shot(&mut h, "peek_photo");

        pretend(&mut h, "birthday.mp4", |_| Shown::NoMpv);
        shot(&mut h, "peek_no_mpv");
        h.state_mut().state.mpv_progress = Some((31 << 20, Some(54 << 20)));
        shot(&mut h, "peek_getting_mpv");
        h.state_mut().state.mpv_progress = None;

        let now = Playing {
            at: 42.0,
            length: Some(190.0),
            opened: true,
            size: Some([1920, 1080]),
            ..Default::default()
        };
        let film = |ctx: &egui::Context| {
            Shown::Film(Box::new(Film::pretend(now, Some(texture(ctx, 960, 540)))))
        };
        pretend(&mut h, "birthday.mp4", film);
        shot(&mut h, "peek_film");
        h.set_size(vec2(900.0, 560.0));
        shot(&mut h, "peek_film_small");
        h.set_size(vec2(1280.0, 800.0));
        let song = Playing {
            at: 12.0,
            length: Some(215.0),
            opened: true,
            paused: true,
            ..Default::default()
        };
        pretend(&mut h, "birthday.mp4", |_| {
            Shown::Film(Box::new(Film::pretend(song, None)))
        });
        shot(&mut h, "peek_song");

        pretend(&mut h, "tax receipt.pdf", |_| {
            let book = Book::open(env!("CARGO_BIN_EXE_remotarium").into(), letter());
            Shown::Pages(Box::new(Pages::new(waits.block_on(book).unwrap())))
        });
        until(&mut h, "the page", |h| h.query_by_label("Page").is_some());
        shot(&mut h, "peek_pdf");

        let long = "a very long file name that has to be cut off somewhere before the size.txt";
        pretend(&mut h, long, |_| {
            let text = NOTES.into();
            Shown::Text { text, cut: false }
        });
        shot(&mut h, "peek_text");
        pretend(&mut h, "Goa trip", |_| {
            Shown::Nothing("This is a folder. Enter opens it.".into())
        });
        shot(&mut h, "peek_folder");
    }
}
