<# : Windows batch part: runs the PowerShell below from this same file
@echo off
setlocal
set "EDOTS_BAT_DIR=%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -Command "iex ([IO.File]::ReadAllText($env:EDOTS_BAT_DIR + '%~nx0'))"
echo.
pause
exit /b
#>
# eDots installer for an Android phone, from a Windows PC over USB (owner, 21 Dec 2026).
# Google Play Protect blocks an app that reads SMS when it is installed from a link, chat or file manager in
# India; a USB install from a PC is not one of those sources. After this one install the app updates itself.
# Double-click this file. It gets Google's adb when the PC has none, the newest eDots APK from the app API
# (checked against its SHA-256), waits for the phone and installs. Nothing else on the PC or phone is changed.
$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$api = 'https://ultron-app-api.bhikan-serein.workers.dev'
$work = Join-Path $env:LOCALAPPDATA 'eDots\installer'
New-Item -ItemType Directory -Force -Path $work | Out-Null

Write-Host ''
Write-Host 'eDots installer' -ForegroundColor Green
Write-Host 'On the phone, once:'
Write-Host '  1. Settings > About phone > tap "Build number" 7 times (Developer options turn on).'
Write-Host '  2. Settings > Developer options > turn on "USB debugging".'
Write-Host '  3. Connect the phone to this PC with a USB cable; tap "Allow" when the phone asks.'
Write-Host ''

try {
    # 1. adb: the PC's own, else Google's platform tools kept in %LOCALAPPDATA%\eDots\installer
    $cmd = Get-Command adb -ErrorAction SilentlyContinue
    if ($cmd) { $adb = $cmd.Source } else {
        $adb = Join-Path $work 'platform-tools\adb.exe'
        if (-not (Test-Path $adb)) {
            Write-Host 'Downloading Android platform tools (adb) from Google...'
            $zip = Join-Path $work 'platform-tools.zip'
            Invoke-WebRequest 'https://dl.google.com/android/repository/platform-tools-latest-windows.zip' -OutFile $zip -UseBasicParsing
            Expand-Archive $zip -DestinationPath $work -Force
            Remove-Item $zip -Force
        }
    }

    # 2. the APK: eDots.apk next to this file, else the newest release from the app API
    $apk = Join-Path $env:EDOTS_BAT_DIR 'eDots.apk'
    if (Test-Path $apk) {
        Write-Host "Using $apk"
    } else {
        Write-Host 'Getting the newest eDots...'
        $rel = Invoke-RestMethod "$api/api/releases/latest?platform=android" -UseBasicParsing
        $apk = Join-Path $work 'eDots.apk'
        $have = (Test-Path $apk) -and ((Get-FileHash $apk -Algorithm SHA256).Hash.ToLower() -eq $rel.sha256)
        if (-not $have) {
            Invoke-WebRequest $rel.url -OutFile $apk -UseBasicParsing
            if ((Get-FileHash $apk -Algorithm SHA256).Hash.ToLower() -ne $rel.sha256) {
                Remove-Item $apk -Force
                throw 'The downloaded APK does not match its checksum. Run this file again.'
            }
        }
        Write-Host "eDots $($rel.version) ready"
    }

    # 3. the phone
    & $adb start-server | Out-Null
    $serial = $null
    for ($i = 0; $i -lt 100 -and -not $serial; $i++) {
        $lines = & $adb devices | Select-Object -Skip 1 | Where-Object { $_ -match '\S' }
        $ready = $lines | Where-Object { $_ -match '\tdevice$' } | Select-Object -First 1
        if ($ready) { $serial = ($ready -split '\t')[0]; break }
        if ($lines | Where-Object { $_ -match 'unauthorized' }) {
            if ($i % 5 -eq 0) { Write-Host 'On the phone: tap "Allow" for USB debugging (tick "Always allow from this computer").' }
        } elseif ($i % 5 -eq 0) {
            Write-Host 'Waiting for the phone: connect it with USB and turn on USB debugging...'
        }
        Start-Sleep -Seconds 3
    }
    if (-not $serial) { throw 'No phone found in 5 minutes. Check the cable and USB debugging, then run this file again.' }

    # 4. install (an existing eDots is updated in place)
    Write-Host 'Installing eDots on the phone...'
    $out = (& $adb -s $serial install -r $apk 2>&1 | Out-String).Trim()
    Write-Host $out
    if ($out -match 'Success') {
        Write-Host ''
        Write-Host 'Done: eDots is on the phone. Open it and sign in. USB debugging can be turned off again.' -ForegroundColor Green
    } elseif ($out -match 'VERIFICATION') {
        Write-Host ''
        Write-Host 'The phone checked the app over USB and stopped it. In Developer options turn off "Verify apps over USB", then run this file again.' -ForegroundColor Yellow
    } elseif ($out -match 'UPDATE_INCOMPATIBLE') {
        Write-Host ''
        Write-Host 'An eDots signed with another key is on the phone. Uninstall it, then run this file again.' -ForegroundColor Yellow
    } else {
        throw 'The install did not finish (message above).'
    }
} catch {
    Write-Host ''
    Write-Host "Not installed: $($_.Exception.Message)" -ForegroundColor Red
}
