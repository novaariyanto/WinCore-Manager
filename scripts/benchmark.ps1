<#
.SYNOPSIS
  Measures startup time, idle CPU and memory of WinCore Manager (including its WebView2 processes).
.DESCRIPTION
  Starts the given executable, waits for the main window, then samples CPU time and memory of the
  WinCore process and all of its descendant processes (msedgewebview2.exe) for -Seconds seconds while
  the window is visible, then again while it is minimized to the tray. Prints a JSON result.
  CPU % is normalized to the whole machine (100 % = all logical processors busy).
#>
param(
  [string]$Exe = (Join-Path (Split-Path -Parent $PSScriptRoot) "src-tauri\target\release\WinCoreManager.exe"),
  [int]$Seconds = 60,
  [string]$Out = ""
)
$ErrorActionPreference = "Stop"
if (-not (Test-Path $Exe)) { throw "Executable not found: $Exe" }
if (Get-Process WinCoreManager -ErrorAction SilentlyContinue) { throw "WinCore Manager is already running; close it first." }

Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class WcWin {
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
}
"@

function Get-Tree([int]$rootPid) {
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
  $ids = New-Object System.Collections.Generic.List[int]
  $ids.Add($rootPid)
  $changed = $true
  while ($changed) {
    $changed = $false
    foreach ($p in $all) {
      if ($ids.Contains([int]$p.ParentProcessId) -and -not $ids.Contains([int]$p.ProcessId)) { $ids.Add([int]$p.ProcessId); $changed = $true }
    }
  }
  return $ids
}

function Measure-Window([int]$rootPid, [int]$secs) {
  $ids = Get-Tree $rootPid
  $procs = $ids | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }
  $cpu0 = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $peakWs = 0; $peakPriv = 0
  while ($sw.Elapsed.TotalSeconds -lt $secs) {
    Start-Sleep -Milliseconds 1000
    $cur = (Get-Tree $rootPid) | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }
    $ws = ($cur | Measure-Object -Property WorkingSet64 -Sum).Sum
    $pv = ($cur | Measure-Object -Property PrivateMemorySize64 -Sum).Sum
    if ($ws -gt $peakWs) { $peakWs = $ws }
    if ($pv -gt $peakPriv) { $peakPriv = $pv }
  }
  $cur = (Get-Tree $rootPid) | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }
  $cpu1 = ($cur | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  $main = Get-Process -Id $rootPid
  $elapsedMs = $sw.Elapsed.TotalMilliseconds
  [ordered]@{
    seconds              = $secs
    processes            = @($cur).Count
    cpuPercentTotal      = [math]::Round(100 * ($cpu1 - $cpu0) / ($elapsedMs * [Environment]::ProcessorCount), 3)
    workingSetMB_all     = [math]::Round((($cur | Measure-Object -Property WorkingSet64 -Sum).Sum) / 1MB, 1)
    privateMB_all        = [math]::Round((($cur | Measure-Object -Property PrivateMemorySize64 -Sum).Sum) / 1MB, 1)
    peakWorkingSetMB_all = [math]::Round($peakWs / 1MB, 1)
    workingSetMB_core    = [math]::Round($main.WorkingSet64 / 1MB, 1)
    privateMB_core       = [math]::Round($main.PrivateMemorySize64 / 1MB, 1)
  }
}

$sw = [Diagnostics.Stopwatch]::StartNew()
$p = Start-Process -FilePath $Exe -PassThru
$hwnd = [IntPtr]::Zero
while ($sw.Elapsed.TotalSeconds -lt 30) {
  $p.Refresh()
  if ($p.MainWindowHandle -ne [IntPtr]::Zero -and [WcWin]::IsWindowVisible($p.MainWindowHandle)) { $hwnd = $p.MainWindowHandle; break }
  Start-Sleep -Milliseconds 20
}
$startupMs = $sw.ElapsedMilliseconds
if ($hwnd -eq [IntPtr]::Zero) { Stop-Process -Id $p.Id; throw "Main window did not appear within 30 s" }

Start-Sleep -Seconds 5   # let the first page load settle
$visible = Measure-Window $p.Id $Seconds
[WcWin]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null   # WM_CLOSE -> hides to tray (closeToTray default)
Start-Sleep -Seconds 5
$hidden = Measure-Window $p.Id $Seconds
Stop-Process -Id $p.Id

$result = [ordered]@{
  date            = (Get-Date).ToString("s")
  exe             = $Exe
  os              = (Get-CimInstance Win32_OperatingSystem).Caption + " " + (Get-CimInstance Win32_OperatingSystem).BuildNumber
  cpu             = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name
  logicalCpus     = [Environment]::ProcessorCount
  startupMsToVisibleWindow = $startupMs
  visible         = $visible
  hiddenInTray    = $hidden
}
$json = $result | ConvertTo-Json -Depth 4
$json
if ($Out) { $json | Set-Content -Encoding utf8 $Out }
