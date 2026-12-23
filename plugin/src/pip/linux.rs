//! The floating window, on X11 or Xwayland. It lives on its own thread; VLC's threads reach it by
//! message, or share its X connection where they need an answer.
use std::ffi::{CStr, VaList, c_char, c_int, c_uint, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::cursor::Handle as CursorTheme;
use x11rb::errors::ReplyOrIdError;
use x11rb::properties::{WmHints, WmSizeHints, WmSizeHintsSpecification::UserSpecified};
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::*;
use x11rb::resource_manager;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

use crate::config::Config;
use crate::geometry::{self, Corner, Point, Rect};
use crate::vlc;

const TICK: Duration = Duration::from_millis(100);
const RETRY_HOTKEY: Duration = Duration::from_secs(1);
/// Longer than the gap between two playlist items.
const NO_VIDEO: Duration = Duration::from_millis(1500);
const WINDOW_MANAGER_LIMIT: Duration = Duration::from_millis(300);
const CURSOR_IDLE: Duration = Duration::from_millis(1500);
const RESIZE_BAND: i32 = 12;
const DRAG_THRESHOLD: i32 = 4;

const LATIN_P: u32 = 0x70;
const USUAL_P_KEY: Keycode = 33;
const ALL_DESKTOPS: u32 = u32::MAX;
/// EWMH's "a pager asks", which window managers obey without a recent click in VLC.
const FROM_PAGER: u32 = 2;
const REMOVE_STATE: u32 = 0;
const ADD_STATE: u32 = 1;

type Result<T> = std::result::Result<T, ReplyOrIdError>;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        PIP_TOGGLE,
        PIP_REFILL,
        PIP_TICK,
        PIP_CLAIM_HOTKEY,
        UTF8_STRING,
        WM_DELETE_WINDOW,
        WM_PROTOCOLS,
        WM_STATE,
        _KDE_NET_WM_WINDOW_TYPE_CRITICAL_NOTIFICATION,
        _MOTIF_WM_HINTS,
        _NET_ACTIVE_WINDOW,
        _NET_CURRENT_DESKTOP,
        _NET_FRAME_EXTENTS,
        _NET_WM_DESKTOP,
        _NET_WM_NAME,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_STATE_MAXIMIZED_HORZ,
        _NET_WM_STATE_MAXIMIZED_VERT,
        _NET_WM_STATE_STICKY,
        _NET_WM_USER_TIME,
        _NET_WM_USER_TIME_WINDOW,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_NORMAL,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WORKAREA,
    }
}

static PIP: OnceLock<Option<Pip>> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The width and height VLC last asked for, which have the picture's shape.
static SHAPE: AtomicU64 = AtomicU64::new(0);
/// Whether Qt holds its window in fullscreen.
static FULLSCREEN: AtomicBool = AtomicBool::new(false);

struct Pip {
    conn: RustConnection,
    root: Window,
    window: Window,
    atoms: Atoms,
    /// By the edges they resize: top, neither, bottom, and in each left, neither, right.
    cursors: [[Cursor; 3]; 3],
    no_cursor: Cursor,
    hotkey: Keycode,
    core: *mut vlc::Object,
    state: Mutex<State>,
}

// VLC locks its variables itself, and `Video` is dropped before its window is.
unsafe impl Send for Pip {}
unsafe impl Sync for Pip {}

struct State {
    video: Option<Video>,
    main: Option<Main>,
    config: Config,
    shape: (i32, i32),
    video_seen: Instant,
    pointer_moved: Instant,
    cursor: Cursor,
    drag: Option<Drag>,
    hotkey_released: Timestamp,
}

#[derive(Clone, Copy)]
struct Video {
    window: *mut vlc::Window,
    /// Qt's window for the video, and our child of it that VLC draws into.
    qt: Window,
    frame: Window,
}

/// VLC's main window, as its window manager last had it.
struct Main {
    window: Window,
    /// Without being maximized or fullscreen.
    place: Rect,
    /// False while VLC is in the tray.
    managed: bool,
    states: Vec<Atom>,
    desktop: Option<u32>,
    /// The sizes of its title bar and borders.
    decorations: Vec<u32>,
}

struct Drag {
    at: Point,
    start: Rect,
    now: Rect,
    edges: (i32, i32),
    moved: bool,
}

