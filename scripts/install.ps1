# Urmate Local Gateway installer (Windows PowerShell) — MIT (c) Gaurav Kumar Yadav, urmate.tech
# Builds the Rust gateway (+ dashboard if npm is present) and installs ulg.exe
# into $env:ULG_INSTALL_DIR or %USERPROFILE%\.local\bin. No admin rights needed.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")
$InstallDir = if ($env:ULG_INSTALL_DIR) { $env:ULG_INSTALL_DIR } else { Join-Path $env:USERPROFILE ".local\bin" }

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Error "Rust not found. Install it: https://rustup.rs"; exit 1
}
if (Get-Command npm -ErrorAction SilentlyContinue) {
    Write-Host "==> Building dashboard"
    Push-Location dashboard
    npm ci --no-audit --no-fund; if ($LASTEXITCODE -ne 0) { npm install --no-audit --no-fund }
    npm run build
    Pop-Location
} else {
    Write-Warning "npm not found; skipping dashboard build (API/CLI still work)"
}
Write-Host "==> Building gateway (release)"
cargo build --release --manifest-path crates/gateway/Cargo.toml
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item "crates/gateway/target/release/ulg.exe" (Join-Path $InstallDir "ulg.exe") -Force
Write-Host "Installed: $(Join-Path $InstallDir 'ulg.exe')"
if (($env:PATH -split ";") -notcontains $InstallDir) {
    Write-Host "Note: $InstallDir is not on your PATH. Add it in Settings > Environment Variables."
}
Write-Host "Run:  ulg start     # gateway + dashboard at http://127.0.0.1:20200"
