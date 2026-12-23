//! A VLC 3 video window provider that wraps the interface's own, so the video can
//! leave VLC's window for a floating one while playback carries on.
#![allow(unsafe_op_in_unsafe_fn)] // every line here talks to VLC or the system

mod config;
#[allow(dead_code)] // each system uses its own part
mod geometry;
#[cfg_attr(windows, path = "pip/windows.rs")]
#[cfg_attr(target_os = "macos", path = "pip/macos.rs")]
#[cfg_attr(target_os = "linux", path = "pip/linux.rs")]
mod pip;
#[allow(dead_code)] // each system uses its own part
mod vlc;

use std::cell::Cell;
use std::ffi::{CStr, VaList, c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use vlc::{Window, WindowConfig, WindowOwner};

/// The interface that normally provides the window.
const HOST: &CStr = if cfg!(target_os = "macos") { c"macosx" } else { c"qt" };

/// Set while a video uses this module. VLC gives any other, such as a visualization, its own window.
static TAKEN: AtomicBool = AtomicBool::new(false);

thread_local! {
    static ASKING_HOST: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "C" fn open(window: *mut Window, config: *const WindowConfig) -> c_int {
    if ASKING_HOST.get() || (*config).is_standalone || TAKEN.swap(true, Relaxed) {
        return vlc::FAILURE;
    }
    let result = wrap(window, config);
    TAKEN.store(result == vlc::SUCCESS, Relaxed);
    result
}

unsafe fn wrap(window: *mut Window, config: *const WindowConfig) -> c_int {
    let owner = WindowOwner {
        sys: window.cast(),
        resized: Some(resized),
        closed: None,
        mouse: Some(mouse),
    };
    // On pause VLC lets the screen sleep for this window only, so the nested one must never
    // keep it awake. It inherits this variable, which starts out false.
    vlc::var_Create(window.cast(), c"disable-screensaver".as_ptr(), vlc::VAR_BOOL);
    // The Mac interface takes the parent for the video output, and keeps the Mac awake itself.
    let parent = if cfg!(target_os = "macos") { (*window).obj.parent } else { window.cast() };
    // This module answers to the same name; declining the nested request passes it on.
    ASKING_HOST.set(true);
    let host = vlc::vout_window_New(parent, HOST.as_ptr(), config, &owner);
    ASKING_HOST.set(false);
    if host.is_null() {
        return vlc::FAILURE;
    }
    let Some(frame) = pip::attach(window, (*host).handle, (*config).is_fullscreen) else {
        vlc::vout_window_Delete(host);
        return vlc::FAILURE;
    };
    (*window).kind = vlc::WINDOW_KIND;
    (*window).handle = frame;
    (*window).control = Some(control);
    (*window).sys = host.cast();
    vlc::SUCCESS
}

unsafe extern "C" fn close(window: *mut Window) {
    pip::detach();
    vlc::vout_window_Delete((*window).sys.cast());
    TAKEN.store(false, Relaxed);
}

unsafe extern "C" fn control(window: *mut Window, query: c_int, args: VaList) -> c_int {
    if let Some(answer) = pip::control(window, query, args.clone()) {
        return answer;
    }
    let host: *mut Window = (*window).sys.cast();
    (*host).control.map_or(vlc::FAILURE, |f| f(host, query, args))
}

unsafe extern "C" fn resized(host: *mut Window, width: c_uint, height: c_uint) {
    if pip::is_active() {
        return;
    }
    pip::refill();
    let window: *mut Window = (*host).owner.sys.cast();
    if let Some(f) = (*window).owner.resized {
        f(window, width, height);
    }
}

unsafe extern "C" fn mouse(host: *mut Window, event: *const c_void) {
    let window: *mut Window = (*host).owner.sys.cast();
    if let Some(f) = (*window).owner.mouse {
        f(window, event);
    }
}

/// # Safety
/// Called by VLC with its own property setter.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vlc_entry__3_0_0f(set: vlc::SetProperty, plugin: *mut c_void) -> c_int {
    let mut module = null_mut::<c_void>();
    if set(plugin, null_mut(), vlc::MODULE_CREATE, &raw mut module) != 0 {
        return vlc::FAILURE;
    }
    set(plugin, module, vlc::MODULE_NAME, c"pip".as_ptr());
    set(plugin, module, vlc::MODULE_DESCRIPTION, c"Picture-in-picture".as_ptr());
    set(plugin, module, vlc::MODULE_CAPABILITY, c"vout window".as_ptr());
    // The interfaces' own providers score up to 100, so VLC asks this one first.
    set(plugin, module, vlc::MODULE_SCORE, 200 as c_int);
    set(plugin, module, vlc::MODULE_SHORTCUT, 1usize, [HOST.as_ptr()].as_ptr());
    set(plugin, module, vlc::MODULE_OPEN, c"open".as_ptr(), open as *const c_void);
    set(plugin, module, vlc::MODULE_CLOSE, c"close".as_ptr(), close as *const c_void);
    // The floating window outlives every video.
    set(plugin, module, vlc::MODULE_NO_UNLOAD);
    vlc::SUCCESS
}

/// # Safety
/// The same, under the name Debian and Ubuntu gave it when they moved to 64-bit times.
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vlc_entry__3_0_0ft64(set: vlc::SetProperty, plugin: *mut c_void) -> c_int {
    vlc_entry__3_0_0f(set, plugin)
}
