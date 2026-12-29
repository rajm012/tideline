#![windows_subsystem = "windows"]
//! Tideline: a small internet monitor for Windows.
mod autostart;
mod dates;
mod net;
mod paint;
mod probe;
mod store;
mod ui;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{atomic::Ordering, Arc};
use std::time::Instant;
use store::{Bytes, Store};
use ui::Button;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW: u32 = WM_APP + 2;
const T_SAMPLE: usize = 1;
const T_FRAME: usize = 2;
const M_OPEN: usize = 1;
const M_WIDGET: usize = 2;
const M_AUTOSTART: usize = 3;
const M_FOLDER: usize = 4;
const M_QUIT: usize = 5;
const MAIN_CLASS: PCWSTR = w!("TidelineMain");
const WIDGET_CLASS: PCWSTR = w!("TidelineWidget");
const SAVE_EVERY: u32 = 30;

struct App {
    kit: paint::Kit,
    main: HWND,
    float: HWND,
    main_target: Option<paint::Target>,
    float_target: Option<paint::Target>,
    store: Store,
    tracker: net::Tracker,
    probe: Arc<probe::Shared>,
    info: probe::Info,
    history: VecDeque<(f32, f32)>,
    now: (f64, f64),
    peak: f64,
    adapter: String,
    ip: String,
    ip_for: u64,
    link_bps: u64,
    sampled: Option<Instant>,
    ticks: u32,
    zoom: f32,
    motion: bool,
    dark: bool,
    autostart: bool,
    focus: Option<usize>,
    /// Skip every other frame while another window has the focus.
    skip: bool,
    tip: String,
    import_day: Option<i32>,
    /// Cursor and window position when the widget was grabbed; and whether it moved.
    drag: Option<(POINT, RECT, bool)>,
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// Runs `f` on the app state. Windows calls back into our window procedures
/// from inside many API calls, so those calls must happen outside `f`; if one
/// slips through, the nested message is skipped instead of crashing.
fn app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

fn system_dark() -> bool {
    let (mut v, mut len) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut len),
        );
    }
    v == 0
}

fn animations_on() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), Default::default());
    }
    on.as_bool()
}

fn work_area(near: HWND) -> RECT {
    let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromWindow(near, MONITOR_DEFAULTTONEAREST), &mut m);
    }
    m.rcWork
}

/// Display scale, reduced if the window would not fit on a small screen.
fn scale_of(hwnd: HWND, height: f32) -> f32 {
    let work = work_area(hwnd);
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
    dpi.min((work.bottom - work.top) as f32 / (height + 16.0))
}

fn client(hwnd: HWND) -> (i32, i32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    (r.right.max(1), r.bottom.max(1))
}

/// Mouse position in logical pixels, if it is over this window.
fn mouse_over(hwnd: HWND, scale: f32) -> Option<(f32, f32)> {
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p).ok()?;
        if WindowFromPoint(p) != hwnd {
            return None;
        }
        let _ = ScreenToClient(hwnd, &mut p);
        Some((p.x as f32 / scale, p.y as f32 / scale))
    }
}

