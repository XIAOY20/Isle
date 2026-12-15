BarTool 1.0   •   Windows x64
SPDX-License-Identifier: GPL-3.0-only

Standalone taskbar appearance utility. No desktop launcher or other host is required.
Start BarTool.exe from a terminal. Enter one line at a time:
  clear 0       transparent, no tint
  blur 30       frosted, 30% tint
  off           restore Windows appearance
  quit          restore and exit
The tint range is 0 through 100. Input EOF also restores and exits.
The two original TranslucentTB 2026.4 x64 libraries belong next to the executable.
Do not run two taskbar appearance tools simultaneously.

Rebuild on Windows x64 with stable Rust (MSVC toolchain), PowerShell 7 and a Windows 10/11 SDK.
Run ./Build-Bar.ps1 from PowerShell. Output is target/release/BarTool.exe.
For tests, copy ExplorerHooks.dll and ExplorerTAP.dll to this source root and run ./Build-Bar.ps1 -Test.
The original TranslucentTB components are unmodified. Source and build files for them are
in the adjacent TranslucentTB-2026.4.zip. Refer to its solution, vcpkg files and upstream build instructions.
BarTool's Rust source is distributed under GPL version 3, without warranty. See LICENSE.md.
The Windows bindings use the Microsoft MIT license included here.
