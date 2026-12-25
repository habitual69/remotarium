# M4 check, 2026-12-25

Windows 11, rclone 1.74.3. The release build from the portable zip, unpacked into a new folder, with its own config. The remote was an `alias` for a local folder. The app was operated through Windows' accessibility interface.

| Check | Result |
|---|---|
| Unpack the zip and start the program | It starts, finds rclone and keeps everything in `remotarium-data` |
| Search for "dupl" and open the tool | The form opens. Nothing runs |
| Find duplicates by contents, "Try without changes" | No file changed |
| The same with "Run…" | It shows the place and the whole command first. Then the copy was deleted, and Files showed it |
| What takes up space | The sizes are right, folders open |
| Compare two folders | One file the same, two only in the first, one only in the second, as set up |
| Quit | No `remotarium` or `rclone` process is left |
| Build the Windows installer with cargo-packager | It builds (10 MB) |

**Not checked:** the installer was built but never run, so installing, updating and uninstalling are open. The Linux and macOS packages and `.github/workflows/release.yml` have never run. No package is signed. Also not checked: `archive`, `backend` and other special commands with a real cloud, and the points listed in `m2-check.md` and `m3-check.md`.
