//! The floating window. AppKit wants everything here on the main thread.
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{VaList, c_int, c_uint, c_ulong, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSNotification, NSNotificationCenter, NSPoint, NSRect, NSSize, ns_string};

use crate::config::Config;
use crate::geometry::{self, Corner, Rect};
use crate::vlc;

/// Longer than the gap between two playlist items.
const NO_VIDEO: Duration = Duration::from_millis(1500);
const CORNER_RADIUS: f64 = 10.0;
const WAIT: Duration = Duration::from_millis(50);
const MAX_WAITS: u32 = 40;

static ACTIVE: AtomicBool = AtomicBool::new(false);

struct Video {
    vout: Vout,
    /// VLC's own view for the video.
    host_view: Retained<NSView>,
    frame: Retained<Frame>,
}

/// VLC's video output. Held, because VLC closes it on another thread.
struct Vout(*mut vlc::Object);

impl Vout {
    unsafe fn hold(vout: *mut vlc::Object) -> Self {
        vlc::vlc_object_hold(vout);
        Self(vout)
    }
}

impl Drop for Vout {
    fn drop(&mut self) {
        unsafe { vlc::vlc_object_release(self.0) };
    }
}

struct Pip {
    panel: Retained<Panel>,
    video: RefCell<Option<Video>>,
    /// Where VLC's window was, unless it had to leave a fullscreen Space.
    main_frame: Cell<Option<NSRect>>,
    was_fullscreen: Cell<bool>,
    waits: Cell<u32>,
    config: Cell<Config>,
    shape: Cell<(i32, i32)>,
    /// Where this code last put the panel, to tell when the user moved it.
    placed: Cell<NSRect>,
    hotkey: Cell<*mut c_void>,
}

thread_local! {
    static PIP: OnceCell<Pip> = const { OnceCell::new() };
}

define_class!(
    #[unsafe(super(NSPanel, NSWindow, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VlcPipPanel"]
    struct Panel;

    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        #[unsafe(method(pipToggle:))]
        fn toggle(&self, _: Option<&AnyObject>) {
            with(Pip::toggle);
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, item: &NSMenuItem) -> bool {
            if item.action() != Some(sel!(pipToggle:)) {
                return unsafe { msg_send![super(self), validateMenuItem: item] };
            }
            item.setState(NSControlStateValue::from(is_active()));
            is_active() || with(|pip| pip.video.borrow().is_some())
        }

        #[unsafe(method(windowBecameKey:))]
        fn window_became_key(&self, note: &NSNotification) {
            with(|pip| pip.brought_back(note.object()));
        }

        #[unsafe(method(willTerminate:))]
        fn will_terminate(&self, _: &NSNotification) {
            with(Pip::remember_place);
        }
    }
);

define_class!(
    /// Holds VLC's picture and moves between the two windows.
    #[unsafe(super(NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VlcPipFrame"]
    struct Frame;

    impl Frame {
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            true
        }

        /// Only the first responder hears of mouse movement, which the picture needs. VLC gives
        /// that role to its video view's child, which is this one now.
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            later(Duration::ZERO, Pip::focus_picture);
            true
        }

        #[unsafe(method(didAddSubview:))]
        fn did_add_subview(&self, _: &NSView) {
            later(Duration::ZERO, Pip::focus_picture);
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            is_active()
                && with(Pip::host_view).is_some_and(|view| view.performKeyEquivalent(event))
        }
    }
);

pub fn is_active() -> bool {
    ACTIVE.load(Relaxed)
}

