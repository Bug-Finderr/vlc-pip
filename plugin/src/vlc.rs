//! The part of VLC 3.0's plugin ABI this plugin uses.
use std::ffi::{c_char, c_int, c_uint, c_void};

pub const SUCCESS: c_int = 0;
pub const FAILURE: c_int = -1;

pub const VAR_VOID: c_int = 0x10;
pub const VAR_BOOL: c_int = 0x20;
pub const VAR_INTEGER: c_int = 0x30;

pub const KEY_ALT: i64 = 0x0100_0000;
pub const KEY_SHIFT: i64 = 0x0200_0000;
pub const KEY_CTRL: i64 = 0x0400_0000;
pub const KEY_WHEEL_UP: i64 = 0x00F0_0000;
pub const KEY_WHEEL_DOWN: i64 = 0x00F1_0000;

pub const WINDOW_HWND: c_uint = 2;
pub const SET_SIZE: c_int = 1;
pub const SET_FULLSCREEN: c_int = 2;

pub const MODULE_CREATE: c_int = 0;
pub const MODULE_SHORTCUT: c_int = 0x101;
pub const MODULE_CAPABILITY: c_int = 0x102;
pub const MODULE_SCORE: c_int = 0x103;
pub const MODULE_OPEN: c_int = 0x104;
pub const MODULE_CLOSE: c_int = 0x105;
pub const MODULE_NO_UNLOAD: c_int = 0x106;
pub const MODULE_NAME: c_int = 0x107;
pub const MODULE_DESCRIPTION: c_int = 0x109;

pub type SetProperty = unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, ...) -> c_int;

#[repr(C)]
pub struct Object {
    object_type: *const c_char,
    header: *mut c_char,
    flags: c_int,
    force: bool,
    pub libvlc: *mut Object,
    pub parent: *mut Object,
}

#[repr(C)]
pub struct Window {
    pub obj: Object,
    pub kind: c_uint,
    pub handle: *mut c_void,
    display: *mut c_void,
    /// The last argument is a C `va_list`, on x64 a pointer to 8-byte slots.
    pub control: Option<unsafe extern "C" fn(*mut Window, c_int, *mut i64) -> c_int>,
    has_double_click: bool,
    pub sys: *mut c_void,
    pub owner: WindowOwner,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WindowOwner {
    pub sys: *mut c_void,
    pub resized: Option<unsafe extern "C" fn(*mut Window, c_uint, c_uint)>,
    pub closed: Option<unsafe extern "C" fn(*mut Window)>,
    pub mouse: Option<unsafe extern "C" fn(*mut Window, *const c_void)>,
}

#[repr(C)]
pub struct WindowConfig {
    kind: c_uint,
    pub is_standalone: bool,
    pub is_fullscreen: bool,
    width: c_uint,
    height: c_uint,
}

pub type Callback =
    unsafe extern "C" fn(*mut Object, *const c_char, i64, i64, *mut c_void) -> c_int;

#[link(name = "libvlccore", kind = "raw-dylib")]
unsafe extern "C" {
    pub fn vout_window_New(
        parent: *mut Object,
        module: *const c_char,
        config: *const WindowConfig,
        owner: *const WindowOwner,
    ) -> *mut Window;
    pub fn vout_window_Delete(window: *mut Window);
    pub fn var_Create(object: *mut Object, name: *const c_char, kind: c_int) -> c_int;
    pub fn var_Type(object: *mut Object, name: *const c_char) -> c_int;
    pub fn var_AddCallback(o: *mut Object, name: *const c_char, f: Callback, data: *mut c_void);
    pub fn var_GetChecked(o: *mut Object, name: *const c_char, kind: c_int, v: *mut i64) -> c_int;
    pub fn var_SetChecked(o: *mut Object, name: *const c_char, kind: c_int, v: i64) -> c_int;
}
