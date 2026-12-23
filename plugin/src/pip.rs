//! The floating window. It lives on its own thread; VLC's threads reach it by message.
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void};
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWM_CLOAKED_SHELL, DWMWA_CLOAKED, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BLACK_BRUSH, CreateRectRgn, GetMonitorInfoW, GetStockObject, GetWindowRgnBox,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, NULLREGION, ScreenToClient,
    SetWindowRgn,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey,
    UnregisterHotKey, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

use crate::config::Config;
use crate::geometry::{self, Corner};
use crate::vlc;

const ATTACH: u32 = WM_APP;
const DETACH: u32 = WM_APP + 1;
const TOGGLE: u32 = WM_APP + 2;
const REFILL: u32 = WM_APP + 3;

const FRAME_CLASS: PCWSTR = w!("VlcPipFrame");

const TICK: usize = 0;
const TICK_MS: u32 = 100;
const RETRY_HOTKEY: usize = 1;
const RETRY_HOTKEY_MS: u32 = 1000;
/// Longer than the gap between two playlist items.
const NO_VIDEO_MS: u32 = 1500;
const CURSOR_IDLE_MS: u32 = 1500;
const RESIZE_BAND: i32 = 12;

static PIP_WINDOW: OnceLock<usize> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Whether Qt holds its window in fullscreen.
static FULLSCREEN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct Video {
    window: *mut vlc::Window,
    /// Qt's window for the video, and our child of it that VLC draws into.
    qt: HWND,
    frame: HWND,
}

struct Pip {
    video: Cell<Option<Video>>,
    core: Cell<*mut vlc::Object>,
    /// VLC's main window, kept past the end of the video to bring it back.
    main: Cell<HWND>,
    config: Cell<Config>,
    shape: Cell<(i32, i32)>,
    /// Where the window was when the mouse went down, and the edges it grabbed.
    drag: Cell<Option<(RECT, (i32, i32))>>,
    video_seen: Cell<u32>,
    cursor: Cell<(POINT, u32)>,
    wheel: Cell<i32>,
}

thread_local! {
    static PIP: Pip = const {
        Pip {
            video: Cell::new(None),
            core: Cell::new(null_mut()),
            main: Cell::new(null_mut()),
            config: Cell::new(Config::DEFAULT),
            shape: Cell::new((16, 9)),
            drag: Cell::new(None),
            video_seen: Cell::new(0),
            cursor: Cell::new((POINT { x: 0, y: 0 }, 0)),
            wheel: Cell::new(0),
        }
    };
}

pub fn is_active() -> bool {
    ACTIVE.load(Relaxed)
}

pub fn remember_fullscreen(on: bool) {
    FULLSCREEN.store(on, Relaxed);
}

/// Gives VLC a window for its video, inside Qt's or in the floating one while that is open.
pub fn attach(window: *mut vlc::Window, qt: HWND, fullscreen: bool) -> HWND {
    remember_fullscreen(fullscreen);
    let pip = *PIP_WINDOW.get_or_init(|| {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let pip = create();
            let _ = sender.send(pip as usize);
            let mut message = zeroed();
            while !pip.is_null() && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&message);
            }
        });
        let pip = receiver.recv().unwrap_or(0);
        unsafe {
            let core = (*window).obj.libvlc;
            vlc::var_Create(core, c"pip-toggle".as_ptr(), vlc::VAR_VOID);
            vlc::var_AddCallback(core, c"pip-toggle".as_ptr(), toggle_requested, null_mut());
        }
        pip
    });
    unsafe { SendMessageW(pip as HWND, ATTACH, window as usize, qt as isize) as HWND }
}

pub fn detach() {
    if let Some(&pip) = PIP_WINDOW.get() {
        unsafe { SendMessageW(pip as HWND, DETACH, 0, 0) };
    }
}

/// Qt resized its video area. Posted, because the caller is Qt's own thread.
pub fn refill() {
    post(REFILL);
}

unsafe extern "C" fn toggle_requested(
    _: *mut vlc::Object,
    _: *const c_char,
    _: i64,
    _: i64,
    _: *mut c_void,
) -> c_int {
    post(TOGGLE);
    vlc::SUCCESS
}

fn post(message: u32) {
    if let Some(&pip) = PIP_WINDOW.get() {
        unsafe { PostMessageW(pip as HWND, message, 0, 0) };
    }
}

