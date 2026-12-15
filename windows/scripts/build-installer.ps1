$ErrorActionPreference = "Stop"

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$windowsDir = Split-Path -Parent $PSScriptRoot
$root = Split-Path -Parent $windowsDir
$runtimeDir = Join-Path $windowsDir "runtime"
$easytierSrc = Join-Path $runtimeDir "easytier"
$appDir = Join-Path $windowsDir "app"
$tauriDir = Join-Path $appDir "src-tauri"
$bundleResDir = Join-Path $tauriDir "bundle-resources"

# 1. Ensure EasyTier virtual LAN sidecar exists
$etCore = Join-Path $easytierSrc "easytier-core.exe"
if (-not (Test-Path $etCore)) {
  Write-Host "EasyTier runtime missing; fetching via windows/scripts/fetch-sidecars.ps1..."
  & (Join-Path $PSScriptRoot "fetch-sidecars.ps1")
  if ($LASTEXITCODE -ne 0) {
    throw "fetch-sidecars.ps1 failed ($LASTEXITCODE)"
  }
}

# 2. Build release freedesk-daemon.exe
if (-not $env:STEEDDESK_BUILD) {
  if ($env:DESKKITE_BUILD) {
    $env:STEEDDESK_BUILD = $env:DESKKITE_BUILD
  } else {
    $env:STEEDDESK_BUILD = (Get-Date -Format "yyMMddHHmm")
  }
}
$env:DESKKITE_BUILD = $env:STEEDDESK_BUILD
Write-Host "Building release freedesk-daemon.exe (STEEDDESK_BUILD=$($env:STEEDDESK_BUILD))..."
Push-Location $root
try {
  cargo build --release -p freedesk-daemon --bin freedesk-daemon
  if ($LASTEXITCODE -ne 0) {
    throw "cargo build --release -p freedesk-daemon --bin freedesk-daemon failed ($LASTEXITCODE)"
  }
} finally {
  Pop-Location
}

$daemonExe = Join-Path $root "target\release\freedesk-daemon.exe"
if (-not (Test-Path $daemonExe)) {
  throw "Expected daemon binary not found: $daemonExe"
}

# 3. Stage clean slim bundle-resources (EasyTier + FreeDesk Daemon only; native capture/decode built-in)
Write-Host "Staging bundle-resources..."
if (Test-Path $bundleResDir) {
  Remove-Item $bundleResDir -Recurse -Force
}
$stagedRuntime = Join-Path $bundleResDir "runtime"
$stagedEasytier = Join-Path $stagedRuntime "easytier"
New-Item -ItemType Directory -Path $stagedEasytier -Force | Out-Null

Copy-Item $daemonExe (Join-Path $bundleResDir "freedesk-daemon.exe") -Force
# Stage pure-userspace EasyTier runtime files including required Packet.dll (exclude WinDivert64.sys / unused web binaries)
foreach ($etFile in @("easytier-core.exe", "easytier-cli.exe", "wintun.dll", "Packet.dll")) {
  $srcFile = Join-Path $easytierSrc $etFile
  if (-not (Test-Path $srcFile)) {
    throw "Required EasyTier runtime file missing: $srcFile"
  }
  Copy-Item $srcFile (Join-Path $stagedEasytier $etFile) -Force
}

& (Join-Path $stagedEasytier "easytier-core.exe") --version | Out-Null
if ($LASTEXITCODE -ne 0) {
  throw "Staged easytier-core.exe failed load check (exit code $LASTEXITCODE)"
}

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

# 5. Run automated release & rollback verification
Write-Host "Running windows/scripts/verify-release.ps1..."
& (Join-Path $PSScriptRoot "verify-release.ps1") -RequireInstaller
if ($LASTEXITCODE -ne 0) {
  throw "verify-release.ps1 failed ($LASTEXITCODE)"
}
