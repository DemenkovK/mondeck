# Installs mondeck and starts it.
#
#   .\scripts\install.ps1              build this checkout, install for the current user
#   .\scripts\install.ps1 -Release     take the latest release from GitHub instead (needs gh)
#   .\scripts\install.ps1 -Elevated    install so that mondeck runs with administrator rights
#
# -Elevated is for computers whose graphics driver lets only administrators
# send the input-select command some monitors need; Intel's does. The program
# then lives in Program Files and is started at logon by a scheduled task with
# the highest privileges. Windows asks for consent once, during installation.
#
# A running copy is asked to exit first, so the files can be replaced.
param(
    [switch]$Release,
    [switch]$Elevated,
    [string]$Repository = 'DemenkovK/mondeck'
)
$ErrorActionPreference = 'Stop'

# Runs a program and fails on a non-zero exit code. Programs such as cargo
# report progress on the error stream, which Windows PowerShell would treat
# as a failure under the 'Stop' preference.
function Invoke-Tool([scriptblock]$Command) {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { & $Command } finally { $ErrorActionPreference = $previous }
    if ($LASTEXITCODE -ne 0) { throw "failed with exit code ${LASTEXITCODE}: $Command" }
}

$root = Split-Path $PSScriptRoot -Parent
$userTarget = Join-Path $env:LOCALAPPDATA 'Programs\mondeck'
$systemTarget = Join-Path $env:ProgramFiles 'mondeck'
$taskExists = [bool](Get-ScheduledTask -TaskName 'mondeck' -ErrorAction SilentlyContinue)

if ($taskExists -and -not $Elevated) {
    throw 'mondeck is installed with administrator rights. Update it with -Elevated, or remove it first with scripts\uninstall.ps1.'
}

$staging = Join-Path ([System.IO.Path]::GetTempPath()) "mondeck-install-$PID"
New-Item -ItemType Directory -Force $staging | Out-Null

try {
    if ($Release) {
        Invoke-Tool { gh release download --repo $Repository --pattern '*windows-x64.zip' --dir $staging }
        $archive = Get-ChildItem $staging -Filter '*.zip' | Select-Object -First 1
        Expand-Archive $archive.FullName -DestinationPath $staging
    } else {
        # rustup puts cargo into the user profile, but not always onto PATH.
        $cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
        if (-not $cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
        if (-not (Test-Path $cargo)) { throw 'cargo was not found. Install Rust, or use -Release.' }
        Invoke-Tool { & $cargo build --release --locked --manifest-path (Join-Path $root 'Cargo.toml') }
        Copy-Item (Join-Path $root 'target\release\mondeck.exe'), (Join-Path $root 'target\release\mondeckctl.exe') $staging
    }

    # Ask whichever copy is running to exit, and wait for it to let go of its
    # files. A copy that runs elevated can only be stopped by the elevated
    # part of the installation, if it does not leave by itself.
    $installed = $systemTarget, $userTarget | ForEach-Object { Join-Path $_ 'mondeck.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
    if ($installed) { & $installed --quit }
    $deadline = (Get-Date).AddSeconds(5)
    while ((Get-Process mondeck -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 200
    }

    if ($Elevated) {
        $user = "$env:USERDOMAIN\$env:USERNAME"
        $inner = Join-Path $PSScriptRoot 'install-elevated.ps1'
        Start-Process powershell.exe -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList @(
            '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$inner`"",
            '-Source', "`"$staging`"", '-User', "`"$user`""
        )
        $result = Join-Path $staging 'result.txt'
        $outcome = if (Test-Path $result) { (Get-Content $result -Raw).Trim() } else { 'the elevated part did not run' }
        if ($outcome -ne 'ok') { throw "installation failed: $outcome" }

        # The elevated installation replaces the per-user one.
        Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'mondeck' -ErrorAction SilentlyContinue
        Remove-Item $userTarget -Recurse -Force -ErrorAction SilentlyContinue
        "mondeck is installed in $systemTarget and running with administrator rights."
    } else {
        Get-Process mondeck -ErrorAction SilentlyContinue | Stop-Process -Force
        New-Item -ItemType Directory -Force $userTarget | Out-Null
        Copy-Item (Join-Path $staging 'mondeck.exe'), (Join-Path $staging 'mondeckctl.exe') $userTarget -Force
        Start-Process (Join-Path $userTarget 'mondeck.exe')
        "mondeck is installed in $userTarget and running."
    }
} finally {
    Remove-Item $staging -Recurse -Force -ErrorAction SilentlyContinue
}
