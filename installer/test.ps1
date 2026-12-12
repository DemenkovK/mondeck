# Installs, updates and removes mondeck for real, and checks what each step
# leaves on the computer.
#
#   .\installer\test.ps1 -Installer <msi> -Update <msi of a higher version>
#
# This is for continuous integration. It needs administrator rights, and it
# REMOVES any mondeck that is installed where it runs, together with the
# "Start with Windows" and "Run as administrator" settings of that copy.
# Outside of CI it therefore refuses to run without -Force.
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$Update,
    [switch]$Force
)
$ErrorActionPreference = 'Stop'

if (-not $env:CI -and -not $Force) {
    throw 'This removes the mondeck installed on this computer. Pass -Force if that is what you want.'
}

$Installer = (Resolve-Path $Installer).Path
$Update = (Resolve-Path $Update).Path
$folder = Join-Path $env:ProgramFiles 'mondeck'
$program = Join-Path $folder 'mondeck.exe'
$tool = Join-Path $folder 'mondeckctl.exe'
$shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\mondeck.lnk'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$log = Join-Path $env:LOCALAPPDATA 'mondeck\mondeck.log'
$script:failures = 0

function Check([string]$what, [bool]$holds) {
    if ($holds) {
        "  ok    $what"
    } else {
        "  FAIL  $what"
        $script:failures++
    }
}

# Runs the Windows Installer without any interface and waits for it.
function Invoke-Installer([string[]]$arguments, [string]$name) {
    $trace = Join-Path $env:TEMP "mondeck-$name.log"
    $process = Start-Process msiexec.exe -ArgumentList ($arguments + '/qn', '/norestart', '/l*v', "`"$trace`"") -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        Get-Content $trace -Tail 60
        throw "msiexec ($name) ended with code $($process.ExitCode)"
    }
}

# Runs mondeck.exe with arguments and returns its exit code. The program has
# no console, so PowerShell would not wait for it by itself.
function Invoke-Program([string[]]$arguments) {
    (Start-Process $program -ArgumentList $arguments -Wait -PassThru).ExitCode
}

function Get-Autostart {
    (Get-ItemProperty $runKey -Name mondeck -ErrorAction SilentlyContinue).mondeck
}

function Test-Task {
    schtasks.exe /Query /TN mondeck 2>$null | Out-Null
    $LASTEXITCODE -eq 0
}

function Get-Installed {
    @(Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |
        Where-Object { $_.DisplayName -eq 'mondeck' })
}

function Get-MachinePath {
    [Environment]::GetEnvironmentVariable('Path', 'Machine')
}

'--- Installation'
Invoke-Installer @('/i', "`"$Installer`"") 'install'
Check 'the programs are in Program Files' ((Test-Path $program) -and (Test-Path $tool))
Check 'the licence is installed' (Test-Path (Join-Path $folder 'LICENSE.txt'))
Check 'the Start menu has an entry' (Test-Path $shortcut)
Check 'the folder is on the search path of the machine' ((Get-MachinePath) -like "*$folder\*")
Check 'one copy is registered with Windows' ((Get-Installed).Count -eq 1)
Check 'the program starts with Windows for this user' ((Get-Autostart) -eq "`"$program`"")
Check 'an unattended installation starts nothing' (-not (Get-Process mondeck -ErrorAction SilentlyContinue))
$version = & $tool --version
Check "the command line tool runs ($version)" ($LASTEXITCODE -eq 0 -and $version -like 'mondeckctl *')
& $tool config check | Out-Null
Check 'the command line tool reads the configuration' ($LASTEXITCODE -eq 0)

'--- Run as administrator'
Check 'the scheduled task can be registered' ((Invoke-Program '--elevation', 'on') -eq 0)
$task = (schtasks.exe /Query /TN mondeck /XML 2>$null) -join "`n"
Check 'the task starts this program' ($task -like "*<Command>$program</Command>*")
Check 'the task asks for the highest privileges' ($task -like '*<RunLevel>HighestAvailable</RunLevel>*')
Check 'the task has no trigger of its own' ($task -notlike '*<LogonTrigger>*' -and $task -notlike '*<BootTrigger>*')
Check 'the definition file is not left behind' (-not (Test-Path (Join-Path $folder 'elevation-task.xml')))

'--- The program itself'
# The job runs in a session with a desktop, so the program can run for real:
# started by the task, as it is on a user's computer.
Remove-Item $log -ErrorAction SilentlyContinue
schtasks.exe /Run /TN mondeck | Out-Null
$deadline = (Get-Date).AddSeconds(20)
while (-not (Get-Process mondeck -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 250
}
Start-Sleep -Seconds 3
Check 'the task starts the program, and it stays' ([bool](Get-Process mondeck -ErrorAction SilentlyContinue))
$lines = if (Test-Path $log) { @(Get-Content $log) } else { @('(no log was written)') }
$lines | ForEach-Object { "        $_" }
Check 'it runs with administrator rights' ([bool]($lines -match 'starting with administrator rights'))
# A second start asks the running copy to open its panel and leaves.
$first = @(Get-Process mondeck -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$code = Invoke-Program '--show'
Start-Sleep -Seconds 2
$after = @(Get-Process mondeck -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
Check "a second start ends at once (code $code)" ($code -eq 0)
Check "the first copy is still the only one (before: $first, after: $after)" ($after.Count -eq 1 -and $after[0] -eq $first[0])
if (Test-Path $log) { Get-Content $log | Select-Object -Skip $lines.Count | ForEach-Object { "        $_" } }
Check 'the running copy leaves when asked' ((Invoke-Program '--quit') -eq 0)
Start-Sleep -Milliseconds 500
Check 'no copy is left running' (-not (Get-Process mondeck -ErrorAction SilentlyContinue))

'--- Update'
# The user switches the start with Windows off; an update must respect that.
Check 'the start with Windows can be switched off' ((Invoke-Program '--autostart', 'off') -eq 0 -and -not (Get-Autostart))
Invoke-Installer @('/i', "`"$Update`"") 'update'
$installed = Get-Installed
Check 'still one copy is registered with Windows' ($installed.Count -eq 1)
Check "it is the new version ($($installed.DisplayVersion))" ($installed.DisplayVersion -eq '99.0.0')
Check 'the programs are still there' ((Test-Path $program) -and (Test-Path $tool))
Check 'the start with Windows stayed off' (-not (Get-Autostart))
Check 'the scheduled task survived' (Test-Task)
Check 'the search path lists the folder once' (@((Get-MachinePath) -split ';' | Where-Object { $_.TrimEnd('\') -eq $folder }).Count -eq 1)

'--- Removal'
Check 'the start with Windows can be switched on' ((Invoke-Program '--autostart', 'on') -eq 0 -and (Get-Autostart))
Invoke-Installer @('/x', "`"$Update`"") 'remove'
Check 'the folder is gone' (-not (Test-Path $folder))
Check 'the Start menu entry is gone' (-not (Test-Path $shortcut))
Check 'the search path no longer lists the folder' ((Get-MachinePath) -notlike "*$folder*")
Check 'the start with Windows is gone' (-not (Get-Autostart))
Check 'the scheduled task is gone' (-not (Test-Task))
Check 'nothing is registered with Windows' ((Get-Installed).Count -eq 0)

if ($script:failures -gt 0) { throw "$($script:failures) check(s) failed" }
'All checks passed.'
# The last program asked above answers "there is no such task" with a failure
# code, which the calling shell would otherwise take for the script's own.
exit 0
