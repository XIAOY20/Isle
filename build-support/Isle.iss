#ifndef AppVersion
  #error AppVersion must be passed by Build-InnoSetup.ps1
#endif
#ifndef RecoveryFile
  #error RecoveryFile must point to verified legacy migration MSI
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
UninstallDisplayIcon={app}\岚屿.exe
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

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "快捷方式"

[Files]
Source: "{#RecoveryFile}"; DestName: "Isle-0.2.3-x64-RECACHE.msi"; Flags: dontcopy noencryption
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

[Icons]
Name: "{autoprograms}\岚屿"; Filename: "{app}\岚屿.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\岚屿"; Filename: "{app}\岚屿.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\岚屿.exe"; WorkingDir: "{app}"; Description: "启动岚屿"; Flags: nowait postinstall skipifsilent

[Code]
const
  LegacyUpgrade = '{7175D29B-F35C-12A9-438E-406035611C86}';
  Legacy023 = '{BA68877A-32FD-507A-35A5-2795948A7BFE}';
  Legacy023Original = '{97DBB3EE-01C2-4523-AFDE-A84060CF68F4}';
  Legacy023Recovery = '{DDB7B5A7-66B6-416F-9012-7FA0CEF9D721}';
  LegacyRecoverySHA = 'a8793dfed8a8e0d54883235c9f98eb96baf9af46818cfe321034468f59523059';
  NoMoreItems = 259;

function MsiEnumRelatedProducts(UpgradeCode: String; Reserved, Index: Cardinal;
  ProductCode: String): Cardinal;
  external 'MsiEnumRelatedProductsW@msi.dll stdcall';
function MsiGetProductInfo(ProductCode, Attribute, Value: String;
  var ValueChars: Cardinal): Cardinal;
  external 'MsiGetProductInfoW@msi.dll stdcall';

function InstalledLegacyProduct(var ServiceError: String): String;
var
  Code: String;
  Status: Cardinal;
begin
  Result := '';
  ServiceError := '';
  SetLength(Code, 39);
  Status := MsiEnumRelatedProducts(LegacyUpgrade, 0, 0, Code);
  if Status = NoMoreItems then exit;
  if Status <> 0 then begin
    ServiceError := '无法确认旧版安装状态。Windows Installer 错误：' + IntToStr(Status);
    exit;
  end;
  Result := Copy(Code, 1, 38);
  Status := MsiEnumRelatedProducts(LegacyUpgrade, 0, 1, Code);
  if Status <> NoMoreItems then
    ServiceError := '检测到多个旧安装或无法完整检查安装状态。请先联系维护者，新的安装未启动。';
end;

function QueryPackageCode(ProductCode: String): String;
var
  Buffer: String;
  ValueChars: Cardinal;
begin
  Result := '';
  ValueChars := 64;
  SetLength(Buffer, ValueChars);
  if MsiGetProductInfo(ProductCode, 'PackageCode', Buffer, ValueChars) = 0 then
    Result := Copy(Buffer, 1, ValueChars);
end;

function IsleProcessStatus(): Integer;
var
  Status: Integer;
begin
  Result := -1;
  Status := 12;
  if Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoLogo -NoProfile -NonInteractive -Command "try { $hits = @(Get-Process -ErrorAction Stop | Where-Object { $_.ProcessName -in @(''Isle'', ''岚屿'', ''BarTool'') }); if ($hits.Count -gt 0) { exit 10 } else { exit 0 } } catch { exit 12 }"',
    '', SW_HIDE, ewWaitUntilTerminated, Status) then begin
    if Status = 0 then Result := 0;
    if Status = 10 then Result := 1;
  end;
  if Result < 0 then Log('Process check failed with status ' + IntToStr(Status));
end;


function LegacyMsi(Params, Action: String; var Failure: String): Boolean;
var
  Status: Integer;
  LogPath: String;
