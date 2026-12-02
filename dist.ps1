# (Saved as UTF-8 with BOM: Windows PowerShell reads the Cyrillic file name right only then.)
# Builds every Windows app and its installer folder (build_installer.py of the Python apps).
#
#   powershell -ExecutionPolicy Bypass -File dist.ps1 [-OpenRgb <folder>] [-Out <folder>]
#
# Order matters: each setup.exe carries the SHA-256 of the exact EXE (and, for NLightin,
# of the OpenRGB files) it may install, so the apps are built first.
#
# Result in -Out (default target\dist):
#   SpecScope Installer\     setup.exe, SpecScope.exe, Установка.txt
#   ServiceScope Installer\  setup.exe, ServiceScope.exe, Установка.txt
#   NLightin Installer\      setup.exe, NLightin.exe, OpenRGB\, Установка.txt
#   MirageSetup.exe            (Mirage carries itself)
# Close the running apps first: a locked EXE can't be replaced.

param(
    [string]$OpenRgb = "",
    [string]$Out = ""
)
$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
if (-not $Out) { $Out = Join-Path $root "target\dist" }
$release = Join-Path $root "target\release"
$staged = Join-Path $root "target\openrgb"

function Invoke-Cargo([string[]]$CargoArgs) {
    # cargo reports progress on stderr: not an error
    $ErrorActionPreference = "Continue"
    & cargo.exe @CargoArgs 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE -ne 0) { throw "cargo $($CargoArgs -join ' ') failed" }
}

Push-Location $root
try {
    # NLightin asks for administrator on start (RAM / SMBus need it)
    Remove-Item Env:NLIGHTIN_NO_ADMIN -ErrorAction SilentlyContinue
    Invoke-Cargo @("build", "--release", "-p", "specscope", "-p", "servicescope", "-p", "nlightin", "-p", "mirage")

    # OpenRGB for NLightin: the given folder, or what is staged already
    if ($OpenRgb) {
        if (-not (Test-Path (Join-Path $OpenRgb "OpenRGB.exe"))) { throw "$OpenRgb has no OpenRGB.exe" }
        if (Test-Path $staged) { Remove-Item -Recurse -Force $staged }
        Copy-Item -Recurse $OpenRgb $staged
    }
    if (-not (Test-Path (Join-Path $staged "OpenRGB.exe"))) {
        throw "No OpenRGB in ${staged}: run with -OpenRgb <folder of the official OpenRGB release>"
    }
    $env:OPENRGB_DIR = $staged
    Invoke-Cargo @("build", "--release", "-p", "setup", "-p", "mirage-setup")

    New-Item -ItemType Directory -Force $Out | Out-Null
    $apps = @(
        @{ Name = "SpecScope"; Id = "specscope"; OpenRgb = $false },
        @{ Name = "ServiceScope"; Id = "servicescope"; OpenRgb = $false },
        @{ Name = "NLightin"; Id = "nlightin"; OpenRgb = $true }
    )
    foreach ($a in $apps) {
        $dir = Join-Path $Out "$($a.Name) Installer"
        if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
        New-Item -ItemType Directory $dir | Out-Null
        Copy-Item (Join-Path $release "$($a.Name)Setup.exe") (Join-Path $dir "setup.exe")
        Copy-Item (Join-Path $release "$($a.Name).exe") $dir
        Copy-Item (Join-Path $root "crates\setup\notes\$($a.Id).txt") (Join-Path $dir "Установка.txt")
        if ($a.OpenRgb) { Copy-Item -Recurse $staged (Join-Path $dir "OpenRGB") }
        Write-Host "$dir"
    }
    Copy-Item (Join-Path $release "MirageSetup.exe") $Out
    Write-Host (Join-Path $Out "MirageSetup.exe")
}
finally {
    Pop-Location
}
