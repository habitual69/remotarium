# Remotarium

A native desktop app for [rclone](https://rclone.org), built in Rust with egui, and an app for Android and Android TV that browses and plays the same clouds.

**Status:** early, and tested on Windows only. It can

- find rclone, or download and check the official build
- show on a dashboard what was transferred, what is planned, how full your storage is and what went wrong
- add, edit and remove remotes, and unlock an encrypted config
- browse remotes and this computer side by side, with tabs, sorting and filtering
- copy, move, rename and delete, showing what would be replaced or deleted first
- make one folder identical to another, after listing what would be deleted
- queue, limit, stop and retry transfers, and keep their history
- save transfers as tasks with filters and other options, preview them, copy them as an rclone command, and import tasks from RcloneBrowser
- keep two folders the same in both directions, after listing what changes on each side
- run tasks on a schedule, with a limit on how many files each run may delete
- show which files a filter takes before you use it
- share a folder as a web page, WebDAV, SFTP, FTP, DLNA, S3 or restic server
- mount remotes as drives, which come back if rclone restarts, and wait for their uploads before quitting
- play videos and music in VLC or another player without downloading them first
- export lists of files, and show what others shared with you on Google Drive
- run every other rclone command from a form, with its output, and try the ones that change things without changing anything
- find any screen, remote, task or command by typing (Ctrl+K)
- compare two folders, and see what takes up space
- protect `rclone.conf` with a password, change it or remove it
- keep running near the clock, start at login, use a proxy, and tell you about new rclone versions

Schedules run while Remotarium is open, also when only its icon near the clock is left.

Mounting needs [WinFsp](https://winfsp.dev/rel/) on Windows, macFUSE or FUSE-T on macOS, and FUSE on Linux. On Linux there is no icon near the clock yet, so closing the window quits.

    cargo run --release -p rt-app

It uses your existing `rclone.conf`, and backs it up before the first change in each session.

For a portable copy, make a folder named `remotarium-data` next to the program. Everything is then kept there, including `rclone.conf`.

| Key | Action | Key | Action |
|---|---|---|---|
| Tab | Other pane | F5, Shift+F5 | Copy, copy with options |
| Enter, Backspace | Open, go up | F6 | Move |
| Alt+Left | Back | F7 | New folder |
| Ctrl+F | Filter | F2 | Rename |
| Ctrl+T, Ctrl+W | New tab, close tab | Del | Delete |
| Ctrl+K | Search everything | | |

Drag files onto a folder, a pane, a tab or a part of the path. Within a drive they move, to
another drive they are copied. Hold Shift to always move, or Ctrl to always copy.

## Android and Android TV

The app contains rclone. It can

- take remotes from the desktop app: Remotes, "Send to a TV or phone…", then the address and the code that the device shows. They travel encrypted with that code. On devices with a file picker it also opens an `rclone.conf`, encrypted or not
- browse folders, rename, delete and download, with a remote control or by touch
- play videos and music with the subtitles beside them, and go on where you stopped
- show photos
- open a file in another app, and, if you switch it on, show your clouds in Android's file picker, for reading only

Android does not let apps mount drives, so other apps see cloud files only in these two ways. Remotes that lead to folders of the computer stay there. To sign in to a new service, add it on the desktop and send it again.

Holding OK, or the menu key, shows what can be done with a file.

Building it needs JDK 17, the Android SDK (platform 35), the NDK r28 and Python:

    rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
    ANDROID_NDK_HOME=… bash android/engine.sh arm64-v8a    # the engine, for the processors you want
    bash android/rclone.sh arm64-v8a                       # rclone's own build, compared with a known sum
    cd android && ./gradlew assembleDebug -Pabis=arm64-v8a

`./gradlew connectedDebugAndroidTest` runs the app's tests on a device or emulator. They remove the downloads that the app has there. The release build is not signed: that needs a key of your own.

## Development

Tests need rclone 1.72 or newer on PATH, or its path in `RCLONE_BIN`. They use temporary configs, never yours.

    cargo test --workspace

- Design: `docs/superpowers/specs/2026-12-25-remotarium-design.md`
- Plans: `docs/superpowers/plans/`
- What was checked by hand: `docs/notes/`

Update screen snapshots with `UPDATE_SNAPSHOTS=1 cargo test -p rt-app`.

## Packages

    cargo build --release -p rt-app
    python packaging/licences.py target/THIRD-PARTY.txt
    cargo packager --config Packager.toml --formats nsis   # or appimage, dmg
    bash packaging/portable.sh                             # Windows zip

Pushing a tag such as `v0.2.0` builds all of them on GitHub and puts them in a draft release. The version is in `Cargo.toml` and `Packager.toml`. Packages are not signed, so Windows and macOS warn before they open them.

Licensed under MIT or Apache-2.0. The bundled fonts, Figtree and IBM Plex Sans, use the SIL Open Font License. Remotarium is not affiliated with the rclone project.
