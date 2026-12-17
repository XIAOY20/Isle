<h1 align="center">Isle · 岚屿</h1>

<p align="center">
  <strong>Keep your favorite apps close and your wallpaper in view.</strong><br>
  A glass dock, app launcher and customizable desktop clock for Windows, built with Rust and Win32.
</p>

<p align="center">
  <a href="https://github.com/XIAOY20/Isle/releases/download/v0.2.7/Isle-0.2.7-windows-x64-setup.exe"><strong>Download installer · Windows x64 ↓</strong></a> ·
  <a href="https://github.com/XIAOY20/Isle/releases/download/v0.2.7/Isle-0.2.7-windows-x64-portable.zip">Portable ZIP</a> ·
  <a href="https://github.com/XIAOY20/Isle/releases/tag/v0.2.7">0.2.7 notes &amp; checksum</a> ·
  <a href="README.md">简体中文</a>
</p>

![Isle preview with a clock above a mountain lake and a glass dock with a cat icon on the right](docs/images/desktop.jpg)

Click the **cat** at the end of the dock to hide your desktop icons. Click again to bring them back. Your files stay in place and your wallpaper stays yours. This illustration uses Isle’s preview scene and sample icons. Your dock shows the apps you pin.

**[New in 0.2.7](CHANGELOG.md)** · New EXE installer and restored monochrome Isle branding. Under 快捷栏 (Dock), enable 水面倒影 (Water Reflection) to make the background fully transparent automatically.

## Set up your desktop

The interface is currently in Simplified Chinese. Here are the labels to look for.

1. **Install Isle.** Verify the [checksum](https://github.com/XIAOY20/Isle/releases/tag/v0.2.7), run the EXE installer, choose a folder and open 岚屿 from Start. For the portable ZIP, extract all files and open `Isle.exe`.
2. **Pin a few apps.** In **应用库** (App Library), choose **一键扫描** to find desktop and Start menu shortcuts. Right-click an app and select **固定到快捷栏** (Pin to Dock). You can also drag in a shortcut.
3. **Go live.** In **桌面总览** (Overview), click **启用桌面** (Enable Desktop). Closing the panel leaves Isle in the system tray. Double-click its tray icon to reopen it.

The binary is unsigned. It has been tested on Windows 10 x64. Windows 11 x64 still needs more testing on real hardware. See the [portable guide](docs/portable.md) for runtime requirements. Already using Isle? Follow the [upgrade guide](docs/upgrade.md) before replacing any files.

## A closer look

| Overview | Glass dock | Desktop clock |
| --- | --- | --- |
| [![Desktop overview](docs/images/overview.jpg)](docs/images/overview.jpg) | [![Dock settings](docs/images/dock.jpg)](docs/images/dock.jpg) | [![Clock settings](docs/images/clock.jpg)](docs/images/clock.jpg) |
| Toggle components independently. The library lets you remove entries in batches without uninstalling apps. Restore entries under **已移除**. | Click to launch, switch or minimize. Change the spacing, use custom icons and toggle glass or magnification. | Drag the clock into place behind app windows. Enable **锁定并穿透** to lock it and let clicks pass through. |

**Switching out of a full-screen game?** Under **快捷栏** (Dock), turn off **全屏时暂停桌面组件** (Pause desktop widgets in full screen) to keep the dock and clock available on the desktop.

## Pick a clock for your wallpaper

![Four clock designs with waves, mountain silhouettes, layered handwriting and a crescent moon](docs/images/clocks.jpg)

Open **时钟 → 导入素材** (Clock → Import) and browse to `source/时钟皮肤/精选/` inside the extracted ZIP or `时钟皮肤/精选/` in the installation directory. Pick **潮汐** (Tide), **山月** (Mountain Moon), **雾笺** (Mist) or **月弦** (Crescent). Keep `岚墨.ttf` beside the JSON files.

To make your own, copy a [sample skin](时钟皮肤/精选), edit the text, font sizes or layer positions, then import it again. Isle also accepts fonts, clock face images and folders of digit images.

<details>
<summary><strong>Local settings, network access and optional taskbar effects</strong></summary>

- Isle draws its interface with Win32 and GDI+. There is no separate frontend runtime. Blur depends on Windows settings.
- The portable build saves settings in `%LOCALAPPDATA%\IsleDesktop`. Official 0.2.7 builds check GitHub Releases by default. You control downloads and installation.
- Transparent and frosted taskbar styles require [separate components](THIRD-PARTY.txt) included in the full EXE installer and omitted from the ZIP. The dock, clock and library work independently.
- Start menu and Search styling is off by default. Enabling it changes some Windows appearance settings. The optional icon clarity feature processes panel images locally in memory without saving or uploading them.

</details>

## Help shape Isle

[Report an issue or suggest a feature](https://github.com/XIAOY20/Isle/issues/new/choose), or share a clock skin you designed. For display issues, include your Windows version, display scaling and steps to reproduce. Please remove personal information from screenshots. If Isle earns a place on your desktop, a **Star** helps others find it.

[Build from source](CONTRIBUTING.md#build-from-source) · [Contributing](CONTRIBUTING.md) · [Accessibility](ACCESSIBILITY.md) · [Security](SECURITY.md) · [Code of conduct](CODE_OF_CONDUCT.md) · [GPL-3.0-only](LICENSE) · [Third-party notices](THIRD-PARTY.txt)