impl App {
    fn theme(&self) -> &'static ui::Theme {
        let dark = match self.store.settings.theme.as_str() {
            "dark" => true,
            "light" => false,
            _ => self.dark,
        };
        if dark { &ui::DARK } else { &ui::LIGHT }
    }

    fn sample(&mut self) {
        let Some(s) = net::snapshot() else { return };
        let first = self.sampled.is_none();
        let elapsed = self.sampled.map_or(1.0, |t| t.elapsed().as_secs_f64()).max(0.05);
        self.sampled = Some(Instant::now());
        let counted: Vec<u64> = s.internet().iter().map(|i| i.luid).collect();
        let used = self.tracker.step(&s.ifaces, &counted, elapsed);
        self.store.add(dates::today(), used);

        // The first step can include traffic from while the app was closed.
        self.now = if first { (0.0, 0.0) } else { (used.0 as f64 / elapsed, used.1 as f64 / elapsed) };
        self.peak = self.peak.max(self.now.0);
        self.history.push_back((self.now.0 as f32, self.now.1 as f32));
        while self.history.len() > ui::SAMPLES + 4 {
            self.history.pop_front();
        }

        match s.primary() {
            Some(i) => {
                if i.luid != self.ip_for || self.ip.is_empty() || self.ticks % 10 == 0 {
                    self.ip = net::local_ip(i.luid).unwrap_or_default();
                    self.ip_for = i.luid;
                }
                self.adapter = i.kind_name().into();
                self.link_bps = i.link_bps;
            }
            None => {
                self.adapter.clear();
                self.ip.clear();
                self.link_bps = 0;
            }
        }

        if let Ok(mut i) = self.probe.info.try_lock() {
            let past = i.history.take();
            self.info = i.clone();
            drop(i);
            if let Some((past, start)) = past.and_then(|p| Some((p, self.import_day.take()?))) {
                // Days before we started, plus today's part before launch.
                past.into_iter().filter(|(d, _)| *d <= start).for_each(|(d, b)| self.store.add(d, b));
                self.save();
            }
        }
        if self.adapter.is_empty() {
            self.info = Default::default();
        }

        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % SAVE_EVERY == 0 {
            self.save();
        }
        if self.ticks % 5 == 0 {
            self.autostart = autostart::enabled();
        }
    }

    fn save(&self) {
        // Until the first-run import lands, leave no state behind, so that
        // quitting early does not lose the import on the next launch.
        if self.import_day.is_none() {
            let _ = self.store.save(&self.tracker.last);
        }
    }

    fn today(&self) -> Bytes {
        self.store.day(dates::today())
    }

    fn paint(&mut self, main: bool) {
        let (hwnd, size) = if main { (self.main, ui::MAIN) } else { (self.float, ui::WIDGET) };
        let (w, h) = client(hwnd);
        let scale = h as f32 / size.1;
        if main {
            let want = ui::target_zoom(&self.history);
            self.zoom += (want - self.zoom) * if self.motion { 0.12 } else { 1.0 };
        }
        let slot = if main { &mut self.main_target } else { &mut self.float_target };
        if slot.is_none() {
            // The widget is small and changes once a second: drawing it on the
            // CPU keeps the graphics driver, and its memory, out of the process.
            *slot = self.kit.target(hwnd, w, h, scale, !main).ok();
        }
        let Some(target) = slot.take() else { return };
        let today = dates::today();
        let v = ui::View {
            theme: self.theme(),
            history: &self.history,
            phase: match self.sampled {
                Some(t) if self.motion => t.elapsed().as_secs_f32().min(1.0),
                _ => 1.0,
            },
            zoom: if main { self.zoom } else { ui::target_zoom(&self.history) },
            now: self.now,
            peak: self.peak,
            bits: self.store.settings.bits,
            autostart: self.autostart,
            widget: self.store.settings.widget,
            info: &self.info,
            adapter: &self.adapter,
            ip: &self.ip,
            link_bps: self.link_bps,
            days: &self.store.days,
            today,
            day: self.store.day(today),
            month: self.store.month(today),
            total: self.store.total(),
            mouse: mouse_over(hwnd, scale),
            focus: self.focus.map(|i| ui::BUTTONS[i].0),
        };
        let mut g = paint::Canvas::begin(&mut self.kit, &target);
        if main { ui::dashboard(&mut g, &v) } else { ui::widget(&mut g, &v) }
        let ok = g.end().is_ok();
        *(if main { &mut self.main_target } else { &mut self.float_target }) = ok.then_some(target);
    }

    fn tray_text(&self) -> String {
        let s = |v| {
            let (n, u) = store::speed(v, self.store.settings.bits);
            format!("{n} {u}")
        };
        let t = self.today();
        let (n, u) = store::size(t.0 + t.1);
        format!("Down {}   Up {}\nToday {n} {u}", s(self.now.0), s(self.now.1))
    }
}

// ---- Tray icon -----------------------------------------------------------

fn tray(hwnd: HWND, action: NOTIFY_ICON_MESSAGE, tip: &str) {
    unsafe {
        let icon = GetModuleHandleW(None)
            .and_then(|m| {
                let (w, h) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
                LoadImageW(Some(m.into()), PCWSTR(1 as _), IMAGE_ICON, w, h, LR_SHARED)
            })
            .map(|h| HICON(h.0))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default();
        let mut d = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon,
            ..Default::default()
        };
        for (slot, ch) in d.szTip[..127].iter_mut().zip(tip.encode_utf16()) {
            *slot = ch;
        }
        let _ = Shell_NotifyIconW(action, &d);
    }
}

