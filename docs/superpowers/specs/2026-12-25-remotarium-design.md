# Remotarium: a modern rclone desktop app in Rust + egui

## Context

RcloneBrowser (`D:\PROJECTS\RcloneBrowser`) is a useful idea in a dated app. It has been dormant since 2020, exposes a small part of rclone, and reads rclone's text output, so its progress display fails on rclone 1.74.3.

**Outcome:** a native, modern app that provides every RcloneBrowser feature plus GUI access to everything the rclone command line does. Later, an Android/TV file manager with media playback reuses its core.

**Decided by the user**
- New project, no code carried over; Windows first, portable to Linux/macOS
- Uses the existing `rclone.conf`
- Sidebar with two file panes
- Closing the window keeps work running in the tray
- Public release; uses installed rclone, or offers a verified download
- Name must not clash with an existing product. CloudDeck is taken by several apps and Nimbus Ferry is an App Store game, so this plan uses **Remotarium** (rclone calls each cloud a "remote"). On 2026-12-25 there was no match for it on crates.io, GitHub, the App Store or web search, and `remotarium.com` was unregistered. Backup name: CloudDrover. This is an availability check, not a trademark search.

**Non-goals for the desktop release:** Android code, own sync engine, own cloud backends, a separate Windows service.

**It would be a failure if** the app deletes data without clear warning, shows a failed job as running or finished, freezes while rclone works, or leaks credentials into logs or command lines.

**Prior art:** RClone Manager and Rclone UI (both Tauri), RcloneView, and rclone's own `rclone gui`. Remotarium's angle: native Rust, two-pane cloud-to-cloud work, complete command coverage, and a path to TV.

## Architecture

```
 remotarium (egui app) ─── commands ──▶ rt-core (tokio, no UI) ── HTTP/JSON ──▶ rclone rcd
        ▲                                  │        │                          127.0.0.1, random port + login
        └──── state snapshots / events ────┘        └── child process ──▶ rclone <any command>
                                           └── SQLite: tasks, schedules, history
```

Cargo workspace at `D:\PROJECTS\remotarium`:

| Crate | Responsibility |
|---|---|
| `crates/rt-rc` | Typed rclone client: transport, request/response types, error type. No app logic |
| `crates/rt-core` | Daemon lifecycle, job manager, remotes, mounts, serve, tasks, scheduler, storage, rclone installer |
| `crates/rt-forms` | Turns rclone's option descriptions into a UI-neutral form model with validation |
| `crates/rt-app` | egui screens, theme, tray, notifications. Binary `remotarium` |

`rt-rc`, `rt-core` and `rt-forms` must never depend on egui. CI checks this, because the TV app relies on it.

**Main libraries** (current versions checked): eframe/egui_extras 0.38, tokio 1, reqwest 0.13, serde, rusqlite 0.44 (bundled), tray-icon 0.29, notify-rust 4, rfd 0.18, croner 5, thiserror, tracing. Dev: egui_kittest 0.38, wiremock. For the OS credential store, use the latest *stable* `keyring`; 5.0 is still alpha.

### Rules that shape the code

1. **The UI never blocks.** Screens send `Command`s over a channel and draw from an immutable `AppState` snapshot. The core calls `request_repaint` on change. No I/O in `update()`.
2. **One daemon, privately owned.** Start `rclone rcd` on `127.0.0.1:0` and read the chosen port from its log. Pass a random username/password and the config path through `RCLONE_*` environment variables, never arguments.
3. **No orphans.** On Windows, put the daemon in a Job Object with kill-on-close. On Linux use parent-death signalling; on macOS clean up stale daemons at launch.
4. **Every long operation is an async job.** Send `_async: true` and our own `_group`. Poll `job/status` and `core/stats` (about 2 Hz while active, stopped when idle). Raise `--rc-job-expire-duration` from its 1-minute default so results aren't lost.
5. **Job state is explicit:** `Queued → Starting → Running → Succeeded | Failed | Cancelled | Interrupted`. `executeId` changes when rclone restarts, so any unfinished job from an earlier one becomes `Interrupted`, with a Retry button.
6. **Per-job options** use `_config` and `_filter`; global settings are never changed to run one job. rclone silently ignores a per-job `BwLimit`, so per-job limits are per file (`BwLimitFile`) and the total limit is app-wide (`core/bwlimit`).
7. **Command runner uses a direct child process**, not `core/command`. This gives reliable cancel, stdin and live output, with the same environment as the daemon. Arguments are always a list, never a shell string.
8. **Destructive actions go through one gate** (`rt-core::safety`), so a screen can't skip it.
9. **Secrets** (config password, proxy password) live in the OS credential store. A redactor covers logs, history and "copy command".

