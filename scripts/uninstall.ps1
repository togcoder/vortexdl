# VortexDL — uninstall for the current user
#
# Removes the app, shortcuts and registry entries. Downloaded files and the task
# database are kept unless -PurgeData is passed.
#
# Usage:
#   pwsh -File scripts\uninstall.ps1
#   pwsh -File scripts\uninstall.ps1 -PurgeData

param(
    [switch]$PurgeData
)

$ErrorActionPreference = 'Stop'
$installDir = Join-Path $env:LOCALAPPDATA 'Programs\VortexDL'

Get-Process vortexdl-desktop -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 400

Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path ([Environment]::GetFolderPath('Desktop')) 'VortexDL.lnk')
Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path ([Environment]::GetFolderPath('StartMenu')) 'Programs\VortexDL.lnk')
Remove-Item -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VortexDL' -Recurse -Force -ErrorAction SilentlyContinue
Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'VortexDL' -ErrorAction SilentlyContinue

# The running exe is what uninstall.ps1 may live next to; delete after stopping it.
if (Test-Path $installDir) {
    Start-Sleep -Milliseconds 600
    Remove-Item -Recurse -Force $installDir -ErrorAction SilentlyContinue
}

if ($PurgeData) {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue (Join-Path $env:APPDATA 'dev.togcoder.vortexdl')
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue (Join-Path $env:LOCALAPPDATA 'dev.togcoder.vortexdl')
    $downloads = Join-Path ([Environment]::GetFolderPath('MyDocuments')) '..\Downloads\VortexDL'
    Write-Host "Task database and WebView cache removed. Download folder kept: $downloads"
}

Write-Host 'VortexDL uninstalled.' -ForegroundColor Green
