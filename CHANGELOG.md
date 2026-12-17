# 岚屿更新记录 · Changelog

## 0.2.7 · 2026-12-17

- 改用中文深色 EXE 安装器，恢复原来的灰白标志。
- 检测到旧 MSI 时不覆盖、不自动卸载。已有用户可从软件内更新，或另开空目录独立试用。
- 快捷栏动效未改动。安装包未签名，下载后核对发布页 SHA-256。

## 0.2.6 · 2026-12-17

### [下载安装版 · Windows x64（推荐）](https://github.com/XIAOY20/Isle/releases/download/v0.2.6/Isle-0.2.6-x64.msi)

第一次使用，双击下载的 MSI，选择安装目录。安装完成后从开始菜单打开「岚屿」，点「启用桌面」。包含任务栏组件和四款精选时钟。已有用户请先从托盘退出旧版。

[免安装便携版](https://github.com/XIAOY20/Isle/releases/download/v0.2.6/Isle-0.2.6-windows-x64-portable.zip) · [仅更新主程序](https://github.com/XIAOY20/Isle/releases/download/v0.2.6/Isle-v0.2.6-windows-x64.zip) · [校验值](https://github.com/XIAOY20/Isle/releases/download/v0.2.6/SHA256SUMS.txt)

### 这次更新了什么

- **水面倒影**。在「快捷栏」打开「水面倒影」，岚屿会自动关闭液态玻璃并将背景调至完全透明。图标下方会出现向下渐隐的倒影，随图标放大和弹跳变化。
- **自动切换**。开启玻璃或把背景不透明度调到 1% 及以上，倒影开关会同步关闭。单独关闭倒影会保留透明背景。「自动隐藏」已移到快捷栏设置页顶部。底部空间不够时，快捷栏会稍微上移，避免倒影被裁掉。
- **完整安装包**。新增 Windows x64 MSI，可选安装路径。首页和发布页直接提供安装入口。便携版解压运行 Isle.exe，不含可选任务栏组件。

已绑定更新源的用户可使用「检查更新 → 下载更新 → 安装并重启」。内置升级只替换主程序，不会补装组件。需要任务栏组件请使用 MSI。程序和安装包尚未签名，请核对 SHA-256。任务栏效果受 Windows 版本与系统设置影响。

### English

Use the [Windows x64 installer](https://github.com/XIAOY20/Isle/releases/download/v0.2.6/Isle-0.2.6-x64.msi) for the full setup. The portable ZIP omits optional taskbar components. Enable Water Reflection (水面倒影) to turn off Liquid Glass and set background opacity to 0% in one click. Turning glass back on or raising opacity switches reflections off. Auto-hide is now at the top of the Dock page. The installer and app are unsigned.

## 0.2.5 · 2026-12-17

## 修复了什么

- **ChatGPT 图标变成文件夹**。某些商店应用更新后，旧快捷方式还指向失效的版本目录。岚屿现在会根据应用包身份查找当前程序，保留原快捷方式和自定义图标。
- **同一个应用出现两次**。修复上述快捷方式与运行窗口匹配失败的问题，固定图标可显示运行下划线，点击可切换或最小化对应窗口。
- **Win+D 后快捷栏和时钟消失**。修复 Windows 把桌面层提到组件前面的情况。切回应用后恢复原有层级。游戏切屏时想保留组件，请关闭「快捷栏 → 全屏时暂停桌面组件」。

## 下载与升级

- 首次使用或从 0.2.4 便携预览迁移，下载 **Isle-0.2.5-windows-x64-portable.zip**。退出旧版，完整解压到独立目录，运行 `Isle.exe`。如果之前开启了旧路径的自启，请先关闭旧版自启，再在新版开启。
- 已安装且绑定更新仓库的用户，可在「检查更新」里下载，校验后点击「安装并重启」。手动升级选 **Isle-v0.2.5-windows-x64.zip**，退出岚屿后仅替换原目录中的 `岚屿.exe`。
- 0.2.5 官方包默认自动检查正式版本，下载和安装由你确认。0.2.4 便携预览未绑定更新源，无法主动发现这次更新。
- Windows x64，程序未签名。请核对 SHA-256。可选任务栏组件未随包分发，升级时保留原有组件和设置。

## English

Fixes stale folder icons and duplicate running entries for supported Windows Store shortcuts, plus the dock and clock disappearing behind the desktop after Win+D. For a first install, choose the portable ZIP. Existing installations with the update feed enabled can use Check for Updates. The 0.2.4 portable preview requires a manual upgrade.
