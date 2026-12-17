# 岚屿 Windows EXE 安装器

1. 运行 `Prepare-Setup.ps1`，准备对应 Cargo 版本的 17 个完整安装载荷。
2. 从官方安装 Inno Setup 6.6 或以上（简体中文语言包、现代深色样式）。
3. 向维护者取得已验证的 0.2.3 RECACHE MSI；其 SHA-256 见 `Build-InnoSetup.ps1`。只用作旧版迁移，不是常规下载选项。
4. 在 PowerShell 7 运行 `./build-support/Build-InnoSetup.ps1 -Compiler <ISCC.exe> -RecoveryMsi <已验证 MSI>`。

发布前在隔离 x64 Windows 10/11 测试：全新安装、自选路径、任务栏组件、快捷方式、卸载与设置保留。另测试确切 MSI 来源的 0.2.3 迁移（先确认、修复缓存、验证 PackageCode、正常卸载、再安装）以及其他 MSI 安装的安全拒绝。不直接修改 Windows Installer 缓存，不终止正在运行的岚屿。便携 ZIP 独立发布，不包含可选任务栏组件。

## 独立试装（当前推荐测试入口）

`Isle-Trial.iss` 不运行旧版 MSI 迁移、不写卸载条目、不创建快捷方式，只允许部署到空目录。准备相同的 17 项载荷，并按 `Build-InnoSetup.ps1` 的固定来源和 SHA-256 准备 `target/setup/ChineseSimplified.isl` 后，可用 Inno Setup 6.7.4 的 `ISCC.exe /DAppVersion=0.2.6 build-support/Isle-Trial.iss` 编译。已在 Windows 10 验证实际安装及非空目录拒绝。前一份完整迁移预览在实机报告过 `Type Mismatch`，不用于正式发布；Win11 升级仍待隔离实测。
