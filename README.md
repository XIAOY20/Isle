<h1 align="center">岚屿 · Isle</h1>

<p align="center">
  <strong>把常用应用留在手边，把桌面还给壁纸。</strong><br>
  Windows 玻璃快捷栏、应用库与自定义时钟，用 Rust 和原生 Win32 构建。
</p>

<p align="center">
  <a href="https://github.com/XIAOY20/Isle/releases/download/v0.2.7/Isle-0.2.7-windows-x64-setup.exe"><strong>下载安装版 · Windows x64（推荐）↓</strong></a> ·
  <a href="https://github.com/XIAOY20/Isle/releases/download/v0.2.7/Isle-0.2.7-windows-x64-portable.zip">便携版</a>　·　
  <a href="https://github.com/XIAOY20/Isle/releases/tag/v0.2.7">0.2.7 说明与校验值</a>　·　
  <a href="README.en.md">English</a>
</p>

![岚屿桌面效果示意。山湖上方是霜棱时钟，下方是玻璃快捷栏，最右侧是切换桌面图标的猫咪](docs/images/desktop.jpg)

点一下右边的**小猫**，桌面图标就收起来了。再点一下，文件和快捷方式都在原位。岚屿不会移动文件，也不会更换你的壁纸。上图用岚屿的预览场景和示例图标绘制，你可以换成自己的应用。

**[0.2.7 更新记录](CHANGELOG.md)**　换用中文 EXE 安装器，并恢复原来的灰白品牌标志。在「快捷栏」开启「水面倒影」，背景会自动变为全透明。

## 从一张干净的桌面开始

1. **安装并打开**　下载上方 EXE 安装器，核对[校验值](https://github.com/XIAOY20/Isle/releases/tag/v0.2.7)，双击后选择安装目录。从开始菜单打开「岚屿」。选便携版则解压整个 ZIP，运行 `Isle.exe`。
2. **选好应用**　进入「应用库 → 一键扫描」，在找到的应用上右键，选择「固定到快捷栏」。也可以直接拖入快捷方式。
3. **启用桌面**　在「桌面总览」点击「启用桌面」。关掉设置窗口后岚屿留在托盘，双击托盘图标可再次打开。

**下载前请留意**　这个版本尚未签名，已在 Windows 10 x64 上测试。Windows 11 x64 仍需更多实机验证。若已安装岚屿，请看[升级说明](docs/upgrade.md)，避免用便携包覆盖原安装。[运行库与便携版说明](docs/portable.md)

## 常用的放在底部，偶尔用的留在应用库

| 桌面总览 | 快捷栏 | 时钟 |
| --- | --- | --- |
| [![桌面总览设置](docs/images/overview.jpg)](docs/images/overview.jpg) | [![快捷栏设置](docs/images/dock.jpg)](docs/images/dock.jpg) | [![时钟设置](docs/images/clock.jpg)](docs/images/clock.jpg) |
| 在总览里单独开关组件。应用库支持多选移除，保留原程序，误删的入口可在「已移除」中恢复。 | 点击启动、切换或最小化窗口。调整图标间距，选择是否开启液态玻璃和放大动效，也能换上自己的图标。 | 时钟留在应用窗口下方。拖到喜欢的位置，开启「锁定并穿透」，鼠标就能点到后面的桌面。 |

**游戏切屏时找不到快捷栏？** 在「快捷栏」里关掉「全屏时暂停桌面组件」。这样游戏全屏时，岚屿会继续在桌面保留快捷栏和时钟。

## 给壁纸配一款时钟

![四款时钟皮肤预览。潮汐的浪线与飞鸟、山月的山影、雾笺的手写星期和月弦的星轨](docs/images/clocks.jpg)

在「时钟 → 导入素材」中选择安装目录下的 `时钟皮肤/精选/`。便携版请打开 `source/时钟皮肤/精选/`，选择 **潮汐、山月、雾笺、月弦** 任一 JSON 文件。请把配套字体 `岚墨.ttf` 留在同一目录。

想做自己的时钟？从[精选模板](时钟皮肤/精选)复制一份，修改文字、字号和图层位置，再导入预览。也可以直接导入字体、表盘图片或数字图片文件夹。

<details>
<summary><strong>设置、联网与可选任务栏效果</strong></summary>

- 岚屿使用 Win32 和 GDI+ 绘制界面，无需另装前端框架。玻璃模糊效果因系统设置而异。
- 便携版免安装，设置保存在 `%LOCALAPPDATA%\IsleDesktop`。官方 0.2.7 版本默认检查 GitHub 正式发布，下载和替换需要用户操作。
- 透明或磨砂任务栏需要[单独的兼容组件](THIRD-PARTY.txt)，完整 EXE 安装版已包含，便携包未附带。快捷栏、应用库和时钟可独立使用。
- 开始菜单与搜索样式默认关闭。开启后会调整部分 Windows 外观设置。「保持图标清晰」只在本机内存里处理相应面板画面，不保存、不上传。

</details>

## 一起打磨岚屿

欢迎[反馈问题或建议](https://github.com/XIAOY20/Isle/issues/new/choose)，也欢迎分享自己设计的时钟。反馈显示问题时，请带上 Windows 版本、缩放比例和复现步骤，截图前记得遮住个人信息。喜欢岚屿的话，可以点个 **Star** 收藏。

[从源码构建](CONTRIBUTING.md#从源码构建) · [贡献指南](CONTRIBUTING.md) · [无障碍](ACCESSIBILITY.md) · [安全报告](SECURITY.md) · [行为准则](CODE_OF_CONDUCT.md) · [GPL-3.0-only](LICENSE) · [第三方声明](THIRD-PARTY.txt)
