//! A VLC 3 video window provider that wraps the Qt interface's own, so the video can
//! leave VLC's window for a floating one while playback carries on.
#![allow(unsafe_op_in_unsafe_fn)] // every line here talks to VLC or Windows

mod config;
mod geometry;
mod pip;
mod vlc;

use std::cell::Cell;
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;

use vlc::{Window, WindowConfig, WindowOwner};

thread_local! {
    static ASKING_QT: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "C" fn open(window: *mut Window, config: *const WindowConfig) -> c_int {
    if ASKING_QT.get() || (*config).is_standalone {
        return vlc::FAILURE;
    }
    let owner = WindowOwner {
        sys: window.cast(),
        resized: Some(resized),
        closed: None,
        mouse: Some(mouse),
    };
    // VLC lets the screen sleep on pause for its own window only, not for the nested one.
    let sleep = c"disable-screensaver".as_ptr();
    vlc::var_Create(window.cast(), sleep, vlc::VAR_BOOL);
    vlc::var_SetChecked(window.cast(), sleep, vlc::VAR_BOOL, 0);
    // This module answers to "qt" too; declining the nested request passes it on to Qt.
    ASKING_QT.set(true);
    let qt = vlc::vout_window_New(window.cast(), c"qt".as_ptr(), config, &owner);
    ASKING_QT.set(false);
    if qt.is_null() {
        return vlc::FAILURE;
    }
    let frame = pip::attach(window, (*qt).handle, (*config).is_fullscreen);
    if frame.is_null() {
        vlc::vout_window_Delete(qt);
        return vlc::FAILURE;
    }
    (*window).kind = vlc::WINDOW_HWND;
    (*window).handle = frame;
    (*window).control = Some(control);
    (*window).sys = qt.cast();
    vlc::SUCCESS
}

unsafe extern "C" fn close(window: *mut Window) {
    pip::detach();
    vlc::vout_window_Delete((*window).sys.cast());
}

unsafe extern "C" fn control(window: *mut Window, query: c_int, args: *mut i64) -> c_int {
    if matches!(query, vlc::SET_SIZE | vlc::SET_FULLSCREEN) && pip::is_active() {
        return vlc::FAILURE;
    }
    if query == vlc::SET_FULLSCREEN {
        pip::remember_fullscreen(*args as i32 != 0);
    }
    let qt: *mut Window = (*window).sys.cast();
    (*qt).control.map_or(vlc::FAILURE, |f| f(qt, query, args))
}

unsafe extern "C" fn resized(qt: *mut Window, width: c_uint, height: c_uint) {
    if pip::is_active() {
        return;
    }
    pip::refill();
    let window: *mut Window = (*qt).owner.sys.cast();
    if let Some(f) = (*window).owner.resized {
        f(window, width, height);
    }
}

unsafe extern "C" fn mouse(qt: *mut Window, event: *const c_void) {
    let window: *mut Window = (*qt).owner.sys.cast();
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
    // Qt's own provider scores 0, so VLC asks this one first.
    set(plugin, module, vlc::MODULE_SCORE, 100 as c_int);
    set(plugin, module, vlc::MODULE_SHORTCUT, 1usize, [c"qt".as_ptr()].as_ptr());
    set(plugin, module, vlc::MODULE_OPEN, c"open".as_ptr(), open as *const c_void);
    set(plugin, module, vlc::MODULE_CLOSE, c"close".as_ptr(), close as *const c_void);
    // The floating window's thread outlives every video.
    set(plugin, module, vlc::MODULE_NO_UNLOAD);
    vlc::SUCCESS
}
