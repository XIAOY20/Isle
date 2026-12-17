#ifndef AppVersion
  #error AppVersion must be passed by Build-InnoSetup.ps1
#endif
[Setup]
AppId={{C48068D2-EC2B-4E9F-9BDF-969066111390}
AppName=岚屿 Isle
AppVersion={#AppVersion}
AppPublisher=Isle
AppPublisherURL=https://github.com/XIAOY20/Isle
AppSupportURL=https://github.com/XIAOY20/Isle/issues
AppUpdatesURL=https://github.com/XIAOY20/Isle/releases
DefaultDirName={localappdata}\Programs\Isle Desktop
DisableDirPage=no
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern dark
Uninstallable=not IsPortableMode()
CreateUninstallRegKey=not IsPortableMode()
UsePreviousAppDir=yes
UsePreviousLanguage=no
CloseApplications=no
RestartApplications=no
SetupIconFile=..\assets\isle.ico
Compression=lzma2
SolidCompression=yes
OutputDir=..\target\setup\inno
OutputBaseFilename=Isle-{#AppVersion}-windows-x64-setup
VersionInfoVersion={#AppVersion}
ChangesAssociations=no

[Languages]
Name: "zhcn"; MessagesFile: "..\target\setup\ChineseSimplified.isl"

[Files]
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\setup\files\MainExe"; DestDir: "{app}"; DestName: "岚屿.exe"; Flags: ignoreversion
Source: "..\target\setup\files\BarExe"; DestDir: "{app}"; DestName: "BarTool.exe"; Flags: ignoreversion
Source: "..\target\setup\files\Hooks"; DestDir: "{app}"; DestName: "ExplorerHooks.dll"; Flags: ignoreversion
Source: "..\target\setup\files\Tap"; DestDir: "{app}"; DestName: "ExplorerTAP.dll"; Flags: ignoreversion
Source: "..\target\setup\files\FirstRun"; DestDir: "{app}"; DestName: "使用说明.txt"; Flags: ignoreversion
Source: "..\target\setup\files\Moon"; DestDir: "{app}\时钟皮肤"; DestName: "月笺.json"; Flags: ignoreversion
Source: "..\target\setup\files\Frost"; DestDir: "{app}\时钟皮肤"; DestName: "霜棱.json"; Flags: ignoreversion
Source: "..\target\setup\files\FontFile"; DestDir: "{app}\时钟皮肤"; DestName: "霜棱.ttf"; Flags: ignoreversion
Source: "..\target\setup\files\Tide"; DestDir: "{app}\时钟皮肤\精选"; DestName: "潮汐.json"; Flags: ignoreversion
Source: "..\target\setup\files\Peaks"; DestDir: "{app}\时钟皮肤\精选"; DestName: "山月.json"; Flags: ignoreversion
Source: "..\target\setup\files\Mist"; DestDir: "{app}\时钟皮肤\精选"; DestName: "雾笺.json"; Flags: ignoreversion
Source: "..\target\setup\files\Crescent"; DestDir: "{app}\时钟皮肤\精选"; DestName: "月弦.json"; Flags: ignoreversion
Source: "..\target\setup\files\Ink"; DestDir: "{app}\时钟皮肤\精选"; DestName: "岚墨.ttf"; Flags: ignoreversion
Source: "..\target\setup\files\ThirdParty"; DestDir: "{app}\Notices"; DestName: "Third-party.txt"; Flags: ignoreversion
Source: "..\target\setup\files\License"; DestDir: "{app}\Notices"; DestName: "LICENSE.md"; Flags: ignoreversion
Source: "..\target\setup\files\BarSources"; DestDir: "{app}\Notices"; DestName: "BarTool-source.zip"; Flags: ignoreversion
Source: "..\target\setup\files\TtbSources"; DestDir: "{app}\Notices"; DestName: "TranslucentTB-2026.4.zip"; Flags: ignoreversion



[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "快捷方式"; Flags: unchecked
Name: "portablemode"; Description: "独立试用（使用空文件夹，不替换旧版，不创建快捷方式）"; Flags: unchecked

[Icons]
Name: "{autoprograms}\岚屿"; Filename: "{app}\岚屿.exe"; WorkingDir: "{app}"; Check: IsNormalInstall
Name: "{autodesktop}\岚屿"; Filename: "{app}\岚屿.exe"; WorkingDir: "{app}"; Tasks: desktopicon; Check: IsNormalInstall

[Run]
Filename: "{app}\岚屿.exe"; WorkingDir: "{app}"; Description: "启动岚屿"; Flags: nowait postinstall skipifsilent unchecked; Check: IsNormalInstall

[Code]
const
  LegacyUpgrade = '{7175D29B-F35C-12A9-438E-406035611C86}';
  SetupRoot = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{C48068D2-EC2B-4E9F-9BDF-969066111390}_is1';
  NoMoreItems = 259;

function MsiEnumRelatedProducts(UpgradeCode: String; Reserved, Index: Cardinal;
  ProductCode: String): Cardinal;
  external 'MsiEnumRelatedProductsW@msi.dll stdcall delayload';

function IsPortableMode(): Boolean;
begin
  Result := WizardIsTaskSelected('portablemode');
end;

function IsNormalInstall(): Boolean;
begin
  Result := not IsPortableMode();
end;

function TargetNotEmpty(Folder: String): Boolean;
var
  Rec: TFindRec;
begin
  Result := False;
  if not DirExists(Folder) then exit;
  if FindFirst(AddBackslash(Folder) + '*', Rec) then begin
    try
      repeat
        if (Rec.Name <> '.') and (Rec.Name <> '..') then Result := True;
      until Result or (not FindNext(Rec));
    finally
      FindClose(Rec);
    end;
  end;
end;

function ProcessStatus(): Integer;
var
  ExitCode: Integer;
begin
  Result := -1;
  ExitCode := 12;
  if Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoLogo -NoProfile -NonInteractive -Command "try { $hits = @(Get-Process -ErrorAction Stop | Where-Object { $_.ProcessName -in @(''Isle'', ''岚屿'', ''BarTool'') }); if ($hits.Count -gt 0) { exit 10 } else { exit 0 } } catch { exit 12 }"',
    '', SW_HIDE, ewWaitUntilTerminated, ExitCode) then begin
    if ExitCode = 0 then Result := 0;
    if ExitCode = 10 then Result := 1;
  end;
  Log('Setup process probe status: ' + IntToStr(ExitCode));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Target, RegisteredDirectory, Code, Stage: String;
  MsiStatus, Running: Integer;
begin
  Result := '';
  Stage := '检查目标文件夹';
  try
    Target := WizardDirValue;
    Log('Setup target: ' + Target);
    if IsPortableMode() then begin
      if TargetNotEmpty(Target) then
        Result := '独立试用只能写入新的空文件夹，现有文件未修改。'
      else
        Log('Independent mode: empty target; no uninstall registration, Start menu, shortcuts or automatic launch.');
      exit;
    end;

    Stage := '检查原 MSI 安装';
    SetLength(Code,39);
    MsiStatus := MsiEnumRelatedProducts(LegacyUpgrade, 0, 0, Code);
    Log('Existing MSI status: ' + IntToStr(MsiStatus));
    if MsiStatus <> NoMoreItems then begin
      Result := '发现旧 MSI 安装，或 Windows 无法确认其状态。新版不会卸载或覆盖旧版。' + #13#10 +
        '可返回并勾选「独立试用」，使用新的空文件夹，或按发布页说明升级原目录中的主程序。';
      exit;
    end;

    Stage := '检查已安装程序目录';
    if TargetNotEmpty(Target) then begin
      if not RegQueryStringValue(HKCU, SetupRoot, 'InstallLocation', RegisteredDirectory) then begin
        Result := '该文件夹非空，且不属于岚屿新版安装器。请选择新的空文件夹。';
        exit;
      end;
      if CompareText(RemoveBackslashUnlessRoot(RegisteredDirectory), RemoveBackslashUnlessRoot(Target)) <> 0 then begin
        Result := '该文件夹非空，且不是当前已安装岚屿的位置。请选择新的空文件夹。';
        exit;
      end;
    end;

    Stage := '检查岚屿进程';
    Running := ProcessStatus();
    if Running <> 0 then begin
      if Running = 1 then
        Result := '岚屿或任务栏组件仍在运行。请先从托盘退出岚屿，再继续安装。'
      else
        Result := '无法确认岚屿及任务栏组件的退出状态，未写入新文件。';
    end;
  except
    Log('Preparation failed in ' + Stage + ': ' + GetExceptionMessage);
    Result := '安装安全停止。失败步骤：' + Stage + '。请保留原安装；可尝试独立试用或便携版。';
  end;
end;
