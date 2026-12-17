# 岚屿 Isle 0.2.5 · Windows x64 便携版

这是首次使用也能运行的开源便携版，不是给旧版本的自动升级包。

1. 核对 ZIP 的 SHA-256（见随附的 `SHA256SUMS.txt`），解压到固定目录。
2. 以普通用户身份打开 `Isle.exe`。首次启动进入预览，不会更换壁纸。
3. 在「应用库 → 一键扫描」找应用，设置快捷栏和时钟后点「启用桌面」。关窗口收进托盘；托盘菜单可暂停或退出。

便携版未签名，不要关闭 Windows 安全防护。如系统提示缺少 Visual C++ 运行库，请从[微软官网](https://learn.microsoft.com/zh-cn/cpp/windows/latest-supported-vc-redist?view=msvc-170)安装 x64 v14 运行库。Windows 10 x64 已在本机验证，Windows 11 x64 尚未真机验收。

此版默认检查 GitHub 正式发布，可在「检查更新」中关闭自动检查，不附带可选任务栏 DLL；快捷栏、应用库、时钟不依赖它们。设置仍保存在 `%LOCALAPPDATA%\IsleDesktop`，因此「便携」指无需安装，并不代表不保存用户设置。退出并关闭开机自启后可移走程序文件。不要直接覆盖已有安装。此 ZIP 内含对应源码、GPL-3.0-only 正文及第三方声明。
