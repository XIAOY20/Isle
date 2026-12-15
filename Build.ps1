#requires -Version 7.0
[CmdletBinding(DefaultParameterSetName='Release')]
param(
    [Parameter(ParameterSetName='Test')][switch]$Test,
    [Parameter(ParameterSetName='Check')][switch]$Check,
    [Parameter(ParameterSetName='Release')][string]$Resource,
    [Parameter(ParameterSetName='Release')][string]$Repository,
    [Parameter(ParameterSetName='Release')][switch]$Package,
    [Parameter(ParameterSetName='Release')][switch]$Upgrade
)
$ErrorActionPreference = 'Stop'
$localRepo = Join-Path $PSScriptRoot 'build-support\update-repository.local'
if ($PSCmdlet.ParameterSetName -eq 'Release' -and !$PSBoundParameters.ContainsKey('Repository') -and
    (Test-Path -LiteralPath $localRepo -PathType Leaf)) {
    $Repository = [IO.File]::ReadAllText($localRepo).Trim()
}
if ($Repository -and ($Repository -cnotmatch '\A[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,37}[a-zA-Z0-9])?/[A-Za-z0-9_.-]{1,100}\z' -or
    $Repository.Split('/')[1] -in '.', '..')) {
    throw '仓库名格式应为 owner/repo，不要填写网址或令牌。'
}
if (($Package -or $Upgrade) -and !$Repository) { throw '更新包需要指定 -Repository owner/repo。' }
if ($Package -and $Upgrade) { throw '请只选择完整试包或主程序升级包。' }
if (($Package -or $Upgrade) -and $null -ne $env:ISLE_UPDATER_TRIAL) { throw '不允许打包本地测试版。' }
if ($Repository) { Write-Host "更新仓库 https://github.com/$Repository" }

function Get-IsleSdk {
    $sdk = Get-ItemPropertyValue 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' -Name KitsRoot10
    $libs = Get-ChildItem -LiteralPath (Join-Path $sdk 'Lib') -Directory |
        Where-Object { $_.Name -match '^10\.0\.\d+\.\d+$' } |
        Sort-Object { [version]$_.Name } -Descending
    foreach ($dir in $libs) {
        if ((Test-Path -LiteralPath "$dir\um\x64\kernel32.lib") -and (Test-Path -LiteralPath "$dir\ucrt\x64\ucrt.lib")) {
            return $dir.FullName
        }
    }
    throw '没有找到含 um 和 ucrt x64 导入库的 Windows 10 SDK。'
}

function Test-IsleMsvc {
    foreach ($path in ($env:LIB -split ';')) {
        if ($path -and (Test-Path -LiteralPath "$path\msvcrt.lib") -and (Get-Command link.exe -ErrorAction SilentlyContinue)) {
            return $true
        }
    }
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path -LiteralPath $vswhere) {
        $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        if ($vs -and (Test-Path -Path "$vs\VC\Tools\MSVC\*\lib\x64\msvcrt.lib")) { return $true }
    }
    return $false
}

