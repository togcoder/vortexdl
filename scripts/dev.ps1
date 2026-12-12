# VortexDL — development mode
#
# Tauri's debug profile navigates the webview to `devUrl` (http://localhost:1420),
# so the Vite dev server MUST be running or the window shows ERR_CONNECTION_REFUSED.
# This script starts Vite, waits for it, then runs the Tauri app with hot reload.
#
# Usage:
#   pwsh -File scripts\dev.ps1

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$desktop = Join-Path $root 'apps\desktop'

if (-not (Test-Path (Join-Path $desktop 'node_modules'))) {
    Write-Host 'Installing frontend dependencies...' -ForegroundColor Yellow
    Push-Location $desktop
    npm install
    if ($LASTEXITCODE -ne 0) { throw 'npm install failed' }
    Pop-Location
}

Write-Host '==> Starting Vite dev server on http://localhost:1420' -ForegroundColor Cyan
$vite = Start-Process -FilePath 'npm.cmd' -ArgumentList 'run','dev' -WorkingDirectory $desktop -PassThru -WindowStyle Minimized

# Wait until the dev server answers before launching the webview.
$ready = $false
for ($i = 0; $i -lt 60; $i++) {
    Start-Sleep -Milliseconds 500
    try {
        $resp = Invoke-WebRequest 'http://localhost:1420' -UseBasicParsing -TimeoutSec 2
        if ($resp.StatusCode -ge 200) { $ready = $true; break }
    } catch {
        if ($vite.HasExited) { throw "Vite exited early (code $($vite.ExitCode)). Run 'npm run dev' manually to see the error." }
    }
}
if (-not $ready) {
    Stop-Process -Id $vite.Id -Force -ErrorAction SilentlyContinue
    throw 'Vite dev server did not start on port 1420 within 30s.'
}

Write-Host '==> Starting Tauri app (debug, HMR enabled)...' -ForegroundColor Cyan
try {
    Push-Location (Join-Path $root 'apps\desktop\src-tauri')
    cargo run
} finally {
    Pop-Location
    Stop-Process -Id $vite.Id -Force -ErrorAction SilentlyContinue
}
