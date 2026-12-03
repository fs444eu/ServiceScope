# (Saved as UTF-8 with BOM: Windows PowerShell reads the Cyrillic file name right only then.)
# Builds ServiceScope for Windows and its installer folder (build_installer.py of the Python apps).
#
#   powershell -ExecutionPolicy Bypass -File dist.ps1 [-OpenRgb <folder>] [-Out <folder>]
#
# Order matters: each setup.exe carries the SHA-256 of the exact EXE (and, for NLightin,
# of the OpenRGB files) it may install, so the apps are built first.
#
# Result in -Out (default target\dist):
#   ServiceScope Installer\     setup.exe, ServiceScope.exe, Установка.txt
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
    Invoke-Cargo @("build", "--release", "-p", "servicescope")

    Invoke-Cargo @("build", "--release", "-p", "setup")

    New-Item -ItemType Directory -Force $Out | Out-Null
    $apps = @(
        @{ Name = "ServiceScope"; Id = "servicescope"; OpenRgb = $false }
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
}
finally {
    Pop-Location
}