/// `None` leaves the request to VLC's interface.
pub unsafe fn control(window: *mut vlc::Window, query: c_int, mut args: VaList) -> Option<c_int> {
    if query == vlc::SET_SIZE {
        set_shape(args.next_arg::<c_uint>() as i32, args.next_arg::<c_uint>() as i32);
    }
    if !is_active() {
        return None;
    }
    match query {
        vlc::SET_SIZE => Some(vlc::FAILURE),
        vlc::SET_FULLSCREEN => {
            // VLC flips its variables before asking.
            vlc::hold_fullscreen((*window).obj.parent, false);
            Some(vlc::FAILURE)
        }
        vlc::HIDE_MOUSE => {
            hide_cursor();
            Some(vlc::SUCCESS)
        }
        _ => None,
    }
}

/// VLC's Mac interface never reports a size.
pub fn refill() {}

pub unsafe fn attach(window: *mut vlc::Window, view: *mut c_void, _: bool) -> Option<*mut c_void> {
    let (vout, view) = ((*window).obj.parent as usize, view as usize);
    let mut frame = 0;
    DispatchQueue::main().exec_sync(|| {
        frame = with(|pip| pip.attach(vout as *mut vlc::Object, view as *mut NSView)) as usize;
    });
    Some(frame as *mut c_void)
}

/// Does not wait: when VLC quits, the main thread waits for the video output.
pub fn detach() {
    DispatchQueue::main().exec_async(|| with(Pip::detach));
}

/// The picture VLC wants to show, after aspect ratio, rotation and crop.
fn set_shape(width: i32, height: i32) {
    if width > 0 && height > 0 {
        DispatchQueue::main().exec_async(move || with(|pip| pip.follow_shape((width, height))));
    }
}

fn hide_cursor() {
    DispatchQueue::main().exec_async(|| {
        with(|pip| {
            let at = NSEvent::mouseLocation();
            let r = pip.panel.frame();
            let (x, y) = (at.x - r.origin.x, at.y - r.origin.y);
            if (0.0..r.size.width).contains(&x) && (0.0..r.size.height).contains(&y) {
                NSCursor::setHiddenUntilMouseMoves(true);
            }
        })
    });
}

fn with<T>(f: impl FnOnce(&Pip) -> T) -> T {
    let mtm = MainThreadMarker::new().expect("main thread");
    PIP.with(|pip| f(pip.get_or_init(|| Pip::new(mtm))))
}

fn later(delay: Duration, f: fn(&Pip)) {
    let when = DispatchTime::try_from(delay).expect("a short delay");
    let _ = DispatchQueue::main().after(when, move || with(f));
}

impl Pip {
    fn new(mtm: MainThreadMarker) -> Self {
        let style = NSWindowStyleMask::Borderless
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::NonactivatingPanel;
        let panel = Panel::alloc(mtm).set_ivars(());
        let panel: Retained<Panel> = unsafe {
            msg_send![super(panel), initWithContentRect: NSRect::ZERO, styleMask: style,
                backing: NSBackingStoreType::Buffered, defer: false]
        };
        panel.setTitle(ns_string!("VLC picture-in-picture"));
        panel.setLevel(NSFloatingWindowLevel);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        panel.setHidesOnDeactivate(false);
        panel.setCanHide(false);
        panel.setMovableByWindowBackground(true);
        panel.setAcceptsMouseMovedEvents(true);
        // Said outright, or clicks fall through the transparent corners.
        panel.setIgnoresMouseEvents(false);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        unsafe {
            add_menu_items(&panel, mtm);
            listen_for_hotkey();
            let center = NSNotificationCenter::defaultCenter();
            for (action, name) in [
                (sel!(windowBecameKey:), NSWindowDidBecomeKeyNotification),
                (sel!(willTerminate:), NSApplicationWillTerminateNotification),
            ] {
                center.addObserver_selector_name_object(&panel, action, Some(name), None);
            }
        }
        Self {
            panel,
            video: RefCell::new(None),
            main_frame: Cell::new(None),
            was_fullscreen: Cell::new(false),
            waits: Cell::new(0),
            config: Cell::new(Config::DEFAULT),
            shape: Cell::new((16, 9)),
            placed: Cell::new(NSRect::ZERO),
            hotkey: Cell::new(null_mut()),
        }
    }

