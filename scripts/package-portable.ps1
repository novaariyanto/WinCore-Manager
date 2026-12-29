<#
.SYNOPSIS
  Creates the portable ZIP and the source ZIP from a finished `tauri build`.
.DESCRIPTION
  Portable package: WinCoreManager.exe + knowledge base copy + README-PORTABLE.txt.
  The executable is self-contained (knowledge base embedded). It needs the Microsoft Edge
  WebView2 Runtime, which is preinstalled on Windows 11 and current Windows 10.
  Data is stored in %LOCALAPPDATA%\WinCoreManager like the installed version.
#>
param(
  [string]$Arch = "x64",
  [string]$Target = ""
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$version = (Get-Content (Join-Path $root "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json).version
$targetDir = if ($Target) { Join-Path $root "src-tauri\target\$Target\release" } else { Join-Path $root "src-tauri\target\release" }
$exe = Join-Path $targetDir "WinCoreManager.exe"
if (-not (Test-Path $exe)) { throw "Release executable not found: $exe. Run 'npm run tauri build' first." }

$out = Join-Path $root "release"
New-Item -ItemType Directory -Force $out | Out-Null
$stage = Join-Path $out "portable-stage"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force (Join-Path $stage "WinCoreManager\resources") | Out-Null

Copy-Item $exe (Join-Path $stage "WinCoreManager\WinCoreManager.exe")
Copy-Item (Join-Path $root "src-tauri\resources\knowledge_base.json") (Join-Path $stage "WinCoreManager\resources\knowledge_base.json")
Copy-Item (Join-Path $root "LICENSE") (Join-Path $stage "WinCoreManager\LICENSE.txt")
@"
WinCore Manager $version - Portable ($Arch)
==========================================

1. Extract this folder anywhere (for example to a USB drive).
2. Run WinCoreManager.exe.

Requirements: Windows 10 22H2 or Windows 11, Microsoft Edge WebView2 Runtime
(preinstalled on Windows 11; available from Microsoft if missing).

Data (settings, logs, backups) is stored in %LOCALAPPDATA%\WinCoreManager.
To remove all data, delete that folder. If you enabled "Run when I sign in",
disable it in Settings first (it points to this executable's location).

This build is not code-signed unless a SHA256SUMS/signature file states otherwise;
Windows SmartScreen may show a warning. Verify the SHA-256 checksum before running.
"@ | Set-Content -Encoding utf8 (Join-Path $stage "WinCoreManager\README-PORTABLE.txt")

$zip = Join-Path $out "WinCoreManager-$version-Portable-$Arch.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path (Join-Path $stage "WinCoreManager") -DestinationPath $zip -CompressionLevel Optimal
Remove-Item -Recurse -Force $stage
Write-Host "Portable package: $zip"

# Copy installers produced by the bundler next to it with stable names.
$bundle = Join-Path $targetDir "bundle"
Get-ChildItem (Join-Path $bundle "nsis") -Filter *.exe -ErrorAction SilentlyContinue | ForEach-Object {
  Copy-Item $_.FullName (Join-Path $out "WinCoreManager-$version-Setup-$Arch.exe") -Force
}
Get-ChildItem (Join-Path $bundle "msi") -Filter *.msi -ErrorAction SilentlyContinue | ForEach-Object {
  Copy-Item $_.FullName (Join-Path $out "WinCoreManager-$version-$Arch.msi") -Force
}

# Source archive (excludes build output, dependencies and local data).
$src = Join-Path $out "WinCoreManager-$version-Source.zip"
if (Test-Path $src) { Remove-Item $src }
$tmp = Join-Path $env:TEMP "wincore-src-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $tmp | Out-Null
$exclude = @("node_modules", "target", "dist", "release", ".git", "gen")
Get-ChildItem $root -Force | Where-Object { $exclude -notcontains $_.Name } | ForEach-Object {
  Copy-Item $_.FullName (Join-Path $tmp $_.Name) -Recurse -Force
}
Get-ChildItem $tmp -Recurse -Directory -Force | Where-Object { $exclude -contains $_.Name } | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
Compress-Archive -Path (Join-Path $tmp "*") -DestinationPath $src -CompressionLevel Optimal
Remove-Item -Recurse -Force $tmp
Write-Host "Source package:   $src"
