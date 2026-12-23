//! Drives a copy of the installed VLC 3 with the release build and checks what a user would see.
//! `real_input` moves the real mouse, so it only runs with `--ignored`.
mod desktop;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use desktop::*;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_MENU};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WIDE: &str = "wide.mkv";
const TALL: &str = "tall.mkv";

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Vlc {
    process: Child,
    main: HWND,
    /// VLC saves its window layout here whatever `--config` says.
    layout: (PathBuf, Option<Vec<u8>>),
    port: u16,
    _turn: MutexGuard<'static, ()>,
}

impl Vlc {
    fn play(args: &[&str]) -> Self {
        see_real_pixels();
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let home = std::env::temp_dir().join("vlc-pip-test");
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("vlc")).unwrap();

        let layout =
            PathBuf::from(std::env::var("APPDATA").unwrap()).join(r"vlc\vlc-qt-interface.ini");
        let saved = std::fs::read(&layout).ok();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        static VLC: LazyLock<PathBuf> = LazyLock::new(copy_of_vlc);
        let mut command = Command::new(VLC.join("vlc.exe"));
        command
            .env("APPDATA", &home)
            .arg(format!("--config={}", home.join("vlcrc").display()))
            .arg(format!("--rc-host=127.0.0.1:{port}"))
            .args(["--extraintf=oldrc", "--rc-quiet", "--no-crashdump", "--no-one-instance"])
            .args(["--aout=directsound", "--no-volume-save", "--no-video-title-show"])
            .args(["--no-qt-privacy-ask", "--no-qt-updates-notif", "--no-qt-recentplay"])
            .args(args)
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/media"));
        let mut vlc = Self {
            process: command.spawn().unwrap(),
            main: std::ptr::null_mut(),
            layout: (layout, saved),
            port,
            _turn: turn,
        };
        let played = |time: &str| time.trim().parse().is_ok_and(|seconds: u32| seconds > 0);
        eventually("VLC plays the video in its window", || {
            // On CI, VLC crashes in about 1 of 100 starts, with or without the plugin.
            if vlc.process.try_wait().unwrap().is_some() {
                vlc.process = command.spawn().unwrap();
            }
            vlc.main = window_of(vlc.process.id(), "Qt5QWindowIcon");
            // No other window may cover what the tests look at.
            let stay = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            unsafe { SetWindowPos(vlc.main, HWND_TOPMOST, 0, 0, 0, 0, stay) };
            // VLC ignores keys in its first second.
            vlc.try_ask("get_time").is_some_and(|answer| answer.lines().any(played))
                && moving(rect(vlc.picture()))
        });
        vlc
    }

    /// The part of VLC's own window that shows the video. Null while it floats.
    fn picture(&self) -> HWND {
        child_of(self.main, "VlcPipFrame")
    }

    fn pip(&self) -> HWND {
        window_of(self.process.id(), "VlcPip")
    }

    fn floating(&self) -> bool {
        visible(self.pip())
    }

    fn press_hotkey(&self) {
        unsafe { PostMessageW(self.pip(), WM_HOTKEY, 0, 0) };
    }

    fn enter(&self) -> HWND {
        self.press_hotkey();
        eventually("the video floats", || self.floating() && moving(rect(self.pip())));
        self.pip()
    }

    fn leave(&self) {
        self.press_hotkey();
        eventually("the video is back in VLC", || !self.floating() && moving(rect(self.picture())));
    }

    /// Asks VLC itself, over its remote control interface.
    fn ask(&self, command: &str) -> String {
        self.try_ask(command).expect("VLC crashed")
    }

    fn try_ask(&self, command: &str) -> Option<String> {
        let mut rc = TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        rc.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        rc.write_all(format!("{command}\n").as_bytes()).ok()?;
        let mut answer = Vec::new();
        let _ = rc.read_to_end(&mut answer);
        Some(String::from_utf8_lossy(&answer).into_owned())
    }

    /// The line VLC marks as chosen in a list of tracks.
    fn chosen(&self, list: &str) -> usize {
        let mut line = None;
        eventually("VLC lists its tracks", || {
            line = self.ask(list).lines().position(|l| l.trim_end().ends_with('*'));
            line.is_some()
        });
        line.unwrap()
    }

    fn quit(mut self) {
        unsafe { PostMessageW(self.main, WM_CLOSE, 0, 0) };
        let mut code = None;
        eventually("VLC exits", || {
            code = self.process.try_wait().unwrap();
            code.is_some()
        });
        assert!(code.unwrap().success(), "VLC crashed on exit: {code:?}");
    }
}