unsafe fn create() -> HWND {
    let mut class = WNDCLASSW {
        lpfnWndProc: Some(DefWindowProcW),
        hInstance: GetModuleHandleW(null()),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: GetStockObject(BLACK_BRUSH),
        lpszClassName: FRAME_CLASS,
        ..zeroed()
    };
    RegisterClassW(&class);
    class.lpszClassName = w!("VlcPip");
    class.lpfnWndProc = Some(window_proc);
    RegisterClassW(&class);
    let pip = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        class.lpszClassName,
        w!("VLC picture-in-picture"),
        WS_POPUP | WS_CLIPCHILDREN,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        class.hInstance,
        null(),
    );
    let round = DWMWCP_ROUND;
    DwmSetWindowAttribute(
        pip,
        DWMWA_WINDOW_CORNER_PREFERENCE as u32,
        (&raw const round).cast(),
        size_of_val(&round) as u32,
    );
    pip
}

unsafe extern "system" fn window_proc(pip: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    PIP.with(|state| unsafe {
        match message {
            ATTACH => return state.attach(pip, wp as *mut vlc::Window, lp as HWND) as LRESULT,
            DETACH => state.detach(pip),
            TOGGLE | WM_HOTKEY if is_active() => state.leave(pip, true),
            TOGGLE | WM_HOTKEY => state.enter(pip),
            REFILL => state.fill(),
            WM_SIZE => state.fill(),
            WM_TIMER if wp == RETRY_HOTKEY => claim_hotkey(pip),
            WM_TIMER if is_active() => state.tick(pip),
            WM_TIMER if is_hidden(state.main.get()) => show(state.main.get()),
            WM_TIMER => {
                KillTimer(pip, TICK);
            }
            WM_CLOSE if is_active() => state.leave(pip, true),
            WM_CLOSE => {}
            WM_NCHITTEST => return hit_test(pip, point(lp)),
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => state.press(pip, wp, lp),
            WM_NCRBUTTONDOWN => {}
            WM_NCRBUTTONUP => {
                focus(state.main.get());
                vlc::var_SetChecked(state.core.get(), c"intf-popupmenu".as_ptr(), vlc::VAR_BOOL, 1);
            }
            WM_MOUSEWHEEL => state.scroll(i32::from((wp >> 16) as i16)),
            WM_SIZING => {
                let dragged = &mut *(lp as *mut RECT);
                if let Some((start, edges)) = state.drag.get() {
                    let shape = state.shape.get();
                    *dragged = geometry::resize(&start, dragged, edges, shape, &work_area(pip));
                }
                return 1;
            }
            _ => return DefWindowProcW(pip, message, wp, lp),
        }
        0
    })
}

