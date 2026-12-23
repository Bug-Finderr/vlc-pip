# Architecture

This page covers the Windows version. The macOS app is described in [macos/README.md](../macos/README.md).

`libpip_plugin.dll` is a VLC 3 plugin. VLC asks a *window provider* module for the window it draws video into, and normally its Qt interface answers. This plugin answers first, asks Qt for the real window, and puts a frame window of its own in between:

```mermaid
flowchart LR
    subgraph VLC["VLC's main window (Qt)"]
        QT["Qt's video area"]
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

## How VLC keeps working in PiP

- **Keyboard.** VLC's main window is hidden with an empty window region and gets the keyboard whenever the floating window is clicked, so VLC handles every shortcut itself. It does not when it is on another virtual desktop, because Windows would switch there. Minimizing it breaks some shortcuts, and cloaking it also hides its dialogs.
- **Mouse.** The frame is disabled in PiP, so Windows sends mouse input to the floating window. The resize cursors are the system's own, but the window follows the mouse itself: the system's drag shows only an outline when "Show window contents while dragging" is off. The wheel and right-click are passed to VLC's `key-pressed` and `intf-popupmenu` variables, and plain clicks go to the video for DVD menus.
- **Fullscreen.** Every fullscreen route ends in a request to the window provider, which refuses it in PiP. VLC flips its `fullscreen` variables before asking, so they are set back.
- **Shape.** VLC sizes its innermost window (`VLC video output`) to exactly the visible picture, after aspect ratio, rotation and crop. The floating window copies that shape. The size VLC requests through the provider is stale after fullscreen, so it is not used.
- **Menu.** VLC's Lua can set VLC variables but not call plugins, so `pip.lua` triggers a `pip-toggle` variable the plugin created.

## Facts worth knowing

- The plugin goes in VLC's own folder. The other way in, the `VLC_PLUGIN_PATH` variable, reaches only programs started after it was set, so a VLC opened from a running browser would have no PiP. VLC's installer lists everything in its folders after each update and deletes that list at the next, so the plugin outlives one update but not two.
- All 3.0.x versions share one plugin ABI. VLC 4 has a different one and draws video without a child window, so it needs a new plugin.
- The plugin runs inside VLC: a panic or a bad pointer closes VLC. Window calls stay on the floating window's own thread, which Qt's thread reaches only by posting.
- With `--vout=gl` on AMD graphics, VLC 3.0.24 sometimes crashes on exit after its window was resized. It does so without this plugin too.

## Development

```powershell
cd plugin
cargo build --release
cargo test                        # drives a copy of the installed VLC 3 on this desktop
cargo test -- --include-ignored   # also moves the real mouse, so hands off
```

The tests use the release build, so build first.
