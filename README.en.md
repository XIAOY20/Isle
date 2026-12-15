# Isle · 岚屿

**A lightweight Windows desktop utility with a glass dock, app launcher, desktop clock and optional taskbar styling.**

[Windows x64 portable preview](https://github.com/XIAOY20/Isle/releases/tag/v0.2.4-portable) · [简体中文](README.md) · [Build from source](CONTRIBUTING.md#build-from-source) · [Report an issue](https://github.com/XIAOY20/Isle/issues/new/choose)

![Isle desktop and component preview](docs/images/overview.jpg)

Keep your wallpaper and turn on only what you use. Isle is written in Rust with Win32 and GDI+, without a separate frontend runtime.

- **Glass dock:** a pointer-following highlight, colored reflections, and independent bounce and magnification toggles.
- **App launcher:** scan the desktop and Start menu on demand, or drag in a shortcut. Pin frequent apps and click to launch, switch, or minimize them.
- **Desktop clock:** sits behind app windows, with optional click-through. Import fonts, clock faces, or JSON skins.
- **A calmer desktop:** hide desktop icons without moving files, or pause the dock and clock when an app goes full screen.
- **Optional taskbar styling:** requires separate compatible components. The dock, clock, and app launcher work without them.

![Isle dock settings and glass preview](docs/images/dock.jpg)

![Isle clock settings and skin preview](docs/images/clock.jpg)

For a first run, download the [Windows x64 portable preview](https://github.com/XIAOY20/Isle/releases/tag/v0.2.4-portable), verify the checksum and extract it, then launch `Isle.exe`. The preview is unsigned and does not bundle optional taskbar components. You can also use the [build guide](CONTRIBUTING.md#build-from-source). Old Releases ZIPs are upgrade-only. Windows 10 x64 was tested; Windows 11 x64 is a target that still needs a physical-machine smoke test. The app UI is currently Simplified Chinese. On first run, choose **启用桌面** to apply your settings; closing the panel leaves Isle in the tray.

Source is [GPL-3.0-only](LICENSE). See [third-party notices](THIRD-PARTY.txt), [security reporting](SECURITY.md), the [contribution guide](CONTRIBUTING.md), and the [accessibility statement](ACCESSIBILITY.md). If Isle replaces a utility you used to keep running, a Star helps others discover it.