function Enable-IsleSdkLinker([string]$OutDir, [switch]$SystemCrt) {
    $sdk = Get-IsleSdk
    $sysroot = & rustc --print sysroot
    $lld = "$sysroot\lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe"
    if (!(Test-Path -LiteralPath $lld) -or !([Environment]::Is64BitProcess)) {
        throw '需要 Windows x64 PowerShell 和 Rust x86_64-pc-windows-msvc 工具链。'
    }
    if (!(Test-Path -LiteralPath "$env:SystemRoot\System32\vcruntime140.dll")) {
        throw '当前缺少 x64 vcruntime140.dll，无法使用 SDK 构建。'
    }
    Write-Host "未找到完整 MSVC 链接工具，使用本机 rust-lld 和 SDK $sdk"
    $env:LIB = "$sdk\um\x64;$sdk\ucrt\x64;$OutDir"
    $obj = Join-Path $OutDir 'entry.obj'
    & rustc "$PSScriptRoot\build-support\entry.rs" --edition 2021 --crate-type=lib --emit=obj -C panic=abort -C opt-level=s -o $obj
    if ($LASTEXITCODE) { throw '构建 x64 启动对象失败。' }

    # 仅为本程序依赖的已有系统导出生成导入库，不复制或改写系统 DLL。
    $imports = [ordered]@{
        vcruntime140 = 'memcpy','memmove','memcmp','memset','memchr','_CxxThrowException','__CxxFrameHandler3','__C_specific_handler'
        kernel32     = '__chkstk'
        msvcrt       = '??1type_info@@UEAA@XZ'
    }
    $flags = @('-C',"linker=$lld",'-C','link-arg=/nodefaultlib:msvcrt','-C','link-arg=/entry:isle_start',
               '-C',"link-arg=$obj",'-C','link-arg=ucrt.lib')
    foreach ($group in $imports.GetEnumerator()) {
        $def = Join-Path $OutDir "$($group.Name).def"
        $lib = "isle-$($group.Name).lib"
        @("LIBRARY $($group.Name).dll",'EXPORTS') + $group.Value | Set-Content -LiteralPath $def -Encoding ascii
        if ($SystemCrt -and $group.Name -eq 'vcruntime140') {
            # The installer uses only the imports also exported by Windows' msvcrt.
            @("LIBRARY msvcrt.dll",'EXPORTS') + $group.Value | Set-Content -LiteralPath $def -Encoding ascii
        }
        & $lld -flavor link /lib /machine:x64 "/def:$def" "/out:$OutDir\$lib"
        if ($LASTEXITCODE) { throw "生成 $lib 失败。" }
        $flags += '-C',"link-arg=$lib"
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
}

$previous = @{}
foreach ($key in 'LIB','TMP','TEMP','CARGO_ENCODED_RUSTFLAGS','CARGO_TARGET_DIR','ISLE_UPDATE_REPO') {
    $previous[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
}
Push-Location -LiteralPath $PSScriptRoot
try {
    # Never inherit an unintended server from this machine's environment.
    $env:ISLE_UPDATE_REPO = $Repository
    $env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot 'target'
    $stage = Join-Path $env:CARGO_TARGET_DIR 'build-support'
    [void][IO.Directory]::CreateDirectory($stage)
    $env:TEMP = $env:TMP = $stage
    if (!(Test-IsleMsvc)) { Enable-IsleSdkLinker $stage }
    if (!$Test -and !$Check) {
        # 发行文件中的错误位置使用相对路径，避免带入构建者的用户名和项目路径。
        $cache = $env:CARGO_HOME ?? (Join-Path $HOME '.cargo')
        $flags = @()
        if ($env:CARGO_ENCODED_RUSTFLAGS) {
            $flags += $env:CARGO_ENCODED_RUSTFLAGS
        } elseif ($env:RUSTFLAGS) {
            $flags += $env:RUSTFLAGS -split ' ' | Where-Object { $_ }
        }
        $flags += "--remap-path-prefix=$cache=cargo", "--remap-path-prefix=$PSScriptRoot=."
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    }
    if ($Test) {
        $filters = @()
        if (!(Test-Path -LiteralPath 'ExplorerHooks.dll' -PathType Leaf) -or
            !(Test-Path -LiteralPath 'ExplorerTAP.dll' -PathType Leaf)) {
            Write-Host 'Skipping the pinned optional taskbar DLL artifact test (not bundled).'
            $filters = @('--skip', 'pinned_release_and_tamper_rejection')
        }
        & cargo test --offline --locked -- --nocapture @filters
    } elseif ($Check) {
        & cargo check --offline --locked
    } else {
        $metadata = & cargo metadata --format-version 1 --offline --locked --no-deps | ConvertFrom-Json
        $version = ($metadata.packages | Where-Object name -eq 'isle').version
        if ($LASTEXITCODE -or $version -notmatch '^\d+\.\d+\.\d+$' -or
            ($version.Split('.') | Where-Object { [int]$_ -gt 65535 })) {
            throw '需要三个 0 到 65535 之间的数字作为正式版本号。'
        }
        if ($Resource) {
            $Resource = (Resolve-Path -LiteralPath $Resource).Path
        } elseif (Test-Path -LiteralPath 'assets\isle.rc') {
            $sdk = Get-Item -LiteralPath (Get-IsleSdk)
            $rc = Join-Path $sdk.Parent.Parent.FullName "bin\$($sdk.Name)\x64\rc.exe"
            if (!(Test-Path -LiteralPath $rc)) { throw "没有找到 Windows SDK 资源编译器 $rc。" }
            $fileVersion = "$version.0"
            $manifest = (Get-Content 'assets\isle.manifest' -Raw).Replace('ISLE_VERSION_TEXT', $fileVersion)
            $source = (Get-Content 'assets\isle.rc' -Raw).Replace('ISLE_VERSION_TEXT', $fileVersion).Replace('ISLE_VERSION_CSV', $fileVersion.Replace('.', ','))
            [IO.File]::WriteAllText("$stage\isle.manifest", $manifest)
            [IO.File]::WriteAllText("$stage\isle.rc", $source)
            & $rc /nologo /fo 'target\isle.res' "$stage\isle.rc"
            if ($LASTEXITCODE) { throw '编译图标和 Windows 应用清单失败。' }
            $Resource = "$env:CARGO_TARGET_DIR\isle.res"
        } elseif (Test-Path -LiteralPath "$env:CARGO_TARGET_DIR\isle.res") {
            $Resource = "$env:CARGO_TARGET_DIR\isle.res"
        }
        if ($Resource) {
            # Cargo 默认不会追踪手工传入的链接文件，内容变化时重新链接主程序。
            $hash = (Get-FileHash -LiteralPath $Resource -Algorithm SHA256).Hash
            & cargo rustc --offline --locked --release -- --cfg "isle_resource_$hash" -C "link-arg=$Resource"
        } else {
            & cargo build --offline --locked --release
        }
    }
    if ($LASTEXITCODE) { throw "Cargo 构建或测试失败，退出码 $LASTEXITCODE。" }
    if ($Upgrade) {
        $exe = Get-Item -LiteralPath 'target\release\Isle.exe'
        if ($exe.VersionInfo.ProductVersion -ne "$version.0" -or $exe.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw '主程序版本或文件类型不符。'
        }
        $text = Get-Content -LiteralPath 'build-support\upgrade.txt' -Raw
        $credits = Get-Content -LiteralPath 'THIRD-PARTY.txt' -Raw
        $first = $credits.IndexOf("windows-sys-", [StringComparison]::Ordinal)
        if ($first -lt 0) { throw '缺少主程序许可说明。' }
        $text = $text.Replace('ISLE_VERSION_TEXT', $version) + "`r`n`r`n" + $credits.Substring($first)
        $zip = [IO.MemoryStream]::new()
        $archive = [IO.Compression.ZipArchive]::new($zip, 'Create', $true, [Text.Encoding]::UTF8)
        try {
            # Built-in updater reads only the first entry and never unpacks paths.
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $exe.FullName, '岚屿.exe', [IO.Compression.CompressionLevel]::NoCompression)
            $writer = [IO.StreamWriter]::new($archive.CreateEntry('升级说明.txt').Open(), [Text.UTF8Encoding]::new($true))
            try { $writer.Write($text) } finally { $writer.Dispose() }
        } finally { $archive.Dispose() }
        $bytes = $zip.ToArray()
        $zip.Dispose()
        if ([BitConverter]::ToUInt16($bytes,8) -ne 0 -or [BitConverter]::ToUInt32($bytes,18) -ne $exe.Length -or $bytes.Length -gt 16MB) {
            throw '升级包格式不受内置更新支持。'
        }
        $out = Join-Path $env:CARGO_TARGET_DIR "Isle-v$version-windows-x64.zip"
        $file = [IO.File]::Open($out, 'CreateNew', 'Write')
        try { $file.Write($bytes) } finally { $file.Dispose() }
        Write-Host "主程序升级包 $out  ·  $Repository  ·  标签 v$version"
        Get-FileHash -LiteralPath $out, $exe.FullName
    }
    if ($Package) {
        $files = [ordered]@{
            '岚屿.exe' = 'target\release\Isle.exe'
            'ExplorerHooks.dll' = 'ExplorerHooks.dll'
            'ExplorerTAP.dll' = 'ExplorerTAP.dll'
            'README.md' = 'README.md'
            'THIRD-PARTY.txt' = 'THIRD-PARTY.txt'
        }
        if ((Get-Item $files['岚屿.exe']).VersionInfo.ProductVersion -ne "$version.0") {
            throw '文件版本与发布标签不符。'
        }
        $credits = Get-Content THIRD-PARTY.txt -Raw
        $zip = [IO.MemoryStream]::new()
        $archive = [IO.Compression.ZipArchive]::new($zip, 'Create', $true, [Text.Encoding]::UTF8)
        try {
            foreach ($entry in $files.Keys) {
                $file = Get-Item -LiteralPath $files[$entry]
                if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "不接受链接文件 $entry" }
                if ($entry -like '*.dll') {
                    $hash = (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant()
                    if ((Get-AuthenticodeSignature -LiteralPath $file.FullName).Status -ne 'Valid' -or
                        !$credits.Contains("$entry SHA-256: $hash")) { throw "组件校验失败 $entry" }
                }
                [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName, $entry)
            }
        } finally { $archive.Dispose() }
        $out = Join-Path $env:CARGO_TARGET_DIR "Isle-v$version-windows-x64.zip"
        $file = [IO.File]::Open($out, 'CreateNew', 'Write')
        try { $zip.WriteTo($file) } finally { $file.Dispose(); $zip.Dispose() }
        Write-Host "本地试包 $out  ·  $Repository  ·  标签 v$version"
        Write-Warning '未上传。向他人提供前请核对 README 中的分发前检查。'
    }
} finally {
    Pop-Location
    foreach ($key in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($key, $previous[$key], 'Process')
    }
}
