# vlc-pip

Picture-in-picture for VLC 3 on Windows and Linux. The playing video leaves VLC for a small window that stays on top of everything, and goes back when you are done. Toggle it with **Ctrl+Alt+P** or **View → PiP Mode**.

It is VLC's own live video, not a copy or a second player, so there is no added delay, and shortcuts, volume boost, subtitles, the right-click menu and the playlist all work in the small window. See [how it works](docs/ARCHITECTURE.md).

https://github.com/user-attachments/assets/c7d427d2-528d-4d21-a1e3-d2d17ec15d27

On macOS 14+, a separate menu-bar app mirrors VLC video into the system Picture in Picture window. It requires VLC 3.x, Screen Recording permission, and permission to control VLC. See [macOS setup and controls](macos/README.md) for the download and source-build options.

## Install on Windows

You need Windows 10 or 11 and the 64-bit VLC 3.

1. Close VLC, then download and extract the [latest release](https://github.com/Bug-Finderr/vlc-pip/releases).
2. Copy its `plugins` and `lua` folders into VLC's folder, usually `C:\Program Files\VideoLAN\VLC`. They merge with the ones there, and Windows asks for permission once.

A VLC update can remove it. If PiP disappears after one, copy the folders again. To remove it yourself, close VLC and delete `plugins\video_output\libpip_plugin.dll` and `lua\extensions\pip.lua` from the same folder.

## Install on Linux

You need VLC 3 from your distribution or Flathub. The Snap package cannot load other plugins.

Close VLC, then copy `libpip_plugin.so` and `pip.lua` from the [latest release](https://github.com/Bug-Finderr/vlc-pip/releases):

| VLC from | `libpip_plugin.so` goes in | `pip.lua` goes in |
| --- | --- | --- |
| Debian, Ubuntu | `/usr/lib/x86_64-linux-gnu/vlc/plugins/video_output` | `~/.local/share/vlc/lua/extensions` |
| Fedora | `/usr/lib64/vlc/plugins/video_output` | `~/.local/share/vlc/lua/extensions` |
| Arch | `/usr/lib/vlc/plugins/video_output` | `~/.local/share/vlc/lua/extensions` |
| Flathub | `~/.local/share/vlc/plugins` | `~/.var/app/org.videolan.VLC/data/vlc/lua/extensions` |

For Flathub, also run this once:

```sh
flatpak override --user --env=VLC_PLUGIN_PATH=$HOME/.local/share/vlc/plugins org.videolan.VLC
```

In GNOME on Wayland, Ctrl+Alt+P works while VLC or the small window has the focus.

## Use

- **Move**: drag the video. It stays where you drop it.
- **Resize**: drag an edge or corner. It keeps the video's shape.
- **Volume**: scroll over it. **Ctrl+scroll** changes the subtitle size.
- **Everything else**: click it once, then use any VLC shortcut, or right-click for VLC's menu.

The window takes the shape of each video in the playlist and closes when nothing is playing. F and double-click do not go fullscreen while it floats.

The size and the nearest corner are remembered in `%APPDATA%\vlc\pip.txt`, or `~/.config/vlc/pip.txt` on Linux, for example `w=640 c=br m=16`: the width, the corner (`tl`, `tr`, `bl`, `br`) and the gap to the screen edge.

If two VLC windows play at once, Ctrl+Alt+P belongs to the one that started first. The menu works in both.

## Contributing

Issues are welcome.
