# VortexDL — install the built app for the current user
#
# The app is not a portable one-file binary: it keeps its SQLite database in
# %APPDATA%\dev.togcoder.vortexdl and downloads into <Downloads>\VortexDL, so
# install it once and launch it from the shortcuts this script creates.
#
# Usage:
#   pwsh -File scripts\install.ps1                 # Desktop + Start Menu shortcuts
#   pwsh -File scripts\install.ps1 -StartWithWindows # additionally auto-start at login
#   pwsh -File scripts\install.ps1 -NoDesktopShortcut

param(
    [switch]$StartWithWindows,
    [switch]$NoDesktopShortcut
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$sourceExe = Join-Path $root 'apps\desktop\src-tauri\target\release\vortexdl-desktop.exe'

if (-not (Test-Path $sourceExe)) {
    throw "Release build not found: $sourceExe`nRun 'pwsh -File scripts\build.ps1' first."
}

$installDir = Join-Path $env:LOCALAPPDATA 'Programs\VortexDL'
$installedExe = Join-Path $installDir 'VortexDL.exe'

Write-Host "==> Installing VortexDL to $installDir" -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path $installDir | Out-Null

# Stop a running instance (installed VortexDL.exe or dev vortexdl-desktop.exe) so the .exe is not locked.
Get-Process VortexDL, vortexdl-desktop -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 400
Copy-Item -Force $sourceExe $installedExe

# Uninstaller lives next to the app and is referenced from the registry entry.
Copy-Item -Force (Join-Path $PSScriptRoot 'uninstall.ps1') (Join-Path $installDir 'uninstall.ps1')

$shell = New-Object -ComObject WScript.Shell
function New-Shortcut([string]$path) {
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
    $lnk = $shell.CreateShortcut($path)
    $lnk.TargetPath = $installedExe
    $lnk.WorkingDirectory = $installDir
    $lnk.IconLocation = "$installedExe,0"
    $lnk.Description = 'VortexDL — Resilient Download Manager'
    $lnk.Save()
    Write-Host "    shortcut: $path"
}

if (-not $NoDesktopShortcut) {
    New-Shortcut (Join-Path ([Environment]::GetFolderPath('Desktop')) 'VortexDL.lnk')
}
New-Shortcut (Join-Path ([Environment]::GetFolderPath('StartMenu')) 'Programs\VortexDL.lnk')

$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VortexDL'
New-Item -Path $uninstallKey -Force | Out-Null
$dword = [Microsoft.Win32.RegistryValueKind]::DWord
Set-ItemProperty -Path $uninstallKey -Name 'DisplayName'     -Value 'VortexDL'
Set-ItemProperty -Path $uninstallKey -Name 'DisplayVersion'  -Value '0.3.0'
Set-ItemProperty -Path $uninstallKey -Name 'Publisher'       -Value 'togcoder'
Set-ItemProperty -Path $uninstallKey -Name 'InstallLocation' -Value $installDir
Set-ItemProperty -Path $uninstallKey -Name 'DisplayIcon'     -Value "$installedExe,0"
Set-ItemProperty -Path $uninstallKey -Name 'UninstallString' -Value "powershell.exe -ExecutionPolicy Bypass -File `"$installDir\uninstall.ps1`""
Set-ItemProperty -Path $uninstallKey -Name 'NoModify' -Value 1 -Type $dword
Set-ItemProperty -Path $uninstallKey -Name 'NoRepair' -Value 1 -Type $dword

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if ($StartWithWindows) {
    Set-ItemProperty -Path $runKey -Name 'VortexDL' -Value "`"$installedExe`""
    Write-Host '    auto-start at login: enabled' -ForegroundColor Yellow
} else {
    Remove-ItemProperty -Path $runKey -Name 'VortexDL' -ErrorAction SilentlyContinue
}

Write-Host ''
Write-Host '==> VortexDL installed.' -ForegroundColor Green
Write-Host "    exe: $installedExe"
Write-Host '    Launch it from the Desktop / Start Menu shortcut.'
Write-Host '    Browser extension: chrome://extensions -> Developer mode -> Load unpacked ->'
Write-Host "      $root\extensions\browser-mv3"
