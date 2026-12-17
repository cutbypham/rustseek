$ErrorActionPreference = "Stop"

$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\Rustseek"
$InstallExe = Join-Path $InstallDir "rustseek.exe"
$BuildExe   = Join-Path $PSScriptRoot "target\release\rustseek.exe"

Write-Host "Running tests..." -ForegroundColor Cyan
cargo test --locked

Write-Host "Building release binary..." -ForegroundColor Cyan
cargo build --release --locked

Write-Host "Stopping running Rustseek..." -ForegroundColor Yellow
Get-Process -Name "rustseek" -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 400

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item -Path $BuildExe -Destination $InstallExe -Force

Write-Host "Installed to $InstallExe — launching..." -ForegroundColor Green
Start-Process -FilePath $InstallExe