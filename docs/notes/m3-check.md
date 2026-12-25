# M3 check, 2026-12-25

Windows 11, rclone 1.74.3, release build, run as a portable copy with its own config. The remote was an `alias` for a local folder. The app was operated through Windows' accessibility interface.

| Check | Result |
|---|---|
| Schedule a sync for two minutes later, close the window | It ran on time with the window hidden. It copied 3 files and deleted 2, as the preview had said. The task shows when it finished |
| The same with a limit of 1 deleted file and 2 files to delete | Nothing was changed. The task says "It would delete 2 files, and its schedule allows 1". Since the review a run also stops if more than half of a folder would go |
| Share a remote as a web page with a login, on this computer only | 401 without the login. With it, Chrome shows the folder, and part of a file can be fetched. It listens on 127.0.0.1 only |
| Kill rclone while sharing | The same address and login work again after 2 seconds |
| Quit with a share on and a schedule | It asks and names both. Afterwards no process is left and the address is dead |
| Look for the share's password in the app's data folder | Not there |

**Not checked:** a share used from another device, DLNA on a TV, a real scanner or backup program, two-way sync with a real cloud, and the points listed in `m2-check.md`.