pub fn is_active() -> bool {
    ACTIVE.load(Relaxed)
}

/// `None` leaves the request to Qt.
pub unsafe fn control(_: *mut vlc::Window, query: c_int, mut args: VaList) -> Option<c_int> {
    match query {
        vlc::SET_SIZE => {
            let (width, height) = (args.next_arg::<c_uint>(), args.next_arg::<c_uint>());
            SHAPE.store(u64::from(width) << 32 | u64::from(height), Relaxed);
        }
        vlc::SET_FULLSCREEN if !is_active() => {
            FULLSCREEN.store(args.next_arg::<c_int>() != 0, Relaxed);
        }
        vlc::SET_FULLSCREEN => {}
        _ => return None,
    }
    is_active().then_some(vlc::FAILURE)
}

fn picture_size() -> Option<(i32, i32)> {
    let shape = SHAPE.load(Relaxed);
    let (width, height) = ((shape >> 32) as i32, shape as i32);
    (width > 0 && height > 0).then_some((width, height))
}

pub fn attach(window: *mut vlc::Window, qt: *mut c_void, fullscreen: bool) -> Option<*mut c_void> {
    FULLSCREEN.store(fullscreen, Relaxed);
    if PIP.get().is_none() {
        let core = unsafe { (*window).obj.libvlc };
        PIP.get_or_init(|| Pip::new(core).ok()).as_ref()?;
        std::thread::spawn(|| pip().map(Pip::run));
        unsafe {
            let name = c"pip-toggle".as_ptr();
            vlc::var_Create(core, name, vlc::VAR_VOID);
            vlc::var_AddCallback(core, name, toggle_requested, std::ptr::null_mut());
        }
    }
    let frame = pip()?.attach(window, qt as usize as Window).ok()?;
    Some(frame as usize as *mut c_void)
}

pub fn detach() {
    let _ = pip().map(Pip::detach);
}

/// Qt resized its video area.
pub fn refill() {
    post(|atoms| atoms.PIP_REFILL);
}

unsafe extern "C" fn toggle_requested(
    _: *mut vlc::Object,
    _: *const c_char,
    _: i64,
    _: i64,
    _: *mut c_void,
) -> c_int {
    post(|atoms| atoms.PIP_TOGGLE);
    vlc::SUCCESS
}

fn pip() -> Option<&'static Pip> {
    PIP.get()?.as_ref()
}

fn post(message: impl Fn(&Atoms) -> Atom) {
    if let Some(Pip { conn, window, atoms, .. }) = pip() {
        let event = ClientMessageEvent::new(32, *window, message(atoms), [0; 5]);
        let _ = conn.send_event(false, *window, EventMask::NO_EVENT, event);
        let _ = conn.flush();
    }
}

impl Pip {
    fn new(core: *mut vlc::Object) -> Result<Self> {
        let (conn, screen) = x11rb::connect(None).map_err(|_| ReplyOrIdError::IdsExhausted)?;
        let root = conn.setup().roots[screen].root;
        let atoms = Atoms::new(&conn)?.reply()?;

        let events = EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::FOCUS_CHANGE
            | EventMask::STRUCTURE_NOTIFY;
        let window = create_window(&conn, root, (1, 1), events)?;
        let set = |property, kind: Atom, values: &[u32]| {
            conn.change_property32(PropMode::REPLACE, window, property, kind, values)
        };
        let set_text = |property: Atom, kind: Atom, text: &str| {
            conn.change_property8(PropMode::REPLACE, window, property, kind, text.as_bytes())
        };
        let name = "VLC picture-in-picture";
        set_text(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into(), name)?;
        set_text(atoms._NET_WM_NAME, atoms.UTF8_STRING, name)?;
        set_text(AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into(), "vlc\0vlc\0")?;
        set(atoms.WM_PROTOCOLS, AtomEnum::ATOM.into(), &[atoms.WM_DELETE_WINDOW])?;
        // Window managers take the first type they know. In KDE only this one stays above another
        // app's fullscreen, and a tiling one lets a window float if any of its types is utility.
        let types = [
            atoms._KDE_NET_WM_WINDOW_TYPE_CRITICAL_NOTIFICATION,
            atoms._NET_WM_WINDOW_TYPE_NORMAL,
            atoms._NET_WM_WINDOW_TYPE_UTILITY,
        ];
        set(atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM.into(), &types)?;
        let no_decorations = [2, 0, 0, 0, 0];
        set(atoms._MOTIF_WM_HINTS, atoms._MOTIF_WM_HINTS, &no_decorations)?;
        WmHints { input: Some(true), ..WmHints::new() }.set(&conn, window)?;

        let keyboard = (conn.setup().min_keycode, conn.setup().max_keycode);
        let keys = conn.get_keyboard_mapping(keyboard.0, keyboard.1 - keyboard.0 + 1)?.reply()?;
        let columns = usize::from(keys.keysyms_per_keycode);
        let p = (0..columns)
            .find_map(|c| keys.keysyms.chunks(columns).position(|symbols| symbols[c] == LATIN_P));

        let state = Mutex::new(State {
            video: None,
            main: None,
            config: Config::DEFAULT,
            shape: (16, 9),
            video_seen: Instant::now(),
            pointer_moved: Instant::now(),
            cursor: NONE,
            drag: None,
            hotkey_released: 0,
        });
        Ok(Self {
            root,
            window,
            atoms,
            cursors: load_cursors(&conn, screen)?,
            no_cursor: create_empty_cursor(&conn, root)?,
            hotkey: p.map_or(USUAL_P_KEY, |p| keyboard.0 + p as u8),
            core,
            state,
            conn,
        })
    }