    fn attach(&self, vout: *mut vlc::Object, view: *mut NSView) -> *mut c_void {
        let host_view = unsafe { Retained::retain(view) }.expect("VLC's video view");
        let frame = Frame::alloc(self.panel.mtm()).set_ivars(());
        let frame: Retained<Frame> =
            unsafe { msg_send![super(frame), initWithFrame: host_view.bounds()] };
        frame.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let handle = Retained::as_ptr(&frame) as *mut c_void;
        let held = unsafe { Vout::hold(vout) };
        *self.video.borrow_mut() = Some(Video { vout: held, host_view, frame });
        if is_active() {
            unsafe { vlc::hold_fullscreen(vout, false) };
            self.fill_panel();
            self.hide_main();
        } else {
            self.fill_host();
        }
        self.claim_hotkey();
        handle
    }

    fn detach(&self) {
        if let Some(video) = self.video.borrow_mut().take() {
            video.frame.removeFromSuperview();
        }
        if is_active() {
            later(NO_VIDEO, |pip| {
                if is_active() && pip.video.borrow().is_none() {
                    pip.leave(false);
                }
            });
        } else {
            self.release_hotkey();
        }
    }

    /// Usually VLC's main window, but without window decorations a video has one of its own.
    fn main(&self) -> Retained<NSWindow> {
        let own = self.host_view().and_then(|view| view.window());
        own.unwrap_or_else(|| unsafe { vlc_main_window() })
    }

    fn host_view(&self) -> Option<Retained<NSView>> {
        self.video.borrow().as_ref().map(|v| v.host_view.clone())
    }

    fn toggle(&self) {
        if is_active() {
            self.leave(true);
        } else {
            self.enter();
        }
    }

    fn enter(&self) {
        let vout = self.video.borrow().as_ref().map(|v| v.vout.0);
        let Some(vout) = vout.filter(|_| !is_active()) else { return };
        // VLC animates its window into fullscreen and out of it, and loses it when interrupted.
        let waits = self.waits.get();
        if waits < MAX_WAITS && unsafe { is_changing_fullscreen(vout) } {
            self.waits.set(waits + 1);
            return later(WAIT, Pip::enter);
        }
        self.waits.set(0);
        self.was_fullscreen.set(unsafe { leave_fullscreen() });
        let main = self.main();
        let in_space = main.styleMask().contains(NSWindowStyleMask::FullScreen);
        self.main_frame.set((!in_space).then(|| main.frame()));
        let screen = main.screen();
        ACTIVE.store(true, Relaxed);
        unsafe { vlc::hold_fullscreen(vout, false) };

        let config = Config::load();
        self.config.set(config);
        let work = work_area(screen.as_deref(), self.panel.mtm());
        let size = geometry::fit(config.width, self.shape.get(), &work);
        self.place(&config.corner.place(size, &geometry::inset(&work, config.margin)));
        self.fill_panel();
        self.panel.orderFrontRegardless();
        self.hide_main();
    }

    fn leave(&self, activate: bool) {
        self.remember_place();
        ACTIVE.store(false, Relaxed);
        self.fill_host();
        self.panel.orderOut(None);
        let main = self.main();
        if activate {
            #[allow(deprecated)] // its replacement needs macOS 14
            NSApplication::sharedApplication(self.panel.mtm()).activateIgnoringOtherApps(true);
            main.makeKeyAndOrderFront(None);
        } else {
            main.orderFront(None);
        }
        let vout = self.video.borrow().as_ref().map(|v| v.vout.0);
        if let (Some(_), Some(frame)) = (vout, self.main_frame.get()) {
            // Stage Manager shrinks a window that fills the screen when it is shown.
            main.setFrame_display(frame, true);
        }
        match vout {
            Some(vout) if self.was_fullscreen.get() => unsafe { vlc::hold_fullscreen(vout, true) },
            Some(_) => {}
            None => self.release_hotkey(),
        }
    }

