# M1 check, 2026-12-25

Windows 11, rclone 1.74.3, release build. The app ran with a temporary config and data folder.

| Check | How | Result |
|---|---|---|
| Install rclone | Real download of v1.76.1 with checksum check (ignored test `downloads_the_real_rclone`) | Works, 25 s |
| Engine with other rclone versions | `rt-core` tests against 1.72.0 and 1.76.1 | See below |
| Add a remote, open it, copy files | UI tests in `rt-app/tests/flows.rs` with real rclone | Works |
| 50,000 files | `frame_time_with_50_000_files`, release | 7.0 ms per frame, budget 16 ms |
| Kill rclone while the app runs | Real app window | Warning shown, new rclone within 4 s, panes intact |
| Kill rclone during a transfer | `daemon_restart_marks_running_as_interrupted_and_retry_works` | Interrupted, retry works |
| Close the window | Real app | Exits in 1.7 s, no rclone left |
| Kill the app | Real app | rclone ends with it |
| Hindi and Japanese file names | Real app window | Drawn correctly |

On 1.72.0 everything passed. On 1.76.1 two remote-setup tests expected exact Google Drive questions, which that version changed; the tests were loosened, not the app.

**Not checked:** a completed browser sign-in, transfers to a real cloud service, Linux and macOS, CI.