    fn run(&self) {
        while let Ok(mut event) = self.conn.wait_for_event() {
            while let Ok(Some(next)) = self.conn.poll_for_event() {
                let outdated =
                    matches!((&event, &next), (Event::MotionNotify(_), Event::MotionNotify(_)));
                if !outdated {
                    let _ = self.handle(event);
                }
                event = next;
            }
            let _ = self.handle(event);
            let _ = self.conn.flush();
        }
    }

    fn handle(&self, event: Event) -> Result<()> {
        let state = &mut *self.state.lock().unwrap();
        match event {
            Event::ClientMessage(e) => self.message(state, e.type_, e.data.as_data32()[0]),
            // A held key repeats as a release and a press at the same moment.
            Event::KeyPress(e) if e.event == self.root && e.time != state.hotkey_released => {
                self.toggle(state)
            }
            Event::KeyRelease(e) if e.event == self.root => {
                state.hotkey_released = e.time;
                Ok(())
            }
            Event::KeyPress(e) | Event::KeyRelease(e) if e.event == self.window => {
                self.send_to_vlc(state, |main| KeyPressEvent { event: main, child: NONE, ..e })
            }
            Event::FocusIn(e) => self.send_to_vlc(state, |main| FocusInEvent { event: main, ..e }),
            Event::ConfigureNotify(_) if is_active() => self.fill(state),
            Event::MotionNotify(e) => {
                self.pointer_moved(state, Point { x: e.root_x.into(), y: e.root_y.into() })
            }
            Event::ButtonPress(e) => match e.detail {
                1 => self.press(state, Point { x: e.root_x.into(), y: e.root_y.into() }),
                4 => self.scroll(vlc::KEY_WHEEL_UP, e.state),
                5 => self.scroll(vlc::KEY_WHEEL_DOWN, e.state),
                6 => self.scroll(vlc::KEY_WHEEL_LEFT, e.state),
                7 => self.scroll(vlc::KEY_WHEEL_RIGHT, e.state),
                _ => Ok(()),
            },
            Event::ButtonRelease(e) => match e.detail {
                1 => self.release(state, Point { x: e.root_x.into(), y: e.root_y.into() }),
                3 => self.set_core(c"intf-popupmenu", vlc::VAR_BOOL, 1),
                _ => Ok(()),
            },
            _ => Ok(()),
        }
    }

    fn message(&self, state: &mut State, message: Atom, data: u32) -> Result<()> {
        let atoms = &self.atoms;
        if message == atoms.PIP_TOGGLE {
            self.toggle(state)
        } else if message == atoms.PIP_REFILL {
            self.fill(state)
        } else if message == atoms.PIP_CLAIM_HOTKEY {
            self.claim_hotkey(state)
        } else if message == atoms.PIP_TICK && is_active() {
            self.tick(state)
        } else if data == atoms.WM_DELETE_WINDOW && is_active() {
            self.leave(state, true)
        } else {
            Ok(())
        }
    }

