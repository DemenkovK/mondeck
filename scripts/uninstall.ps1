# Removes mondeck: its programs, its autostart entry and, where it was
# installed with -Elevated, its scheduled task. Removing that installation
# asks for administrator rights. The configuration in %APPDATA%\mondeck and
# the log in %LOCALAPPDATA%\mondeck stay.
$ErrorActionPreference = 'Stop'

$userTarget = Join-Path $env:LOCALAPPDATA 'Programs\mondeck'
$systemTarget = Join-Path $env:ProgramFiles 'mondeck'

$installed = $systemTarget, $userTarget | ForEach-Object { Join-Path $_ 'mondeck.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($installed) { & $installed --quit }
$deadline = (Get-Date).AddSeconds(5)
while ((Get-Process mondeck -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 200
}

$taskExists = [bool](Get-ScheduledTask -TaskName 'mondeck' -ErrorAction SilentlyContinue)
if ($taskExists -or (Test-Path $systemTarget)) {
    $commands = @(
        "Get-Process mondeck -ErrorAction SilentlyContinue | Stop-Process -Force"
        "Unregister-ScheduledTask -TaskName 'mondeck' -Confirm:`$false -ErrorAction SilentlyContinue"
        "Remove-Item '$systemTarget' -Recurse -Force -ErrorAction SilentlyContinue"
    ) -join '; '
    Start-Process powershell.exe -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile', '-Command', $commands
}

Get-Process mondeck -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'mondeck' -ErrorAction SilentlyContinue
Remove-Item $userTarget -Recurse -Force -ErrorAction SilentlyContinue

if ((Test-Path $systemTarget) -or (Get-ScheduledTask -TaskName 'mondeck' -ErrorAction SilentlyContinue)) {
    throw 'the elevated installation is still there: the request for administrator rights was declined'
}
'mondeck is removed.'
