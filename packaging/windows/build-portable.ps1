# Build a portable ZIP of Local Remote Desktop (LRD) for Windows x64.
# Run from the repository root after: cargo build --release --workspace
# Output: packaging\out\LRD-<version>-windows-x64-portable.zip
$ErrorActionPreference = "Stop"
$Root = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $Root
$Version = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$Out = Join-Path $Root "packaging\out"
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Stage = Join-Path $Out "portable"
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

foreach ($f in @("lrd-desktop.exe", "lrd.exe", "lrdd.exe")) {
  $src = Join-Path $Root "target\release\$f"
  if (-not (Test-Path $src)) { throw "Missing $src - run cargo build --release --workspace first" }
  Copy-Item $src $Stage
}
Copy-Item (Join-Path $Root "README.md"), (Join-Path $Root "USER_GUIDE.md"), (Join-Path $Root "INSTALLATION.md"), (Join-Path $Root "TROUBLESHOOTING.md"), (Join-Path $Root "LICENSE"), (Join-Path $Root "LICENSE-MIT"), (Join-Path $Root "THIRD_PARTY_LICENSES.md") $Stage
Copy-Item (Join-Path $Root "crates\lrd-gui\fonts\OFL.txt") (Join-Path $Stage "OFL-Vazirmatn.txt")
# Documents for the portable folder.
Set-Content -Path (Join-Path $Stage "START-HERE.txt") -Encoding UTF8 -Value @"
Local Remote Desktop $Version (portable)
Run lrd-desktop.exe to open the application.
Allow UDP 47820/47821 on private networks in Windows Firewall when prompted.
These binaries are unsigned; Windows SmartScreen may ask for confirmation.
Do not run the host as a Windows service: desktop capture and input must run
in your interactive user session.
"@

$Zip = Join-Path $Out "LRD-$Version-windows-x64-portable.zip"
if (Test-Path $Zip) { Remove-Item $Zip }
Compress-Archive -Path "$Stage\*" -DestinationPath $Zip
Write-Host "Built $Zip"
Write-Host "Note: binaries are unsigned. Allow UDP 47820/47821 on private networks in Windows Firewall."
