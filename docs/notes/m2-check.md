# M2 check, 2026-12-25

Windows 11, rclone 1.74.3, WinFsp, release build. The app ran as a portable copy with its own config; the remote was an `alias` for a local folder, slowed to 300 KB/s. It was operated through Windows' accessibility interface.

| Check | Result |
|---|---|
| Mount from the Mounts screen, any free letter | Z: appears, files can be read and written |
| Save 6 MB on the drive, close the window, choose Quit | **Bug found:** quit without mentioning the unfinished upload. Fixed, test `quitting_from_the_first_close_asks_too` |
| Start again and mount | The unfinished upload continues and completes |
| The same after the fix, with 5 MB | Asks; "Quit when finished" waits, the file is complete, the drive is gone, no process is left |
| Close the window, then start a second time | Hidden, then shown again; still one Remotarium and one rclone |
| Start with `--hidden` | The window is never visible in 6 s of looking |
| Kill rclone with a drive mounted | New rclone, same letter, files readable within 9 s |
| Play a sound file with Enter | VLC opens it from a local stream, titled with the file's name |
| Kill the app | No rclone is left |

All tests pass on rclone 1.72.0, 1.74.3 and 1.76.1. Running them there found two more bugs, both fixed:

- Before 1.74, rclone does not tell which drive letter it chose, so a drive with an automatic letter could not be opened. Remotarium now chooses the letter.
- 1.76 has a new filter, `--files-from0`, that would have been ignored for single files.

A review of the whole milestone then found eight faults, all fixed and tested. The worst two:

- Options such as `--progress` changed rclone's output, so a sync preview was empty although files would be deleted. They are now refused, and a preview that can't be read in full stops the sync.
- A move with `--checksum`, or to a place that keeps no times, compared only sizes and could delete a file without copying it. Such files are now always copied.

**Not checked:**

- clicking the tray icon, a real notification, the start-at-login entry and the system's password store. Tests use stand-ins for them
- a real cloud service, a completed browser sign-in, and a video from a cloud
- Linux and macOS, and CI, since nothing has been pushed