begin
  LogPath := ExpandConstant('{localappdata}\IsleSetup\Logs');
  if not ForceDirectories(LogPath) then begin
    Failure := '无法创建迁移日志目录。为避免旧版安装状态无法排查，安装已停止。';
    Result := False;
    exit;
  end;
  LogPath := LogPath + '\' + GetDateTimeString('yyyymmdd-hhnnss', '', '') + '-Isle-Migration-' + Action + '.log';
  Status := -1;
  Result := Exec(ExpandConstant('{sys}\msiexec.exe'),
    Params + ' /qn /norestart /L*v "' + LogPath + '"', '', SW_HIDE, ewWaitUntilTerminated, Status) and (Status = 0);
  if not Result then begin
    Log('Legacy MSI ' + Action + ' returned ' + IntToStr(Status) + '. Diagnostic log: ' + LogPath);
    Failure := '旧版安装迁移未完成（' + Action + '，代码 ' + IntToStr(Status) + '）。' +
    Chr(13) + Chr(10) + '新版文件未写入。请不要手动删除系统安装缓存。' + #13#10 + '日志：' + LogPath;
    if (Status = 3010) or (Status = 1641) then
      Failure := Failure + #13#10 + 'Windows 要求重启；重启后再运行本安装器。';
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Product, PackageCode, StatusText, Source, OldFolder, Destination: String;
  Running: Integer;
begin
  Result := '';
  Running := IsleProcessStatus();
  if Running <> 0 then begin
    if Running < 0 then
      Result := '无法确认岚屿是否已退出。请先从系统托盘退出岚屿，再重新运行安装器。'
    else
      Result := '岚屿或任务栏组件仍在运行。请先从系统托盘退出岚屿，再重新运行安装器。';
    exit;
  end;

  Product := InstalledLegacyProduct(StatusText);
  if StatusText <> '' then begin Result := StatusText; exit; end;
  if Product = '' then exit;
  Destination := RemoveBackslashUnlessRoot(WizardDirValue);
  if RegQueryStringValue(HKCU, 'Software\IsleDesktop\Installer', 'Folder', OldFolder) and
    (CompareText(Destination, RemoveBackslashUnlessRoot(OldFolder)) = 0) then begin
    Result := '请给新版选择与旧版不同的文件夹，避免迁移时移除目标文件。';
    exit;
  end;
  if CompareText(Product, Legacy023) <> 0 then begin
    Result := '检测到未验证的旧版 MSI 安装。为避免覆盖或误卸载，请先在 Windows「已安装的应用」中正常卸载旧版，再运行本安装器。卸载失败时请联系维护者。';
    exit;
  end;
  PackageCode := QueryPackageCode(Product);
  if (CompareText(PackageCode, Legacy023Original) <> 0) and (CompareText(PackageCode, Legacy023Recovery) <> 0) then begin
    Result := '旧版岚屿的安装包与已验证版本不一致。不会尝试卸载，请联系维护者。';
    exit;
  end;
  if WizardSilent then begin
    Result := '旧版迁移需要明确同意。请使用图形安装界面。';
    exit;
  end;
  if MsgBox('检测到旧版岚屿 0.2.3。继续将先修复旧安装记录，再正常卸载旧版后安装新版。旧版会先卸载；如新版安装随后失败，旧版不会自动恢复。个人设置不会被删除。' +
    Chr(13) + Chr(10) + '是否继续？', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) <> IDYES then begin
    Result := '已取消旧版迁移，未继续安装。';
    exit;
  end;
  if CompareText(PackageCode, Legacy023Original) = 0 then begin
    try
      ExtractTemporaryFile('Isle-0.2.3-x64-RECACHE.msi');
      Source := ExpandConstant('{tmp}\Isle-0.2.3-x64-RECACHE.msi');
      if CompareText(GetSHA256OfFile(Source), LegacyRecoverySHA) <> 0 then begin
        Result := '旧版修复程序未通过 SHA-256 校验。安装已停止。';
        exit;
      end;
    except
      Result := '无法提取旧版修复程序。安装已停止。';
      exit;
    end;
    if not LegacyMsi('/i "' + Source + '" REINSTALL=ALL REINSTALLMODE=vp', 'recache', StatusText) then begin Result := StatusText; exit; end;
    if CompareText(QueryPackageCode(Product), Legacy023Recovery) <> 0 then begin
      Result := '旧版安装记录未更新到修复后的安装包。不会尝试卸载；安装已停止。';
      exit;
    end;
  end;
  if not LegacyMsi('/x ' + Product, 'uninstall', StatusText) then begin Result := StatusText; exit; end;
  Product := InstalledLegacyProduct(StatusText);
  if (Product <> '') or (StatusText <> '') then
    Result := '旧版仍在系统安装列表中，已停止安装新版。';
end;