    fn attach(&self, window: *mut vlc::Window, qt: Window) -> Result<Window> {
        let state = &mut *self.state.lock().unwrap();
        let parent = if is_active() { self.window } else { qt };
        let frame = create_window(&self.conn, parent, (1, 1), EventMask::NO_EVENT)?;
        self.conn.map_window(frame)?;
        state.video = Some(Video { window, qt, frame });
        self.fill(state)?;
        self.claim_hotkey(state)?;
        Ok(frame)
    }

    fn detach(&self) -> Result<()> {
        let state = &mut *self.state.lock().unwrap();
        if let Some(video) = state.video.take() {
            self.conn.destroy_window(video.frame)?;
        }
        if !is_active() {
            self.release_hotkey()?;
        }
        Ok(self.conn.sync()?)
    }

    fn toggle(&self, state: &mut State) -> Result<()> {
        if is_active() { self.leave(state, true) } else { self.enter(state) }
    }

    fn enter(&self, state: &mut State) -> Result<()> {
        let Some(video) = state.video else { return Ok(()) };
        let atoms = &self.atoms;
        let window = self.main_window(video.qt)?;
        let was_focused = self.is_focused(window)?;
        let place = self.place_of(window)?;
        let work = self.work_area(&place)?;
        let main = Main {
            window,
            managed: self.is_managed(window)?,
            states: self.get(window, atoms._NET_WM_STATE)?,
            desktop: self.get(window, atoms._NET_WM_DESKTOP)?.first().copied(),
            decorations: Vec::new(),
            place,
        };
        state.main = Some(main);
        state.config = Config::load();
        state.shape = picture_size().unwrap_or(state.shape);
        state.video_seen = Instant::now();
        state.pointer_moved = Instant::now();
        ACTIVE.store(true, Relaxed);

        let size = geometry::fit(state.config.width, state.shape, &work);
        let place = state.config.corner.place(size, &geometry::inset(&work, state.config.margin));
        let states = [atoms._NET_WM_STATE_ABOVE, atoms._NET_WM_STATE_STICKY];
        self.show(self.window, &place, &states, Some(ALL_DESKTOPS))?;
        self.conn.reparent_window(video.frame, self.window, 0, 0)?;
        self.fill(state)?;
        if let Some(main) = &mut state.main
            && main.managed
        {
            main.place = self.normal_place(main)?;
            main.decorations = self.get(window, atoms._NET_FRAME_EXTENTS)?;
            self.withdraw(window)?;
            self.wait_for(|| Ok(!self.is_managed(window)?))?;
            self.set(window, atoms._NET_WM_STATE, AtomEnum::ATOM, &main.states)?;
        }
        if was_focused {
            self.activate(self.window)?;
        }
        std::thread::spawn(|| {
            while is_active() {
                std::thread::sleep(TICK);
                post(|atoms| atoms.PIP_TICK);
            }
        });
        Ok(())
    }

    fn leave(&self, state: &mut State, activate: bool) -> Result<()> {
        ACTIVE.store(false, Relaxed);
        state.drag = None;
        let activate = activate || self.is_focused(self.window)?;
        match state.video {
            Some(video) => {
                self.conn.reparent_window(video.frame, video.qt, 0, 0)?;
                self.fill(state)?;
            }
            None => self.release_hotkey()?,
        }
        if let Some(main) = state.main.take() {
            if main.managed {
                self.show_main(state, &main)?;
            } else if activate {
                // In the tray. Only VLC itself can bring it back from there.
                self.set_core(c"intf-show", vlc::VAR_BOOL, 1)?;
            }
            if activate {
                self.activate(main.window)?;
            }
        }
        self.withdraw(self.window)
    }

