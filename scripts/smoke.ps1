# VortexDL — end-to-end smoke test
#
# Starts a throw-away VortexDL instance with an isolated profile (temporary
# %APPDATA%/%LOCALAPPDATA%), pushes a real download through the Local Bridge,
# waits for completion, verifies the file on disk, then cleans everything up.
# Your own VortexDL profile, database and download history are untouched.
#
# The Local Bridge port (17171) must be free: close the running VortexDL first.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\smoke.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\smoke.ps1 -Url "https://speed.hetzner.de/1MB.bin" -TimeoutSec 120
#   powershell -ExecutionPolicy Bypass -File scripts\smoke.ps1 -ExePath "$env:LOCALAPPDATA\Programs\VortexDL\VortexDL.exe"

param(
    [string]$Url = 'https://raw.githubusercontent.com/togcoder/vortexdl/main/Cargo.toml',
    [string]$ExePath,
    [int]$Port = 17171,
    [int]$TimeoutSec = 120
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$bridge = "http://127.0.0.1:$Port/api/v1"

if (-not $ExePath) {
    $candidates = @(
        (Join-Path $root 'apps\desktop\src-tauri\target\release\vortexdl-desktop.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\VortexDL\VortexDL.exe')
    )
    $ExePath = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $ExePath -or -not (Test-Path $ExePath)) {
    throw "VortexDL exe not found. Build it first: powershell -ExecutionPolicy Bypass -File scripts\build.ps1"
}

function Test-Bridge([int]$p) {
    try {
        $r = Invoke-RestMethod -Uri "http://127.0.0.1:$p/api/v1/health" -TimeoutSec 2
        return $r
    } catch {
        return $null
    }
}

if (Test-Bridge $Port) {
    throw "A VortexDL instance is already serving port $Port. Close it (tray -> Thoát hoàn toàn) and re-run."
}

$work = Join-Path ([System.IO.Path]::GetTempPath()) ("vortex-smoke-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
$appData = Join-Path $work 'AppData'
$local = Join-Path $work 'Local'
$downloads = Join-Path $work 'Downloads'
New-Item -ItemType Directory -Force -Path $appData, $local, $downloads | Out-Null

Write-Host "==> isolated profile: $work" -ForegroundColor Cyan
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = (Resolve-Path $ExePath).Path
$psi.UseShellExecute = $false
$psi.WorkingDirectory = Split-Path -Parent (Resolve-Path $ExePath).Path
# The app honours this for its SQLite DB + video tools, so the smoke run never
# touches the real %APPDATA%\dev.togcoder.vortexdl profile.
$psi.EnvironmentVariables['VORTEXDL_APP_DATA_DIR'] = $appData
# Keep the WebView2 cache out of the real profile as well.
$psi.EnvironmentVariables['LOCALAPPDATA'] = $local
$proc = [System.Diagnostics.Process]::Start($psi)

$passed = $false
try {
    Write-Host '==> waiting for Local Bridge...' -ForegroundColor Cyan
    $ready = $false
    for ($i = 0; $i -lt 60; $i++) {
        Start-Sleep -Milliseconds 500
        if ($proc.HasExited) { throw "VortexDL exited early (code $($proc.ExitCode))." }
        if (Test-Bridge $Port) { $ready = $true; break }
    }
    if (-not $ready) { throw 'Local Bridge did not come up within 30s.' }

    $health = Test-Bridge $Port
    Write-Host ("    health: version={0} status={1} port={2}" -f $health.version, $health.status, $health.port)

    $fileName = 'vortex-smoke-' + [guid]::NewGuid().ToString('N').Substring(0, 6) + '.bin'
    $dest = Join-Path $downloads $fileName
    $body = @{
        url        = $Url
        filename   = $fileName
        dest_path  = $dest
        connections = 4
        auto_start = $true
    } | ConvertTo-Json -Depth 5

    Write-Host "==> POST $Url" -ForegroundColor Cyan
    $task = Invoke-RestMethod -Uri "$bridge/downloads" -Method Post -Body $body -ContentType 'application/json' -TimeoutSec 30
    if (-not $task.id) { throw 'Bridge did not return a task id.' }
    Write-Host ("    task {0} -> {1}" -f $task.id, $task.dest_path)

    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    $task = $null
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 750
        $all = Invoke-RestMethod -Uri "$bridge/downloads" -TimeoutSec 5
        $task = $all | Where-Object { $_.id -eq $task.id } | Select-Object -First 1
        if (-not $task) { $task = $all | Where-Object { $_.dest_path -eq $dest } | Select-Object -First 1 }
        if (-not $task) { throw 'Task disappeared from the bridge task list.' }
        $state = $task.state.state
        $pct = if ($task.total_bytes -gt 0) { [math]::Round(100 * $task.downloaded_bytes / $task.total_bytes, 1) } else { 0 }
        Write-Host ("    state={0} {1}% ({2}/{3} bytes)" -f $state, $pct, $task.downloaded_bytes, $task.total_bytes)
        if ($state -eq 'completed' -or $state -eq 'failed' -or $state -eq 'needs_refresh') { break }
    }

    $state = $task.state.state
    if ($state -ne 'completed') { throw "Download did not complete (final state: $state, error: $($task.error_message))" }
    if (-not (Test-Path $dest)) { throw "Completed but file missing: $dest" }
    $size = (Get-Item $dest).Length
    if ($size -le 0) { throw 'Downloaded file is empty.' }
    if ($task.total_bytes -gt 0 -and $size -ne $task.total_bytes) {
        throw "Size mismatch: file=$size bytes, task.total_bytes=$($task.total_bytes)"
    }
    $part = "$dest.part"
    if (Test-Path $part) { throw "Leftover partial file: $part" }

    Write-Host ("==> PASS: downloaded {0} bytes to {1}" -f $size, $dest) -ForegroundColor Green
    Write-Host ("    sha256: {0}" -f (Get-FileHash -Path $dest -Algorithm SHA256).Hash)
    $passed = $true
} finally {
    if ($proc -and -not $proc.HasExited) {
        $proc.Kill()
        $proc.WaitForExit(5000) | Out-Null
    }
    Start-Sleep -Milliseconds 400
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

if (-not $passed) { exit 1 }
