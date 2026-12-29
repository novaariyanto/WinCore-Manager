<#
.SYNOPSIS
  Writes release\SHA256SUMS.txt for every artifact in the release folder and reports the
  Authenticode status of executables honestly (Signed / NotSigned / HashMismatch ...).
#>
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root "release"
if (-not (Test-Path $out)) { throw "release folder not found. Run scripts\package-portable.ps1 first." }
$files = Get-ChildItem $out -File | Where-Object { $_.Name -ne "SHA256SUMS.txt" } | Sort-Object Name
$lines = foreach ($f in $files) {
  $h = (Get-FileHash -Algorithm SHA256 $f.FullName).Hash.ToLower()
  "$h  $($f.Name)"
}
$lines | Set-Content -Encoding ascii (Join-Path $out "SHA256SUMS.txt")
$lines | ForEach-Object { Write-Host $_ }
Write-Host ""
foreach ($f in $files | Where-Object { $_.Extension -in ".exe", ".msi" }) {
  $sig = Get-AuthenticodeSignature $f.FullName
  Write-Host ("{0}: Authenticode = {1}" -f $f.Name, $sig.Status)
}