impl Pip {
    unsafe fn attach(&self, pip: HWND, window: *mut vlc::Window, qt: HWND) -> HWND {
        let (parent, disabled) = if is_active() { (pip, WS_DISABLED) } else { (qt, 0) };
        let RECT { right, bottom, .. } = client_rect(parent);
        let frame = CreateWindowExW(
            WS_EX_NOPARENTNOTIFY,
            FRAME_CLASS,
            null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | disabled,
            0,
            0,
            right,
            bottom,
            parent,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        self.core.set((*window).obj.libvlc);
        self.video.set(Some(Video { window, qt, frame }));
        claim_hotkey(pip);
        frame
    }

    unsafe fn detach(&self, pip: HWND) {
        if let Some(video) = self.video.take() {
            DestroyWindow(video.frame);
        }
        if !is_active() {
            release_hotkey(pip);
        }
    }

    unsafe fn enter(&self, pip: HWND) {
        let Some(video) = self.video.get() else { return };
        let main = GetAncestor(video.qt, GA_ROOT);
        let config = Config::load();
        let work = work_area(main);
        let shape = picture_size(video.frame).unwrap_or(self.shape.get());
        self.main.set(main);
        self.config.set(config);
        self.shape.set(shape);
        self.video_seen.set(GetTickCount());
        ACTIVE.store(true, Relaxed);

        let size = geometry::fit(config.width, shape, &work);
        place(pip, &config.corner.place(size, &geometry::inset(&work, config.margin)));
        SetParent(video.frame, pip);
        // Mouse input falls through a disabled child to the floating window.
        EnableWindow(video.frame, 0);
        self.fill();
        ShowWindow(pip, SW_SHOWNOACTIVATE);
        hide(main);
        SetTimer(pip, TICK, TICK_MS, None);
    }

    unsafe fn leave(&self, pip: HWND, activate: bool) {
        ACTIVE.store(false, Relaxed);
        match self.video.get() {
            Some(video) => {
                EnableWindow(video.frame, 1);
                SetParent(video.frame, video.qt);
                self.fill();
            }
            None => release_hotkey(pip),
        }
        let main = self.main.get();
        show(main);
        if activate {
            if IsIconic(main) != 0 {
                ShowWindowAsync(main, SW_RESTORE);
            }
            if IsWindowVisible(main) == 0 {
                // In the tray. Only VLC itself can bring it back from there.
                vlc::var_SetChecked(self.core.get(), c"intf-show".as_ptr(), vlc::VAR_BOOL, 1);
            }
            SetForegroundWindow(main);
        }
        ShowWindow(pip, SW_HIDE);
    }

    unsafe fn fill(&self) {
        if let Some(Video { frame, .. }) = self.video.get() {
            let RECT { right, bottom, .. } = client_rect(GetParent(frame));
            SetWindowPos(frame, null_mut(), 0, 0, right, bottom, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    unsafe fn tick(&self, pip: HWND) {
        let now = GetTickCount();
        let Some(video) = self.video.get() else {
            if now.wrapping_sub(self.video_seen.get()) > NO_VIDEO_MS {
                self.leave(pip, false);
            }
            return;
        };
        self.video_seen.set(now);
        self.main.set(GetAncestor(video.qt, GA_ROOT));
        hold_fullscreen(video.window);
        hide(self.main.get());
        if self.drag.get().is_none() {
            self.follow_shape(pip, video.frame);
            self.hide_idle_cursor(pip, now);
        }
    }

    unsafe fn follow_shape(&self, pip: HWND, frame: HWND) {
        let Some(shape) = picture_size(frame) else { return };
        let window = window_rect(pip);
        let width = window.right - window.left;
        let height = i64::from(width) * i64::from(shape.1) / i64::from(shape.0);
        // VLC rounds the picture to whole pixels.
        if (height - i64::from(window.bottom - window.top)).abs() <= 2 {
            return;
        }
        self.shape.set(shape);
        let work = work_area(pip);
        let size = geometry::fit(self.config.get().width, shape, &work);
        let grown = Corner::nearest(&window, &work).place(size, &window);
        place(pip, &geometry::pull_inside(&grown, &work));
    }

    unsafe fn hide_idle_cursor(&self, pip: HWND, now: u32) {
        let mut at = zeroed();
        GetCursorPos(&mut at);
        let (last, since) = self.cursor.get();
        if (at.x, at.y) != (last.x, last.y) {
            self.cursor.set((at, now));
        } else if now.wrapping_sub(since) > CURSOR_IDLE_MS && WindowFromPoint(at) == pip {
            SetCursor(null_mut());
        }
    }

    unsafe fn press(&self, pip: HWND, area: WPARAM, at: LPARAM) {
        let start = window_rect(pip);
        self.drag.set(Some((start, grabbed_edges(pip, point(at)))));
        // Runs the whole move or resize, until the button is up.
        DefWindowProcW(pip, WM_NCLBUTTONDOWN, area, at);
        self.drag.set(None);
        // VLC's hidden window takes the keyboard, so all its shortcuts work.
        focus(self.main.get());

        let end = window_rect(pip);
        let resized = end.right - end.left != start.right - start.left;
        if resized || (end.left, end.top) != (start.left, start.top) {
            let mut config = self.config.get();
            config.corner = Corner::nearest(&end, &work_area(pip));
            if resized {
                config.width = end.right - end.left;
            }
            self.config.set(config);
            config.save();
        } else if area == HTCAPTION as WPARAM {
            self.click_video(point(at));
        }
    }

    /// For DVD menus.
    unsafe fn click_video(&self, mut at: POINT) {
        let Some(picture) = self.video.get().and_then(|v| picture(v.frame)) else { return };
        // Mouse movement would bring up Qt's fullscreen controls.
        if FULLSCREEN.load(Relaxed) {
            return;
        }
        ScreenToClient(picture, &mut at);
        let at = (at.y << 16 | at.x & 0xFFFF) as LPARAM;
        for message in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            PostMessageW(picture, message, 0, at);
        }
    }

    unsafe fn scroll(&self, delta: i32) {
        let total = self.wheel.get() + delta;
        let step = WHEEL_DELTA as i32;
        self.wheel.set(total % step);
        let mut key = if total > 0 { vlc::KEY_WHEEL_UP } else { vlc::KEY_WHEEL_DOWN };
        for (modifier, flag) in
            [(VK_CONTROL, vlc::KEY_CTRL), (VK_SHIFT, vlc::KEY_SHIFT), (VK_MENU, vlc::KEY_ALT)]
        {
            if GetKeyState(i32::from(modifier)) < 0 {
                key |= flag;
            }
        }
        for _ in 0..(total / step).abs() {
            vlc::var_SetChecked(self.core.get(), c"key-pressed".as_ptr(), vlc::VAR_INTEGER, key);
        }
    }
}

/// Another VLC can hold the hotkey, so this keeps asking until that one lets go.
unsafe fn claim_hotkey(pip: HWND) {
    release_hotkey(pip);
    if RegisterHotKey(pip, 0, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, u32::from(b'P')) == 0 {
        SetTimer(pip, RETRY_HOTKEY, RETRY_HOTKEY_MS, None);
    }
}

unsafe fn release_hotkey(pip: HWND) {
    KillTimer(pip, RETRY_HOTKEY);
    UnregisterHotKey(pip, 0);
}

/// Gives VLC the keyboard, unless it is on another virtual desktop: Windows would switch there.
unsafe fn focus(main: HWND) {
    let mut cloaked = 0u32;
    let out = (&raw mut cloaked).cast();
    DwmGetWindowAttribute(main, DWMWA_CLOAKED as u32, out, size_of::<u32>() as u32);
    if cloaked & DWM_CLOAKED_SHELL == 0 {
        SetForegroundWindow(main);
    }
}

/// An empty region keeps VLC's window able to take the keyboard and show its dialogs,
/// which a minimized or cloaked window cannot.
unsafe fn hide(main: HWND) {
    if !is_hidden(main) {
        SetWindowRgn(main, CreateRectRgn(0, 0, 0, 0), 1);
    }
    if IsIconic(main) != 0 {
        ShowWindowAsync(main, SW_SHOWNOACTIVATE);
    }
}

/// Windows can report success and still keep the empty region, so the timer checks.
unsafe fn show(main: HWND) {
    SetWindowRgn(main, null_mut(), 1);
}

unsafe fn is_hidden(main: HWND) -> bool {
    GetWindowRgnBox(main, &mut zeroed()) == NULLREGION
}

/// VLC flips its `fullscreen` variables before asking, so a refusal leaves them wrong.
unsafe fn hold_fullscreen(window: *mut vlc::Window) {
    let wanted = i64::from(FULLSCREEN.load(Relaxed));
    let name = c"fullscreen".as_ptr();
    let mut object = (*window).obj.parent;
    while !object.is_null() {
        let mut value = 0;
        if vlc::var_Type(object, name) != 0
            && vlc::var_GetChecked(object, name, vlc::VAR_BOOL, &mut value) == vlc::SUCCESS
            && value & 1 != wanted
        {
            vlc::var_SetChecked(object, name, vlc::VAR_BOOL, wanted);
        }
        object = (*object).parent;
    }
}

/// VLC sizes this window to exactly the picture, without bars.
unsafe fn picture(frame: HWND) -> Option<HWND> {
    let picture = GetWindow(GetWindow(frame, GW_CHILD), GW_CHILD);
    (IsWindowVisible(picture) != 0).then_some(picture)
}

unsafe fn picture_size(frame: HWND) -> Option<(i32, i32)> {
    let RECT { right, bottom, .. } = client_rect(picture(frame)?);
    (right > 0 && bottom > 0).then_some((right, bottom))
}

unsafe fn grabbed_edges(pip: HWND, at: POINT) -> (i32, i32) {
    let band = RESIZE_BAND * GetDpiForWindow(pip) as i32 / 96;
    geometry::edges(at, &window_rect(pip), band)
}

unsafe fn hit_test(pip: HWND, at: POINT) -> LRESULT {
    let area = match grabbed_edges(pip, at) {
        (-1, -1) => HTTOPLEFT,
        (0, -1) => HTTOP,
        (1, -1) => HTTOPRIGHT,
        (-1, 0) => HTLEFT,
        (1, 0) => HTRIGHT,
        (-1, 1) => HTBOTTOMLEFT,
        (0, 1) => HTBOTTOM,
        (1, 1) => HTBOTTOMRIGHT,
        _ => HTCAPTION,
    };
    area as LRESULT
}

fn point(lp: LPARAM) -> POINT {
    POINT { x: i32::from(lp as i16), y: i32::from((lp >> 16) as i16) }
}

unsafe fn place(window: HWND, r: &RECT) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    SetWindowPos(window, null_mut(), r.left, r.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
}

unsafe fn window_rect(window: HWND) -> RECT {
    let mut rect = zeroed();
    GetWindowRect(window, &mut rect);
    rect
}

unsafe fn client_rect(window: HWND) -> RECT {
    let mut rect = zeroed();
    GetClientRect(window, &mut rect);
    rect
}

unsafe fn work_area(window: HWND) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..zeroed() };
    GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info);
    info.rcWork
}