    fn show_main(&self, state: &State, main: &Main) -> Result<()> {
        let (fullscreen, minimized) =
            (self.atoms._NET_WM_STATE_FULLSCREEN, self.atoms._NET_WM_STATE_HIDDEN);
        let mut states = main.states.clone();
        let ended = FULLSCREEN.load(Relaxed) && state.video.is_none();
        states.retain(|&s| s != minimized && !(s == fullscreen && ended));
        // VLC resizes its window for the next video even while it is hidden.
        let now = self.place_of(main.window)?;
        let Rect { left, top, .. } = main.place;
        let mut place = main.place;
        if !self.fills_screen(&main.states) {
            place.right = left + now.right - now.left;
            place.bottom = top + now.bottom - now.top;
        }
        let (filling, plain): (Vec<Atom>, Vec<Atom>) =
            states.into_iter().partition(|&state| self.fills_screen(&[state]));
        let decorations = self.atoms._NET_FRAME_EXTENTS;
        self.conn.delete_property(main.window, decorations)?;
        self.show(main.window, &place, &plain, main.desktop)?;
        // GNOME cannot maximize a window before it is on screen and has its title bar.
        self.wait_for(|| {
            let same = self.get(main.window, decorations)? == main.decorations;
            Ok(same && self.is_managed(main.window)?)
        })?;
        self.wait_for(|| {
            let now = self.get(main.window, self.atoms._NET_WM_STATE)?;
            let done = filling.iter().all(|s| now.contains(s));
            if !done {
                self.change_filling(main.window, ADD_STATE, &filling)?;
            }
            Ok(done)
        })
    }

    /// Hands a window to the window manager, which must not focus it by itself.
    fn show(&self, window: Window, to: &Rect, states: &[Atom], desktop: Option<u32>) -> Result<()> {
        let hints = WmSizeHints::get_normal_hints(&self.conn, window)?.reply()?;
        WmSizeHints {
            position: Some((UserSpecified, to.left, to.top)),
            win_gravity: Some(Gravity::STATIC),
            ..hints.unwrap_or_default()
        }
        .set_normal_hints(&self.conn, window)?;
        self.set(window, self.atoms._NET_WM_STATE, AtomEnum::ATOM, states)?;
        // Qt keeps this time on a window of its own.
        let holder = self.get(window, self.atoms._NET_WM_USER_TIME_WINDOW)?;
        let holder = holder.first().copied().unwrap_or(window);
        self.set(holder, self.atoms._NET_WM_USER_TIME, AtomEnum::CARDINAL, &[0])?;
        if let Some(desktop) = desktop {
            self.set(window, self.atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[desktop])?;
        }
        self.place(window, to)?;
        self.conn.map_window(window)?;
        Ok(())
    }

    /// Takes a window from the window manager. Minimizing VLC's window instead would hide its
    /// dialogs too, and VLC restores a minimized window for each video.
    fn withdraw(&self, window: Window) -> Result<()> {
        self.conn.unmap_window(window)?;
        let gone = UnmapNotifyEvent {
            response_type: UNMAP_NOTIFY_EVENT,
            sequence: 0,
            event: self.root,
            window,
            from_configure: false,
        };
        self.tell_window_manager(gone)
    }

    fn activate(&self, window: Window) -> Result<()> {
        let data = [FROM_PAGER, CURRENT_TIME, 0, 0, 0];
        let active = self.atoms._NET_ACTIVE_WINDOW;
        self.tell_window_manager(ClientMessageEvent::new(32, window, active, data))
    }

    fn tell_window_manager(&self, event: impl Into<[u8; 32]>) -> Result<()> {
        let to = EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT;
        self.conn.send_event(false, self.root, to, event)?;
        Ok(())
    }

    /// Fits VLC's video into its parent, and tells VLC, which does not look by itself.
    fn fill(&self, state: &State) -> Result<()> {
        let Some(video) = state.video else { return Ok(()) };
        let parent = if is_active() { self.window } else { video.qt };
        let size = self.conn.get_geometry(parent)?.reply()?;
        let (width, height) = (size.width.into(), size.height.into());
        let size = ConfigureWindowAux::new().width(width).height(height);
        self.conn.configure_window(video.frame, &size)?;
        self.conn.sync()?;
        unsafe {
            if let Some(resized) = (*video.window).owner.resized {
                resized(video.window, width, height);
            }
        }
        Ok(())
    }

    fn tick(&self, state: &mut State) -> Result<()> {
        let Some(video) = state.video else {
            if state.video_seen.elapsed() > NO_VIDEO {
                self.leave(state, false)?;
            }
            return Ok(());
        };
        state.video_seen = Instant::now();
        unsafe { vlc::hold_fullscreen((*video.window).obj.parent, FULLSCREEN.load(Relaxed)) };
        let main = self.main_window(video.qt)?;
        if self.is_managed(main)? {
            self.withdraw(main)?;
        }
        if state.drag.is_none() {
            self.follow_shape(state)?;
            if state.pointer_moved.elapsed() > CURSOR_IDLE {
                self.set_cursor(state, self.no_cursor)?;
            }
        }
        Ok(())
    }