impl Drop for Vlc {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        if let (path, Some(saved)) = &self.layout {
            let _ = std::fs::write(path, saved);
        }
    }
}

/// VLC with the plugin added the way the README says.
fn copy_of_vlc() -> PathBuf {
    let plugin = Path::new(env!("CARGO_MANIFEST_DIR"));
    let vlc = plugin.join(r"target\vlc");
    let installed = std::env::var("VLC_DIR").unwrap_or(r"C:\Program Files\VideoLAN\VLC".into());
    let copied = Command::new("robocopy")
        .args([installed.as_ref(), vlc.as_os_str()])
        .args(["/MIR", "/MT", "/NJH", "/NJS", "/NFL", "/NDL", "/NP"])
        .status()
        .unwrap();
    assert!(copied.code().is_some_and(|code| code < 8), "copying VLC failed");
    for (from, to) in [
        (r"target\release\libpip_plugin.dll", r"plugins\video_output\libpip_plugin.dll"),
        (r"..\lua\extensions\pip.lua", r"lua\extensions\pip.lua"),
    ] {
        std::fs::copy(plugin.join(from), vlc.join(to)).unwrap();
    }
    vlc
}

fn eventually(what: &str, mut happened: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !happened() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn size(r: RECT) -> (i32, i32) {
    (r.right - r.left, r.bottom - r.top)
}

fn has_shape(r: RECT, w: i32, h: i32) -> bool {
    let (width, height) = size(r);
    (width * h / w - height).abs() <= 2
}

#[test]
fn floats_and_returns() {
    let vlc = Vlc::play(&[WIDE]);
    let layout = || (bounds(vlc.main), bounds(vlc.picture()));
    let before = layout();

    let pip = vlc.enter();
    let (floating, work) = (rect(pip), work_area(pip));
    assert_eq!(size(floating), (480, 270));
    assert_eq!((work.right - floating.right, work.bottom - floating.bottom), (16, 16));
    assert!(topmost(pip));
    assert!(!paints(vlc.main), "VLC's own window should be out of sight");
    eventually("the video fills the window", || !has_bars(floating));

    vlc.leave();
    assert_eq!(layout(), before);
    assert!(paints(vlc.main));

    vlc.enter();
    vlc.quit();
}

#[test]
fn survives_quick_toggles() {
    let vlc = Vlc::play(&[WIDE]);
    for _ in 0..60 {
        vlc.press_hotkey();
        std::thread::sleep(Duration::from_millis(100));
        vlc.press_hotkey();
        eventually("VLC is visible again", || !vlc.floating() && paints(vlc.main));
    }
    eventually("the video still plays in VLC", || moving(rect(vlc.picture())));
    vlc.quit();
}

#[test]
fn follows_the_playlist() {
    let vlc = Vlc::play(&[WIDE, ":stop-time=5", TALL, ":stop-time=5"]);
    let before = bounds(vlc.main);
    let corner = rect(vlc.enter());

    eventually("the window takes the next video's shape", || {
        let now = rect(vlc.pip());
        has_shape(now, 3, 4) && moving(now) && !has_bars(now)
    });
    let now = rect(vlc.pip());
    assert_eq!((now.right, now.bottom), (corner.right, corner.bottom));

    eventually("the window closes once nothing plays", || !vlc.floating() && paints(vlc.main));
    assert_eq!((bounds(vlc.main).0, bounds(vlc.main).1), (before.0, before.1));
    vlc.quit();
}

#[test]
fn keeps_vlc_controls() {
    let vlc = Vlc::play(&[WIDE]);
    let pip = vlc.enter();

    eventually("the wheel boosts the volume past 100%", || {
        unsafe { PostMessageW(pip, WM_MOUSEWHEEL, 120 << 16, 0) };
        let answer = vlc.ask("volume");
        answer.split(|c: char| !c.is_ascii_digit()).any(|n| n.parse().is_ok_and(|n: u32| n > 256))
    });

    let (audio, subtitle) = (vlc.chosen("atrack"), vlc.chosen("strack"));
    type_key(vlc.main, b'B');
    type_key(vlc.main, b'V');
    eventually("B changes the audio track", || vlc.chosen("atrack") != audio);
    eventually("V changes the subtitles", || vlc.chosen("strack") != subtitle);

    unsafe { PostMessageW(pip, WM_NCRBUTTONUP, HTCAPTION as usize, 0) };
    let menu = || window_of(vlc.process.id(), "Qt5QWindowPopupDropShadowSaveBits");
    eventually("a right-click opens VLC's menu", || visible(menu()));
    type_key(menu(), 0x1B);
    eventually("Esc closes the menu", || !visible(menu()));
    assert!(vlc.floating());
    vlc.quit();
}

#[test]
fn stays_small_from_fullscreen() {
    let vlc = Vlc::play(&[WIDE]);
    type_key(vlc.main, b'F');
    eventually("VLC goes fullscreen", || size(rect(vlc.main)) == screen());
    let floating = rect(vlc.enter());

    for key in [b'F', 0x1B] {
        type_key(vlc.main, key);
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(size(rect(vlc.pip())), size(floating));
        assert!(!paints(vlc.main));
    }

    vlc.leave();
    assert_eq!(size(rect(vlc.main)), screen());
    type_key(vlc.main, b'F');
    eventually("F still leaves fullscreen", || size(rect(vlc.main)) != screen());
    vlc.quit();
}

#[test]
fn works_with_direct3d_and_gdi() {
    for output in ["--vout=direct3d11", "--vout=direct3d9", "--vout=wingdi"] {
        let vlc = Vlc::play(&[output, WIDE]);
        vlc.enter();
        vlc.leave();
        vlc.enter();
    }
}

#[test]
#[ignore = "moves the real mouse"]
fn real_input() {
    let vlc = Vlc::play(&[WIDE]);
    chord(&[VK_CONTROL, VK_MENU, u16::from(b'P')]);
    eventually("Ctrl+Alt+P floats the video", || vlc.floating() && moving(rect(vlc.pip())));
    let start = rect(vlc.pip());
    let middle = ((start.left + start.right) / 2, (start.top + start.bottom) / 2);

    drag(middle, (middle.0 - 300, middle.1 - 200));
    let moved = rect(vlc.pip());
    assert_eq!((start.left - moved.left, start.top - moved.top), (300, 200));
    assert_eq!(size(moved), size(start));

    drag((moved.left + 2, moved.top + 2), (moved.left - 158, moved.top - 88));
    let resized = rect(vlc.pip());
    assert_eq!((resized.right, resized.bottom), (moved.right, moved.bottom));
    assert!(size(resized).0 > size(moved).0 + 140);
    assert!(has_shape(resized, 16, 9));
    eventually("the video fills the new size", || moving(resized) && !has_bars(resized));

    double_click((resized.left + 200, resized.top + 100));
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(size(rect(vlc.pip())), size(resized), "a double-click must not go fullscreen");

    let audio = vlc.chosen("atrack");
    chord(&[u16::from(b'B')]);
    eventually("a clicked window takes VLC's keys", || vlc.chosen("atrack") != audio);

    let (w, h) = size(resized);
    drag((resized.left + w / 2, resized.top + h / 2), (w / 2 + 40, h / 2 + 40));
    chord(&[VK_CONTROL, VK_MENU, u16::from(b'P')]);
    eventually("Ctrl+Alt+P brings the video back", || !vlc.floating() && foreground(vlc.main));

    let (again, work) = (rect(vlc.enter()), work_area(vlc.main));
    assert_eq!(size(again), size(resized));
    assert_eq!((again.left - work.left, again.top - work.top), (16, 16));
    vlc.quit();
}
