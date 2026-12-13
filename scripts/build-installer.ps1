$ErrorActionPreference = "Stop"

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$root = Split-Path -Parent $PSScriptRoot
$runtimeDir = Join-Path $root "runtime"
$easytierSrc = Join-Path $runtimeDir "easytier"
$moonlightSrc = Join-Path $runtimeDir "moonlight"
$sunshineSrc = Join-Path $runtimeDir "sunshine"
$appDir = Join-Path $root "app"
$tauriDir = Join-Path $appDir "src-tauri"
$bundleResDir = Join-Path $tauriDir "bundle-resources"

# 1. Ensure EasyTier + Moonlight + Sunshine sidecars exist
$etCore = Join-Path $easytierSrc "easytier-core.exe"
$mlExe = Join-Path $moonlightSrc "Moonlight.exe"
$sunExe = Join-Path $sunshineSrc "sunshine.exe"
if (-not ((Test-Path $etCore) -and (Test-Path $mlExe) -and (Test-Path $sunExe))) {
  Write-Host "Runtime sidecars missing; fetching via scripts/fetch-sidecars.ps1..."
  & (Join-Path $PSScriptRoot "fetch-sidecars.ps1")
  if ($LASTEXITCODE -ne 0) {
    throw "fetch-sidecars.ps1 failed ($LASTEXITCODE)"
  }
}

# 2. Build release freedesk-daemon.exe
Write-Host "Building release freedesk-daemon.exe..."
Push-Location $root
try {
  cargo build --release --bin freedesk-daemon
  if ($LASTEXITCODE -ne 0) {
    throw "cargo build --release --bin freedesk-daemon failed ($LASTEXITCODE)"
  }
} finally {
  Pop-Location
}

$daemonExe = Join-Path $root "target\release\freedesk-daemon.exe"
if (-not (Test-Path $daemonExe)) {
  throw "Expected daemon binary not found: $daemonExe"
}

# 3. Stage bundle-resources cleanly
Write-Host "Staging bundle-resources..."
if (Test-Path $bundleResDir) {
  Remove-Item $bundleResDir -Recurse -Force
}
$stagedRuntime = Join-Path $bundleResDir "runtime"
$stagedEasytier = Join-Path $stagedRuntime "easytier"
$stagedMoonlight = Join-Path $stagedRuntime "moonlight"
$stagedSunshine = Join-Path $stagedRuntime "sunshine"
New-Item -ItemType Directory -Path $stagedEasytier, $stagedMoonlight, $stagedSunshine -Force | Out-Null

Copy-Item $daemonExe (Join-Path $bundleResDir "freedesk-daemon.exe") -Force
Copy-Item (Join-Path $easytierSrc "*") $stagedEasytier -Recurse -Force
Copy-Item (Join-Path $moonlightSrc "*") $stagedMoonlight -Recurse -Force
Copy-Item (Join-Path $sunshineSrc "*") $stagedSunshine -Recurse -Force

# Ensure no pre-existing user credentials/state leak into bundled Sunshine
Remove-Item (Join-Path $stagedSunshine "sunshine.conf") -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $stagedSunshine "sunshine_state.json") -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $stagedSunshine "sunshine_creds.json") -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $stagedSunshine "credentials") -Recurse -Force -ErrorAction SilentlyContinue

# Remove portable.dat & any local Moonlight.ini so installed Moonlight uses writable HKCU registry in Program Files
Remove-Item (Join-Path $stagedMoonlight "portable.dat") -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $stagedMoonlight "Moonlight.ini") -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $stagedMoonlight "Moonlight Game Streaming Project") -Recurse -Force -ErrorAction SilentlyContinue

# 4. Build Tauri Windows NSIS single-file installer
Write-Host "Building Tauri NSIS installer..."
Push-Location $appDir
try {
  npm run tauri -- build --bundles nsis
  if ($LASTEXITCODE -ne 0) {
    throw "tauri build --bundles nsis failed ($LASTEXITCODE)"
  }
} finally {
  Pop-Location
}

$nsisDir = Join-Path $tauriDir "target\release\bundle\nsis"
$installers = @(Get-ChildItem $nsisDir -Filter "*-setup.exe" -ErrorAction SilentlyContinue)
if ($installers.Count -eq 0) {
  throw "No *-setup.exe installer found under $nsisDir"
}

Write-Host "=== INSTALLER BUILT ==="
foreach ($item in $installers) {
  $mb = [Math]::Round($item.Length / 1MB, 2)
  Write-Host "$($item.FullName) ($mb MB)"
}
