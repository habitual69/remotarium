<div align="center">

<img src="site/img/icon.png" width="96" height="96" alt="">

# Remotarium

**All your cloud storage in one window.**<br>
A native desktop app for [rclone](https://rclone.org), built in Rust.

![rclone 1.72 or newer](https://img.shields.io/badge/rclone-1.72%2B-4A86E8?style=flat-square)
![Rust 1.95](https://img.shields.io/badge/Rust-1.95-E8752A?style=flat-square)
![Tested on Windows 11](https://img.shields.io/badge/tested_on-Windows_11-2FA36B?style=flat-square)
![License: MIT or Apache-2.0](https://img.shields.io/badge/license-MIT_or_Apache--2.0-9A78F0?style=flat-square)

[**Download**](https://habitual69.github.io/remotarium/) &nbsp;&nbsp; [Features](#features) &nbsp;&nbsp; [Install](#install) &nbsp;&nbsp; [Keyboard](#keyboard-and-mouse) &nbsp;&nbsp; [Android and TV](#android-and-android-tv) &nbsp;&nbsp; [Build it](#build-it-yourself)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/img/dashboard-light.webp">
  <img src="site/img/dashboard-dark.webp" alt="The dashboard: live speeds, a calendar of runs, storage in use and the latest transfers">
</picture>

</div>

Browse Google Drive, Dropbox, S3 and everything else rclone supports beside your own disks. Copy, sync, schedule, mount and share without typing a command. Remotarium uses the `rclone.conf` you already have.

> [!NOTE]
> This is an early version. It is tested on Windows 11; the macOS and Linux versions are built from the same code but have not been tried by a person yet. Keep a second copy of files you can't replace.

## Features

### Two places, side by side

Open remotes and local folders next to each other, in tabs. Drag files across, or use the keyboard. Before anything starts, you see what would be replaced or deleted.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/img/files-light.webp">
  <img src="site/img/files-dark.webp" alt="A Google Drive folder next to a local folder, with a transfer running below">
</picture>

### A look without copying

Select a file and press <kbd>Space</kbd>. Photos, films, music, PDFs and text open right there, also from an encrypted remote. The arrow keys go to the next file.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/img/preview-light.webp">
  <img src="site/img/preview-dark.webp" alt="A film from Google Drive playing in the preview, above the list of files">
</picture>

Films, music and new kinds of photos (HEIC, AVIF, JPEG XL) use [mpv](https://mpv.io).

### Tasks that run by themselves

Save a transfer as a task and choose when it runs: by hand, once, repeating, or whenever a file is added or changed. Click a day in the calendar to plan one.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/img/task-light.webp">
  <img src="site/img/task-dark.webp" alt="The form for a task, with the choices By hand, Once, Repeat and On changes">
</picture>

### Syncs that ask first

New files go through at once. Before a sync deletes or replaces something, you get a notification and see each file with where it comes from and where it goes. Nothing changes until you press "Sync".

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/img/sync-light.webp">
  <img src="site/img/sync-dark.webp" alt="A sync that waits for an OK: the files it would add, update and delete, each with its icon and where it goes">
</picture>

### From a link to your cloud

Paste web links or magnet links, or open a torrent file, and choose a folder on a remote. [aria2](https://aria2.github.io) downloads in several connections, goes on after a break, and rclone sends the result on. With "Send straight to the remote", a web file never touches your disk.

Links that need a browser or a sign-in work too: choose "Copy as cURL" in your browser's developer tools and paste it as the link.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/img/downloads-light.webp">
  <img src="site/img/downloads-dark.webp" alt="The Downloads page: files on their way to a remote, with their speed and step">
</picture>

### On a server without a screen

`remotarium-cli` is Remotarium without a window. It runs as a service on Linux, Windows or macOS, and does its transfers, schedules, mounts and shares day and night. You use it from the Remotarium on your own computer, with the same interface as always. [How to set it up](#on-a-server).

### A widget for your desktop

How full each cloud is, what is running and what comes next, in three sizes and several looks.

<p align="center">
  <img src="site/img/widget-glass.webp" width="200" alt="The widget, glass">
  <img src="site/img/widget-frosted.webp" width="200" alt="The widget, frosted">
  <img src="site/img/widget-dark.webp" width="200" alt="The widget, dark">
  <img src="site/img/widget-light.webp" width="200" alt="The widget, light">
</p>

### And the rest of rclone

| | |
|---|---|
| **Transfers** | Queue, speed limit, pause, retry, resume, and a history of what was done |
| **Sync** | One way or both ways, after a list of what would be new, updated or deleted. Syncs that start by themselves ask before they delete or replace a file |
| **Notifications** | Tell you before a sync starts, when something is finished or went wrong. On Windows, a click opens the right place |
| **Mounts** | Remotes as drives, which come back if rclone restarts; quitting waits for uploads |
| **Shares** | A folder as a web page, WebDAV, SFTP, FTP, DLNA, S3 or restic server |
| **Media** | Films and music also play in VLC or another player, without downloading them first |
| **Tools** | Compare folders, find duplicates, see what takes up space, make archives and checksums |
| **Every command** | A form for each rclone command, with a trial run for those that change something |
| **Remotes** | Add and edit them with forms, including encrypted ones; protect `rclone.conf` with a password |
| **Filters** | See which files a filter takes before you use it |
| **RcloneBrowser** | Import the tasks you saved there |
| **In the background** | Keeps running near the clock, starts when you sign in, tells you what went wrong |
| **Appearance** | Light or dark, and full or calm movement, as your system has them or as you choose |

<details>
<summary><b>More pictures</b></summary>
<br>

**Transfers**

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/img/transfers-light.webp">
  <img src="site/img/transfers-dark.webp" alt="A running transfer with its files, above finished ones that can be retried or resumed">
</picture>

**Tools**

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/img/tools-light.webp">
  <img src="site/img/tools-dark.webp" alt="The list of tools and rclone commands">
</picture>

</details>

All pictures show sample data.

## Install

One line gets the latest version, checks it and installs it for your account only. Run it again to update.

On Windows, in PowerShell:

```powershell
irm https://habitual69.github.io/remotarium/install.ps1 | iex
```

On Linux or macOS, in a terminal:

```sh
curl -fsSL https://habitual69.github.io/remotarium/install.sh | sh
```

Or take the file for your system from the [download page](https://habitual69.github.io/remotarium/).

| System | File | Mounting drives needs |
|---|---|---|
| Windows | `…-windows-x64-setup.exe`, or `…-portable.zip` to keep everything in one folder | [WinFsp](https://winfsp.dev/rel/) |
| macOS | `…-macos-arm64.dmg` (Apple chip) or `…-macos-x64.dmg` (Intel) | macFUSE or FUSE-T |
| Linux | `…-linux-x64.AppImage` | FUSE |

- The packages are **not signed**, so Windows and macOS warn before they open them. `SHA256SUMS` on the same page lets you check a file.
- If rclone 1.72 or newer isn't there, the app downloads the official build and checks it.
- aria2 is needed only for downloads. On Windows the app can fetch the official build; on macOS and Linux, install it with `brew install aria2` or `sudo apt install aria2`.
- mpv is needed only for films, music and HEIC photos in the preview. On Windows the app can fetch the official build; on macOS and Linux, install it with `brew install mpv` or `sudo apt install libmpv2`. HEIC photos need mpv 0.42 or newer.
- `rclone.conf` is backed up before the first change in each session.
- Schedules run while Remotarium is open, also when only its icon near the clock is left. A Linux desktop without a place for such icons quits when you close the window. On a server they run all the time.
- For a portable copy, make a folder named `remotarium-data` next to the program. Everything is then kept there, including `rclone.conf`.

## On a server

`remotarium-cli` needs no desktop, and on Linux glibc 2.35 or newer (Ubuntu 22.04, Debian 12). On a Mac it is in the app, at `Remotarium.app/Contents/MacOS/remotarium-cli`. The Windows installer puts it beside the app, and `remotarium-cli-…-windows-x64.zip` has it alone.

1. On the server, install the service. On Windows, run `irm https://habitual69.github.io/remotarium/cli.ps1 | iex` in PowerShell. It shows the command for the service, which needs a PowerShell that runs as administrator.

   ```sh
   curl -fsSL https://habitual69.github.io/remotarium/install.sh | sh -s -- --server
   sudo ~/.local/bin/remotarium-cli service install
   ```

   It starts now and with the computer, and shows a code.
2. On your computer, open the menu with your remotes, choose "Connect to another Remotarium…", pick the server from the list and type the code.
3. The window now shows the server. Set it up there. That is needed only once: every device that you pair later sees the same remotes, tasks and schedules. To use remotes that you have already, go back with the menu beside the title, then choose Remotes, "Send to another device…".

To copy or sync between the server and the computer you sit at, open Files on the server and choose "Use the drives of …" in the list of places. After you allow it, your drives are a remote there, for copies, syncs and schedules, as long as Remotarium runs on your computer. To end it, choose "Connect to another Remotarium…", "Stop sharing drives".

For another device, or after losing one:

```sh
sudo remotarium-cli --pair                    # a new code
sudo remotarium-cli --pair --forget-others    # and shut out all devices paired before
```

| Command | What it does |
|---|---|
| `status` | What runs, what comes next, and what waits for your answer |
| `tasks`, `tasks run NAME` | Saved tasks. A sync that would delete or replace files asks first |
| `transfers`, `transfers stop ID`, `pause`, `resume` | The queue |
| `mounts`, `mounts on NAME`, `mounts off NAME` | Saved mounts |
| `devices`, `devices remove NAME` | Who may connect |
| `log` | The latest messages |
| `service status`, `service uninstall` | The service. Uninstalling keeps your settings |
| `run` | Without a service, in this terminal until <kbd>Ctrl</kbd>+<kbd>C</kbd> |

On Windows, `service install` says where the program is; it is not on the PATH. `mounts off` waits for uploads, and `--now` does not. Commands take `--json`, and what fails ends with an exit code other than 0.

- Both computers must be in the same network, or in the same VPN such as Tailscale or WireGuard. There, type the server's address if it isn't in the list. It answers private addresses only.
- What travels between them is encrypted. Only paired devices get in, and a paired device can do everything there that the service can.
- The firewall of the server has to let UDP port 47621 in, and 5353 for finding it. `service install` does that on Windows, for private networks, and shows the commands on Linux.
- The service has a user of its own, who can't open your folders at first. `service install` shows the command that lets it into one. On Linux, `--user NAME` runs it as somebody else.
- Mounts are in `/mnt/remotarium` on Linux, for the group `remotarium`, and in `C:\Remotarium` on Windows, since drive letters of a service are invisible to others. There, everybody who uses the computer can read them, but only the service can change them.
- Films and music play on the computer you sit at, and sign-in pages open there.

## Keyboard and mouse

| Key | Action | Key | Action |
|---|---|---|---|
| <kbd>Tab</kbd> | Other pane | <kbd>F5</kbd>, <kbd>Shift</kbd>+<kbd>F5</kbd> | Copy, copy with options |
| <kbd>Enter</kbd>, <kbd>Backspace</kbd> | Open, go up | <kbd>F6</kbd> | Move |
| <kbd>Alt</kbd>+<kbd>Left</kbd> | Back | <kbd>F7</kbd> | New folder |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Filter | <kbd>F2</kbd> | Rename |
| <kbd>Ctrl</kbd>+<kbd>T</kbd>, <kbd>Ctrl</kbd>+<kbd>W</kbd> | New tab, close tab | <kbd>Del</kbd> | Delete |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> | Search everything | <kbd>Space</kbd> | Preview |

In the preview, <kbd>Up</kbd> and <kbd>Down</kbd> change the file, <kbd>Left</kbd> and <kbd>Right</kbd> go 5 seconds or one page back and on, <kbd>P</kbd> pauses, <kbd>Enter</kbd> opens a film in your own player, and <kbd>Space</kbd> or <kbd>Esc</kbd> closes it.

Drag files onto a folder, a pane, a tab or a part of the path. Within a drive they move; to another drive they are copied. Hold <kbd>Shift</kbd> to always move, or <kbd>Ctrl</kbd> to always copy.

## Android and Android TV

A second app, for phones and TVs, contains rclone itself. It can

- take remotes from the desktop app: Remotes, "Send to another device…", then the address and the code that the device shows. They travel encrypted with that code. On devices with a file picker it also opens an `rclone.conf`, encrypted or not
- browse folders, rename, delete and download, with a remote control or by touch
- play videos and music with the subtitles beside them, and go on where you stopped
- show photos
- open a file in another app, and, if you switch it on, show your clouds in Android's file picker, for reading only

Android does not let apps mount drives, so other apps see cloud files only in these two ways. Remotes that lead to folders of the computer stay there. To sign in to a new service, add it on the desktop and send it again. Holding OK, or the menu key, shows what can be done with a file.

There is no download for it yet.

<details>
<summary><b>Build the Android app</b></summary>
<br>

It needs JDK 17, the Android SDK (platform 35), the NDK r28 and Python.

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
ANDROID_NDK_HOME=… bash android/engine.sh arm64-v8a    # the engine, for the processors you want
bash android/rclone.sh arm64-v8a                       # rclone's own build, compared with a known sum
cd android && ./gradlew assembleDebug -Pabis=arm64-v8a
```

`./gradlew connectedDebugAndroidTest` runs the app's tests on a device or emulator. They remove the downloads that the app has there. The release build is not signed: that needs a key of your own.

</details>

## Build it yourself

```sh
cargo run --release -p rt-app
```

| Folder | What it holds |
|---|---|
| `crates/rt-rc` | Talks to rclone |
| `crates/rt-core` | Transfers, tasks, schedules, mounts and storage, without any interface |
| `crates/rt-forms` | Forms made from rclone's own list of options |
| `crates/rt-app` | The desktop app, drawn with [egui](https://github.com/emilk/egui) |
| `crates/rt-mobile`, `android` | The Android app and its engine |
| `site` | The download page |

**Tests** need rclone 1.72 or newer on PATH, or its path in `RCLONE_BIN`. They use temporary configs, never yours.

```sh
cargo test --workspace
UPDATE_SNAPSHOTS=1 cargo test -p rt-app    # after changing how something looks
```

**Packages**

```sh
cargo build --release -p rt-app
python packaging/licences.py target/THIRD-PARTY.txt
cargo packager --config Packager.toml --formats nsis   # or appimage, dmg
bash packaging/portable.sh                             # Windows zip
bash packaging/cli.sh                                  # the program for servers
```

Pushing a tag such as `v0.4.0` builds all of them on GitHub and puts them in a draft release; running the workflow "Release" by hand only builds them. The workflow "Installer" tries the Windows installer of that draft on a clean machine. Once the release is published, its files and a list of them go to the download page. The version is in `Cargo.toml` and `Packager.toml`, and what changed is in [CHANGELOG.md](CHANGELOG.md).

**Notes:** the [design](docs/superpowers/specs/2026-12-25-remotarium-design.md), the [plans](docs/superpowers/plans), and [what was decided and checked](docs/notes).

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), as you prefer. The bundled fonts, Figtree and IBM Plex Sans, use the SIL Open Font License. Remotarium is not affiliated with the rclone project.
