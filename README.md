# vlc-pip

Picture-in-picture for VLC 3 on Windows. The playing video leaves VLC for a small window that stays on top of everything, and goes back when you are done. Toggle it with **Ctrl+Alt+P** or **View → PiP Mode**.

It is VLC's own live video, not a copy or a second player, so there is no added delay, and shortcuts, volume boost, subtitles, the right-click menu and the playlist all work in the small window. See [how it works](docs/ARCHITECTURE.md).

![vlc-pip demo](docs/demo.webp)

On macOS 14+, a separate menu-bar app mirrors VLC video into the system Picture in Picture window. It requires VLC 3.x, Screen Recording permission, and permission to control VLC. See [macOS setup and controls](macos/README.md) for the download and source-build options.

## Install on Windows

You need Windows 10 or 11 and the 64-bit VLC 3. Close VLC, download and extract the [latest release](https://github.com/Bug-Finderr/vlc-pip/releases), then run this in its folder:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

No admin rights are needed, and it replaces version 2 if you have it. In a source checkout the same command builds the plugin first, which needs the Rust MSVC toolchain. To remove it, close VLC and run the same command with `scripts\uninstall.ps1`.

## Use

- **Move**: drag the video. It stays where you drop it.
- **Resize**: drag an edge or corner. It keeps the video's shape.
- **Volume**: scroll over it. **Ctrl+scroll** changes the subtitle size.
- **Everything else**: click it once, then use any VLC shortcut, or right-click for VLC's menu.

The window takes the shape of each video in the playlist and closes when nothing is playing. F and double-click do not go fullscreen while it floats.

The size and the nearest corner are remembered in `%APPDATA%\vlc\pip\config.txt`, for example `w=640 c=br m=16`: the width, the corner (`tl`, `tr`, `bl`, `br`) and the gap to the screen edge.

If two VLC windows play at once, Ctrl+Alt+P belongs to the one that started first. The menu works in both.

## Contributing

Issues are welcome.
