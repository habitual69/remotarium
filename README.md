# Remotarium

A native desktop app for [rclone](https://rclone.org), built in Rust with egui.

**Status:** early, and tested on Windows only. It can

- find rclone, or download and check the official build
- add, edit and remove remotes, and unlock an encrypted config
- browse remotes and this computer side by side, with tabs, sorting and filtering
- copy, move, rename and delete, showing what would be replaced or deleted first
- make one folder identical to another, after listing what would be deleted
- queue, limit, stop and retry transfers, and keep their history

Mounting, streaming, scheduling, serving and the other rclone commands are planned but not built yet.

    cargo run --release -p rt-app

It uses your existing `rclone.conf`, and backs it up before the first change in each session.

| Key | Action | Key | Action |
|---|---|---|---|
| Tab | Other pane | F5, Shift+F5 | Copy, copy with options |
| Enter, Backspace | Open, go up | F6 | Move |
| Alt+Left | Back | F7 | New folder |
| Ctrl+F | Filter | F2 | Rename |
| Ctrl+T, Ctrl+W | New tab, close tab | Del | Delete |

## Development

Tests need rclone 1.72 or newer on PATH, or its path in `RCLONE_BIN`. They use temporary configs, never yours.

    cargo test --workspace

- Design: `docs/superpowers/specs/2026-12-25-remotarium-design.md`
- Plan: `docs/superpowers/plans/2026-12-25-m0-m1.md`

Update screen snapshots with `UPDATE_SNAPSHOTS=1 cargo test -p rt-app`.

Licensed under MIT or Apache-2.0. The bundled IBM Plex Sans font uses the SIL Open Font License. Remotarium is not affiliated with the rclone project.
