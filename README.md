# Remotarium

A native desktop app for [rclone](https://rclone.org): browse, transfer, mount and sync across cloud storage. Built in Rust with egui.

**Status:** early. The current build is a design mockup with fake data. It does not connect to rclone yet.

    cargo run -p rt-app

- Design: `docs/superpowers/specs/2026-12-25-remotarium-design.md`
- Plan: `docs/superpowers/plans/2026-12-25-m0-m1.md`

Update screen snapshots with `UPDATE_SNAPSHOTS=1 cargo test -p rt-app`.

Licensed under MIT or Apache-2.0. The bundled IBM Plex Sans font uses the SIL Open Font License. Remotarium is not affiliated with the rclone project.
