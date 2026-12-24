# Tray and hidden window (Windows 11, eframe 0.38.1, tray-icon 0.29.0)

Result: works. Checked with a scripted run and `IsWindowVisible` from another process.

- In `App::logic`, when `close_requested()` and the user has not chosen Quit: send `CancelClose`, then `Visible(false)`.
- Restore: send `Visible(true)` and `Focus`, then `request_repaint()`.
- `logic` still runs while hidden if something calls `request_repaint()`. A background thread kept working throughout.
- Quit: set a flag, send `Close`. The process exited with code 0.
- `MenuEvent::set_event_handler` takes an `Arc` closure; `TrayIconEvent::set_event_handler` takes a plain one.
- `ui` also runs while hidden when repainting, so stop repaint requests for purely visual changes while hidden.

Not checked: clicking the real tray icon (the script called the same restore function), Linux, macOS.
