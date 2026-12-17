# Tests and builds the app, then packs dist\EDSpotify-Setup-<version>.exe.
# Needs Rust (rustup) and Inno Setup 6.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
# This one brings its own linker, so Visual Studio is not needed.
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'

$iscc = "$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}, $env:ProgramFiles |
    ForEach-Object { "$_\Inno Setup 6\ISCC.exe" } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 was not found. Get it from https://jrsoftware.org/isdl.php' }

cargo test --locked
if ($LASTEXITCODE) { throw 'Tests failed' }
cargo build --locked --release
if ($LASTEXITCODE) { throw 'Build failed' }

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "(.+?)"').Groups[1].Value
& $iscc /Qp "/DVersion=$version" installer.iss
if ($LASTEXITCODE) { throw 'Installer failed' }
Get-Item "dist\EDSpotify-Setup-$version.exe" | Select-Object Name, Length
