#requires -Version 7.0
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$version=([regex]::Match((Get-Content -LiteralPath "$root\Cargo.toml" -Raw),'(?m)^version = "(\d+\.\d+\.\d+)"')).Groups[1].Value
$app=Get-Item -LiteralPath "$root\target\release\Isle.exe"
$dest=Join-Path $root "target\Isle-$version-windows-x64-portable.zip"
if (!$version -or $app.VersionInfo.ProductVersion -ne "$version.0") { throw 'Run Build.ps1 -Repository first' }
$names=@('.gitignore','Build.ps1','CHANGELOG.md','README.md','README.en.md','Cargo.toml','Cargo.lock','LICENSE','THIRD-PARTY.txt','CONTRIBUTING.md','CODE_OF_CONDUCT.md','SECURITY.md','ACCESSIBILITY.md')
$dirs=@('.github','assets','src','build-support','licenses','docs','时钟皮肤')
$stream=[IO.File]::Open($dest,'CreateNew','ReadWrite')
$z=[IO.Compression.ZipArchive]::new($stream,'Create',$false,[Text.Encoding]::UTF8)
function Include([string]$From,[string]$To) {
  $f=Get-Item -LiteralPath $From
  if(($f.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $f.Extension -in '.dll','.msi','.lnk'){throw "Invalid member $From"}
  [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($z,$f.FullName,$To)
}
try {
  Include $app.FullName 'Isle.exe'
  Include "$root\docs\portable.md" '开始使用.md'
  Include "$root\LICENSE" LICENSE
  Include "$root\THIRD-PARTY.txt" THIRD-PARTY.txt
  foreach($name in $names){Include (Join-Path $root $name) "source/$name"}
  foreach($dir in $dirs){
    foreach($fi in (Get-ChildItem -LiteralPath (Join-Path $root $dir) -File -Recurse -Force)){
      $rel=$fi.FullName.Substring($root.Length+1).Replace('\','/')
      Include $fi.FullName "source/$rel"
      if($dir -eq 'licenses'){Include $fi.FullName $rel}
    }
  }
} finally { $z.Dispose() }
Get-FileHash -LiteralPath $dest | Format-List
