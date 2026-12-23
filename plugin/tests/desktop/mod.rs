//! What is on screen, and the mouse and keyboard.
use std::mem::zeroed;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::BOOL;

/// The first match among a window's children, or among all top-level windows for null.
fn find(parent: HWND, wanted: &dyn Fn(HWND) -> bool) -> HWND {
    type Search<'a> = (&'a dyn Fn(HWND) -> bool, HWND);
    unsafe extern "system" fn check(window: HWND, search: LPARAM) -> BOOL {
        let search = unsafe { &mut *(search as *mut Search) };
        let found = (search.0)(window);
        if found {
            search.1 = window;
        }
        i32::from(!found)
    }
    let mut search: Search = (wanted, std::ptr::null_mut());
    unsafe { EnumChildWindows(parent, Some(check), &raw mut search as LPARAM) };
    search.1
}

fn class_of(window: HWND) -> String {
    let mut name = [0; 64];
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), 64) } as usize;
    String::from_utf16_lossy(&name[..length])
}

pub fn window_of(process: u32, class: &str) -> HWND {
    find(std::ptr::null_mut(), &|window| {
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, &mut owner) };
        let titled = unsafe { GetWindowTextLengthW(window) } > 0;
        owner == process && titled && class_of(window) == class
    })
}

pub fn child_of(parent: HWND, class: &str) -> HWND {
    find(parent, &|window| class_of(window) == class)
}

pub fn visible(window: HWND) -> bool {
    unsafe { IsWindowVisible(window) != 0 }
}

pub fn foreground(window: HWND) -> bool {
    unsafe { GetForegroundWindow() == window }
}

pub fn topmost(window: HWND) -> bool {
    unsafe { GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}

/// False for a window whose region is empty.
pub fn paints(window: HWND) -> bool {
    unsafe { visible(window) && GetWindowRgnBox(window, &mut zeroed()) != NULLREGION }
}

pub fn rect(window: HWND) -> RECT {
    unsafe {
        let mut rect = zeroed();
        GetWindowRect(window, &mut rect);
        rect
    }
}

pub fn bounds(window: HWND) -> (i32, i32, i32, i32) {
    let r = rect(window);
    (r.left, r.top, r.right, r.bottom)
}

pub fn work_area(window: HWND) -> RECT {
    unsafe {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..zeroed() };
        GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info);
        info.rcWork
    }
}

/// Without this, Windows gives scaled-down positions on a scaled display.
pub fn see_real_pixels() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn screen() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// The pixels a person sees there, as rows of 0x00RRGGBB.
fn capture(r: RECT) -> Vec<Vec<u32>> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let mut pixels = vec![0u32; (w * h) as usize];
    unsafe {
        let desktop = GetDC(std::ptr::null_mut());
        let memory = CreateCompatibleDC(desktop);
        let bitmap = CreateCompatibleBitmap(desktop, w, h);
        let previous = SelectObject(memory, bitmap);
        BitBlt(memory, 0, 0, w, h, desktop, r.left, r.top, SRCCOPY);
        SelectObject(memory, previous);
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..zeroed()
        };
        let out = pixels.as_mut_ptr().cast();
        GetDIBits(memory, bitmap, 0, h as u32, out, &mut info, DIB_RGB_COLORS);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), desktop);
    }
    pixels.chunks(w as usize).map(|row| row.iter().map(|p| p & 0xFF_FFFF).collect()).collect()
}

pub fn moving(r: RECT) -> bool {
    if r.right <= r.left || r.bottom <= r.top {
        return false;
    }
    let before = capture(r);
    std::thread::sleep(Duration::from_millis(150));
    capture(r) != before
}

/// Black along a whole side. The test videos have bright edges.
pub fn has_bars(r: RECT) -> bool {
    let pixels = capture(r);
    let dark = |p: &u32| p & 0xE0_E0E0 == 0;
    let (last_row, last_column) = (pixels.len() - 4, pixels[0].len() - 4);
    [3, last_row].iter().any(|&y| pixels[y].iter().all(dark))
        || [3, last_column].iter().any(|&x| pixels.iter().all(|row| dark(&row[x])))
}

/// Straight to one window, wherever the keyboard focus is.
pub fn type_key(window: HWND, key: u8) {
    unsafe {
        let scan = (MapVirtualKeyW(u32::from(key), MAPVK_VK_TO_VSC) << 16 | 1) as LPARAM;
        PostMessageW(window, WM_KEYDOWN, usize::from(key), scan);
        PostMessageW(window, WM_KEYUP, usize::from(key), scan | 0xC000_0000);
    }
}

pub fn chord(keys: &[u16]) {
    let key = |&key: &u16, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, dwFlags: flags, ..Default::default() } },
    };
    let down = keys.iter().map(|k| key(k, 0));
    let up = keys.iter().rev().map(|k| key(k, KEYEVENTF_KEYUP));
    send(&down.chain(up).collect::<Vec<_>>());
}

fn mouse(flags: MOUSE_EVENT_FLAGS, (x, y): (i32, i32)) {
    let (w, h) = screen();
    let mi = MOUSEINPUT {
        dx: (x * 65536 + 32768) / w,
        dy: (y * 65536 + 32768) / h,
        dwFlags: flags | MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
        ..Default::default()
    };
    send(&[INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }]);
    std::thread::sleep(Duration::from_millis(20));
}

fn send(inputs: &[INPUT]) {
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

pub fn drag(from: (i32, i32), to: (i32, i32)) {
    mouse(0, from);
    mouse(MOUSEEVENTF_LEFTDOWN, from);
    for step in 1..=20 {
        let along = |a: i32, b: i32| a + (b - a) * step / 20;
        mouse(0, (along(from.0, to.0), along(from.1, to.1)));
    }
    mouse(MOUSEEVENTF_LEFTUP, to);
    std::thread::sleep(Duration::from_millis(400));
}

pub fn double_click(at: (i32, i32)) {
    for _ in 0..2 {
        mouse(MOUSEEVENTF_LEFTDOWN, at);
        mouse(MOUSEEVENTF_LEFTUP, at);
    }
}