    fn follow_shape(&self, state: &mut State) -> Result<()> {
        let Some(shape) = picture_size() else { return Ok(()) };
        if shape == state.shape {
            return Ok(());
        }
        state.shape = shape;
        let window = self.place_of(self.window)?;
        let work = self.work_area(&window)?;
        let size = geometry::fit(state.config.width, shape, &work);
        let grown = Corner::nearest(&window, &work).place(size, &window);
        self.place(self.window, &geometry::pull_inside(&grown, &work))
    }

    fn press(&self, state: &mut State, at: Point) -> Result<()> {
        let start = self.place_of(self.window)?;
        let edges = geometry::edges(at, &start, RESIZE_BAND);
        state.drag = Some(Drag { at, start, now: start, edges, moved: false });
        self.activate(self.window)
    }

    fn pointer_moved(&self, state: &mut State, to: Point) -> Result<()> {
        state.pointer_moved = Instant::now();
        let Some(drag) = &mut state.drag else {
            let (x, y) = geometry::edges(to, &self.place_of(self.window)?, RESIZE_BAND);
            return self.set_cursor(state, self.cursors[(y + 1) as usize][(x + 1) as usize]);
        };
        let by = (to.x - drag.at.x, to.y - drag.at.y);
        drag.moved |= by.0.abs().max(by.1.abs()) > DRAG_THRESHOLD;
        if drag.moved {
            let work = self.work_area(&drag.now)?;
            drag.now = geometry::drag(&drag.start, by, drag.edges, state.shape, &work);
            self.place(self.window, &drag.now)?;
        }
        Ok(())
    }

    fn release(&self, state: &mut State, at: Point) -> Result<()> {
        let Some(Drag { start, edges, moved, now, .. }) = state.drag.take() else { return Ok(()) };
        if moved {
            state.config.corner = Corner::nearest(&now, &self.work_area(&now)?);
            if edges != (0, 0) {
                state.config.width = now.right - now.left;
            }
            state.config.save();
        } else if edges == (0, 0) {
            click_video(state, Point { x: at.x - start.left, y: at.y - start.top });
        }
        Ok(())
    }

    fn scroll(&self, mut key: i64, held: KeyButMask) -> Result<()> {
        for (modifier, flag) in [
            (KeyButMask::CONTROL, vlc::KEY_CTRL),
            (KeyButMask::SHIFT, vlc::KEY_SHIFT),
            (KeyButMask::MOD1, vlc::KEY_ALT),
        ] {
            if held.contains(modifier) {
                key |= flag;
            }
        }
        self.set_core(c"key-pressed", vlc::VAR_INTEGER, key)
    }

    fn set_core(&self, name: &CStr, kind: c_int, value: i64) -> Result<()> {
        unsafe { vlc::var_SetChecked(self.core, name.as_ptr(), kind, value) };
        Ok(())
    }

    fn set_cursor(&self, state: &mut State, cursor: Cursor) -> Result<()> {
        if state.cursor != cursor {
            state.cursor = cursor;
            let look = ChangeWindowAttributesAux::new().cursor(cursor);
            self.conn.change_window_attributes(self.window, &look)?;
        }
        Ok(())
    }

    /// Another VLC can hold the hotkey, so this keeps asking until that one lets go.
    fn claim_hotkey(&self, state: &State) -> Result<()> {
        if state.video.is_none() && !is_active() {
            return Ok(());
        }
        for held in hotkey_modifiers() {
            let grab = GrabMode::ASYNC;
            let asked = self.conn.grab_key(false, self.root, held, self.hotkey, grab, grab)?;
            if asked.check().is_err() {
                std::thread::spawn(|| {
                    std::thread::sleep(RETRY_HOTKEY);
                    post(|atoms| atoms.PIP_CLAIM_HOTKEY);
                });
                break;
            }
        }
        Ok(())
    }

    fn release_hotkey(&self) -> Result<()> {
        for held in hotkey_modifiers() {
            self.conn.ungrab_key(self.hotkey, self.root, held)?;
        }
        Ok(())
    }

