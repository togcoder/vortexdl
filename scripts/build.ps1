# VortexDL — production build
# Builds the React frontend, then the Tauri desktop app in release mode with the
# `custom-protocol` feature enabled so the UI is embedded inside the .exe.
#
# Usage:
#   pwsh -File scripts\build.ps1
#
# Output:
#   apps\desktop\src-tauri\target\release\vortexdl-desktop.exe

## NOTE: Windows PowerShell 5.1 turns redirected native stderr into terminating
## errors when $ErrorActionPreference = 'Stop', so native commands are invoked
## plainly and their exit codes are checked manually.
$root = Split-Path -Parent $PSScriptRoot

Write-Host '==> [1/2] Building frontend (React + Vite)...' -ForegroundColor Cyan
Push-Location (Join-Path $root 'apps\desktop')
try {
    if (-not (Test-Path 'node_modules')) {
        Write-Host '    node_modules missing, running npm install...' -ForegroundColor Yellow
        npm install
        if ($LASTEXITCODE -ne 0) { throw 'npm install failed' }
    }
    npm run build
    if ($LASTEXITCODE -ne 0) { throw 'npm run build failed' }
} finally {
    Pop-Location
}

Write-Host '==> [2/2] Building desktop app (cargo release)...' -ForegroundColor Cyan
Push-Location (Join-Path $root 'apps\desktop\src-tauri')
try {
    cargo build --release --features custom-protocol
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
} finally {
    Pop-Location
}

$exe = Join-Path $root 'apps\desktop\src-tauri\target\release\vortexdl-desktop.exe'
if (-not (Test-Path $exe)) { throw "Build finished but $exe is missing" }

$sizeMb = [math]::Round((Get-Item $exe).Length / 1MB, 1)
Write-Host ''
Write-Host "==> Build OK: $exe ($sizeMb MB)" -ForegroundColor Green
Write-Host '    Install it with:  pwsh -File scripts\install.ps1' -ForegroundColor Green
