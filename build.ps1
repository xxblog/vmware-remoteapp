#Requires -Version 5.1
$ErrorActionPreference = "Stop"

$CargoBin = if ($env:CARGO_HOME) {
    Join-Path $env:CARGO_HOME "bin"
} else {
    Join-Path $env:USERPROFILE ".cargo\bin"
}
if (Test-Path $CargoBin) {
    $env:PATH = "$CargoBin;$env:PATH"
}

$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $RepoRoot

Write-Host "1/3 Running unit tests..." -ForegroundColor Cyan
& cargo test
if ($LASTEXITCODE -ne 0) { throw "Unit tests failed" }

Write-Host "2/3 Building optimized Release binary..." -ForegroundColor Cyan
& cargo build --release
if ($LASTEXITCODE -ne 0) { throw "Release build failed" }

Write-Host "3/3 Exporting standalone executable to dist\..." -ForegroundColor Cyan
$DistDir = Join-Path $RepoRoot "dist"
New-Item -ItemType Directory -Path $DistDir -Force | Out-Null
$Dst = Join-Path $DistDir "vmware-remoteapp.exe"
Copy-Item (Join-Path $RepoRoot "target\release\vmware-remoteapp.exe") $Dst -Force
$sizeMB = [math]::Round((Get-Item $Dst).Length / 1MB, 2)
Write-Host "  [OK] $Dst ($sizeMB MB)" -ForegroundColor Green
