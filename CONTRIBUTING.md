# 贡献指南 · Contributing

欢迎提交错误报告、可复现的性能数据、时钟皮肤或代码改动。较大的交互或架构改动请先开 Issue。改动尽量小，别顺手格式化无关文件。

## 从源码构建

### Build from source

需要 Windows x64、PowerShell 7、Rust MSVC 工具链、Visual Studio C++ Build Tools 和 Windows SDK。以下命令在仓库根目录执行：

~~~powershell
rustup target add x86_64-pc-windows-msvc
cargo fetch --locked
.\Build.ps1 -Check
./Build.ps1 -Test
.\Build.ps1 -Repository ''
~~~

输出是 `target\release\Isle.exe`。不绑定更新仓库，不需要任务栏 DLL 即可构建、预览并使用主要桌面功能。若要在本地运行全部测试，按 [THIRD-PARTY.txt](THIRD-PARTY.txt) 放置原版组件并校验哈希，然后运行 `.\Build.ps1 -Test`。不运行多个任务栏样式工具。不要关闭系统安全防护。

To build, open PowerShell 7 at the repo root and run the commands above. The first command makes the x64 MSVC target available; use the x64 MSVC toolchain as your active toolchain. The default commands do not fetch or load optional taskbar DLLs. The generated GUI preview can be checked with `Isle.exe --render-preview`; do not share screenshots generated using `--current` without reviewing personal data.

## 提交前

1. 运行检查和相关测试。注明系统版本、显示缩放、硬件环境，以及未验证项。
2. 界面改动附前后图或简短录屏，检查键盘操作和高 DPI。不提交私有桌面、设置、令牌、已构建程序或 DLL。
3. 单测覆盖失败路径，不用性能承诺替代实测。第三方素材须说明来源与许可。
4. 只提交有权许可的内容。项目源码按 [GPL-3.0-only](LICENSE) 接收贡献。