    /// The user clicked VLC's Dock icon or picked its window from a menu.
    fn brought_back(&self, window: Option<Retained<AnyObject>>) {
        if !is_active() || self.video.borrow().is_none() {
            return;
        }
        let main = Retained::as_ptr(&self.main()) as usize;
        if window.is_some_and(|w| Retained::as_ptr(&w) as usize == main) {
            self.leave(true);
        }
    }

    fn focus_picture(&self) {
        let video = self.video.borrow();
        let Some(Video { frame, .. }) = &*video else { return };
        let (Some(window), Some(picture)) = (frame.window(), frame.subviews().firstObject()) else {
            return;
        };
        let first = window.firstResponder().map(|r| Retained::as_ptr(&r) as usize);
        if first == Some(Retained::as_ptr(frame) as usize) {
            window.makeFirstResponder(Some(&picture));
        }
    }

    fn fill_panel(&self) {
        let video = self.video.borrow();
        let Some(Video { host_view, frame, .. }) = &*video else { return };
        self.panel.setContentView(Some(frame));
        frame.setWantsLayer(true);
        round(frame, CORNER_RADIUS);
        // Keys, wheel and right-clicks the picture leaves alone go on to VLC's own view.
        unsafe { frame.setNextResponder(Some(host_view)) };
        self.panel.makeFirstResponder(Some(frame));
    }

    fn fill_host(&self) {
        let video = self.video.borrow();
        let Some(Video { host_view, frame, .. }) = &*video else { return };
        round(frame, 0.0);
        frame.setFrame(host_view.bounds());
        host_view.addSubview(frame);
        if let (Some(window), Some(picture)) = (frame.window(), frame.subviews().firstObject()) {
            window.makeFirstResponder(Some(&picture));
        }
    }

    fn hide_main(&self) {
        if !is_active() {
            return;
        }
        let main = self.main();
        if main.styleMask().contains(NSWindowStyleMask::FullScreen) {
            // Its own Space is still closing.
            later(WAIT, Pip::hide_main);
        } else {
            main.orderOut(None);
        }
    }

    fn follow_shape(&self, shape: (i32, i32)) {
        self.shape.set(shape);
        if !is_active() {
            return;
        }
        let window = flip(self.panel.frame());
        let work = work_area(self.panel.screen().as_deref(), self.panel.mtm());
        self.remember_place();
        let size = geometry::fit(self.config.get().width, shape, &work);
        let grown = Corner::nearest(&window, &work).place(size, &window);
        self.place(&geometry::pull_inside(&grown, &work));
    }

    fn place(&self, to: &Rect) {
        let (w, h) = self.shape.get();
        let min = geometry::MIN_WIDTH;
        self.panel.setContentAspectRatio(NSSize::new(w.into(), h.into()));
        self.panel.setContentMinSize(NSSize::new(min.into(), (min * h / w).into()));
        self.panel.setFrame_display(unflip(to), true);
        self.placed.set(self.panel.frame());
    }

    fn remember_place(&self) {
        let (frame, placed) = (self.panel.frame(), self.placed.get());
        if !is_active() || frame == placed {
            return;
        }
        let work = work_area(self.panel.screen().as_deref(), self.panel.mtm());
        let mut config = self.config.get();
        config.corner = Corner::nearest(&flip(frame), &work);
        if frame.size != placed.size {
            config.width = frame.size.width as i32;
        }
        self.config.set(config);
        self.placed.set(frame);
        config.save();
    }

    fn claim_hotkey(&self) {
        if self.hotkey.get().is_null() {
            let id = HotKeyId { signature: 0, id: 0 };
            let mut key = null_mut();
            unsafe {
                let target = GetEventDispatcherTarget();
                RegisterEventHotKey(KEY_P, CONTROL | OPTION, id, target, 0, &mut key);
            }
            self.hotkey.set(key);
        }
    }