## Screens

```
┌───────────┬──────────────────────────────┬──────────────────────────────┐
│ Remotes   │ gdrive: ▸ Photos ▸ 2026   ⟳ │ This PC ▸ D: ▸ Backup     ⟳ │
│ Files   ● │ Name           Size   Date  │ Name           Size   Date  │
│ Transfers │ ▸ Trip                      │ ▸ Old                       │
│ Mounts    │   a.jpg      4.1 MB  12 Dec │   notes.txt    2 KB  01 Dec │
│ Sync      │   b.mp4      1.2 GB  12 Dec │                             │
│ Serve     │                             │                             │
│ Tasks     │ 2 selected · 1.2 GB         │ 214 GB free                 │
│ Tools     ├──────────────────────────────┴──────────────────────────────┤
│ Settings  │ ↑ Copying Trip  ███████░░░ 68%  12.4 MB/s  2 min left   ⏸ ✕ │
└───────────┴─────────────────────────────────────────────────────────────┘
```

- **Look:** light, dark and follow-system themes from one token file (`rt-app/src/theme.rs`): color, spacing, radius, type scale. Bundled readable font with fallback for Indic, CJK and Arabic names; test right-to-left names early, since egui's support is limited.
- **Keyboard:** Tab switches pane, F2 rename, F5 copy, F6 move, Del delete, Ctrl+K command palette for every action.
- **Pause caveat:** rclone has no per-job pause. ⏸ pauses the *queue*; a running job can be stopped and retried, which skips files already copied. The UI must say so.
- Before screens are built, produce static egui mockups of Files, Add remote and Transfers with fake data for user review.

## Feature coverage

| Area | How it is done |
|---|---|
| Add/edit remotes | Generated from `config/providers` (69 types), honoring provider-specific, advanced, required, password and example fields. Uses `config/create`/`update` with `nonInteractive`, looping on `state`/`result` for follow-up questions and browser sign-in |
| Encrypted config | `config/unlock`; set/remove encryption through the CLI child process |
| Browse | `operations/list`, `about`, `fsinfo`; hide actions a backend doesn't support |
| File actions | `operations/*`: mkdir, copyfile, movefile, deletefile, purge, publiclink, size, settier, copyurl |
| Folder transfers | `sync/copy`, `sync/move`, `sync/sync`; mixed selections use `job/batch` under one group |
| Bisync | `sync/bisync`, with a guided first run (dry run → resync → normal) |
| Mount | `mount/mount`, `unmount`, `listmounts`; cache status from `vfs/stats` and `vfs/queue`; check for WinFsp/FUSE first |
| Serve | `serve/start`, `stop`, `list`; defaults to localhost, warns when opened to the network without a login |
| Media streaming | Temporary `serve/start type=http` on localhost with its own random login, opened in the chosen player. Never hand the daemon's login to a player |
| Options and filters | `options/info`: searchable, grouped, advanced hidden, changed values highlighted |
| Tools | `check`, `hashsum`, `cleanup` by API; `dedupe`, `cryptcheck`, `cryptdecode`, `convmv`, `archive`, `tree`, `touch`, `backend`, `rcat`, `selfupdate` by child process. A native disk-usage view replaces `ncdu` |
| Everything else | Command runner: command list and flags read from the installed rclone's help, plus raw arguments, live output, cancel |
| Left out | `completion`, `gendocs`, `gitannex`, `test`; `gui`, `rcd` and `rc` are replaced by the app itself |

RcloneBrowser parity: tabs per pane, drag and drop, saved tasks, dry run, export list (CSV/text), player streaming, public link, Drive "shared with me" (**per tab**, not global), hidden files toggle, tray, notifications, portable mode, proxy, bandwidth limit, single instance, update checks, copy as rclone command (correctly quoted).

## Bugs from RcloneBrowser we design out

| Old bug | Prevention |
|---|---|
| Text scraping broke progress | JSON API only for listings and progress |
| Failed launch shows as running | Explicit `Starting`/`Failed`, with spawn errors handled |
| "Run" performs a dry run | Dry run is part of the submitted request, not leftover dialog state |
| Saved tasks lost on corruption | SQLite transactions, versioned migrations, backup before migrating |
| Quit skips some mounts | Shutdown waits on every mount, with a timeout and a per-item report |
| Move unpacks a folder into the destination | Confirmation shows the exact final path; both folders refresh |
| Quoted options split wrongly | Proper argument parsing, kept as a list |

## Data safety

