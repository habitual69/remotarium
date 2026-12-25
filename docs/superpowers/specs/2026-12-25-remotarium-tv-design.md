# Remotarium for Android and Android TV: design

2026-12-25. Follows M5 of `2026-12-25-remotarium-design.md`.

## What it is for

Sit on the sofa, open the app with the remote control, and look through cloud storage as through folders on a disk. Films, music and photos play straight from the cloud, without downloading them first. It also works on phones and tablets.

**It would be a failure if** it needs a mouse or a keyboard for daily use, if a film can't be paused, resumed or skipped through, if sign-ins leak to other apps or devices, or if it deletes something without asking.

## What was checked first

| Question | Answer |
|---|---|
| Can rclone run on Android as a program of its own? | Yes, if it is shipped as a native library of the app, because Android only lets an app run files from there. rclone publishes builds for the four kinds of Android processors with every release, beside its beta builds |
| Or as a library inside the app (`librclone`)? | Possible, but it needs a Go toolchain and leaves a crash in rclone without a process to restart. `rt-core` already looks after an rclone process, so nothing new is needed for the first way |
| Can Android mount a cloud drive? | Not without root. The app shows the files itself, and offers them to other apps through Android's document provider |
| Signing in on a TV | Most services need a browser, and TVs rarely have one. So the desktop app hands its remotes over |

## Approaches

1. **Native Kotlin app that uses `rt-core` through generated bindings** (chosen). Compose for TV handles the remote control, Media3 plays nearly everything. The engine is the one that is tested on the desktop.
2. Native Kotlin app that talks to rclone's web interface itself. No Rust tools needed, but looking after the process, streaming, jobs and safety would be written a second time.
3. egui on Android. One interface for everything, but moving the focus with a remote control, subtitles and hardware decoding would all have to be made by hand.

## Parts

```
 app (Kotlin, Compose for TV, Media3) ── UniFFI ──▶ rt-mobile ──▶ rt-core ── HTTP ──▶ rclone (librclone.so)
        ▲                                                             │
        └────────────── http://127.0.0.1/<secret>/film.mkv ◀── rclone serve http
```

| Part | Job |
|---|---|
| `crates/rt-core/src/handover.rs` | Hands remotes from the desktop to another device. Both ends |
| `crates/rt-mobile` | A small interface over `rt-core` for Kotlin: start, list, stream address, receive, download, rename, delete |
| `android/` | The app |
| `android/rclone.sh` | Fetches the rclone builds and compares them with SHA-256 sums kept in this repository. rclone publishes none for them |

## Handing remotes over

The TV shows an address, `192.168.1.20:47620`, and a code of 12 characters. In Remotarium on the computer, one opens Remotes, "Send to a TV or phone…", ticks remotes and types both.

- The code has 60 bits. Both ends derive a key from it with Argon2id and a fresh salt, and the message is sealed with ChaCha20-Poly1305. Whoever listens in the network learns nothing, and a wrong code opens nothing.
- The TV listens only while that screen is open, takes one delivery, and stops after 5 wrong tries.
- A remote that builds on another one, such as `crypt`, takes that one along. Remotes that lead to folders of the computer can't be sent.
- Remotes that are on the TV already are replaced only after a question.
- Some services, Box among them, give each sign-in to one device only. The dialog says so: if a remote stops working on the computer, sign in there again.

A phone can also open an `rclone.conf` with Android's file picker.

## Screens

```
┌──────────────┬──────────────────────────────────────────────┐
│ ● Films      │ Films ▸ 2026                                 │
│   Photos     │ ▸ Holidays                                   │
│   Music      │   Goa trip.mkv            1.2 GB   ▓▓▓░ 62 % │
│              │   Wedding.mp4             2.0 GB             │
│ ─────────    │                                              │
│ + Add        │                                              │
└──────────────┴──────────────────────────────────────────────┘
```

- **Left:** remotes, downloads on this device, add. **Right:** folders first, then files. Back goes up one folder. A long press or the menu key opens Play, Open with…, Download, Rename, Delete, Details.
- **Player:** play, pause, skip, sound and subtitle tracks. It continues where one stopped, and goes on to the next film or song of the folder. Subtitle files with the same name are found by themselves. What the device can't decode can be opened in VLC.
- **Photos:** full screen, left and right for the next one.
- **Downloads:** go into the app's own folder on the device, and show their progress.
- **Delete** always names the item and asks. A folder needs a second look: the number of files and their size.

## Safety

- `rclone.conf` lies in the app's private folder and is left out of Android's backups.
- rclone and its streams listen on 127.0.0.1 behind secrets, as on the desktop.
- The document provider is read-only and off until one turns it on.
- No file is uploaded or changed in this first version, other than rename and delete.

## Left to the builder

Android 8 and newer. Names, colors and fonts follow the desktop app. Not in the first version: uploads, sync, schedules, adding a remote by a form, music with the screen off, publishing in the Play Store.
