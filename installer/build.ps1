# Собирает pometka.exe и установщик dist\Pometka-<версия>-Setup.exe.
# Нужны Rust и Inno Setup 6 (winget install JRSoftware.InnoSetup).
#   installer\build.ps1 [-Target x86_64-pc-windows-msvc]   (по умолчанию — x86_64-pc-windows-gnu)
param([string]$Target = 'x86_64-pc-windows-gnu')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    cargo build --release --target $Target
    if ($LASTEXITCODE) { throw 'cargo build failed' }
    $version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
    $iscc = @(
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $iscc) { throw 'Inno Setup 6 не найден' }
    & $iscc "/DAppVersion=$version" "/DBinDir=..\target\$Target\release" installer\pometka.iss
    if ($LASTEXITCODE) { throw 'ISCC failed' }
} finally {
    Pop-Location
}