    /// VLC's window cannot have the keyboard while it is hidden, but Qt takes sent events too.
    fn send_to_vlc<E: Into<[u8; 32]>>(
        &self,
        state: &State,
        event: impl FnOnce(Window) -> E,
    ) -> Result<()> {
        if let Some(main) = &state.main {
            let event = event(main.window);
            self.conn.send_event(false, main.window, EventMask::NO_EVENT, event)?;
        }
        Ok(())
    }

    /// The window manager marks the windows it has, and may put them inside a frame.
    fn main_window(&self, mut window: Window) -> Result<Window> {
        loop {
            let parent = self.conn.query_tree(window)?.reply()?.parent;
            if parent == self.root || self.is_managed(window)? {
                return Ok(window);
            }
            window = parent;
        }
    }

    fn is_focused(&self, window: Window) -> Result<bool> {
        Ok(self.get(self.root, self.atoms._NET_ACTIVE_WINDOW)?.contains(&window))
    }

    fn is_managed(&self, window: Window) -> Result<bool> {
        Ok(self.get(window, self.atoms.WM_STATE)?.first().is_some_and(|&state| state != 0))
    }

    /// Only the window manager knows where a maximized or fullscreen window belongs, so this has
    /// it put back first.
    fn normal_place(&self, main: &Main) -> Result<Rect> {
        let decorations = self.atoms._NET_FRAME_EXTENTS;
        let fullscreen = main.states.contains(&self.atoms._NET_WM_STATE_FULLSCREEN);
        let bare = self.get(main.window, decorations)?;
        self.change_filling(main.window, REMOVE_STATE, &main.states)?;
        if self.fills_screen(&main.states) {
            // GNOME gives a window its title bar back a moment after its size.
            self.wait_for(|| {
                let decorated = !fullscreen || self.get(main.window, decorations)? != bare;
                Ok(decorated && self.place_of(main.window)? != main.place)
            })?;
        }
        self.place_of(main.window)
    }

