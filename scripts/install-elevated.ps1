# The part of `install.ps1 -Elevated` that needs administrator rights. It is
# started by that script and not meant to be run by hand.
#
# Copies the programs from -Source into Program Files and registers the
# scheduled task that starts mondeck for -User at logon with the highest
# privileges. The outcome goes to result.txt in -Source, because the caller
# cannot see this process's output.
param(
    [Parameter(Mandatory)][string]$Source,
    [Parameter(Mandatory)][string]$User
)
$ErrorActionPreference = 'Stop'
$result = Join-Path $Source 'result.txt'

try {
    $target = Join-Path $env:ProgramFiles 'mondeck'
    $program = Join-Path $target 'mondeck.exe'

    Get-Process mondeck -ErrorAction SilentlyContinue | Stop-Process -Force
    New-Item -ItemType Directory -Force $target | Out-Null
    Copy-Item (Join-Path $Source 'mondeck.exe'), (Join-Path $Source 'mondeckctl.exe') $target -Force

    $action = New-ScheduledTaskAction -Execute $program
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $User
    $principal = New-ScheduledTaskPrincipal -UserId $User -LogonType Interactive -RunLevel Highest
    # Without these a laptop on battery would neither start the task nor keep
    # it running, and Windows would end it after three days.
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
        -StartWhenAvailable -MultipleInstances IgnoreNew -ExecutionTimeLimit ([TimeSpan]::Zero)
    Register-ScheduledTask -TaskName 'mondeck' -Action $action -Trigger $trigger -Principal $principal `
        -Settings $settings -Description 'mondeck: monitor control from the tray' -Force | Out-Null

    Start-ScheduledTask -TaskName 'mondeck'
    Set-Content -Path $result -Value 'ok' -Encoding utf8
} catch {
    Set-Content -Path $result -Value "$_" -Encoding utf8
    exit 1
}
