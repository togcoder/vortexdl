# Run from repository root. Uses only a disposable profile and localhost files.
$ErrorActionPreference = 'Stop'
$repo = (Get-Location).Path
$artifacts = Join-Path $repo 'docs\verification\utilities'
$work = Join-Path $env:TEMP ('vortex-utils-' + [guid]::NewGuid().ToString('N').Substring(0,8))
New-Item -ItemType Directory -Force -Path $work, (Join-Path $work 'Profile'), (Join-Path $work 'Local'), (Join-Path $work 'Source'), (Join-Path $work 'Downloads'), (Join-Path $work 'ZipInput') | Out-Null
$clipboardBefore = Get-Clipboard -Raw -ErrorAction SilentlyContinue
$sourceProc = $null
$appProc = $null
$nodeProc = $null
$success = $false
try {
    $sourceDir = Join-Path $work 'Source'
    [System.IO.File]::WriteAllText((Join-Path $sourceDir 'asset.bin'), ('VortexDL utilities local payload ' * 4096))
    [System.IO.File]::WriteAllText((Join-Path $work 'ZipInput\hello.txt'), 'VortexDL ZIP smoke - extracted successfully')
    Compress-Archive -LiteralPath (Join-Path $work 'ZipInput\hello.txt') -DestinationPath (Join-Path $sourceDir 'sample.zip') -Force
    [System.IO.File]::WriteAllText((Join-Path $sourceDir 'index.html'), '<html><a href="sample.zip">ZIP</a><a href="./sample.zip#dup">Dup</a><a href="/doc.pdf">PDF</a><img src="image.jpg"></html>')
    [System.IO.File]::WriteAllText((Join-Path $sourceDir 'clipboard-only.pdf'), 'clipboard file')
    $sourceProc = Start-Process -FilePath (Get-Command python.exe).Source -ArgumentList @('-m','http.server','18773','--bind','127.0.0.1','--directory',$sourceDir) -PassThru -WindowStyle Hidden -RedirectStandardOutput (Join-Path $work 'source.stdout') -RedirectStandardError (Join-Path $work 'source.stderr')
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = Join-Path $repo 'apps\desktop\src-tauri\target\release\vortexdl-desktop.exe'
    $psi.WorkingDirectory = $repo
    $psi.UseShellExecute = $false
    $psi.EnvironmentVariables['VORTEXDL_APP_DATA_DIR'] = Join-Path $work 'Profile'
    $psi.EnvironmentVariables['LOCALAPPDATA'] = Join-Path $work 'Local'
    $psi.EnvironmentVariables['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = '--remote-debugging-port=9224'
    $psi.EnvironmentVariables['VORTEXDL_TEST_MODE'] = '1'
    $psi.EnvironmentVariables.Remove('VORTEXDL_ALLOW_POWER_ACTION')
    $appProc = [System.Diagnostics.Process]::Start($psi)
    $env:VORTEXDL_VERIFY_DIR = $work
    $nodeProc = Start-Process -FilePath (Get-Command node.exe).Source -ArgumentList @('docs/verification/utilities/live-test.mjs') -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $artifacts 'live-run.stdout.txt') -RedirectStandardError (Join-Path $artifacts 'live-run.stderr.txt')
    $nodeHandle = $nodeProc.Handle
    $deadline = (Get-Date).AddSeconds(120)
    $clipboardSet = $false
    while (-not $nodeProc.HasExited) {
        if ((Get-Date) -ge $deadline) { throw 'Live test timeout (120s)' }
        $clipboardRequest = Join-Path $work 'clipboard-request.txt'
        if (-not $clipboardSet -and (Test-Path $clipboardRequest)) {
            Set-Clipboard -Value ([System.IO.File]::ReadAllText($clipboardRequest))
            $clipboardSet = $true
        }
        Start-Sleep -Milliseconds 250
        $nodeProc.Refresh()
    }
    $nodeProc.WaitForExit()
    if ($nodeProc.ExitCode -ne 0) { throw ('Node verification failed: exit ' + $nodeProc.ExitCode) }
    $success = $true
    Write-Output ('LIVE_TEST PASS profile=' + $work)
} finally {
    if ($nodeProc -and -not $nodeProc.HasExited) { Stop-Process -Id $nodeProc.Id -Force }
    if ($appProc -and -not $appProc.HasExited) {
        & taskkill.exe /PID $appProc.Id /T /F
        $appProc.WaitForExit(5000) | Out-Null
    }
    if ($sourceProc -and -not $sourceProc.HasExited) { Stop-Process -Id $sourceProc.Id -Force }
    if ($null -ne $clipboardBefore) { Set-Clipboard -Value $clipboardBefore }
    $remaining = @(Get-Process VortexDL,vortexdl-desktop -ErrorAction SilentlyContinue).Count
    [System.IO.File]::WriteAllText((Join-Path $artifacts 'cleanup.txt'), ('VortexDL/vortexdl-desktop remaining=' + $remaining + [Environment]::NewLine + 'App data profile: ' + $work))
    Write-Output ('VortexDL/vortexdl-desktop remaining=' + $remaining)
    # Retain disposable files as audit evidence; never delete the real application DB.
}
if (-not $success) { exit 1 }
