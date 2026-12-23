# Build a portable Windows zip for Local Remote Desktop (LRD).
# UNTESTED in 0.1.0 - run on Windows 10/11 with the MSVC toolchain.
param(
    [string]$Version = "0.1.0"
)
$ErrorActionPreference = "Stop"
$Root = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $Root

cargo build --release --workspace
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$Out = Join-Path $Root "packaging\out"
$Stage = Join-Path $Out "LRD-$Version-windows-x64"
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Path $Stage | Out-Null

Copy-Item "target\release\lrd.exe"  $Stage
Copy-Item "target\release\lrdd.exe" $Stage
Copy-Item "README.md","USER_GUIDE.md","INSTALLATION.md","TROUBLESHOOTING.md" $Stage

$Zip = Join-Path $Out "LRD-$Version-windows-x64-portable.zip"
if (Test-Path $Zip) { Remove-Item $Zip }
Compress-Archive -Path "$Stage\*" -DestinationPath $Zip
Write-Host "Built $Zip"
Write-Host "Note: binaries are unsigned. Allow UDP 47820/47821 on private networks in Windows Firewall."
