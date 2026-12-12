# Builds the installer: target\installer\mondeck-<version>-x64.msi
#
#   .\scripts\build-installer.ps1               build the programs, then the installer
#   .\scripts\build-installer.ps1 -SkipBuild    package what is in target\release
#
# Needs WiX Toolset 3.14, which GitHub's Windows runners have. Elsewhere:
#   winget install WiXToolset.WiXToolset
param(
    [switch]$SkipBuild,
    # Version of the package, instead of the one in Cargo.toml. The tests of
    # the installer use it to make a package that counts as an update.
    [string]$Version,
    # Where the installer goes, instead of target\installer.
    [string]$OutputDirectory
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
$manifest = Join-Path $root 'Cargo.toml'
$binaries = Join-Path $root 'target\release'
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $root 'target\installer' }
New-Item -ItemType Directory -Force $OutputDirectory | Out-Null
$OutputDirectory = (Resolve-Path $OutputDirectory).Path

# rustup puts cargo into the user profile, but not always onto PATH.
$cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
if (-not $cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
if (-not (Test-Path $cargo)) { throw 'cargo was not found. Install Rust first.' }

# The WiX installer sets WIX to its folder.
$wix = $null
if ($env:WIX) {
    $wix = Join-Path $env:WIX 'bin'
} else {
    $candle = Get-Command candle.exe -ErrorAction SilentlyContinue
    if ($candle) { $wix = Split-Path $candle.Source }
}
if (-not $wix -or -not (Test-Path (Join-Path $wix 'candle.exe'))) {
    throw 'WiX Toolset 3.14 was not found. Install it with: winget install WiXToolset.WiXToolset'
}

if (-not $SkipBuild) {
    Invoke-Tool { & $cargo build --release --locked --manifest-path $manifest -p mondeck -p mondeckctl }
}
foreach ($program in 'mondeck.exe', 'mondeckctl.exe') {
    if (-not (Test-Path (Join-Path $binaries $program))) { throw "$program is missing in $binaries. Build without -SkipBuild." }
}

if (-not $Version) {
    $metadata = Invoke-Tool { & $cargo metadata --no-deps --format-version 1 --manifest-path $manifest } | ConvertFrom-Json
    $Version = ($metadata.packages | Where-Object { $_.name -eq 'mondeck' }).version
    # Windows Installer knows numbers only; "1.2.3-rc.1" is packaged as 1.2.3.
    $Version = ($Version -split '[-+]')[0]
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "version '$Version' is not of the form 1.2.3" }

# The icon is drawn by code; the installer shows it in the list of apps.
$icon = Join-Path $OutputDirectory 'mondeck.ico'
Invoke-Tool { & $cargo run --release --locked --quiet --manifest-path $manifest -p mondeck-icon --example ico -- $icon } | Out-Null

$object = Join-Path $OutputDirectory 'mondeck.wixobj'
$installer = Join-Path $OutputDirectory "mondeck-$Version-x64.msi"
# An installer of an earlier version may be left from a previous build, or
# come back with the build cache in CI; whoever takes "the installer" from
# this folder must find one.
Remove-Item (Join-Path $OutputDirectory 'mondeck-*-x64.msi') -ErrorAction SilentlyContinue

# What the tools print goes to the console, so that the path of the installer
# is all this script returns.
Invoke-Tool {
    & (Join-Path $wix 'candle.exe') -nologo -arch x64 `
        "-dVersion=$Version" "-dBinaries=$binaries" "-dIcon=$icon" "-dLicense=$(Join-Path $root 'LICENSE')" `
        -out $object (Join-Path $root 'installer\mondeck.wxs')
} | Out-Host
# Warning 1076 is the validator noting that a package of the same version
# replaces the installed one, which is intended; see MajorUpgrade.
Invoke-Tool { & (Join-Path $wix 'light.exe') -nologo -sw1076 -out $installer $object } | Out-Host
Remove-Item $object, ([System.IO.Path]::ChangeExtension($installer, '.wixpdb')) -ErrorAction SilentlyContinue

$installer
