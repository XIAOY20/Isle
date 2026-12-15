#requires -Version 7.0
# Run in its own pwsh process. Target is separate from the portable build.
$ErrorActionPreference='Stop'
Set-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
$root=$PWD.Path
$work=Join-Path $root 'target\setup'
$source=Join-Path $work 'bar-src'
$payload=Join-Path $work 'files'
$version=([regex]::Match((Get-Content Cargo.toml -Raw),'(?m)^version = "(\d+\.\d+\.\d+)"')).Groups[1].Value
if(!$version -or $env:ISLE_UPDATER_TRIAL){throw 'Expected stable source tree'}
foreach($d in @($source,"$source\src\taskbar",$payload,"$work\app","$work\app\build-support")){
    [void][IO.Directory]::CreateDirectory($d)
    if((Get-Item -LiteralPath $d).Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Unexpected link'}
}
function Copy-SetupFile([string]$From,[string]$To){
    $item=Get-Item -LiteralPath $From
    if($item.Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Unexpected link: $From"}
    [IO.File]::Copy($item.FullName,$To,$true)
}
$ttb=Join-Path $work 'TranslucentTB-2026.4.zip'
if(!(Test-Path -LiteralPath $ttb)){
    Invoke-WebRequest 'https://codeload.github.com/TranslucentTB/TranslucentTB/zip/05bbdf57c8a185bfbb44e5f11457e45365994e82' -OutFile $ttb
}
if((Get-FileHash $ttb).Hash -ne '6E5A7579805713F98DDCEEE962FCBC8F9CBC9CE464EEECE2DCFBDCD8B17B3E4E'){throw 'Source archive mismatch'}
$z=[IO.Compression.ZipFile]::OpenRead($ttb)
try {
    $lic=$z.GetEntry('TranslucentTB-05bbdf57c8a185bfbb44e5f11457e45365994e82/LICENSE.md')
    if($lic.Length -ne 32196){throw 'No GPL license'}
    [IO.Compression.ZipFileExtensions]::ExtractToFile($lic,"$source\LICENSE.md",$true)
}finally{$z.Dispose()}
$notice=(Get-Content THIRD-PARTY.txt -Raw).Replace('For private local use. Review GPLv3 source and licensing obligations before distribution.','BarTool 1.0, GNU GPLv3. See LICENSE.md, BarTool-source.zip and TranslucentTB-2026.4.zip in this directory.')
[IO.File]::WriteAllText("$payload\ThirdParty",$notice)
[IO.File]::WriteAllText("$source\MIT.txt",$notice.Substring($notice.IndexOf('windows-sys-'),$notice.IndexOf('itoa-')-$notice.IndexOf('windows-sys-')))
foreach($name in 'ExplorerHooks.dll','ExplorerTAP.dll'){
    $hash=(Get-FileHash $name).Hash.ToLowerInvariant()
    if(!$notice.Contains("$name SHA-256: $hash") -or (Get-AuthenticodeSignature $name).Status -ne 'Valid'){throw "Check $name"}
    Copy-SetupFile $name "$source\$name"
}
foreach($name in 'Cargo.toml','Build-Bar.ps1','README.txt'){Copy-SetupFile "build-support\BarTool\$name" "$source\$name"}
Copy-SetupFile 'build-support\BarTool\main.rs' "$source\src\main.rs"
Copy-SetupFile 'src\taskbar.rs' "$source\src\taskbar.rs"
foreach($name in 'conflicts.rs','guard.rs','xaml.rs'){Copy-SetupFile "src\taskbar\$name" "$source\src\taskbar\$name"}
Copy-SetupFile 'build-support\entry.rs' "$source\entry.rs"
$linker=Get-Content Build.ps1 -Raw
$linker=$linker.Substring($linker.IndexOf('function Get-IsleSdk'),$linker.IndexOf('$previous = @{}')-$linker.IndexOf('function Get-IsleSdk'))
$linker=$linker.Replace('build-support\entry.rs','entry.rs')
[IO.File]::WriteAllText("$source\linker.ps1",$linker)
$manifest=(Get-Content assets/isle.manifest -Raw).Replace('ISLE_VERSION_TEXT','1.0.0.0').Replace('Isle.Desktop','BarTool').Replace('岚屿 Isle','BarTool')
[IO.File]::WriteAllText("$source\BarTool.manifest",$manifest)
[IO.File]::WriteAllText("$source\BarTool.rc",'1 24 "BarTool.manifest"')
if(!(Test-Path "$source\Cargo.lock")){cargo generate-lockfile --manifest-path "$source\Cargo.toml" --offline}
foreach($test in $true,$false){
    $opts=@();if($test){$opts+='-Test'}
    & pwsh -NoLogo -NoProfile -File "$source\Build-Bar.ps1" -Offline @opts
    if($LASTEXITCODE){throw 'BarTool failed'}
}
$zip=[IO.Compression.ZipArchive]::new([IO.File]::Open("$payload\BarSources",'Create','Write'),'Create')
try{
    foreach($name in 'LICENSE.md','README.txt','MIT.txt','Cargo.toml','Cargo.lock','Build-Bar.ps1','entry.rs','linker.ps1','BarTool.rc','BarTool.manifest','src/main.rs','src/taskbar.rs','src/taskbar/guard.rs','src/taskbar/conflicts.rs','src/taskbar/xaml.rs'){
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,"$source\$name",$name)
    }
}finally{$zip.Dispose()}
. "$root\Build.ps1" -Check
$env:CARGO_TARGET_DIR="$work\app"
$stage="$work\app\build-support"
Enable-IsleSdkLinker $stage -SystemCrt
$env:ISLE_UPDATE_REPO='XIAOY20/Isle'
$env:CARGO_ENCODED_RUSTFLAGS += [char]31 + "--remap-path-prefix=$root=." + [char]31 + "--remap-path-prefix=$HOME=home"
$sdk=Get-Item (Get-IsleSdk)
$rc=Join-Path $sdk.Parent.Parent.FullName "bin\$($sdk.Name)\x64\rc.exe"
[IO.File]::WriteAllText("$stage\isle.manifest",(Get-Content assets/isle.manifest -Raw).Replace('ISLE_VERSION_TEXT',"$version.0"))
$resource=(Get-Content assets/isle.rc -Raw).Replace('ISLE_VERSION_TEXT',"$version.0").Replace('ISLE_VERSION_CSV',"$version.0".Replace('.',',')).Replace('target\\build-support','target\\setup\\app\\build-support')
[IO.File]::WriteAllText("$stage\isle.rc",$resource)
& $rc /nologo /fo "$stage\isle.res" "$stage\isle.rc"
if($LASTEXITCODE){throw 'Resource error'}
& cargo test --features standalone-bar --locked --offline
if($LASTEXITCODE){throw 'Packaged app tests failed'}
& cargo rustc --features standalone-bar --locked --offline --release -- --cfg "isle_resource_$((Get-FileHash "$stage\isle.res").Hash)" -C "link-arg=$stage\isle.res"
if($LASTEXITCODE){throw 'Build failed'}
Copy-SetupFile "$work\app\release\Isle.exe" "$payload\MainExe"
Copy-SetupFile "$source\target\release\BarTool.exe" "$payload\BarExe"
foreach($exe in 'MainExe','BarExe'){
    $s=[Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes("$payload\$exe"))
    if($s.Contains($env:USERPROFILE) -or $s.Contains($root) -or $s.Contains('vcruntime140.dll')){throw "Unexpected dependency or path: $exe"}
    if($exe -eq 'MainExe' -and (!$s.Contains('XIAOY20/Isle') -or $s.Contains('InjectExplorerHook') -or $s.Contains('InjectExplorerTAP'))){throw 'Unexpected packaging variant'}
}
if((Get-Item "$payload\MainExe").VersionInfo.ProductVersion -ne "$version.0"){throw 'Version resource error'}
Write-Host "Prepared $version"
