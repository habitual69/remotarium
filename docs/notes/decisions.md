# Decisions and postponed items

Made while building, without asking. Each decision ends with what it costs if it was wrong.

## M0 and M1: remotes, files, transfers

Decided:

- browser sign-in runs `rclone authorize TYPE --auth-no-open-browser` as a child process and feeds the token back via config_is_local=false — cancel is a kill, frees port 53682, never disturbs transfers — cost if wrong: sign-in flow rework
- config/unlock returns 200 for a wrong password, so unlocking is verified with config/listremotes — cost if wrong: none
- on macOS orphan prevention is kill-on-drop only for M1 (no Mac to test on) — cost if wrong: a stray rclone after a crash on macOS
- UI starts async work through a handle and receives messages, instead of one Command enum — same non-blocking guarantee, less code — cost if wrong: small refactor
- capitals-only folder rename goes through NAME.renaming with rollback, because rclone calls the names overlapping — cost if wrong: a leftover .renaming folder after a crash
- minimum rclone is 1.72 (first with job/batch, per rclone's changelog) — cost if wrong: a clear message instead of odd failures
- capture of Tab for switching panes applies only when nothing has focus — cost if wrong: small keymap change
- a one-off "Sync this folder to the other pane" is included with mandatory preview, though sync screens are M3 — cost if wrong: remove one menu entry
- a file that appears at the destination during a running copy is kept and skipped, but not reported — checking would mean listing everything again; a move does report it — cost if wrong: a copy can say it succeeded with one file skipped
- overlapping jobs are recognised by path only, so two remotes that point at the same place (alias, crypt) are not — the check before each start still applies — cost if wrong: the original C2 in that rare setup
- two running app windows would interrupt each other's jobs; M1 is not released on its own and M2 adds single instance — cost if wrong: none if M2 ships first
- macOS needs the daemon's PID recorded and cleaned up at launch before any macOS release (M4) — cost if wrong: a transfer run twice after a crash

Postponed:

- M4 small SQLite reads and writes on the UI thread
- M5 quitting anyway while rclone is creating a remote can leave it half made (it now asks first)
- M6 Homebrew's rclone is not found when started from Finder
- dropping onto a folder row; only the active tab of each pane is remembered

## M2: mounts, playing, tasks, tray

Decided:

- no tray on Linux in M2 (needs GTK, and no Linux machine to test on), so closing quits there — cost if wrong: add later behind the same interface
- Remotarium's own update check moves to M4, since no releases are published anywhere — cost if wrong: none now
- rclone's API copies a file chosen by name even if a filter excludes it, and its command line refuses filters there — such files are filtered by listing first (preview::narrowed), and copied commands leave filters out for them — cost if wrong: an extra listing before such jobs
- a move refuses size-only, ignore-size, compare-dest, copy-dest and modify-window, because rclone then deletes sources it did not copy — cost if wrong: those moves need the command line
- a sync honours "keep" and "replace only older" (RcloneBrowser tasks used them) — the preview runs with the same choice, so approval still covers it — cost if wrong: none seen
- for uploads RcloneBrowser stored whether the destination was a folder, not the source, so the importer looks at the disk — cost if wrong: a task for a missing single file is read as a folder and fails with rclone's message
- extra options that can't be read stay in the task and stop it, instead of being dropped (one could be a dry run) — cost if wrong: the person edits them once
- the same folder can't be mounted twice at once, since rclone can't tell their uploads apart — cost if wrong: a person who wants two presets for one folder must choose one
- tests and probes had filled rclone's real cache folder; deleted vfs and vfsMeta there (both made today by these tests, nothing else in them), and tests now use their own — cost: none
- "Quit when finished" waits for transfers and uploads and then looks again, instead of a waiting dialog; a banner cancels it — cost if wrong: none
- on Windows notifications need one entry in the person's registry (Software\Classes\AppUserModelId\Remotarium.Desktop), or they would claim to be from PowerShell — cost if wrong: an uninstaller must remove it (M4)
- a portable copy keeps passwords only until it quits, has no start at login and writes nothing to the registry — cost if wrong: portable users type their password at each start
- the daily rclone version check is on by default and can be turned off; it sends nothing but the request — cost if wrong: privacy-minded people must untick it
- a copied command holds the options and places as the person typed them, because hiding a value would break the command; Remotarium adds no password of its own (config and proxy logins are never in it), only --config — cost if wrong: someone who typed a secret into the options pastes it along
- files matching both "Skip" and "Only" are skipped (rclone alone would take them), written as --filter rules — cost if wrong: the copied command looks different from what was typed
- a saved move starts without asking if nothing is replaced, since Run on a named task is deliberate (F6 still asks) — cost if wrong: one click moves files
- names that start with a dot are hidden at first, with a count and a button that shows them; Windows' own hidden mark is not known to rclone — cost if wrong: one click
- Enter or a double-click on a film or song plays it instead of showing details — cost if wrong: Details is in the menu
- export cells that look like formulas get a leading apostrophe, so such a name differs from the real one — cost if wrong: use the text format for exact names
- tray click, real notification, login entry and password store are left for a check with the user, as they change their Windows account — cost if wrong: a fault there is found by the user first
- moves between places where only sizes can be compared copy files again even if they look the same (this was a declined item, now treated as C2) — cost if wrong: repeated uploads
- options rclone reads only at its start (--timeout, --tpslimit, --http-proxy…) are refused per transfer instead of silently ignored; imported time limits are dropped with a note — cost if wrong: someone who needs them has no place for them until Settings offers global options
- tray clicks, notification, login entry, credential store, real cloud and sign-in, Windows sign-out during an upload stay unchecked, need the user's account — cost if wrong: the user finds a fault first
- copied commands with double quotes in PowerShell 5.1 stay as written for PowerShell 7 and cmd — cost if wrong: such a command fails in the old shell
- Linux and macOS are compiled for but not run here — cost if wrong: faults appear in CI or with users

Postponed:

- Preview of many single files starts one rclone per file, so it is slow for hundreds
- a second start while quitting is ignored rather than starting anew
- "Unmount when finished" does not end after a file from the mounted folder was played, until the player is closed
- imported tasks from unreachable network folders can stall the window briefly (is_file on the UI thread)
- backend options in imported tasks get no note
- the transfer form stays editable while a pressed Copy is still checking
- the newer-rclone notice is gone for the day after a restart
- saving a task that finished while it was edited overwrites its last run
- RCLONE_CONFIG of the host wins over a portable copy's own config
- with --name-transform conflicts are looked up by the old name
- options that hold secrets go to the preview process as arguments

## M3: sync, sharing, schedules

Decided:

- a two-way sync uses `rclone bisync` as a process, not the API — on 1.72 the API reports a first run that copied nothing as done — cost if wrong: none visible
- Action::Sync carries both_ways instead of a new kind of action — cost if wrong: none visible
- half-written files named *.<8 hex>.partial are never synced — cost if wrong: a file really named so is left out
- filters from files, --max-age, --min-age, --delete-excluded, --backup-dir are refused for two-way syncs, since rclone would take the changed set for deletions — cost if wrong: such rules must be typed in
- shares use no write cache, so a device learns whether its file arrived; some programs that write out of order need a mount instead — cost if wrong: those programs fail on a share
- S3 access keys are letters and digits, at least 3; secret keys have no comma, because rclone can't take others — cost if wrong: none
- scheduled copies and moves run without asking, also when they replace files, since that was agreed to with the schedule; only syncs have a delete limit — cost if wrong: an unattended copy replaces a changed file at the destination
- a two-way sync needs a first run by hand before its schedule works, because only that run can overwrite without a copy — cost if wrong: one extra click
- speed limits are not part of the agreement, so changing one does not ask again — cost if wrong: none
- a run counts as missed after 5 minutes — cost if wrong: none
- quitting asks whenever a folder is shared or a task has a schedule, since both stop without a word otherwise — cost if wrong: one more click for people with schedules
- "show which files match" lists all files of the source at once, without paging — cost if wrong: slow for very large remotes; closing the dialog stops it
- the schedule button sits in each task's menu, not as its own icon — cost if wrong: less visible
- a portable copy forgets share passwords when it quits (as with all passwords), so such shares ask for a new one — cost if wrong: portable users type it again
- a scheduled run never deletes more than half of a folder, even if the preview showed that many — the person then runs it once by hand; a source that is half there looks the same — costs one failed night after a big clean-up
- what a remote stands for is judged by the config file's path and the remote's settings without passwords and tokens — signing in to another account under the same remote name is not noticed — costs a sync with the wrong account, still limited in deletes
- a portable copy that moves to another drive letter asks for its schedules and two-way first runs again if they use remotes — the config path changed — costs a few clicks
- two-way with a whole remote on either side needs its name typed — either side can lose files — costs one more step for a common use
- failed schedules have a switch of their own, on even if other messages are off — nobody looks for a backup that stopped — costs one more setting
- saving a share that is on cuts off whoever uses it for a second — the list must be true — costs a broken download
- scheduled copies and moves replace files that differ without limit — the dialog says so before agreeing — costs replaced files if the source was damaged; a backup folder option helps
- the quit question names schedules and shares each time — quitting ends them — costs one click
- "which files match" lists the whole source — rclone has no paging — slow for huge clouds, and can be cancelled
- in a portable copy passwords of shares last until it is closed — writing them next to the program would expose them — costs typing them again
- schedules run only while the app is open — a Windows service was a non-goal (there is one since 0.4.0, see "On a server") — costs missed runs, which are made up for
- two running copies of the app on different data folders may run the same task — the app allows one per data folder — costs a doubled run, which rclone copes with
- share passwords and files travel unencrypted except with SFTP — the dialog says so — costs privacy in an untrusted network
- Linux, macOS, DLNA on a TV and real clouds were not tried — no devices or accounts here — listed as not checked

Postponed:

- with catch-up off, today's run is dropped if yesterday's was missed and the app starts within seconds of today's time
- deletes made between the check and the run of a two-way sync are only limited by rclone's 50 %
- a network share started before the network is up shows 127.0.0.1 until it is restarted
- starting the app removes the lock of a two-way command that somebody pasted into a terminal and that still runs

## M4: tools, commands, packages

Decided:

- "Try without changes" is not offered for `backend` — the special commands of some storages ignore the flag that rclone advertises there — cost if wrong: one trial run less.
- a command this app has not heard of counts as changing things and gets a form — it may delete — cost if wrong: one question too many.
- left out with a reason shown: `completion`, `gitannex`, `serve docker` (terminals and other programs), `gendocs`, `test` (developers), `rc`, `rcd`, `gui` (the app does this itself) — as in the spec — cost if wrong: someone needs a terminal for these.
- `dedupe` in the mode "list" and `backend help` count as reading, so they run without a question — cost if wrong: none known, both only print.
- `rclone delete` on a whole remote or drive needs its name typed, checked in the engine — the spec asks for this for purge and sync, and `delete` is as final — cost if wrong: a little typing.
- the palette lives in `src/palette.rs`, not under `dialogs/` — it is no question and closes by a click beside it — cost if wrong: none.
- a form for a command that changes things starts empty; one that only reads starts with the folder on screen — so nobody deletes the open folder by accident — cost if wrong: one click on "From Files".
- only the last run of each command is kept on screen — a list of runs was not asked for — cost if wrong: earlier output is gone unless copied or saved.
- choosing a task in the palette runs it as its Run button does, with the same questions — cost if wrong: a copy task starts on Enter.
- compare and disk usage work on one place at a time and stop when the app quits, without asking — they change nothing — cost if wrong: they have to be started again.
- encrypting leaves the unprotected copy in `backups` and says so with its path, instead of deleting it — losing the password would otherwise lose every remote — cost if wrong: sign-ins stay readable until the person deletes that file.
- options for everything are checked by rclone itself before they are saved, and rclone starts again — cost if wrong: they can't be changed while something runs.
- the installer puts the program into `%LOCALAPPDATA%\Programs\Remotarium`, not where cargo-packager would (`%LOCALAPPDATA%\Remotarium`, the data folder) — cost if wrong: none.
- packages are not signed, because there is no certificate — Windows and macOS warn when one opens them — cost if wrong: fewer people dare to install it.
- success of protecting the settings is not checked again by reading the file, because the known cause is refused before — cost if wrong: the copy in `backups` must be put back by hand.
- the installer was not run here, since it would install on the person's computer — cost if wrong: a fault in install, update or uninstall is found by the first user.
- `config show`, `config dump` and `authorize` print sign-ins on one click, because that is what they are for — cost if wrong: somebody looking on sees them.
- a task chosen in the palette runs, also a saved move, because its line says Run — cost if wrong: a move starts by a hasty Enter.
- packages for macOS and Linux were not judged; nothing here can build them — cost if wrong: the first release build fails or the app does not start there.
- commands that need a real cloud (copyurl, cleanup, settier, dedupe, archive, backend) were tried only against local folders — cost if wrong: a form misses something for one service.
- a browser that `authorize` starts, settings read while drawing, options for everything that also change the tools, one-letter remote names, changing the password without the old one, and commands left in an old engine stay as they are, for the reasons in the review — cost if wrong: small oddities.

Postponed:

- uninstalling from the installer's own page leaves the entries for login and notifications.
- installer and uninstaller end every running remotarium.exe, also a portable one, after asking; stored passwords stay after an uninstall.
- the engine believes a trial run for commands that don't know trials; the interface never asks for one.
- Further options takes only flags, no extra values without a name.
- very long lines of output may slow the window.
- a schedule that starts while the password dialog is open is cut off when rclone restarts.
- a copied command leaves out `--`; the page of a new release is not checked to be on GitHub; options for everything are not checked again for another rclone; reading commands with --output-file replace a local file without a question.

## M5: Android and TV app

Decided:

- the design and plan were not shown for approval first, because the goal says to finish all phases without asking — cost if wrong: parts of the TV app are redone.
- rclone runs as its own program inside the app (official Android build, bundled as a native library), not librclone — checked: v1.76.1 runs on Android TV 14 in the emulator and lists over HTTPS — cost if wrong: only the transport changes.
- rclone's Android builds come from its beta site, the only place that has them, and it publishes no checksums there; the sums in our repository are those of the first download over HTTPS — cost if wrong: a build that was bad on the first day would go unnoticed.
- plain Compose with an own focus style instead of the TV component library, because phones need touch too — cost if wrong: looks slightly less like other TV apps.
- application ID io.github.remotarium is a placeholder — cost if wrong: must be changed before the first publication, never after.
- `subtitles(place)` became `playlist(place)`, which gives the whole folder with its subtitles in one call, and `close` became `stop`, because Kotlin's objects have a `close` already — cost if wrong: none.
- the app's tests read the screen through Android's accessibility tree, not through Compose's test rule, because that rule resumes in the engine's thread and a nested JNA call from there aborts the process — cost if wrong: tests are a little slower.
- a film whose picture can't be decoded gets a message with "Open with…"; missing sound only a short note — cost if wrong: one more tap.
- rclone.conf is flushed to the disk before it replaces the old one, without a failing test — a power cut can't be tested here, and an empty file would lose every remote — cost if wrong: none but a moment
- a video file whose picture the player doesn't report plays its sound with a note instead of being refused — audio-only .mp4 files are common — cost if wrong: a few old .avi files play sound over black, with a note that says so
- places keep a space at their end also when typed — a listed folder has to be reachable — cost if wrong: an accidental space at the end of a typed folder means another folder, as in rclone itself
- no media session, picture-in-picture or music with the screen off — beyond the first version — cost if wrong: an addition
- IPv6-only networks, shared sign-in tokens, ARM and 16 KB pages, real players: stay as listed under "Not checked" — they need devices — cost if wrong: a fix after the first try on a real device
- other places that change remotes (import, rename) and stream renewal not traced further — a restart of the app cures it — cost if wrong: a stream uses old settings until then

Postponed:

- choosing a huge file as rclone.conf copies all of it first
- a chosen rclone.conf stays in the app's private cache if the screen is left while it opens
- a network error on accept ends the receiving screen, with a message
- union/combine remotes and key files that lead to the computer are sent without a warning
- a film named "Film: Part 2" shows as "Part 2" in the player
- an expired sign-in while playing says "The connection broke off"
- a photo that fails to load has no "Try again"
- coming back from Home scrolls a long folder to the last opened item, and every Back lists again
- Back during "Deleting…" stops waiting without a refresh
- one request per track before a film starts in a large folder
- stream servers of visited folders stay until the app ends
- a download that was cut off goes on only when one chooses it
- no wake lock, so a phone may pause a download with the screen off
- after five quick crashes of rclone the TV app needs a force stop
- a failed first start leaves an engine behind when one tries again
- a list of clouds that is loaded twice may flash a line about a cancelled job
- the place in a film is written on the main thread every 5 seconds

## Redesign and drag and drop

- dragging works as in Explorer: a move within a drive, a copy to another one, Shift moves, Ctrl copies — people know it from there — cost if wrong: one line in `State::drag_to`
- a drag asks only if something would be replaced, also when it moves — the gesture is a clear choice, and F6 still asks — cost if wrong: a file moved by accident has to be dragged back
- files shared with me count as another drive than one's own — moving would take them from their owner — cost if wrong: Shift is needed
- the profile and the notes about a doctor in the design are left out, and "Personal Workspace" chooses the rclone config file — the app has no accounts, and shows nothing invented — cost if wrong: an addition
- speeds come from the app's own transfers, by direction; what goes through mounted drives and shares is not in them — rclone gives one number for everything — cost if wrong: the chart shows less than the network does
- a two-way sync counts in the direction it was started in — rclone does not say which way — cost if wrong: its speed shows at the wrong arrow
- a Mac keeps the system's title bar — its buttons are on the other side — cost if wrong: one line in `frame.rs`

## Second redesign, with a dashboard

- the sidebar shows only pictures until it is opened with its button or Ctrl+B, and stays as it was left; it does not close by itself in small windows — cost if wrong: one condition
- the rail at the left replaces the sidebar, the dock and the status bar; how rclone is shows next to the settings in use — the design has one place for navigation — cost if wrong: a layout change
- the app starts with the dashboard; the overview column next to the files is gone, because the dashboard says the same — cost if wrong: one line in `App::new`
- the design's assistant became "Right now", which says what goes on in sentences made from the app's own records, and its person became the rclone config in use — the app has no assistant and no accounts — cost if wrong: an addition
- a table `days` counts what was transferred, so the charts stay right when the history is cleared; it has no new version number, because older versions of the app don't mind it — cost if wrong: none
- a transfer counts on the day it ended, with all it moved — a day's bar is not when each byte moved — cost if wrong: a long transfer over midnight shows on the second day
- a year is the last 12 calendar months, compared with the same months a year before up to the same day — cost if wrong: one function
- remotes that wrap another one (crypt, alias, union, …) are not in the storage ring — their space would count twice — cost if wrong: a union of drives that are not remotes by themselves is missing
- purple is never next to blue in the storage ring, unlike in the design — blue and purple look the same to some people — cost if wrong: none
- the calendar shows each task once a day, however often it runs — cost if wrong: none
- Figtree for text, IBM Plex Sans for Greek and Cyrillic, which Figtree lacks — cost if wrong: one file
- whoever answers last on a connection of ours waits up to a second for the other side to hang up — Windows sometimes drops the answer otherwise, and a second start then said that the app does not answer — cost if wrong: a second of waiting for a program that is gone
- Tools, Settings and adding a remote are several cards instead of one; the menu of Tools shows each command once, the common ones under a name that says what they do — cost if wrong: layout only
- the bar below a command shows the whole command as it is so far, with “…” for what is missing, and copies it when clicked — cost if wrong: none, running still refuses what is incomplete
- buttons, text fields and lists to choose from are 38 high with round corners; a choice of a few things is a row of boxes, and in Settings and commands a switch replaces a tick box — cost if wrong: theme.rs and glass.rs
- in Settings the cards of a row are as high as the higher one; its height is known only after drawing it, so a change draws the frame twice — cost if wrong: layout only

## Live reads, and choosing places

- what is played, opened on a mounted drive or read from a share comes from the stats group `global_stats` of rclone, asked every second while something moves and every three otherwise; the app's own jobs have groups of their own, so nothing counts twice — cost if wrong: `activity.rs`
- pieces of a file add up to one line, by place and name; two people who read the same file at once are one line too — rclone lists running pieces by name — cost if wrong: one line less
- the dashboard counts what goes over the internet by default; copies between own drives, or inside one cloud, are under "All copies" — "downloads and uploads" would be wrong for them — cost if wrong: the default in `Show`
- such traffic is in a table `traffic` of its own, without a new version number, as with `days` — cost if wrong: none
- the lines about files in use are kept until the app closes, 50 at most; only the sums are saved — a list of what was opened is private — cost if wrong: an addition
- if a folder is mounted, shared and played from at the same time, its files are just "Read" — rclone does not say who reads — cost if wrong: a word
- what a parameter of a command takes (a remote, a folder, a file, a new file or text) is worked out from its name and command in `commands.rs`; a test holds it against every command of the rclone in use — cost if wrong: a field that offers too much, and typing still works
- a click on a folder in the list fills the field at once and shows what is in it, so one can stop at any level — cost if wrong: one click more to close the list
- folders are read when a list shows them and kept for a minute — cost if wrong: a new folder appears a little later
- a command that only reads starts with the folder open in Files, or with the only remote; one that changes files starts empty, because a deletion must not begin with a guess — cost if wrong: one line in `open_form`
- special commands and storage classes come from what rclone tells about the type of storage; Azure's four classes are written down here, since rclone has no list of them — cost if wrong: typing still works
- a storage type is built on others if rclone calls its option `remote` or `upstreams`; a test holds this against the descriptions of all types — cost if wrong: a plain text field
- a place without a colon or a slash is refused there, because rclone would silently use a folder of that name next to itself — cost if wrong: `./name` has to be typed for such a folder
- the entries of the sidebar begin right below the logo, and what is left over is above “Quit” — cost if wrong: one line in `sidebar`

## Planning from the calendar

- a click on today or a later day opens a form for a new task and its schedule in one; a day that is over is only looked at — cost if wrong: one condition in `planned`
- a single run is stored as a day and time where cron text was; older versions can't read it, so they never run it, which is safer than once a year — cost if wrong: none
- what repeats starts on the day that was clicked; older versions ignore that and start at once — cost if wrong: earlier runs after going back to an older version
- choosing a sync switches to "Repeat", daily, until the person decides otherwise — folders stay the same only if it runs again and again — cost if wrong: one click
- a sync shows its preview before it can be scheduled; a copy or move only says what it does without asking — cost if wrong: one more step
- the first run of a two-way sync can start together with its schedule, after its preview was shown; before, it had to be run from the list of tasks — the person still starts it, and later runs still refuse to be the first — cost if wrong: `Plan::first_run`
- days 29 to 31 can be chosen for each month, with a note that shorter months are left out — cost if wrong: none

## Desktop widget

- it is a second window of the app and not an entry in the Widgets panel of Windows or macOS: those need a signed store package or a separate Swift program, and this way it is the same everywhere — cost if wrong: a separate program that asks this one; `widget::board` already holds all it would need
- Glass and Frosted paint no background, only their edge; text is plain there, without outline or shadow as the user asked, and is light or dark after what is around the window. What is right behind it can't be read without hiding the widget from screenshots — cost if wrong: people add color to the glass in Settings
- blur comes from `CreateHostBackdropBrush` of Windows.UI.Composition: `DWMWA_SYSTEMBACKDROP_TYPE` turns solid as soon as another window is in front, and `SetWindowCompositionAttribute` can't have large round corners — cost if wrong: Frosted looks like Glass, as it does before Windows 11 and on other systems
- for see-through windows the app draws with DX12 and `present_above_child_windows`, which egui keeps for special cases; without DX12 the looks without a background are solid — cost if wrong: two lines in `main.rs`
- the window refuses every frame of the system (`frameless`): the title bar showed through the glass whenever its focus changed — cost if wrong: none
- it stays behind other windows but above those that cover the desktop, such as a program that replaces it; at the very bottom it was below them and could not be seen — cost if wrong: `is_desktop`
- a hidden start has to show the main window once, because eframe does so with the first picture; it is cloaked for that moment — cost if wrong: a flash at login
- "No answer" is learned from the app's own transfers during the last 15 minutes; no server is asked, so nothing about the person is sent — cost if wrong: it says "Online" until a transfer fails
- on Windows the app starts a drag itself (`backdrop::Window::drag`): `ViewportCommand::StartDrag` does nothing for a window without the keyboard, and the widget never takes it from someone's work. So it could only be dragged while Remotarium was in front; tests in a real window have to have another program there — cost if wrong: none
- Medium shows all places together as one large ring, then three of them, what goes on, and the last minute; a single place gets all the room. Its pin and menu buttons take the place of the graph while the pointer is there, so they cover nothing — cost if wrong: layout only
- Medium pages through more than three places; Small shows all places together or one that was picked — cost if wrong: layout only
- drives of this computer are off at first, because the widget is about remotes — cost if wrong: one switch

## Running when files change

- "as occurs" became a third choice beside Once and Repeat; it follows the folder that files come from, and both folders of a two-way sync — cost if wrong: `watching::sides`
- folders on this computer tell by themselves through `notify` (CC0); cloud storage has to be listed, because rclone passes on such messages only to drives. "As soon as possible" does so every 15 seconds, but pauses at least 20 times as long as a listing took, up to 5 minutes; storage billed by request stays at 5 minutes. Times saved earlier are kept — cost if wrong: more or fewer requests to the cloud
- a run starts when the list of files differs (names, sizes, times), and not when a message arrives, so what a task changed itself does not start it again; only a sync cares for deleted files — cost if wrong: a run that finds nothing to do
- files must be the same for 2 seconds, and on Windows not held by another program, but after 5 minutes it runs anyway, since some files are never at rest — cost if wrong: `QUIET` and `PATIENCE`
- the first run starts right away with everything there is, as the first change would have copied all of it too — cost if wrong: one line in `follow`
- what a sync may delete keeps its limits, and a folder that is gone starts nothing and is told in Tasks — cost if wrong: none
- the forms for a new and an old task also say when it runs, as people looked for it there; "Schedule…" in the menu stays for the rest, such as the limit for deletes — cost if wrong: two ways to the same
- saving that form agrees to what a copy or move does by itself, since it says so right there; a sync still shows what it would do first — cost if wrong: `Edit::keeps`
- "By hand" turns a schedule off and keeps its times — cost if wrong: none

## Syncs that ask

- a sync that starts by itself and only brings new files is told and runs; one that deletes or replaces waits for an answer, as the user chose. This also holds for schedules made before, and can be turned off in each — cost if wrong: people find syncs waiting that ran before
- "One-way sync" is the new name of "Sync": the old one was taken for a two-way sync, and then deletes what was added in the cloud — cost if wrong: a text
- after the answer it looks again, and asks again if more would be lost by then — cost if wrong: a second dry run
- files may also change between that look and the run. rclone is then told to delete nothing, and in a one-way sync to replace nothing, if the look found nothing of that kind. For replaced files in a two-way sync rclone has no such option, so a file that is saved during those seconds replaces the other version without a question — cost if wrong: that one version, unless the cloud keeps old ones
- whether a file replaces another one is decided by the rules of the side it is written to: Windows takes `Budget.xlsx` and `budget.xlsx` for one file, Google Drive does not — cost if wrong: a file is lost without a question
- while a sync waits, its new files wait too, because rclone can't run half of a two-way sync — cost if wrong: "Not now" delays them until the next change
- the window comes up by itself, but not over a full-screen program (`desktop/busy.rs`), and an open dialog is finished first — cost if wrong: one condition in `asking.rs`
- Windows notifications are made with the `windows` crate: they need a tag to be taken back once a question is answered, which the smaller crates don't offer — cost if wrong: about 200 lines in `notify.rs`
- the portable version shows notifications under the name of PowerShell, since Windows wants a registry entry for any other — cost if wrong: a name

## The download page

- the repository is private, so the page carries a copy of the latest release's files, and `release.json` beside them — cost if wrong: GitHub limits a page to 1 GB and about 100 GB of downloads a month
- the app looks for newer versions in that same file, since GitHub would not answer it — cost if wrong: a new address of the page needs a new build, as old ones keep asking the old address
- a plain push is only checked on Windows and Linux with the current rclone; pull requests, releases and runs by hand check everything — cost if wrong: a fault on macOS is found later

## Downloads

- aria2 can only save to a disk, so a download has two steps: aria2 saves into a folder of its own, then a normal Move job sends it on — cost if wrong: disk space for as long as that takes; "Send straight to the remote" needs none
- straight to the remote is our own request, piped into `rclone rcat --size`. rclone's `copyurl` can't: it fixes its headers when it starts and would send a site's cookies to the cloud as well — cost if wrong: `direct.rs`
- if such a download fails, rclone is killed and never told that the input has ended, because it would store half a file as if it were whole — cost if wrong: none
- the final address of a link is found before aria2 starts, because it may have another name, size or login — cost if wrong: one more request for each start
- aria2 repeats cookies and passwords after every redirect, also to another site, and saves a sign-in page as if it were the file. So with secrets it gets an address on this computer (`relay.rs`), and our own requests behind it send them only where they belong — cost if wrong: `relay.rs`
- a direct download is called `remotarium-….part` until it is complete, where the remote can rename files; elsewhere it has its name from the start, because such services show no file before all of it is there — cost if wrong: one more request for each
- the folder of a torrent keeps its name at the destination when the upload is tried again, so that it isn't split over two — cost if wrong: `Download::target`
- shared torrents don't take a place in the queue and end after a day, whatever the ratio — cost if wrong: one number in `aria2.rs`
- cookies, passwords and own headers stay in memory only; after a restart the download asks for them — cost if wrong: people paste them twice
- a page (`text/html`) in place of a file is never saved; it leads to the form for sign-ins — cost if wrong: people who want a web page can't get it this way
- nothing on the remote is replaced: a name that is taken becomes "name (2)" — cost if wrong: two copies
- links to more than one site can't share cookies or a sign-in — cost if wrong: two forms in place of one
- torrents aren't shared unless people choose to; the form says that others see the internet address, and that a proxy doesn't hide it — cost if wrong: none
- aria2 1.37.0 can be crashed by a prepared torrent (CVE-2026-71832) and there is no newer version; a crash restarts it and sets aside the download that was running — cost if wrong: `Download::crashed`
- the app fetches aria2 on Windows only, as there is no official build for other systems — cost if wrong: one command to type
- `X.aria2` beside `X` means that parts are missing, so nothing is uploaded while there is one — cost if wrong: none

## The preview

- mpv is loaded as a library, so people without it lose only films, music and new kinds of photos. It plays in a second copy of this program (`peek/player.rs`): mpv 0.42 ends its whole process when it finds a mistake in itself, and an ordinary 4K film made it do that. The app itself loads it only to ask for its version — cost if wrong: about half a core more for 4K with 60 pictures a second, as each picture goes through a pipe
- mpv draws with its older scaler (`sws-allow-zimg=no`), because the newer one was at fault above: at some sizes of the window it asked for an odd number of columns. Films use the bilinear filter, which is as fast as before — cost if wrong: two options in `mpv.rs`, and `a_large_film_is_drawn_in_every_size`
- a start of the app waits up to 15 seconds for another one that is quitting — cost if wrong: `QUITTING` in `instance.rs`
- films are decoded on the processor only (`hwdec=no`). In the trial a damaged film stopped the driver of the graphics card — cost if wrong: more work for the processor, about three quarters of one core for 1080p and up to 4 cores for 4K with 60 pictures a second
- mpv draws into memory and the app shows that as a texture, so it needs nothing from the graphics card and stays inside the rounded window — cost if wrong: `mpv.rs`
- mpv gets our own rclone server as its proxy, because a proxy of the system would otherwise be told the secret address, and nothing would play — cost if wrong: one option
- mpv reads no settings, scripts or playlists and opens only the one address it was given, and no ports for a broadcast that a file describes — cost if wrong: `NEEDED` in `mpv.rs`
- pictures and PDFs are read by a second copy of this program with a limit of 1 GB and 20 seconds, because a tiny file can ask for more memory than there is, and Rust ends a program that doesn't get it — cost if wrong: about 0.1 seconds for each picture; `peek/worker.rs`
- a folder that only the preview looked at stops being served when the preview closes, because a mounted drive of the same folder can't tell whether uploads wait while it is — cost if wrong: opening it again takes a moment longer
- on Windows mpv comes from its own release, with a fixed checksum, into the app's folder, and is never searched for elsewhere; other systems have it in their package manager — cost if wrong: a new version needs a new checksum
- HEIC needs mpv 0.42, since older versions show one tile of the photo. They say so in place of showing it — cost if wrong: `Mpv::joins_tiles`
- the turn of a HEIC photo is read by ourselves, because mpv leaves it out — cost if wrong: `peek::heif_turn`
- a file is loaded once the cursor rests on it for 150 ms, so that holding an arrow doesn't fetch everything — cost if wrong: one number
- photos and PDFs over 100 MB aren't loaded, and of a text only the first 256 KB — cost if wrong: two numbers in `peek.rs`
- hiding the window closes the preview, as nobody could stop its sound — cost if wrong: one line in `leaving.rs`
- pictures of the preview go to the graphics chip in a batch of their own. Sent together with new letters and icons, the Iris Xe driver from June 2023 left blocks in the film's colors around them, in 9 of 12 starts — cost if wrong: `canvas.rs`

## Movement

- movement follows springs (`motion.rs`), not fixed times, so that anything can turn around halfway and keep its speed. Only what a person throws goes a little too far — cost if wrong: four springs at the top of that file
- the mark in the sidebar slides over the entries and shows those below it in its own colors — cost if wrong: `shell.rs`
- pages come from the side where they are in the sidebar, folders from the right when going in and from the left when going back; the old contents fade out as drawn shapes that nobody can click, so nothing waits for a movement — cost if wrong: `motion::swap`
- a new folder shows its loading picture only after a moment, and the old contents stay up to 0.16 seconds, because most folders open faster than that and would flicker — cost if wrong: two numbers
- a dragged file becomes a card that says what a drop would do. Dropped on nothing, it flies back to its row — cost if wrong: `carry.rs`
- the loading pictures are drawn as shapes, one kind for each sort of waiting: blades for folders, a swirl for the preview, dots for rclone, ticks for counting, arrows for comparing, and a ring in buttons — cost if wrong: `loader.rs`
- "Calm" lets things fade in their place. It is chosen by itself if the system asks for less movement — cost if wrong: one setting
- nothing is drawn while nothing moves, so an open window at rest needs no processor time — cost if wrong: `pages_and_dialogs_come_to_rest`
- tests see everything at its end at once, so pictures of the app don't depend on time — cost if wrong: `Level::Still`
- messages that say something went wrong have a red picture, and all others a blue one; the list behind the bell keeps the last 20 of this session until "Clear all" — cost if wrong: `messages.rs`
- each file of tests draws in one test only, because the drawing program of Windows (WARP) crashes if two draw at once — cost if wrong: tests that end by chance

## On a server

- the program for servers runs the same interface without a window and sends finished drawings to the app of a paired device, so no screen is written twice — cost if wrong: each click makes one trip over the network
- it is a program of its own (`remotarium-cli`), because the app has no console on Windows and a code could not be shown — cost if wrong: one more file in the packages
- there is no web access; only the Remotarium app connects, after pairing with a code that works once, for 10 minutes — cost if wrong: a second way in would need its own drawing program
- QUIC and not WebRTC: at home both take the same direct way, and WebRTC needs a meeting server for anything else — cost if wrong: `link/` is the only place that knows how data travels
- it answers private addresses only — cost if wrong: people without a VPN can't use it on the way
- everything is kept on the server, and a device keeps only the server's name, address and key, so nothing is set up twice — cost if wrong: none
- it is shown in the window of the app instead of in one of its own, and stays connected after going back, so files on their way arrive — cost if wrong: two computers can't be seen side by side
- the drives of the person's computer are served by rclone (SFTP, this computer only, with a password) and led through the connection to a port on the server, where they are an ordinary remote. So copies, syncs and schedules need nothing new — cost if wrong: `remote/drives.rs`
- only the person at the computer can allow that, in a dialog that the server can't draw or click, and the server can only ask after a click — cost if wrong: a server could read a whole computer
- one device sees it at a time, and the newest wins — cost if wrong: two windows would need two states of the interface
- passwords are in a file that only the service can read, because servers have no store for them — cost if wrong: an administrator there can read them, who could anyway
- on Linux the unit has no `NoNewPrivileges`, because mounting needs `fusermount3`, which becomes root for a moment — cost if wrong: one line
- mounts are open to the group `remotarium` on Linux. On Windows all users can read them, but only the service can change them. For that, `service install` adds `user_allow_other` to `/etc/fuse.conf` — cost if wrong: files there are only for the service
- on Windows they are folders and not letters, since letters of a service are invisible to others — cost if wrong: `mounts_for_all`
- on macOS the service runs as the user who installs it, never as root — cost if wrong: `--user`
- a command that would delete or replace files asks in the terminal. Without a terminal it changes nothing and says so; only a sync with a schedule then asks in the app — cost if wrong: scripts need a schedule or the app for such syncs
