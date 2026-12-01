# ============================================================
#  Build the portable desktop exe and prove it is a production build.
#
#    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-desktop-exe.ps1
#    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-desktop-exe.ps1 -Publish
#
#  Why this script exists: Tauri 2 defines dev = !custom-protocol. A plain
#  `cargo build --release` leaves the app in dev mode, so the frontend is not
#  embedded and the window proxies /__byok-api__/* to Vite on 127.0.0.1:1420
#  (blank page, only a local address). The tauri/custom-protocol feature is
#  mandatory for anything we ship.
#
#  Keep this file ASCII-only: Windows PowerShell 5.1 reads scripts without a
#  BOM as ANSI, and a multi-byte comment can swallow the next line of code.
#
#  -Publish also refreshes dist\cursor-byok-<version>-windows-amd64\ and its zip.
# ============================================================

param(
    [switch]$Publish
)

$ErrorActionPreference = 'Stop'

$Root = Split-Path -Parent $PSScriptRoot
$AppDir = Join-Path $Root 'apps\desktop'
$Exe = Join-Path $Root 'target\release\cursor-byok-desktop.exe'
$DevMarker = 'Vite development URL'

function Read-BinaryText([string]$Path) {
    $latin1 = [Text.Encoding]::GetEncoding(28591)
    $bytes = [IO.File]::ReadAllBytes($Path)
    $text = $latin1.GetString($bytes)
    $bytes = $null
    return $text
}

function Assert-ProductionBuild([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) {
        throw "binary not found: $Path"
    }
    $text = Read-BinaryText $Path
    if ($text.Contains($DevMarker)) {
        throw "DEV build: '$DevMarker' found in $Path. Rebuild with --features tauri/custom-protocol."
    }
    if ($text -notmatch 'assets/index-[^"'']+\.js') {
        throw "frontend not embedded in ${Path}: no assets/index-*.js entry."
    }
    $size = (Get-Item -LiteralPath $Path).Length
    Write-Host ("  OK: production build, frontend embedded ({0:N0} bytes)" -f $size)
}

Write-Host '[1/3] Building frontend assets...'
npm --prefix $AppDir run build
if ($LASTEXITCODE -ne 0) { throw "frontend build failed with exit code $LASTEXITCODE" }

Write-Host '[2/3] Building release exe with tauri/custom-protocol...'
cargo build --release --package cursor-byok-desktop --features tauri/custom-protocol
if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }

Write-Host '[3/3] Verifying the build is not a dev build...'
Assert-ProductionBuild $Exe

if ($Publish) {
    $version = (Get-Content (Join-Path $AppDir 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json).version
    $folder = Join-Path $Root "dist\cursor-byok-$version-windows-amd64"
    $zip = Join-Path $Root "dist\cursor-byok-$version-windows-amd64.zip"
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
    Copy-Item -LiteralPath $Exe -Destination (Join-Path $folder 'cursor-byok-desktop.exe') -Force
    if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
    Compress-Archive -Path (Join-Path $folder 'cursor-byok-desktop.exe') -DestinationPath $zip -CompressionLevel Optimal
    Write-Host ("  published: {0}" -f $folder)
    Write-Host ("  published: {0}" -f $zip)
}

Write-Host 'Done.' -ForegroundColor Green