    fn release_hotkey(&self) {
        let key = self.hotkey.replace(null_mut());
        if !key.is_null() {
            unsafe { UnregisterEventHotKey(key) };
        }
    }
}

unsafe fn vlc_main() -> Retained<AnyObject> {
    let class = AnyClass::get(c"VLCMain").expect("VLC's interface");
    msg_send![class, sharedInstance]
}

unsafe fn vlc_main_window() -> Retained<NSWindow> {
    msg_send![&vlc_main(), mainWindow]
}

unsafe fn is_changing_fullscreen(vout: *mut vlc::Object) -> bool {
    let main = vlc_main_window();
    let (is, changing): (bool, bool) =
        (msg_send![&main, fullscreen], msg_send![&main, inFullscreenTransition]);
    changing || is != vlc::is_fullscreen(vout).unwrap_or(is)
}

unsafe fn leave_fullscreen() -> bool {
    let main = vlc_main_window();
    if !msg_send![&main, fullscreen] {
        return false;
    }
    if msg_send![&vlc_main(), nativeFullscreenMode] {
        main.toggleFullScreen(None);
    } else {
        let _: () = msg_send![&main, leaveFullscreenWithAnimation: false];
    }
    true
}

unsafe fn add_menu_items(panel: &Panel, mtm: MainThreadMarker) {
    let menus: Retained<AnyObject> = msg_send![&vlc_main(), mainMenu];
    let fullscreen: [Option<Retained<NSMenuItem>>; 2] =
        [msg_send![&menus, fullscreenItem], msg_send![&menus, voutMenufullscreen]];
    for after in fullscreen.into_iter().flatten() {
        let Some(menu) = after.menu() else { continue };
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            ns_string!("PiP Mode"),
            Some(sel!(pipToggle:)),
            ns_string!("p"),
        );
        item.setKeyEquivalentModifierMask(
            NSEventModifierFlags::Control | NSEventModifierFlags::Option,
        );
        item.setTarget(Some(panel));
        menu.insertItem_atIndex(&item, menu.indexOfItem(&after) + 1);
    }
}

fn round(frame: &Frame, radius: f64) {
    if let Some(layer) = frame.layer() {
        layer.setCornerRadius(radius);
        layer.setMasksToBounds(radius > 0.0);
    }
}

fn work_area(screen: Option<&NSScreen>, mtm: MainThreadMarker) -> Rect {
    let main = NSScreen::mainScreen(mtm);
    flip(screen.or(main.as_deref()).map_or(NSRect::ZERO, NSScreen::visibleFrame))
}

/// AppKit counts up from the bottom, the shared geometry down from the top.
fn flip(r: NSRect) -> Rect {
    let (left, bottom) = (r.origin.x as i32, -r.origin.y as i32);
    let (w, h) = (r.size.width.round() as i32, r.size.height.round() as i32);
    Rect { left, top: bottom - h, right: left + w, bottom }
}

fn unflip(r: &Rect) -> NSRect {
    NSRect::new(
        NSPoint::new(r.left.into(), (-r.bottom).into()),
        NSSize::new((r.right - r.left).into(), (r.bottom - r.top).into()),
    )
}

const KEY_P: u32 = 35;
const CONTROL: u32 = 0x1000;
const OPTION: u32 = 0x800;

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

type EventHandler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetEventDispatcherTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: EventHandler,
        count: c_ulong,
        types: *const EventType,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(key: *mut c_void) -> i32;
}

unsafe fn listen_for_hotkey() {
    extern "C" fn pressed(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
        with(Pip::toggle);
        0
    }
    let hotkey_pressed = EventType { class: u32::from_be_bytes(*b"keyb"), kind: 5 };
    let target = GetEventDispatcherTarget();
    InstallEventHandler(target, pressed, 1, &hotkey_pressed, null_mut(), null_mut());
}
