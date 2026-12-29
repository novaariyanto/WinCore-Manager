<#
.SYNOPSIS
  Optional Authenticode signing of release artifacts with an OFFICIAL code-signing certificate.
.DESCRIPTION
  WinCore Manager is never signed with a self-made certificate and never claims to be signed
  when it is not. Provide a real certificate:
    -Thumbprint <sha1>   certificate in CurrentUser\My or LocalMachine\My (e.g. a hardware token)
  or
    -PfxPath <file> -PfxPassword (SecureString)
  signtool.exe from the Windows SDK must be available.
#>
param(
  [string]$Thumbprint,
  [string]$PfxPath,
  [SecureString]$PfxPassword,
  [string]$TimestampUrl = "http://timestamp.digicert.com"
)
$ErrorActionPreference = "Stop"
if (-not $Thumbprint -and -not $PfxPath) { throw "No certificate given. Signing skipped; artifacts remain unsigned." }
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
  Where-Object { $_.FullName -match "\\x64\\" } | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $signtool) { throw "signtool.exe not found (install the Windows SDK)." }
$root = Split-Path -Parent $PSScriptRoot
$targets = Get-ChildItem (Join-Path $root "release") -File | Where-Object { $_.Extension -in ".exe", ".msi" }
foreach ($t in $targets) {
  $sargs = @("sign", "/fd", "sha256", "/tr", $TimestampUrl, "/td", "sha256")
  if ($Thumbprint) { $sargs += @("/sha1", $Thumbprint) }
  else {
    $plain = [Runtime.InteropServices.Marshal]::PtrToStringAuto([Runtime.InteropServices.Marshal]::SecureStringToBSTR($PfxPassword))
    $sargs += @("/f", $PfxPath, "/p", $plain)
  }
  & $signtool.FullName @sargs $t.FullName
  if ($LASTEXITCODE -ne 0) { throw "signtool failed for $($t.Name)" }
}
Write-Host "Signed. Re-run scripts\checksums.ps1 to refresh SHA256SUMS.txt."
