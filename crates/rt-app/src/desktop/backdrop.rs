//! What Windows has to do for windows without a background: let the wallpaper through, blur it,
//! keep them behind others, and tell how bright it is around them.

/// What a window should be like.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Want {
    /// In pixels.
    pub size: [i32; 2],
    pub radius: f32,
    pub blur: bool,
    pub level: Level,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Behind all other windows, and never in front by a click.
    Bottom,
    Top,
    /// On top, and gets the keyboard.
    Menu,
}

/// Where a window of this size goes so that all of it is on a screen.
/// `area` is the part of the screen that programs may use: left, top, right, bottom.
pub fn inside(at: [i32; 2], size: [i32; 2], area: [i32; 4]) -> [i32; 2] {
    let fit = |i: usize| {
        let last = area[i + 2] - size[i];
        at[i].min(last).max(area[i])
    };
    [fit(0), fit(1)]
}

#[cfg(windows)]
mod system {
    use super::*;
    use crate::widget::look::light;
    use std::{
        cell::RefCell,
        collections::{HashMap, hash_map::Entry},
    };
    use windows::{
        System::DispatcherQueueController,
        UI::Composition::{
            CompositionBackdropBrush, Compositor, Desktop::DesktopWindowTarget, SpriteVisual,
        },
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
            Graphics::{
                Dwm::{
                    DWMNCRP_DISABLED, DWMWA_CLOAK, DWMWA_NCRENDERING_POLICY,
                    DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute,
                },
                Gdi::{
                    BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, BitBlt, CreateCompatibleDC,
                    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, FillRect, GetDC,
                    GetMonitorInfoW, GetStockObject, GetWindowDC, HBRUSH, HGDIOBJ,
                    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
                    MonitorFromPoint, MonitorFromRect, MonitorFromWindow, ReleaseDC, SRCCOPY,
                    SelectObject,
                },
            },
            System::{
                Threading::GetCurrentThreadId,
                WinRT::{
                    Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
                    DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
                },
            },
            UI::Input::KeyboardAndMouse::{
                GetAsyncKeyState, ReleaseCapture, VIRTUAL_KEY, VK_LBUTTON, VK_RBUTTON,
            },
            UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            UI::WindowsAndMessaging::{
                EnumThreadWindows, GW_HWNDLAST, GW_HWNDPREV, GWL_EXSTYLE, GWL_STYLE, GetCursorPos,
                GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, HTCAPTION,
                HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible,
                PostMessageW, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
                WM_EXITSIZEMOVE, WM_LBUTTONUP, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY,
                WM_NCLBUTTONDOWN, WM_NCPAINT, WM_STYLECHANGING, WS_CAPTION, WS_EX_APPWINDOW,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
                WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
            },
        },
        core::{BOOL, Interface, Result},
    };
    use windows_numerics::Vector2;

    /// The system's blur, in the shape of the window. Goes with the window.
    struct Blur {
        sprite: SpriteVisual,
        brush: CompositionBackdropBrush,
        _target: DesktopWindowTarget,
    }

    impl Blur {
        fn new(composer: &Compositor, h: HWND) -> Result<Self> {
            // Only Windows 11 lets other programs' windows through.
            set(h, DWMWA_USE_HOSTBACKDROPBRUSH, BOOL::from(true))?;
            let desktop: ICompositorDesktopInterop = composer.cast()?;
            // SAFETY: the window is ours. What we draw is above this.
            let target = unsafe { desktop.CreateDesktopWindowTarget(h, false) }?;
            let sprite = composer.CreateSpriteVisual()?;
            target.SetRoot(&sprite)?;
            Ok(Self {
                sprite,
                brush: composer.CreateHostBackdropBrush()?,
                _target: target,
            })
        }
    }

    #[derive(Default)]
    struct Known {
        /// The system needs one for each thread that uses it.
        queue: Option<DispatcherQueueController>,
        composer: Option<Compositor>,
        blurs: HashMap<isize, Blur>,
        /// What was done, and how often it still has to be done.
        wants: HashMap<isize, (Want, u8)>,
        /// This system has no such blur.
        no_blur: bool,
    }

    thread_local! {
        static KNOWN: RefCell<Known> = RefCell::default();
    }

    /// One of our windows on this thread.
    #[derive(Clone, Copy)]
    pub struct Window(HWND);

    struct Search<'a> {
        title: &'a str,
        found: Option<HWND>,
    }

    unsafe extern "system" fn look(h: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `find` passes its own search, and waits for this to end.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let mut text = [0; 64];
        // SAFETY: the buffer knows its length.
        let n = unsafe { GetWindowTextW(h, &mut text) } as usize;
        if String::from_utf16_lossy(&text[..n]) == search.title {
            search.found = Some(h);
        }
        search.found.is_none().into()
    }

    pub fn find(title: &str) -> Option<Window> {
        let mut search = Search { title, found: None };
        // SAFETY: `look` gets a pointer to `search`, which outlives the call.
        unsafe {
            let search = LPARAM(&raw mut search as isize);
            let _ = EnumThreadWindows(GetCurrentThreadId(), Some(look), search);
        }
        search.found.map(Window)
    }

    fn set<T>(
        h: HWND,
        what: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE,
        to: T,
    ) -> Result<()> {
        // SAFETY: the pointer and the size are those of `to`.
        unsafe { DwmSetWindowAttribute(h, what, (&raw const to).cast(), size_of::<T>() as u32) }
    }

    /// Everything that makes the system draw something around a window.
    const FRAME: u32 =
        WS_CAPTION.0 | WS_THICKFRAME.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0;
    /// Told to a window that should draw its title bar. The system has no names for them.
    const DRAW_CAPTION: u32 = 0xAE;
    const DRAW_FRAME: u32 = 0xAF;

    /// Listens before the window itself, and keeps any frame away from it. Otherwise a title bar
    /// would show through the glass whenever the window is told about its focus.
    unsafe extern "system" fn frameless(
        h: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        // SAFETY: the system calls this with what belongs to the message.
        unsafe {
            match message {
                WM_NCPAINT | DRAW_CAPTION | DRAW_FRAME => return LRESULT(0),
                // All of the window is ours, without a line at the top.
                WM_NCCALCSIZE if w.0 != 0 => return LRESULT(0),
                // This way it draws nothing.
                WM_NCACTIVATE => return DefSubclassProc(h, message, w, LPARAM(-1)),
                WM_STYLECHANGING if w.0 as i32 == GWL_STYLE.0 => {
                    let style = &mut *(l.0 as *mut STYLESTRUCT);
                    style.styleNew = style.styleNew & !FRAME | WS_POPUP.0;
                }
                // The system kept the end of the drag for itself.
                WM_EXITSIZEMOVE => {
                    let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), LPARAM(0));
                }
                WM_NCDESTROY => {
                    let _ = RemoveWindowSubclass(h, Some(frameless), id);
                }
                _ => {}
            }
            DefSubclassProc(h, message, w, l)
        }
    }

    impl Window {
        pub fn rect(self) -> Option<[i32; 4]> {
            let mut r = RECT::default();
            // SAFETY: `r` is ours. A window that is gone gives an error.
            unsafe { GetWindowRect(self.0, &mut r) }.ok()?;
            Some([r.left, r.top, r.right, r.bottom])
        }

        pub fn corner(self) -> Option<[i32; 2]> {
            self.rect().map(|r| [r[0], r[1]])
        }

        /// Moves it to a place, or near it if that is not on a screen.
        pub fn place(self, at: Option<[i32; 2]>, size: [i32; 2]) {
            let [x, y] = start(at, size);
            if self.corner() == Some([x, y]) {
                return;
            }
            let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            // SAFETY: only takes numbers.
            let _ = unsafe { SetWindowPos(self.0, None, x, y, 0, 0, how) };
        }

        /// Makes it as wanted. Cheap if it is already. Returns whether it has to be done again
        /// soon.
        pub fn arrange(self, want: Want) -> bool {
            /// The system draws a title bar a little after the window appears.
            const AGAIN: u8 = 6;
            let h = self.0;
            let key = h.0 as isize;
            // SAFETY: the function lives as long as the program. Doing it again changes nothing.
            let _ = unsafe { SetWindowSubclass(h, Some(frameless), 1, 0) };
            let changed = self.style(want.level);
            let again = KNOWN.with_borrow_mut(|k| {
                if !changed
                    && let Some((old, again)) = k.wants.get_mut(&key)
                    && *old == want
                {
                    *again = again.saturating_sub(1);
                    return *again;
                }
                // SAFETY: only asks about a number.
                let gone = |h: &isize| unsafe { !IsWindow(Some(HWND(*h as _))).as_bool() };
                k.wants.retain(|h, _| !gone(h));
                k.blurs.retain(|h, _| !gone(h));
                k.wants.insert(key, (want, AGAIN));
                AGAIN
            });
            if again == 0 {
                return false;
            }
            if again == AGAIN {
                // No shadow and corners of the system's, which would not fit ours.
                let _ = set(h, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED);
                KNOWN.with_borrow_mut(|k| k.no_blur = k.no_blur || k.blur(h, want).is_err());
            }
            // Below everything is a surface that is white at first. Black is clear there.
            // SAFETY: the device context is released, and the brush belongs to the system.
            unsafe {
                let dc = GetWindowDC(Some(h));
                let all = RECT {
                    left: 0,
                    top: 0,
                    right: want.size[0] + 2,
                    bottom: want.size[1] + 2,
                };
                FillRect(dc, &all, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                ReleaseDC(Some(h), dc);
            }
            true
        }

        /// Returns whether something had to be changed.
        fn style(self, level: Level) -> bool {
            let h = self.0;
            // SAFETY: these only take and give numbers.
            unsafe {
                let (old, old_more) = (
                    GetWindowLongPtrW(h, GWL_STYLE),
                    GetWindowLongPtrW(h, GWL_EXSTYLE),
                );
                let new = old & !(FRAME as isize) | WS_POPUP.0 as isize;
                let mut more = old_more & !(WS_EX_APPWINDOW.0 as isize);
                more |= WS_EX_TOOLWINDOW.0 as isize;
                if level != Level::Menu {
                    // A click must not take the keyboard away from someone's work.
                    more |= WS_EX_NOACTIVATE.0 as isize;
                }
                let is_top = more & WS_EX_TOPMOST.0 as isize != 0;
                let changed = (new, more) != (old, old_more);
                if changed {
                    SetWindowLongPtrW(h, GWL_STYLE, new);
                    SetWindowLongPtrW(h, GWL_EXSTYLE, more);
                }
                let after = match level {
                    Level::Bottom => HWND_NOTOPMOST,
                    _ => HWND_TOPMOST,
                };
                if changed || is_top != (level != Level::Bottom) {
                    let how = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED;
                    let _ = SetWindowPos(h, Some(after), 0, 0, 0, 0, how);
                }
                changed
            }
        }

        pub fn focus(self) {
            // SAFETY: only takes a number.
            let _ = unsafe { SetForegroundWindow(self.0) };
        }

        /// Lets the mouse move it until the button is released. `ViewportCommand::StartDrag`
        /// only does that for the window with the keyboard, which this one never takes.
        pub fn drag(self) {
            let (at, held) = mouse();
            if !held {
                // Otherwise it would stick to the mouse until the next click.
                return;
            }
            let place = (at.y as u16 as usize) << 16 | at.x as u16 as usize;
            // SAFETY: these only take numbers.
            unsafe {
                let _ = ReleaseCapture();
                let bar = WPARAM(HTCAPTION as usize);
                let _ = PostMessageW(Some(self.0), WM_NCLBUTTONDOWN, bar, LPARAM(place as isize));
            }
        }

        /// A mouse button is held down somewhere outside this window.
        pub fn pressed_elsewhere(self) -> bool {
            let (at, held) = mouse();
            let over = self
                .rect()
                .is_some_and(|[l, t, r, b]| (l..r).contains(&at.x) && (t..b).contains(&at.y));
            held && !over
        }

        /// Behind all others, but above the desktop. Some programs have a window over the whole
        /// desktop that nobody should notice, and it must not cover this one.
        pub fn lower(self) {
            // SAFETY: these take and give numbers, and a window that is gone gives an error.
            unsafe {
                let mut over = GetWindow(self.0, GW_HWNDLAST).unwrap_or_default();
                let mut last = HWND::default();
                while !over.is_invalid() && (over == self.0 || is_desktop(over)) {
                    if over != self.0 {
                        last = over;
                    }
                    over = GetWindow(over, GW_HWNDPREV).unwrap_or_default();
                }
                let above = match last.is_invalid() {
                    true => HWND_BOTTOM,
                    false => GetWindow(last, GW_HWNDPREV).unwrap_or(HWND_BOTTOM),
                };
                if above == self.0 {
                    return;
                }
                let how = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                let _ = SetWindowPos(self.0, Some(above), 0, 0, 0, 0, how);
            }
        }

        /// How much light there is around it, from 0 to 1. What is right behind it can't be
        /// seen without hiding it from everyone's screenshots.
        pub fn light(self) -> Option<f32> {
            const WIDE: i32 = 12;
            let [l, t, r, b] = self.rect()?;
            let strips = [
                [l, t - WIDE, r - l, WIDE],
                [l, b, r - l, WIDE],
                [l - WIDE, t, WIDE, b - t],
                [r, t, WIDE, b - t],
            ];
            let all: Vec<_> = strips.into_iter().filter_map(average).collect();
            let n: f32 = all.iter().map(|a| a.1).sum();
            (n > 0.0).then(|| all.iter().map(|(light, n)| light * n).sum::<f32>() / n)
        }
    }

    /// Where the mouse is, and whether one of its buttons is held down.
    fn mouse() -> (POINT, bool) {
        let mut at = POINT::default();
        let down = |key: VIRTUAL_KEY| {
            // SAFETY: only takes a number.
            unsafe { GetAsyncKeyState(key.0.into()) < 0 }
        };
        // SAFETY: `at` is ours.
        let _ = unsafe { GetCursorPos(&mut at) };
        (at, down(VK_LBUTTON) || down(VK_RBUTTON))
    }

    /// Whether a window belongs to the desktop: it can't be seen, or is over a whole screen
    /// without being in the list of open windows.
    unsafe fn is_desktop(h: HWND) -> bool {
        // SAFETY: only takes numbers, and writes to what is ours.
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return true;
            }
            let mut r = RECT::default();
            let mut screen = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetWindowRect(h, &mut r);
            let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            let _ = GetMonitorInfoW(monitor, &mut screen);
            let s = screen.rcMonitor;
            // Some leave out a line, so that Windows doesn't take them for a full screen game.
            let near = |a: i32, b: i32| (a - b).abs() <= 2;
            let covers = (r.left <= s.left || near(r.left, s.left))
                && (r.top <= s.top || near(r.top, s.top))
                && (r.right >= s.right || near(r.right, s.right))
                && (r.bottom >= s.bottom || near(r.bottom, s.bottom));
            let more = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            covers && more & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0
        }
    }

    /// Lets the main window be shown for a moment without anyone seeing it.
    pub fn cloak(on: bool) {
        if let Some(w) = find("Remotarium") {
            let _ = set(w.0, DWMWA_CLOAK, BOOL::from(on));
        }
    }

    impl Known {
        fn blur(&mut self, h: HWND, want: Want) -> Result<()> {
            let key = h.0 as isize;
            if !want.blur && !self.blurs.contains_key(&key) {
                return Ok(());
            }
            if self.queue.is_none() {
                let options = DispatcherQueueOptions {
                    dwSize: size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_NONE,
                };
                // SAFETY: the options are whole, and the queue is kept.
                self.queue = Some(unsafe { CreateDispatcherQueueController(options) }?);
            }
            let composer = match &self.composer {
                Some(c) => c.clone(),
                None => self.composer.insert(Compositor::new()?).clone(),
            };
            let b = match self.blurs.entry(key) {
                Entry::Occupied(b) => b.into_mut(),
                Entry::Vacant(place) => place.insert(Blur::new(&composer, h)?),
            };
            if want.blur {
                b.sprite.SetBrush(&b.brush)?;
            } else {
                b.sprite.SetBrush(None)?;
            }
            let [w, h] = want.size.map(|n| n as f32);
            b.sprite.SetSize(Vector2 { X: w, Y: h })?;
            let r = Vector2 {
                X: want.radius,
                Y: want.radius,
            };
            let shape =
                composer.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, w, h, r, r, r, r)?;
            b.sprite.SetClip(&shape)
        }
    }

    /// Where a window goes. At first it is where most desktops are empty.
    pub fn start(at: Option<[i32; 2]>, size: [i32; 2]) -> [i32; 2] {
        let area = area(at, size);
        let gap = 24;
        let at = at.unwrap_or([area[2] - size[0] - gap, area[1] + gap]);
        inside(at, size, area)
    }

    /// The part of a screen that programs may use.
    fn area(at: Option<[i32; 2]>, size: [i32; 2]) -> [i32; 4] {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: only takes numbers, and `info` says how large it is.
        unsafe {
            let screen = match at {
                Some([x, y]) => {
                    let all = RECT {
                        left: x,
                        top: y,
                        right: x + size[0],
                        bottom: y + size[1],
                    };
                    MonitorFromRect(&all, MONITOR_DEFAULTTONEAREST)
                }
                None => MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY),
            };
            let _ = GetMonitorInfoW(screen, &mut info);
        }
        let r = info.rcWork;
        [r.left, r.top, r.right, r.bottom]
    }

    /// How much light a part of the screen gives, and how many pixels it has.
    fn average([x, y, w, h]: [i32; 4]) -> Option<(f32, f32)> {
        if w <= 0 || h <= 0 {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the picture has `w * h` pixels of 4 bytes, and lives until the end.
        unsafe {
            let screen = GetDC(None);
            let own = CreateCompatibleDC(Some(screen));
            let mut bits = std::ptr::null_mut();
            let picture = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
            let found = picture.ok().and_then(|picture| {
                let old = SelectObject(own, HGDIOBJ(picture.0));
                let copied = BitBlt(own, 0, 0, w, h, Some(screen), x, y, SRCCOPY).is_ok();
                let n = (w * h) as usize;
                let light = (copied && !bits.is_null()).then(|| {
                    let all = std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), n);
                    // Some of them are enough.
                    let some: Vec<_> = all.iter().step_by(7).collect();
                    let sum: f32 = some
                        .iter()
                        .map(|p| light([p[2], p[1], p[0]].map(f32::from)))
                        .sum();
                    (sum / some.len() as f32, n as f32)
                });
                SelectObject(own, old);
                let _ = DeleteObject(HGDIOBJ(picture.0));
                light
            });
            let _ = DeleteDC(own);
            ReleaseDC(None, screen);
            found
        }
    }
}

#[cfg(windows)]
pub use system::{cloak, find, start};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_never_lost_off_the_screen() {
        let screen = [0, 0, 1920, 1040];
        let size = [400, 200];
        for (at, to) in [
            ([100, 100], [100, 100]),
            ([1900, 1000], [1520, 840]),
            ([-3000, 50], [0, 50]),
            ([50, -900], [50, 0]),
        ] {
            assert_eq!(inside(at, size, screen), to);
        }
        // A screen to the left of the main one.
        assert_eq!(inside([-1800, 20], size, [-1920, 0, 0, 1080]), [-1800, 20]);
        // Larger than the screen: its top left can still be reached.
        assert_eq!(inside([5, 5], [3000, 2000], screen), [0, 0]);
    }
}