fn menu(owner: HWND) {
    let Some((widget, auto)) = app(|a| (a.store.settings.widget, a.autostart)) else { return };
    let tick = |on: bool| if on { MF_STRING | MF_CHECKED } else { MF_STRING };
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(m, MF_STRING, M_OPEN, w!("Open Tideline"));
        let _ = AppendMenuW(m, tick(widget), M_WIDGET, w!("Floating widget"));
        let _ = AppendMenuW(m, tick(auto), M_AUTOSTART, w!("Start with Windows"));
        let _ = AppendMenuW(m, MF_STRING, M_FOLDER, w!("Open usage data folder"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, M_QUIT, w!("Quit"));
        let _ = SetMenuDefaultItem(m, M_OPEN as u32, 0);
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(owner);
        let pick = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, owner, None);
        let _ = DestroyMenu(m);
        match pick.0 as usize {
            M_OPEN => show_main(),
            M_WIDGET => press(Button::Widget),
            M_AUTOSTART => press(Button::Autostart),
            M_FOLDER => {
                if let Some(dir) = app(|a| HSTRING::from(a.store.dir.as_path())) {
                    ShellExecuteW(None, w!("open"), &dir, None, None, SW_SHOWNORMAL);
                }
            }
            M_QUIT => {
                if let Some(main) = app(|a| a.main) {
                    let _ = DestroyWindow(main);
                }
            }
            _ => {}
        }
    }
}

// ---- Showing, placing and closing ----------------------------------------

/// Sizes a window for its monitor and keeps it fully on screen.
fn place(hwnd: HWND, size: (f32, f32), pos: Option<(i32, i32)>, corner: bool) {
    unsafe {
        if let Some((x, y)) = pos {
            let _ = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let scale = scale_of(hwnd, size.1);
        let (w, h) = ((size.0 * scale).round() as i32, (size.1 * scale).round() as i32);
        let a = work_area(hwnd);
        let gap = (12.0 * scale) as i32;
        let (x, y) = pos.unwrap_or(if corner {
            (a.right - w - gap, a.bottom - h - gap)
        } else {
            ((a.left + a.right - w) / 2, (a.top + a.bottom - h) / 2)
        });
        let x = x.min(a.right - w).max(a.left);
        let y = y.min(a.bottom - h).max(a.top);
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

fn show_main() {
    let Some((hwnd, pos, motion)) = app(|a| {
        a.motion = animations_on();
        a.dark = system_dark();
        a.probe.watching.store(true, Ordering::Relaxed);
        a.focus = None;
        (a.main, a.store.settings.main_pos, a.motion)
    }) else {
        return;
    };
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            place(hwnd, ui::MAIN, pos, false);
        }
        let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
        // 30 frames a second while visible; a calm 4 when animations are off in Windows.
        SetTimer(Some(hwnd), T_FRAME, if motion { 33 } else { 250 }, None);
    }
}

/// The dashboard is out of sight: stop drawing and free its graphics memory.
fn rest() {
    if let Some(hwnd) = app(|a| {
        a.probe.watching.store(false, Ordering::Relaxed);
        a.main_target = None;
        a.main
    }) {
        unsafe {
            let _ = KillTimer(Some(hwnd), T_FRAME);
        }
    }
}

fn hide_main() {
    if let Some(hwnd) = app(|a| a.main) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        rest();
    }
}

