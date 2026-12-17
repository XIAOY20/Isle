#ifndef AppVersion
  #error AppVersion must be passed by Build-InnoSetup.ps1
#endif
[Setup]
AppId={{E3DB2B83-FBD0-4853-9990-885E8C5843CC}
AppName=岚屿 Isle 试用
AppVersion={#AppVersion}
AppPublisher=Isle
AppPublisherURL=https://github.com/XIAOY20/Isle
AppSupportURL=https://github.com/XIAOY20/Isle/issues
AppUpdatesURL=https://github.com/XIAOY20/Isle/releases
DefaultDirName={code:DefaultTrialFolder}
DisableDirPage=no
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern dark
Uninstallable=no
CreateUninstallRegKey=no
UsePreviousAppDir=no
UsePreviousLanguage=no
CloseApplications=no
RestartApplications=no
SetupIconFile=..\assets\isle.ico
Compression=lzma2
SolidCompression=yes
OutputDir=..\target\setup\inno
OutputBaseFilename=Isle-{#AppVersion}-windows-x64-trial-setup
VersionInfoVersion={#AppVersion}
ChangesAssociations=no

[Languages]
Name: "zhcn"; MessagesFile: "..\target\setup\ChineseSimplified.isl"

[Files]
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


[Code]
function DefaultTrialFolder(Param: String): String;
begin
  if DirExists('E:\') then Result := 'E:\岚屿试用'
  else Result := ExpandConstant('{userdesktop}\岚屿试用');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Folder: String;
  Rec: TFindRec;
  NotEmpty: Boolean;
begin
  Result := '';
  try
    Folder := WizardDirValue;
    Log('Trial target: ' + Folder);
    NotEmpty := False;
    if DirExists(Folder) then begin
      if FindFirst(AddBackslash(Folder) + '*', Rec) then begin
        try
          repeat
            if (Rec.Name <> '.') and (Rec.Name <> '..') then NotEmpty := True;
          until NotEmpty or (not FindNext(Rec));
        finally
          FindClose(Rec);
        end;
      end;
    end;
    if NotEmpty then
      Result := '试用版只能安装到新的空文件夹。现有目录没有被修改。'
    else
      Log('Trial destination empty; no legacy MSI actions, shortcuts, registry entries or auto launch.');
  except
    Log('Trial destination check: ' + GetExceptionMessage);
    Result := '未能确认目标目录为空，安装已停止。请选择一个新文件夹。';
  end;
end;
