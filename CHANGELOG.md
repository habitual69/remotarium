# Changelog

## 0.4.0 (2 January 2027)

Remotarium on a computer without a screen, used from the one you sit at. The widget looks like real glass, and Linux desktops get the widget, icons and top bar that Windows has.

### New
- `remotarium-cli` runs Remotarium on a server or any other computer without a window, in a terminal or as a service. `remotarium-cli --pair` shows a code, and with it you open that computer in the Remotarium on your own one. You see the same pages as always, in the same window. Both computers must be in the same network, or in the same VPN such as Tailscale.
- It is set up once. Every device that you pair later sees the same remotes, tasks and schedules, and losing a device loses nothing. Your remotes can be sent there, so nobody has to sign in again.
- Your own drives can be used on the other computer: open Files there, choose "Use the drives of …", and allow it. Copies, syncs and schedules then work between both, while Remotarium runs on your computer. You can end it at any time.
- Computers that you paired are in the sidebar, the last one first. A green dot shows which are connected.
- `status`, `tasks`, `transfers`, `mounts`, `devices` and `log` show in the terminal what the server does. A sync that would delete or replace files asks there first.
- One line installs Remotarium, and updates it later. On Windows, in PowerShell: `irm https://habitual69.github.io/remotarium/install.ps1 | iex`. On Linux and macOS: `curl -fsSL https://habitual69.github.io/remotarium/install.sh | sh`.
- The Glass widget bends the wallpaper at its edges, like a real piece of glass.

### Linux desktops
- The widget has round corners, and is clear or blurred as you choose. It can be moved, resized and right-clicked.
- Remotarium has an icon in the top bar, and goes on there when you close the window.
- The AppImage shows its icon in the dock and the list of apps.

### Changed
- The storage card shows all your remotes, not only those that say how full they are. iCloud, S3 and some others can't tell: click "Count" there, and Remotarium adds up their files.

### Fixed
- The widget says why it can't show a size, such as a sign-in that is no longer valid.

## 0.3.0 (1 January 2027)

Syncs that ask before they delete, downloads straight to your cloud, and a quick look at any file.

### New
- Every sync shows what it would do first: each file with its icon and size, where it comes from and where it goes, and whether it is new, updated or deleted.
- A sync that starts by itself now waits for your OK before it deletes or replaces a file. This also applies to syncs you scheduled earlier. You can turn it off for each one, in its schedule: "Ask me before it deletes or replaces files".
- System notifications have an icon and tell you before a sync starts. On Windows they also have buttons, and a click opens the right place in the app.
- Select a file and press Space to see it: photos, films, music, PDFs and text, also from an encrypted remote and without copying it first. The arrow keys go to the next file. HEIC photos from iPhones work too.
- The Downloads page takes web links, magnet links and torrent files, and puts what they lead to on a remote. [aria2](https://aria2.github.io) does the downloading, in several connections, and goes on after a break or a restart.
- "Send straight to the remote" copies a web file without saving it on your disk first.
- Links that need a browser or a sign-in work too: choose "Copy as cURL" in your browser's developer tools and paste it as the link. Cookies and passwords stay in memory only.
- Nothing on the remote is replaced by a download. A name that is taken becomes "name (2)".
- The side menu, pages, folders, buttons and dialogs move smoothly, with new loading animations. A dragged file becomes a card that says what a drop would do. Settings, Appearance, Movement: "Calm" only fades.

### Changed
- "Sync" is now called "One-way sync", because it deletes what is only at the destination. To keep files from both sides, choose "Two-way sync".

### Fixed
- After the network was away, or the computer slept, remotes work again by themselves. Until now you had to close Remotarium and start it again. Folders that could not be opened open on their own, and mounts and shares that failed are started again.
- Files added in the cloud are noticed within seconds instead of after 5 minutes, in small folders. Large folders and storage billed per request, such as S3, take up to 5 minutes. Tasks you saved earlier keep their time: to change it, edit the task and set "Look for changes in the cloud" to "As soon as possible".
- Messages behind the bell are easy to read again, and can be cleared.
- A transfer no longer hangs when an answer from rclone gets lost.
- Esc closes a menu that is open over the files.
- Starting the app again right after quitting works.
