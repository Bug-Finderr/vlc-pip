# vlc-pip

Picture-in-picture for VLC 3 on Windows, macOS and Linux. The playing video leaves VLC for a small window that stays on top of everything, and goes back when you are done. Toggle it with **Ctrl+Alt+P** (**⌃⌥P** on a Mac) or **View → PiP Mode** (**Video → PiP Mode** on a Mac).

It is VLC's own live video, not a copy or a second player, so there is no added delay, and shortcuts, volume boost, subtitles, the right-click menu and the playlist all work in the small window. See [how it works](docs/ARCHITECTURE.md).

https://github.com/user-attachments/assets/c7d427d2-528d-4d21-a1e3-d2d17ec15d27

## Install on Windows

You need Windows 10 or 11 and the 64-bit VLC 3.

1. Close VLC, then download and extract the [latest release](https://github.com/Bug-Finderr/vlc-pip/releases).
2. Copy its `plugins` and `lua` folders into VLC's folder, usually `C:\Program Files\VideoLAN\VLC`. They merge with the ones there, and Windows asks for permission once.

A VLC update can remove it. If PiP disappears after one, copy the folders again. To remove it yourself, close VLC and delete `plugins\video_output\libpip_plugin.dll` and `lua\extensions\pip.lua` from the same folder.

## Install on macOS

You need VLC 3 for Apple silicon or Intel. Close VLC, then paste this into Terminal:

```sh
curl -L https://github.com/Bug-Finderr/vlc-pip/releases/latest/download/vlc-pip-macos.tar.gz | tar -xz -C ~/Library
launchctl bootstrap gui/$UID ~/Library/LaunchAgents/io.github.bug-finderr.vlc-pip.plist
```

macOS then says that "sh" can run in the background. That is one command at login that tells VLC where the plugin is, because macOS does not open a VLC with files added inside it. A VLC update does not remove it.

To remove it, close VLC and run:

```sh
launchctl bootout gui/$UID/io.github.bug-finderr.vlc-pip
launchctl unsetenv VLC_PLUGIN_PATH
rm -r ~/Library/LaunchAgents/io.github.bug-finderr.vlc-pip.plist ~/Library/Application\ Support/vlc-pip
```

## Install on Linux

You need VLC 3 from your distribution or Flathub. The Snap package cannot load other plugins.

Close VLC, then download the [latest release](https://github.com/Bug-Finderr/vlc-pip/releases) for your processor and copy its two files:

| VLC from | `libpip_plugin.so` goes in | `pip.lua` goes in |
| --- | --- | --- |
| Debian, Ubuntu | `/usr/lib/x86_64-linux-gnu/vlc/plugins/video_output`, or `aarch64-linux-gnu` on ARM | `~/.local/share/vlc/lua/extensions` |
| Fedora | `/usr/lib64/vlc/plugins/video_output` | `~/.local/share/vlc/lua/extensions` |
| Arch | `/usr/lib/vlc/plugins/video_output` | `~/.local/share/vlc/lua/extensions` |
| Flathub | `~/.local/share/vlc/plugins` | `~/.var/app/org.videolan.VLC/data/vlc/lua/extensions` |

For Flathub, also run this once:

```sh
flatpak override --user --env=VLC_PLUGIN_PATH=$HOME/.local/share/vlc/plugins org.videolan.VLC
```

In GNOME on Wayland, Ctrl+Alt+P works while VLC or the small window has the focus. The menu always works.

## Use

- **Move**: drag the video. It stays where you drop it.
- **Resize**: drag an edge or corner. It keeps the video's shape.
- **Volume**: scroll over it. **Ctrl+scroll** changes the subtitle size.
- **Everything else**: click it once, then use any VLC shortcut, or right-click for VLC's menu.

The window takes the shape of each video in the playlist and closes when nothing is playing. Fullscreen shortcuts and double-click do nothing while it floats.

The size and the nearest corner are remembered in `pip.txt` in VLC's settings folder (`%APPDATA%\vlc`, `~/Library/Application Support/org.videolan.vlc` or `~/.config/vlc`), for example `w=640 c=br m=16`: the width, the corner (`tl`, `tr`, `bl`, `br`) and the gap to the screen edge.

If two VLC windows play at once, Ctrl+Alt+P belongs to the one that started first. The menu works in both.

## Tested on

Version 3.0.0 with VLC 3.0.24, using a real mouse and keyboard or injected input, and judged by what is on screen.

| System | Tested | Not tested |
| --- | --- | --- |
| Windows | Windows 11, and Windows Server on every change | Windows 10, several monitors |
| macOS | macOS 15 on Apple silicon, and the Intel version through Rosetta | macOS 26, a real Intel Mac, several monitors |
| Linux | GNOME and KDE on Wayland, XFCE and openbox on X11, all in Debian 13 containers. Shorter checks in Fedora, Arch, Flathub and ARM Debian | A real PC with its own graphics card, Ubuntu |

Every change is built and linted on all three systems, but only Windows runs VLC automatically. The macOS and Linux checks are run by hand.

## Contributing

Issues are welcome.
