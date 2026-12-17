#requires -Version 7.0
# Build the embedded, per-user MSI from Prepare-Setup.ps1 output.
$ErrorActionPreference='Stop'
Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
$root=$PWD.Path
$work=Join-Path $root 'target\setup'
$payload=Join-Path $work 'files'
$version=([regex]::Match((Get-Content Cargo.toml -Raw),'(?m)^version = "(\d+\.\d+\.\d+)"')).Groups[1].Value
if(!$version -or (Get-Item "$payload\MainExe").VersionInfo.ProductVersion -ne "$version.0"){throw 'Run Prepare-Setup.ps1 first'}
$msi=Join-Path $work "Isle-$version-x64.msi"
if(Test-Path $msi){throw "Existing MSI: $msi"}
$files=[ordered]@{
  MainExe=@('Core','ISLE.EXE|岚屿.exe')
  BarExe=@('Taskbar','BarTool.exe')
  Hooks=@('Taskbar','HOOKS.DLL|ExplorerHooks.dll','ExplorerHooks.dll')
  Tap=@('Taskbar','TAP.DLL|ExplorerTAP.dll','ExplorerTAP.dll')
  FirstRun=@('Core','GUIDE.TXT|使用说明.txt','build-support\first-run.txt')
  Moon=@('Skins','MOON.JSN|月笺.json','时钟皮肤\月笺.json')
  Frost=@('Skins','FROST.JSN|霜棱.json','时钟皮肤\霜棱.json')
  FontFile=@('Skins','FROST.TTF|霜棱.ttf','时钟皮肤\霜棱.ttf')
  Tide=@('Featured','TIDE.JSN|潮汐.json','时钟皮肤\精选\潮汐.json')
  Peaks=@('Featured','PEAKS.JSN|山月.json','时钟皮肤\精选\山月.json')
  Mist=@('Featured','MIST.JSN|雾笺.json','时钟皮肤\精选\雾笺.json')
  Crescent=@('Featured','CRESCENT.JSN|月弦.json','时钟皮肤\精选\月弦.json')
  Ink=@('Featured','INK.TTF|岚墨.ttf','时钟皮肤\精选\岚墨.ttf')
  ThirdParty=@('Notices','CREDITS.TXT|Third-party.txt')
  License=@('Notices','LICENSE.md','target\setup\bar-src\LICENSE.md')
  BarSources=@('Notices','BAR-SRC.ZIP|BarTool-source.zip')
  TtbSources=@('Notices','TTB-SRC.ZIP|TranslucentTB-2026.4.zip','target\setup\TranslucentTB-2026.4.zip')
}
$dir=[ordered]@{Core='INSTALLDIR';Taskbar='INSTALLDIR';Skins='SKINS';Featured='FEATURED';Notices='NOTICES'}
function Get-IsleId([string]$key){
    $bytes=[Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes("Isle.x64.desktop.$key"))
    [guid]::new([byte[]]$bytes[0..15]).ToString('B').ToUpperInvariant()
}
$fileRows=@()
$installedBytes=0L
$seq=0
foreach($id in $files.Keys){
    $entry=$files[$id]
    $dest=Join-Path $payload $id
    if($entry.Count -gt 2){
        $orig=Get-Item -LiteralPath $entry[2]
        if($orig.Attributes -band [IO.FileAttributes]::ReparsePoint){throw $orig.Name}
        [IO.File]::Copy($orig.FullName,$dest,$true)
    }
    $f=Get-Item -LiteralPath $dest
    if($f.Attributes -band [IO.FileAttributes]::ReparsePoint){throw $f.Name}
    if($id -in 'Hooks','Tap' -and (!(Get-Content "$payload\ThirdParty" -Raw).Contains((Get-FileHash $dest).Hash.ToLowerInvariant()) -or (Get-AuthenticodeSignature $orig.FullName).Status -ne 'Valid')){throw "DLL mismatch: $id"}
    $seq++
    $installedBytes+=$f.Length
    $ver=if($id -eq 'MainExe'){"$version.0"}else{''}
    $fileRows+=@($id,$entry[0],$entry[1],$f.Length,$ver,'',512,$seq) -join '~'
}
if((Get-FileHash "$payload\TtbSources").Hash -ne '6E5A7579805713F98DDCEEE962FCBC8F9CBC9CE464EEECE2DCFBDCD8B17B3E4E'){throw 'Source mismatch'}
$ddf=@('.OPTION EXPLICIT','.Set CabinetNameTemplate=Isle.cab','.Set DiskDirectoryTemplate=.','.Set MaxDiskSize=0','.Set MaxCabinetSize=0','.Set Cabinet=ON','.Set Compress=ON','.Set CompressionType=MSZIP','.Set RptFileName=setup.rpt','.Set InfFileName=setup.inf')
foreach($id in $files.Keys){$ddf+="files\$id $id"}
Set-Content "$work\package.ddf" -Encoding ascii -Value $ddf
Push-Location $work
try {makecab.exe /F package.ddf |Out-Null;if($LASTEXITCODE){throw 'Cabinet creation failed'}} finally {Pop-Location}
function Invoke-InstallerMember($obj,[string]$method,[object[]]$values=@(),$kind='InvokeMethod'){
    for($i=0;$i -lt $values.Length;$i++){ $values[$i]=$values[$i].PSObject.BaseObject }
    $obj.GetType().InvokeMember($method,$kind,$null,$obj,$values)
}
$installer=New-Object -ComObject WindowsInstaller.Installer
$db=Invoke-InstallerMember $installer 'OpenDatabase' @($msi,3)
function Add-IsleTable([string]$name,[string]$names,[string]$types,[string]$keys,[string[]]$rows){
    $columns=$names.Split(' ').Count
    $header=@($names.Replace(' ',"`t"),$types.Replace(' ',"`t"),("$name "+$keys).Replace(' ',"`t"))
    $records=foreach($line in $rows){
        if($line.Split('~').Count -ne $columns){throw "Bad row for $name $line"}
        $line.Replace('~',"`t")
    }
    [IO.File]::WriteAllLines("$work\Table.idt",[string[]]($header+$records),[Text.Encoding]::GetEncoding(936))
    try{Invoke-InstallerMember $db 'Import' @($work,'Table.idt')}catch{throw "$name $_"}
}
function Write-IsleStream($table,$field,$key,$path){
    $q='INSERT INTO `'+$table+'` (`'+$field+'`,`Data`) VALUES (?,?)'
    $view=Invoke-InstallerMember $db 'OpenView' @($q)
    $row=Invoke-InstallerMember $installer 'CreateRecord' @(2)
    Invoke-InstallerMember $row 'StringData' @(1,$key) 'SetProperty'
    Invoke-InstallerMember $row 'SetStream' @(2,$path)
    Invoke-InstallerMember $view 'Execute' @($row)
    Invoke-InstallerMember $view 'Close'
}
[IO.File]::WriteAllText("$work\CodePage.idt","`r`n`r`n936`t_ForceCodepage`r`n",[Text.Encoding]::ASCII)
Invoke-InstallerMember $db 'Import' @($work,'CodePage.idt')
$summary=Invoke-InstallerMember $db 'SummaryInformation' @(16) 'GetProperty'
$summaryPairs=@(@(1,936),@(2,'Installation Database'),@(3,'岚屿 Isle'),@(4,'Isle'),@(7,'x64;2052'),@(9,([guid]::NewGuid().ToString('B').ToUpperInvariant())),@(14,500),@(15,10),@(18,'Windows Installer'),@(19,2))
foreach($pair in $summaryPairs){Invoke-InstallerMember $summary 'Property' $pair 'SetProperty'}
Invoke-InstallerMember $summary 'Persist'
Add-IsleTable Property 'Property Value' 's72 l0' Property @(
    "ProductCode~$(Get-IsleId "Product.$version")","UpgradeCode~$(Get-IsleId 'Upgrade')",
    'ProductName~岚屿 Isle',"ProductVersion~$version",'Manufacturer~Isle','ProductLanguage~2052',
    'DefaultUIFont~Normal','INSTALLLEVEL~1','ARPNOMODIFY~1','ARPPRODUCTICON~Isle.ico',
    'SecureCustomProperties~OLDERISLE;NEWERISLE;INSTALLDIR;SKIPDESKTOP',
    'DESKTOPLINK~1'
)
Add-IsleTable CheckBox 'Property Value' 's72 S64' Property @('DESKTOPLINK~1')
Add-IsleTable Directory 'Directory Directory_Parent DefaultDir' 's72 S72 l255' Directory @(
    'TARGETDIR~~SourceDir','LocalAppDataFolder~TARGETDIR~.','Programs~LocalAppDataFolder~Programs',
    'INSTALLDIR~Programs~Isle','SKINS~INSTALLDIR~SKINS|时钟皮肤','NOTICES~INSTALLDIR~Notices',
    'FEATURED~SKINS~FEATURED|精选',
    'DesktopFolder~TARGETDIR~.','ProgramMenuFolder~TARGETDIR~.'
)
Add-IsleTable Feature 'Feature Feature_Parent Title Description Display Level Directory_ Attributes' 's38 S38 L64 L255 I2 i2 S72 i2' Feature @('Isle~~岚屿~~1~1~INSTALLDIR~0')
Add-IsleTable Component 'Component ComponentId Directory_ Attributes Condition KeyPath' 's72 S38 s72 i2 S255 S72' Component @(
    foreach($name in $dir.Keys){"$name~$(Get-IsleId "Component.$name")~$($dir[$name])~260~~Key$name"}
    "DesktopLink~$(Get-IsleId 'Component.DesktopLink')~DesktopFolder~260~NOT SKIPDESKTOP~KeyDesktopLink"
)
Add-IsleTable FeatureComponents 'Feature_ Component_' 's38 s72' 'Feature_ Component_' @(
    foreach($name in $dir.Keys){"Isle~$name"}
    'Isle~DesktopLink'
)
Add-IsleTable Registry 'Registry Root Key Name Value Component_' 's72 i2 l255 L255 L0 s72' Registry @(
    foreach($name in $dir.Keys){"Key$name~1~Software\IsleDesktop\Installer~$name~[ProductVersion]~$name"}
    'KeyDesktopLink~1~Software\IsleDesktop\Installer~DesktopLink~1~DesktopLink'
    'InstallFolder~1~Software\IsleDesktop\Installer~Folder~[INSTALLDIR]~Core'
)
# Restore the chosen directory during maintenance, before Windows costs the files.
# Newer MSI engines query Signature during registry-directory AppSearch.
# Keep it empty: IslePath denotes a directory, not a file.
Add-IsleTable Signature 'Signature FileName MinVersion MaxVersion MinSize MaxSize MinDate MaxDate Languages' 's72 s255 S20 S20 I4 I4 I4 I4 S255' Signature @()
Add-IsleTable RegLocator 'Signature_ Root Key Name Type' 's72 i2 s255 S255 I2' Signature_ @(
    'IslePath~1~Software\IsleDesktop\Installer~Folder~18'
)
Add-IsleTable AppSearch 'Property Signature_' 's72 s72' 'Property Signature_' @('INSTALLDIR~IslePath')
Add-IsleTable File 'File Component_ FileName FileSize Version Language Attributes Sequence' 's72 s72 l255 i4 S72 S20 I2 i4' File $fileRows
Add-IsleTable Media 'DiskId LastSequence DiskPrompt Cabinet VolumeLabel Source' 'i2 i4 L64 S255 S32 S72' DiskId @("1~$seq~~#Isle.cab~~")
Add-IsleTable Shortcut 'Shortcut Directory_ Name Component_ Target Arguments Description Hotkey Icon_ IconIndex ShowCmd WkDir' 's72 s72 l128 s72 s72 S255 L255 I2 S72 I2 I2 S72' Shortcut @(
    'Desktop~DesktopFolder~ISLE|岚屿~DesktopLink~[#MainExe]~~打开岚屿~~Isle.ico~0~1~INSTALLDIR',
    'Start~ProgramMenuFolder~ISLE|岚屿~Core~[#MainExe]~~打开岚屿~~Isle.ico~0~1~INSTALLDIR'
)
Add-IsleTable Upgrade 'UpgradeCode VersionMin VersionMax Language Attributes Remove ActionProperty' 's38 S20 S20 S255 i4 S255 s72' 'UpgradeCode VersionMin VersionMax Language Attributes' @(
    "$(Get-IsleId 'Upgrade')~~$version~~1~~OLDERISLE",
    "$(Get-IsleId 'Upgrade')~$version~~~258~~NEWERISLE"
)
Add-IsleTable LaunchCondition 'Condition Description' 's255 l255' Condition @(
    'Installed OR (VersionNT64 AND VersionNT >= 603)~岚屿需要 Windows 10 或 11 的 64 位系统。',
    'Installed OR NOT NEWERISLE~已安装相同或更新的岚屿版本。'
)
Add-IsleTable InstallExecuteSequence 'Action Condition Sequence' 's72 S255 I2' Action @(
    'AppSearch~Installed~50',
    'FindRelatedProducts~NOT Installed~25','LaunchConditions~~100','CostInitialize~~800','FileCost~~900','CostFinalize~~1000',
    'MigrateFeatureStates~~1200','InstallValidate~~1400','InstallInitialize~~1500','RemoveExistingProducts~OLDERISLE~1520',
    'ProcessComponents~~1600','UnpublishFeatures~~1800','RemoveRegistryValues~~2600','RemoveShortcuts~~3200','RemoveFiles~~3500',
    'InstallFiles~~4000','CreateShortcuts~~4500','WriteRegistryValues~~5000','RegisterUser~~6000','RegisterProduct~~6100',
    'PublishFeatures~~6300','PublishProduct~~6400','InstallFinalize~~6600'
)
Add-IsleTable AdminExecuteSequence 'Action Condition Sequence' 's72 S255 I2' Action @(
    'CostInitialize~~800','FileCost~~900','CostFinalize~~1000','InstallValidate~~1400','InstallInitialize~~1500',
    'InstallAdminPackage~~3900','InstallFiles~~4000','InstallFinalize~~6600'
)
Add-IsleTable TextStyle 'TextStyle FaceName Size Color StyleBits' 's72 s32 i2 I4 I2' TextStyle @(
    'Normal~Microsoft YaHei UI~9~~0','Heading~Microsoft YaHei UI~14~~1'
)
Add-IsleTable Dialog 'Dialog HCentering VCentering Width Height Attributes Title Control_First Control_Default Control_Cancel' 's72 i2 i2 i2 i2 I4 L128 s50 S50 S50' Dialog @(
    'Welcome~50~50~380~204~7~安装岚屿~Install~Install~Cancel',
    'Browse~50~50~380~296~7~自定义安装~Path~OK~Cancel',
    'Done~50~50~338~152~7~岚屿~Finish~Finish~Finish',
    'Maintenance~50~50~338~158~7~岚屿~Cancel~Cancel~Cancel'
)
$sizeMB=[Math]::Ceiling($installedBytes/1MB)
Add-IsleTable Control 'Dialog_ Control Type X Y Width Height Attributes Property Text Control_Next Help' 's72 s50 s20 i2 i2 i2 i2 I4 S50 L0 S50 L50' 'Dialog_ Control' @(
    'Welcome~Title~Text~19~14~342~24~3~~{\Heading}岚屿  Isle   [ProductVersion]~~',
    "Welcome~Info~Text~20~43~340~17~3~~仅为当前用户安装    ·    所需空间约 $sizeMB MB~~",
    'Welcome~Label~Text~20~70~340~15~3~~安装位置~~',
    'Welcome~Path~PathEdit~20~89~244~21~7~INSTALLDIR~~Custom~|安装文件夹',
    'Welcome~Custom~PushButton~272~88~88~23~3~~自定义安装(&B)…~Shortcut~',
    'Welcome~Shortcut~CheckBox~20~122~338~19~3~DESKTOPLINK~创建桌面快捷方式(&D)~Install~',
    'Welcome~Rule~Line~0~154~380~1~3~~~~',
    'Welcome~Install~PushButton~196~166~88~24~3~~立即安装(&I)~Cancel~',
    'Welcome~Cancel~PushButton~292~166~68~24~3~~取消(&C)~Path~',
    'Browse~Title~Text~19~13~344~24~3~~{\Heading}选择安装文件夹~~',
    'Browse~Combo~DirectoryCombo~20~48~194~100~131075~INSTALLDIR~~Up~|选择磁盘或文件夹',
    'Browse~Up~PushButton~222~46~58~22~3~~上一级(&U)~New~',
    'Browse~New~PushButton~286~46~74~22~3~~新建文件夹(&N)~Folders~',
    'Browse~Folders~DirectoryList~20~76~340~110~7~INSTALLDIR~~Path~|文件夹列表',
    'Browse~Hint~Text~20~196~340~16~3~~输入路径如 D:\软件\岚屿。只选盘符会自动添加 Isle 文件夹。~~',
    'Browse~Path~PathEdit~20~216~340~21~7~INSTALLDIR~~OK~|安装文件夹',
    'Browse~Rule~Line~0~250~380~1~3~~~~',
    'Browse~OK~PushButton~216~260~68~23~3~~确定(&O)~Cancel~',
    'Browse~Cancel~PushButton~292~260~68~23~3~~取消(&C)~Combo~',
    'Done~Title~Text~18~14~300~24~3~~{\Heading}岚屿已安装~~',
    'Done~Next~Text~19~49~302~48~3~~从开始菜单打开「岚屿」。选好样式后，点击「启用桌面」即可应用。~~',
    'Done~Finish~PushButton~254~113~66~24~3~~完成(&F)~Finish~',
    'Maintenance~Title~Text~18~14~300~24~3~~{\Heading}卸载岚屿？~~',
    'Maintenance~Note~Text~19~47~302~55~3~~请先关闭岚屿的开机自启，并从托盘退出。卸载会移除程序和快捷方式，保留个人设置。~~',
    'Maintenance~Remove~PushButton~180~120~66~24~3~~卸载(&U)~Cancel~',
    'Maintenance~Cancel~PushButton~254~120~66~24~3~~取消(&C)~Remove~'
)
Add-IsleTable EventMapping 'Dialog_ Control_ Event Attribute' 's72 s50 s50 s50' 'Dialog_ Control_ Event' @(
    'Browse~Combo~IgnoreChange~IgnoreChange'
)
Add-IsleTable ControlEvent 'Dialog_ Control_ Event Argument Condition Ordering' 's72 s50 s50 l255 S255 I2' 'Dialog_ Control_ Event Argument Condition' @(
    'Welcome~Custom~SpawnDialog~Browse~1~1',
    'Browse~Up~DirectoryListUp~0~1~1','Browse~New~DirectoryListNew~0~1~1',
    'Browse~OK~[INSTALLDIR]~[INSTALLDIR]Isle\~INSTALLDIR >> ":\"~1',
    'Browse~OK~SetTargetPath~INSTALLDIR~1~2','Browse~OK~EndDialog~Return~1~3',
    'Browse~Cancel~Reset~0~1~1','Browse~Cancel~EndDialog~Return~1~2',
    'Welcome~Install~[INSTALLDIR]~[INSTALLDIR]Isle\~INSTALLDIR >> ":\"~1',
    'Welcome~Install~SetTargetPath~INSTALLDIR~1~2',
    'Welcome~Install~[SKIPDESKTOP]~1~NOT DESKTOPLINK~3',
    'Welcome~Install~EndDialog~Return~1~4','Welcome~Cancel~EndDialog~Exit~1~1',
    'Done~Finish~EndDialog~Return~1~1',
    'Maintenance~Remove~Remove~ALL~1~1','Maintenance~Remove~EndDialog~Return~1~2',
    'Maintenance~Cancel~EndDialog~Exit~1~1'
)
Add-IsleTable InstallUISequence 'Action Condition Sequence' 's72 S255 I2' Action @(
    'AppSearch~Installed~50',
    'FindRelatedProducts~NOT Installed~25','LaunchConditions~~100','CostInitialize~~800','FileCost~~900','CostFinalize~~1000',
    'Welcome~NOT Installed AND NOT REMOVE~1100','Maintenance~Installed AND NOT REMOVE AND NOT REINSTALL~1150',
    'ExecuteAction~~1300','Done~NOT Installed AND NOT REMOVE~-1'
)
$view=Invoke-InstallerMember $db 'OpenView' @('CREATE TABLE `Icon` (`Name` CHAR(72) NOT NULL, `Data` OBJECT NOT NULL PRIMARY KEY `Name`)')
Invoke-InstallerMember $view 'Execute'
Invoke-InstallerMember $view 'Close'
Write-IsleStream 'Icon' 'Name' 'Isle.ico' "$root\assets\isle.ico"
Write-IsleStream '_Streams' 'Name' 'Isle.cab' "$work\Isle.cab"
$signatureCheck = Invoke-InstallerMember $db 'OpenView' @('SELECT `Signature` FROM `Signature`')
Invoke-InstallerMember $signatureCheck 'Execute'
if (Invoke-InstallerMember $signatureCheck 'Fetch') { throw 'Directory-only AppSearch requires an empty Signature table' }
Invoke-InstallerMember $signatureCheck 'Close'
Invoke-InstallerMember $db 'Commit'
Write-Host $msi