- **Sync and bisync:** a dry run is offered first and required the first time a task runs. Show counts and names of files to be deleted. Previews run through the CLI with JSON logs, because the API keeps only the last 100 entries.
- **Purge / delete folder:** confirmation names the full path and shows item count and size when available.
- **Whole-remote roots:** purge or sync onto a root needs the remote's name typed in.
- **Scheduled sync:** a default `MaxDelete` limit. If hit, the task fails and notifies.
- `rclone.conf` is changed only through rclone, with a timestamped backup before the first change in each session.

## Milestones

Each one ends usable, tested and committed.

**M0: Foundations and risk checks**
- Workspace, CI (Windows, Linux, macOS), lint, license, design doc at `docs/superpowers/specs/`
- Three short spikes, because failure would change the design:
  1. Tray + hidden window + restore in eframe on Windows, with the core still running while hidden
  2. Daemon start, port discovery, login by environment, and kill-on-close
  3. `config/create` question loop, including a browser sign-in
- Mockups for user review
- *Done when:* the spikes work, or this plan is revised; mockups approved

**M1: Remotes, files, transfers** (first useful version)
- `rt-rc` client; daemon supervisor with health check and restart backoff
- Find rclone on PATH or by setting; otherwise download the official build over HTTPS, verify its published SHA-256, install per user. Set the minimum version from what M0 finds
- Add/edit/delete remotes; config unlock
- Two-pane browser with virtualized lists, sort, filter, multi-select, drag and drop, all file actions
- Transfer queue, progress per file, bandwidth limit, history, retry
- *Done when:* a new user can install rclone, add a remote and move files both ways, and a 50,000-entry folder scrolls smoothly

**M2: Mounts, streaming, tasks, tray**
- Mount screen with presets (browse, stream media, edit files), auto-mount at startup
- Player streaming; saved tasks with import from RcloneBrowser's `tasks.bin`
- Tray, notifications, start at login, clean quit, single instance, portable mode, proxy
- *Done when:* every item in the parity list works, and quitting with active mounts leaves none behind

**M3: Sync, serve, scheduling**
- Sync and bisync screens, filter editor with a "what would match" preview
- Serve screen; scheduler (cron and simple presets), run-if-missed option, no overlapping runs of one task
- *Done when:* a scheduled sync runs from the tray, respects its delete limit and records its result

**M4: Tools, command runner, public release**
- Tools screens, disk usage, generated command forms, command palette
- Windows installer and portable zip; Linux AppImage; macOS app. Signed if certificates are available; unsigned builds trigger SmartScreen/Gatekeeper warnings
- *Done when:* an automated check maps every command in `rclone help` to a screen, a runner form or the left-out list

**M5: Android/TV (separate design first)**
- Native Kotlin/Compose for TV interface, since egui suits remote-control navigation poorly; reuses `rt-core` through generated bindings
- Media3 playback from a local stream. Android can't mount drives without root, so cloud files appear in our browser and, where possible, to other apps through Android's document provider
- First check: running rclone on Android as a bundled binary versus `librclone`. This is why `rt-rc` keeps its transport behind a trait

## Critical files to create

- `crates/rt-rc/src/{transport,client,types,error}.rs`
- `crates/rt-core/src/{daemon,jobs,remotes,mounts,serve,tasks,scheduler,safety,store,installer,cli}.rs`
- `crates/rt-forms/src/{schema,validate}.rs`
- `crates/rt-app/src/{main,app,state,theme,tray}.rs`, `crates/rt-app/src/screens/*.rs`, `crates/rt-app/src/widgets/{file_table,option_form,job_row}.rs`

Reference only, for behavior parity: RcloneBrowser's `src/transfer_dialog.cpp`, `src/job_options.cpp`, and `src/list_of_job_options.cpp` (the `tasks.bin` format, versions 1–3).

## Verification

- **Unit:** form generation against a saved `config/providers` response, job state transitions, safety gate, argument quoting, `tasks.bin` import, redaction
- **Client:** `wiremock` for errors, timeouts, malformed replies and daemon restarts
- **Integration with real rclone:** a temporary config with `local`, `alias`, `crypt` and `memory` remotes. Cover copy, move, sync, dry run, cancel, bisync and serve. Never touch the user's real `rclone.conf`
- **UI:** `egui_kittest` interaction and snapshot tests for each main screen, in light and dark
- **Manual on Windows, each milestone:** add a real cloud remote, transfer a large file, kill rclone mid-transfer, mount and play a video, close to tray, quit with work active
- **CI on every push:** `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace`, and the no-egui-in-core check; test against the minimum supported and latest rclone

## After approval

1. Create `D:\PROJECTS\remotarium` and commit this as the design doc
2. Write the task-by-task implementation plan for **M0 and M1 only**; later milestones are planned when reached, using what was learned
3. Start with the M0 spikes
