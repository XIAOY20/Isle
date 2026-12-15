# SPDX-License-Identifier: GPL-3.0-only
# Run in a new PowerShell 7 process on Windows x64, with Rust and Windows SDK.
param([switch]$Offline,[switch]$Test)
$ErrorActionPreference='Stop'
Set-Location -LiteralPath $PSScriptRoot
. "$PSScriptRoot\linker.ps1"
$stage=Join-Path $PSScriptRoot 'target'
[void][IO.Directory]::CreateDirectory($stage)
$env:CARGO_TARGET_DIR=$stage
Enable-IsleSdkLinker $stage -SystemCrt
$env:CARGO_ENCODED_RUSTFLAGS += [char]31 + "--remap-path-prefix=$PSScriptRoot=." + [char]31 + "--remap-path-prefix=$HOME=home"
$opts=@('--locked')
if($Offline){ $opts+='--offline' }
if($Test){
    & cargo test @opts
}else{
    $sdk=Get-Item (Get-IsleSdk)
    $rc=Join-Path $sdk.Parent.Parent.FullName "bin\$($sdk.Name)\x64\rc.exe"
    & $rc /nologo /fo "$stage\BarTool.res" 'BarTool.rc'
    if($LASTEXITCODE){throw 'Resource error'}
    & cargo rustc --release @opts -- -C "link-arg=$stage\BarTool.res"
}
if($LASTEXITCODE){throw 'BarTool build/test failed'}