    /// Gives the window manager a moment to do what it was asked.
    fn wait_for(&self, done: impl Fn() -> Result<bool>) -> Result<()> {
        let asked = Instant::now();
        while !done()? && asked.elapsed() < WINDOW_MANAGER_LIMIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    /// Adds or removes those of the states that make a window fill the screen.
    fn change_filling(&self, window: Window, action: u32, states: &[Atom]) -> Result<()> {
        for [first, second] in self.filling_states() {
            if states.contains(&first) || states.contains(&second) {
                let data = [action, first, second, FROM_PAGER, 0];
                let kind = self.atoms._NET_WM_STATE;
                self.tell_window_manager(ClientMessageEvent::new(32, window, kind, data))?;
            }
        }
        Ok(())
    }

    fn fills_screen(&self, states: &[Atom]) -> bool {
        self.filling_states().as_flattened().iter().any(|state| states.contains(state))
    }

    fn filling_states(&self) -> [[Atom; 2]; 2] {
        let atoms = &self.atoms;
        [
            [atoms._NET_WM_STATE_MAXIMIZED_HORZ, atoms._NET_WM_STATE_MAXIMIZED_VERT],
            [atoms._NET_WM_STATE_FULLSCREEN, NONE],
        ]
    }

    fn get(&self, window: Window, property: Atom) -> Result<Vec<u32>> {
        let any = AtomEnum::ANY;
        let reply = self.conn.get_property(false, window, property, any, 0, 1024)?.reply()?;
        Ok(reply.value32().map(Iterator::collect).unwrap_or_default())
    }

    fn set(&self, window: Window, property: Atom, kind: AtomEnum, values: &[u32]) -> Result<()> {
        self.conn.change_property32(PropMode::REPLACE, window, property, kind, values)?;
        Ok(())
    }

    fn place(&self, window: Window, to: &Rect) -> Result<()> {
        let (width, height) = ((to.right - to.left) as u32, (to.bottom - to.top) as u32);
        let place = ConfigureWindowAux::new().x(to.left).y(to.top).width(width).height(height);
        self.conn.configure_window(window, &place)?;
        Ok(())
    }

    fn place_of(&self, window: Window) -> Result<Rect> {
        let size = self.conn.get_geometry(window)?.reply()?;
        let at = self.conn.translate_coordinates(window, self.root, 0, 0)?.reply()?;
        Ok(rect(at.dst_x, at.dst_y, size.width, size.height))
    }

    /// The part of the window's monitor that panels leave free.
    fn work_area(&self, window: &Rect) -> Result<Rect> {
        let (x, y) = ((window.left + window.right) / 2, (window.top + window.bottom) / 2);
        let distance = |area: &Rect| {
            let past = |p: i32, low: i32, high: i32| (low - p).max(p - high).max(0);
            past(x, area.left, area.right) + past(y, area.top, area.bottom)
        };
        let monitors = self.conn.randr_get_monitors(self.root, true)?.reply()?.monitors;
        let monitors = monitors.iter().map(|m| rect(m.x, m.y, m.width, m.height));
        let monitor = monitors.min_by_key(distance).unwrap_or(self.place_of(self.root)?);

        let desktop = self.get(self.root, self.atoms._NET_CURRENT_DESKTOP)?;
        let areas = self.get(self.root, self.atoms._NET_WORKAREA)?;
        let area = areas.as_chunks().0.get(desktop.first().map_or(0, |&d| d as usize));
        let Some(&[x, y, w, h]) = area else { return Ok(monitor) };
        let area = rect(x as i16, y as i16, w as u16, h as u16);
        Ok(Rect {
            left: monitor.left.max(area.left),
            top: monitor.top.max(area.top),
            right: monitor.right.min(area.right),
            bottom: monitor.bottom.min(area.bottom),
        })
    }
}

/// For DVD menus.
fn click_video(state: &State, at: Point) {
    let Some(video) = state.video else { return };
    // Mouse movement would bring up Qt's fullscreen controls.
    if FULLSCREEN.load(Relaxed) {
        return;
    }
    for kind in [vlc::MOUSE_MOVED, vlc::MOUSE_PRESSED, vlc::MOUSE_RELEASED] {
        let event = vlc::MouseEvent { kind, x: at.x, y: at.y, button: 0 };
        unsafe {
            if let Some(mouse) = (*video.window).owner.mouse {
                mouse(video.window, (&raw const event).cast());
            }
        }
    }
}

/// Ctrl+Alt, whether or not Caps Lock and Num Lock are on.
fn hotkey_modifiers() -> [ModMask; 4] {
    let held = ModMask::CONTROL | ModMask::M1;
    [held, held | ModMask::LOCK, held | ModMask::M2, held | ModMask::LOCK | ModMask::M2]
}

fn rect(x: i16, y: i16, width: u16, height: u16) -> Rect {
    let (left, top) = (x.into(), y.into());
    Rect { left, top, right: left + i32::from(width), bottom: top + i32::from(height) }
}

fn create_window(
    conn: &RustConnection,
    parent: Window,
    (width, height): (u16, u16),
    events: EventMask,
) -> Result<Window> {
    let window = conn.generate_id()?;
    let look = CreateWindowAux::new().background_pixel(0).event_mask(events);
    let kind = WindowClass::INPUT_OUTPUT;
    let (depth, visual) = (COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT);
    conn.create_window(depth, window, parent, 0, 0, width, height, 0, kind, visual, &look)?;
    Ok(window)
}

fn load_cursors(conn: &RustConnection, screen: usize) -> Result<[[Cursor; 3]; 3]> {
    let resources = resource_manager::new_from_default(conn)?;
    let theme = CursorTheme::new(conn, screen, &resources)?.reply()?;
    let mut cursors = [[NONE; 3]; 3];
    let names = [
        ["nw-resize", "n-resize", "ne-resize"],
        ["w-resize", "left_ptr", "e-resize"],
        ["sw-resize", "s-resize", "se-resize"],
    ];
    for (cursor, name) in cursors.as_flattened_mut().iter_mut().zip(names.as_flattened()) {
        *cursor = theme.load_cursor(conn, name)?;
    }
    Ok(cursors)
}

fn create_empty_cursor(conn: &RustConnection, root: Window) -> Result<Cursor> {
    let (pixel, clear, cursor) = (conn.generate_id()?, conn.generate_id()?, conn.generate_id()?);
    conn.create_pixmap(1, pixel, root, 1, 1)?;
    conn.create_gc(clear, pixel, &CreateGCAux::new().foreground(0))?;
    conn.poly_fill_rectangle(pixel, clear, &[Rectangle { x: 0, y: 0, width: 1, height: 1 }])?;
    conn.create_cursor(cursor, pixel, pixel, 0, 0, 0, 0, 0, 0, 0, 0)?;
    Ok(cursor)
}