fn show_widget() {
    if let Some((hwnd, on, pos)) = app(|a| (a.float, a.store.settings.widget, a.store.settings.widget_pos)) {
        unsafe {
            if on {
                place(hwnd, ui::WIDGET, pos, true);
            }
            let _ = ShowWindow(hwnd, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

fn press(b: Button) {
    match b {
        Button::Close => hide_main(),
        Button::Minimise => {
            if let Some(h) = app(|a| a.main) {
                unsafe {
                    let _ = ShowWindow(h, SW_MINIMIZE);
                }
                rest();
            }
        }
        Button::Widget => {
            app(|a| {
                a.store.settings.widget ^= true;
                a.save();
            });
            show_widget();
        }
        Button::Autostart => {
            app(|a| {
                autostart::set(!a.autostart);
                a.autostart = autostart::enabled();
            });
        }
        Button::Units => {
            app(|a| {
                a.store.settings.bits ^= true;
                a.save();
            });
        }
    }
}

// ---- Window procedures ---------------------------------------------------

fn point(l: LPARAM) -> (i32, i32) {
    (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32)
}

fn logical(hwnd: HWND, p: (i32, i32), height: f32) -> (f32, f32) {
    let s = client(hwnd).1 as f32 / height;
    (p.0 as f32 / s, p.1 as f32 / s)
}

extern "system" fn main_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    thread_local!(static TASKBAR: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    unsafe {
        match msg {
            WM_TIMER if w.0 == T_SAMPLE => {
                let update = app(|a| {
                    a.sample();
                    let tip = a.tray_text();
                    let changed = tip != a.tip;
                    a.tip = tip.clone();
                    (a.float, changed.then_some(tip))
                });
                if let Some((float, tip)) = update {
                    if let Some(tip) = tip {
                        tray(hwnd, NIM_MODIFY, &tip);
                    }
                    let _ = InvalidateRect(Some(float), None, false);
                }
            }
            WM_TIMER if GetForegroundWindow() != hwnd && app(|a| { a.skip = !a.skip; a.skip }) == Some(true) => {}
            WM_TIMER | WM_MOUSEMOVE => {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            WM_PAINT => {
                app(|a| a.paint(true));
                let _ = ValidateRect(Some(hwnd), None);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCHITTEST => {
                let (x, y) = point(l);
                let mut p = POINT { x, y };
                let _ = ScreenToClient(hwnd, &mut p);
                let p = logical(hwnd, (p.x, p.y), ui::MAIN.1);
                let bar = p.1 < ui::TITLE_H && ui::button_at(p).is_none();
                return LRESULT(if bar { HTCAPTION } else { HTCLIENT } as isize);
            }
            WM_LBUTTONUP => {
                if let Some(b) = ui::button_at(logical(hwnd, point(l), ui::MAIN.1)) {
                    app(|a| a.focus = None);
                    press(b);
                }
            }
            WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
                VK_ESCAPE => hide_main(),
                VK_TAB => {
                    let back = GetKeyState(VK_SHIFT.0 as i32) < 0;
                    let n = ui::BUTTONS.len();
                    app(|a| {
                        a.focus = Some(match a.focus {
                            None => if back { n - 1 } else { 0 },
                            Some(i) => (i + if back { n - 1 } else { 1 }) % n,
                        })
                    });
                }
                VK_RETURN | VK_SPACE => {
                    if let Some(i) = app(|a| a.focus).flatten() {
                        press(ui::BUTTONS[i].0);
                    }
                }
                _ => {}
            },
            WM_EXITSIZEMOVE => {
                let mut r = RECT::default();
                let _ = GetWindowRect(hwnd, &mut r);
                app(|a| a.store.settings.main_pos = Some((r.left, r.top)));
            }
            WM_SIZE => {
                app(|a| a.main_target = None);
                if w.0 == SIZE_MINIMIZED as usize {
                    rest();
                } else if w.0 == SIZE_RESTORED as usize && IsWindowVisible(hwnd).as_bool() {
                    // Restored from the taskbar
                    let motion = app(|a| {
                        a.probe.watching.store(true, Ordering::Relaxed);
                        a.motion
                    });
                    SetTimer(Some(hwnd), T_FRAME, if motion.unwrap_or(true) { 33 } else { 250 }, None);
                }
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                place(hwnd, ui::MAIN, Some((r.left, r.top)), false);
            }
            WM_DISPLAYCHANGE => show_widget(),
            WM_SETTINGCHANGE => {
                app(|a| {
                    a.dark = system_dark();
                    a.motion = animations_on();
                });
            }
            WM_POWERBROADCAST => {
                app(|a| a.save());
                return LRESULT(1);
            }
            WM_ENDSESSION => {
                app(|a| a.save());
            }
            WM_CLOSE => hide_main(),
            WM_SHOW => show_main(),
            WM_TRAY => match l.0 as u32 {
                WM_LBUTTONUP => {
                    if IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                        hide_main()
                    } else {
                        show_main()
                    }
                }
                WM_RBUTTONUP => menu(hwnd),
                _ => {}
            },
            WM_DESTROY => {
                app(|a| {
                    a.sample();
                    a.save();
                });
                tray(hwnd, NIM_DELETE, "");
                PostQuitMessage(0);
            }
            m if m == TASKBAR.with(|t| *t) => {
                // Explorer restarted, or started after us at sign-in
                let tip = app(|a| a.tip.clone()).unwrap_or_default();
                tray(hwnd, NIM_ADD, &tip);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

extern "system" fn widget_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                app(|a| a.paint(false));
                let _ = ValidateRect(Some(hwnd), None);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN => {
                let (mut p, mut r) = (POINT::default(), RECT::default());
                let _ = GetCursorPos(&mut p);
                let _ = GetWindowRect(hwnd, &mut r);
                app(|a| a.drag = Some((p, r, false)));
                SetCapture(hwnd);
            }
            WM_MOUSEMOVE => {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let to = app(|a| {
                    let (from, r, moved) = a.drag.as_mut()?;
                    let (dx, dy) = (p.x - from.x, p.y - from.y);
                    *moved |= dx.abs() + dy.abs() > 6;
                    moved.then_some((r.left + dx, r.top + dy))
                })
                .flatten();
                if let Some((x, y)) = to {
                    let _ = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
            WM_LBUTTONUP => {
                let drag = app(|a| a.drag.take()).flatten();
                let _ = ReleaseCapture();
                match drag {
                    Some((_, _, true)) => {
                        let mut r = RECT::default();
                        let _ = GetWindowRect(hwnd, &mut r);
                        place(hwnd, ui::WIDGET, Some((r.left, r.top)), true);
                        let _ = GetWindowRect(hwnd, &mut r);
                        app(|a| {
                            a.store.settings.widget_pos = Some((r.left, r.top));
                            a.save();
                        });
                    }
                    Some(_) => show_main(),
                    None => {}
                }
            }
            WM_CAPTURECHANGED => {
                app(|a| a.drag = None);
            }
            WM_RBUTTONUP => menu(hwnd),
            WM_SIZE => {
                app(|a| a.float_target = None);
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let held = app(|a| a.drag.is_some()).unwrap_or(false);
                if !held {
                    place(hwnd, ui::WIDGET, Some((r.left, r.top)), true);
                }
            }
            WM_CLOSE => {}
            WM_MOUSELEAVE => {}
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

fn round_corners(hwnd: HWND) {
    let pref = DWMWCP_ROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, 4);
    }
}

fn main() -> Result<()> {
    let quiet = std::env::args().any(|a| a == "--tray");
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // One copy only: a second launch just opens the first one's window.
        let _one = CreateMutexW(None, false, w!("Local\\TidelineSingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let (false, Ok(h)) = (quiet, FindWindowW(MAIN_CLASS, None)) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(Some(h), WM_SHOW, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }

        let module = GetModuleHandleW(None)?;
        let icon = LoadIconW(Some(module.into()), PCWSTR(1 as _)).unwrap_or_default();
        for (name, proc) in [
            (MAIN_CLASS, main_proc as unsafe extern "system" fn(_, _, _, _) -> _),
            (WIDGET_CLASS, widget_proc as _),
        ] {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hIcon: icon,
                lpszClassName: name,
                ..Default::default()
            });
        }
        let new = |ex, class, style| CreateWindowExW(ex, class, w!("Tideline"), style, 0, 0, 10, 10, None, None, Some(module.into()), None);
        let main = new(WS_EX_APPWINDOW, MAIN_CLASS, WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU)?;
        let float = new(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, WIDGET_CLASS, WS_POPUP)?;
        round_corners(main);
        round_corners(float);

        let sandbox = std::env::var_os("TIDELINE_DATA").is_some();
        let (store, counters) = Store::load(store::data_dir());
        let first_run = store.settings.first_run;
        if first_run && !sandbox {
            autostart::set(true);
        } else if !sandbox {
            autostart::repair();
        }
        let import = first_run && store.days.is_empty();
        let mut state = App {
            kit: paint::Kit::new()?,
            main,
            float,
            main_target: None,
            float_target: None,
            tracker: net::Tracker::new(counters),
            probe: probe::spawn(import),
            info: Default::default(),
            history: VecDeque::new(),
            now: (0.0, 0.0),
            peak: 0.0,
            adapter: String::new(),
            ip: String::new(),
            ip_for: 0,
            link_bps: 0,
            sampled: None,
            ticks: 0,
            zoom: 0.0,
            motion: animations_on(),
            dark: system_dark(),
            autostart: autostart::enabled(),
            focus: None,
            skip: false,
            tip: String::new(),
            import_day: import.then(dates::today),
            drag: None,
            store,
        };
        state.sample();
        state.zoom = ui::target_zoom(&state.history);
        state.tip = state.tray_text();
        let tip = state.tip.clone();
        APP.with(|a| *a.borrow_mut() = Some(state));

        tray(main, NIM_ADD, &tip);
        SetTimer(Some(main), T_SAMPLE, 1000, None);
        show_widget();
        if !quiet {
            show_main();
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
