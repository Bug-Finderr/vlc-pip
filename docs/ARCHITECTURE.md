# Architecture

`libpip_plugin` is a VLC 3 plugin. VLC asks a *window provider* module for the window it draws video into, and normally its interface answers: Qt on Windows and Linux, a native one on macOS. This plugin answers first, asks the interface for the real window, and puts a frame window of its own in between:

```mermaid
flowchart LR
    subgraph VLC["VLC's main window"]
        QT["The interface's video area"]
    end
    subgraph PIP["Floating window (ours)"]
        SPOT["on top of everything"]
    end
    FRAME["Our frame, with VLC's live video inside"]
    FRAME -->|normally| QT
    FRAME -->|in PiP| SPOT
```

Entering PiP moves the frame to the floating window and leaving moves it back. The video output never restarts, so there is no gap, copy or second player, and VLC's own window keeps its size, place and fullscreen state.

## What PiP must do

- Keep every VLC feature: shortcuts, wheel volume, right-click menu, subtitles, playlist.
- Take the shape of the playing video, with no bars, and follow the playlist when the shape changes.
- Stay where the user drops it. The size and nearest corner are remembered.
- Never go fullscreen. A VLC that was fullscreen is fullscreen again afterwards.
- Close by itself once nothing plays, leaving VLC's window where it was.

## How VLC keeps working in PiP on Windows

- **Keyboard.** VLC's main window is hidden with an empty window region and gets the keyboard whenever the floating window is clicked, so VLC handles every shortcut itself. It does not when it is on another virtual desktop, because Windows would switch there. Minimizing it breaks some shortcuts, and cloaking it also hides its dialogs.
- **Mouse.** The frame is disabled in PiP, so Windows sends mouse input to the floating window. The resize cursors are the system's own, but the window follows the mouse itself: the system's drag shows only an outline when "Show window contents while dragging" is off. The wheel and right-click are passed to VLC's `key-pressed` and `intf-popupmenu` variables, and plain clicks go to the video for DVD menus.
- **Fullscreen.** Every fullscreen route ends in a request to the window provider, which refuses it in PiP. VLC flips its `fullscreen` variables before asking, so they are set back.
- **Shape.** VLC sizes its innermost window (`VLC video output`) to exactly the visible picture, after aspect ratio, rotation and crop. The floating window copies that shape. The size VLC requests through the provider is stale after fullscreen, so it is not used.
- **Menu.** VLC's Lua can set VLC variables but not call plugins, so `pip.lua` triggers a `pip-toggle` variable the plugin created.

## What differs on Linux

VLC 3 always runs on X11, which is Xwayland in a Wayland session, so there is one implementation for both.

- **Hiding VLC.** Its main window is taken away from the window manager and given back with its place, workspace and state. Minimizing would hide its dialogs too, and VLC restores a minimized window for each video. Only the window manager knows the normal place of a maximized or fullscreen window, so it is asked to put the window back before it is hidden.
- **Keyboard.** The floating window has the real focus and sends each focus and key event on to VLC's main window. Qt accepts sent events, so its menu shortcuts work as well as VLC's own.
- **Mouse.** Nothing inside the floating window listens to the mouse, so events reach it by themselves. A click goes back to VLC through the window provider.
- **Size.** VLC does not watch its window here, so the plugin reports every new size to it.
- **Shape.** VLC's OpenGL output fills the whole window, so no window has the picture's size. The shape is the size VLC last requested through the provider, which includes crop, aspect ratio and rotation. Only on Windows does that go stale.
- **Entry point.** Debian and Ubuntu renamed VLC's plugin entry point with a `t64` ending, so the plugin exports both names.

A Wayland compositor decides what Xwayland windows can do. In GNOME the hotkey works only while an X11 window, such as VLC or the floating window, has the focus. In sway the floating window stays where sway puts it.

## What differs on macOS

The frame is an `NSView` and the floating window an `NSPanel`, which floats over every Space and can have the keyboard while another app stays active. Everything runs on the main thread.

- **Input.** VLC's own video view handles keys, wheel and right-click. In PiP it is the frame's next responder, so it keeps doing so from its hidden window. Dragging and resizing are the system's own.
- **Shape.** The size VLC requests, as on Linux.
- **Fullscreen.** VLC leaves it before the video floats and enters it again afterwards.
- **Menu.** The plugin adds its entry to VLC's Video and right-click menus itself, so there is no Lua script.
- **Video output.** VLC's Mac interface takes the parent of its window object for the video output, so that object is created under the real one and not under this plugin's.

## Facts worth knowing

- macOS refuses to open a VLC that has files added inside it, so there `VLC_PLUGIN_PATH` is set at login by a launch agent. Apps on a Mac are started by launchd and not by each other, so it reaches all of them.
- On Windows the plugin goes in VLC's own folder. The other way in, the `VLC_PLUGIN_PATH` variable, reaches only programs started after it was set, so a VLC opened from a running browser would have no PiP. VLC's installer lists everything in its folders after each update and deletes that list at the next, so the plugin outlives one update but not two.
- All 3.0.x versions share one plugin ABI. VLC 4 has a different one and draws video without a child window, so it needs a new plugin.
- The plugin runs inside VLC: a panic or a bad pointer closes VLC. On Windows, window calls stay on the floating window's own thread, which Qt's thread reaches only by posting.
- With `--vout=gl` on AMD graphics, VLC 3.0.24 sometimes crashes on exit after its window was resized. It does so without this plugin too.

## Development

```powershell
cd plugin
cargo build --release
cargo test                        # drives a copy of the installed VLC 3 on this desktop
cargo test -- --include-ignored   # also moves the real mouse, so hands off
```

The tests use the release build, so build first.

On macOS and Linux, `cargo build --release` makes `liblibpip_plugin`, which is installed as `libpip_plugin`, and `cargo test` checks only the rules. On Linux it needs at least the glibc of the system it was built on.
