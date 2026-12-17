#requires -Version 7.0
[CmdletBinding()]
param(
  [Parameter(Mandatory)][string]$Compiler,
  [Parameter(Mandatory)][string]$RecoveryMsi
)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$compilerPath=(Get-Item -LiteralPath $Compiler).FullName
$recoveryPath=(Get-Item -LiteralPath $RecoveryMsi).FullName
$expectedRecovery='A8793DFED8A8E0D54883235C9F98EB96BAF9AF46818CFE321034468F59523059'
if ((Get-FileHash -LiteralPath $recoveryPath).Hash -ne $expectedRecovery) { throw '0.2.3 migration MSI hash mismatch' }
if ((Get-AuthenticodeSignature -LiteralPath $compilerPath).Status -ne 'Valid') { throw 'Inno compiler signature is not valid' }
$version=([regex]::Match((Get-Content -LiteralPath "$root\Cargo.toml" -Raw),'(?m)^version = "(\d+\.\d+\.\d+)"')).Groups[1].Value
$payload=Join-Path $root 'target\setup\files'
$exe=Get-Item -LiteralPath "$payload\MainExe"
if (!$version -or $exe.VersionInfo.ProductVersion -ne "$version.0") { throw 'Run Prepare-Setup.ps1 first for this version' }
$stageFiles=@{
  Hooks='ExplorerHooks.dll'; Tap='ExplorerTAP.dll'; FirstRun='build-support\first-run.txt';
  Moon='时钟皮肤\月笺.json'; Frost='时钟皮肤\霜棱.json'; FontFile='时钟皮肤\霜棱.ttf';
  Tide='时钟皮肤\精选\潮汐.json'; Peaks='时钟皮肤\精选\山月.json'; Mist='时钟皮肤\精选\雾笺.json';
  Crescent='时钟皮肤\精选\月弦.json'; Ink='时钟皮肤\精选\岚墨.ttf';
  License='target\setup\bar-src\LICENSE.md'; TtbSources='target\setup\TranslucentTB-2026.4.zip';
}
foreach($key in $stageFiles.Keys) {
  $source=Get-Item -LiteralPath (Join-Path $root $stageFiles[$key])
  $staged=Join-Path $payload $key
  if (($source.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
      ((Test-Path -LiteralPath $staged) -and ((Get-Item -LiteralPath $staged).Attributes -band [IO.FileAttributes]::ReparsePoint))) {
    throw "Unexpected link for $key"
  }
  [IO.File]::Copy($source.FullName,$staged,$true)
}
$lang=Join-Path $root 'target\setup\ChineseSimplified.isl'
if (!(Test-Path -LiteralPath $lang)) {
  Invoke-WebRequest 'https://raw.githubusercontent.com/jrsoftware/issrc/6ef32198ef1f7b7b375cd4b6b90896c2a58eb4c2/Files/Languages/ChineseSimplified.isl' -OutFile $lang
}
if ((Get-FileHash -LiteralPath $lang).Hash -ne 'E0B0B350E2245F3C5E65586DFE43D574F6E7F06F2261149ABA284954B3FC9A8D') { throw 'Inno language file hash mismatch' }

$expected='MainExe','BarExe','Hooks','Tap','FirstRun','Moon','Frost','FontFile','Tide','Peaks','Mist','Crescent','Ink','ThirdParty','License','BarSources','TtbSources'
$items=Get-ChildItem -LiteralPath $payload -File
if ($items.Count -ne $expected.Count -or (Compare-Object $expected $items.Name)) { throw 'Unexpected full-install payload file list' }
foreach($item in $items) {
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.Length -eq 0) { throw "Invalid payload file $($item.Name)" }
}
foreach ($id in 'Hooks','Tap') {
  $p=Join-Path $payload $id
  if ((Get-AuthenticodeSignature -LiteralPath $p).Status -ne 'Valid') { throw "Invalid signature for $id" }
  if (!(Get-Content -LiteralPath "$payload\ThirdParty" -Raw).Contains((Get-FileHash -LiteralPath $p).Hash.ToLowerInvariant())) { throw "DLL mismatch: $id" }
}
$dest=Join-Path $root "target\setup\inno\Isle-$version-windows-x64-setup.exe"
if (Test-Path -LiteralPath $dest) { throw "Installer output exists: $dest" }
& $compilerPath "/DAppVersion=$version" "/DRecoveryFile=$recoveryPath" (Join-Path $PSScriptRoot 'Isle.iss')
if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $dest)) { throw "Inno compiler failed: $LASTEXITCODE" }
$hash=(Get-FileHash -LiteralPath $dest).Hash.ToLowerInvariant()
Set-Content -LiteralPath "${dest}.sha256" -Value "$hash  $(Split-Path -Leaf $dest)" -Encoding ascii
Get-Item -LiteralPath $dest
