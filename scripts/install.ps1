# Installs mondeck for the current user and starts it.
#
#   .\scripts\install.ps1            build this checkout and install it
#   .\scripts\install.ps1 -Release   install the latest release from GitHub (needs gh)
#
# A running copy is asked to exit first, so the files can be replaced.
param(
    [switch]$Release,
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
$target = Join-Path $env:LOCALAPPDATA 'Programs\mondeck'
$staging = Join-Path ([System.IO.Path]::GetTempPath()) "mondeck-install-$PID"
New-Item -ItemType Directory -Force $staging | Out-Null

try {
    if ($Release) {
        Invoke-Tool { gh release download --repo $Repository --pattern '*windows-x64.zip' --dir $staging }
        $archive = Get-ChildItem $staging -Filter '*.zip' | Select-Object -First 1
        Expand-Archive $archive.FullName -DestinationPath $staging
    } else {
        Invoke-Tool { cargo build --release --locked --manifest-path (Join-Path $root 'Cargo.toml') }
        Copy-Item (Join-Path $root 'target\release\mondeck.exe'), (Join-Path $root 'target\release\mondeckctl.exe') $staging
    }

    $installed = Join-Path $target 'mondeck.exe'
    if (Test-Path $installed) {
        & $installed --quit
    }
    # Whichever copy is running, wait for it to let go of its files.
    $deadline = (Get-Date).AddSeconds(5)
    while ((Get-Process mondeck -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 200
    }
    Get-Process mondeck -ErrorAction SilentlyContinue | Stop-Process -Force

    New-Item -ItemType Directory -Force $target | Out-Null
    Copy-Item (Join-Path $staging 'mondeck.exe'), (Join-Path $staging 'mondeckctl.exe') $target -Force
    Start-Process $installed
    "mondeck is installed in $target and running."
} finally {
    Remove-Item $staging -Recurse -Force -ErrorAction SilentlyContinue
}
