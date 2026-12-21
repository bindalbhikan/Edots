# Windows: install the agent in a virtualenv and run it as a scheduled task that starts at logon
# and restarts when it stops.
#   cd <the folder with agent.toml and .env>
#   powershell -ExecutionPolicy Bypass -File <eDots>\deploy\windows\install.ps1   ($env:EDOTS_SPEC for another copy)
$ErrorActionPreference = "Stop"
$Dir = (Get-Location).Path
$Root = (Resolve-Path "$PSScriptRoot\..\..").Path      # the eDots checkout
$Spec = if ($env:EDOTS_SPEC) { $env:EDOTS_SPEC } else { "${Root}[full]" }
if (-not (Test-Path "$Dir\agent.toml")) { throw "run this in the folder that holds agent.toml" }
if (-not (Test-Path "$Dir\.env")) { Write-Host "note: no .env here yet - put the secrets in $Dir\.env (see eDots's README.md)" }

if (Get-Command uv -ErrorAction SilentlyContinue) {   # uv (docs/libraries/02-uv.md) when installed, else pip
    uv venv -q .venv
    uv pip install -q --python "$Dir\.venv\Scripts\python.exe" "$Spec"
} else {
    $py = if (Get-Command py -ErrorAction SilentlyContinue) { "py" } else { "python" }   # works in Windows PowerShell 5.1 too
    & $py -m venv .venv
    & "$Dir\.venv\Scripts\python.exe" -m pip install --upgrade pip | Out-Null
    & "$Dir\.venv\Scripts\pip.exe" install "$Spec"
}
& "$Dir\.venv\Scripts\edots-py.exe" check

$action = New-ScheduledTaskAction -Execute "$PSScriptRoot\run_agent.bat" -WorkingDirectory $Dir
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
    -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) -ExecutionTimeLimit ([TimeSpan]::Zero)
Register-ScheduledTask -TaskName "eDots" -Action $action -Trigger $trigger -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskName "eDots"
Write-Host "running. log: $Dir\output\edots.log   stop: Stop-ScheduledTask eDots"
