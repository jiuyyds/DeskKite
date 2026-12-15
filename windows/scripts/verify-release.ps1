param(
  [string]$ExpectedVersion = "",
  [switch]$RequireInstaller,
  [switch]$CheckLive,
  [string]$ApiUrl = "https://freedesk-api.xiaojiu.men"
)

$ErrorActionPreference = "Stop"

$windowsDir = Split-Path -Parent $PSScriptRoot
$root = Split-Path -Parent $windowsDir
$appDir = Join-Path $windowsDir "app"
$tauriDir = Join-Path $appDir "src-tauri"
$bundleResDir = Join-Path $tauriDir "bundle-resources"
$failures = New-Object System.Collections.Generic.List[string]

function Get-Sha256Hex([string]$Path) {
  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    $stream = [System.IO.File]::OpenRead($Path)
    try {
      return ([BitConverter]::ToString($sha.ComputeHash($stream))).Replace("-", "").ToLowerInvariant()
    } finally {
      $stream.Dispose()
    }
  } finally {
    $sha.Dispose()
  }
}

function Pass($msg) {
  Write-Host "[PASS] $msg" -ForegroundColor Green
}

function Fail($msg) {
  Write-Host "[FAIL] $msg" -ForegroundColor Red
  $failures.Add($msg) | Out-Null
}

Write-Host "=== SteedDesk Release & Rollback Verification ===" -ForegroundColor Cyan

# 1. Four-file version consistency
$rootCargoText = Get-Content -Raw (Join-Path $root "Cargo.toml")
$rootVer = ""
if ($rootCargoText -match '(?ms)\[workspace\.package\].*?^\s*version\s*=\s*"([^"]+)"') {
  $rootVer = $Matches[1]
}
if ([string]::IsNullOrWhiteSpace($ExpectedVersion)) {
  $ExpectedVersion = $rootVer
}

$pkgJson = Get-Content -Raw (Join-Path $appDir "package.json") | ConvertFrom-Json
$pkgVer = [string]$pkgJson.version

$tauriCargoText = Get-Content -Raw (Join-Path $tauriDir "Cargo.toml")
$tauriCargoVer = ""
if ($tauriCargoText -match '(?ms)\[package\].*?^\s*version\s*=\s*"([^"]+)"') {
  $tauriCargoVer = $Matches[1]
}

$tauriConf = Get-Content -Raw (Join-Path $tauriDir "tauri.conf.json") | ConvertFrom-Json
$tauriConfVer = [string]$tauriConf.version

if (
  $ExpectedVersion -and
  $rootVer -eq $ExpectedVersion -and
  $pkgVer -eq $ExpectedVersion -and
  $tauriCargoVer -eq $ExpectedVersion -and
  $tauriConfVer -eq $ExpectedVersion
) {
  Pass "Version sync OK across 4 manifests: $ExpectedVersion"
} else {
  Fail "Version mismatch! Expected=$ExpectedVersion | Cargo.toml=$rootVer | windows/app/package.json=$pkgVer | windows/app/src-tauri/Cargo.toml=$tauriCargoVer | windows/app/src-tauri/tauri.conf.json=$tauriConfVer"
}

# 2. EasyTier runtime integrity (Packet.dll required, WinDivert64.sys strictly forbidden)
$etDir = Join-Path $bundleResDir "runtime\easytier"
if (-not (Test-Path $etDir)) {
  $etDir = Join-Path $windowsDir "runtime\easytier"
}

if (Test-Path $etDir) {
  $requiredEt = @("easytier-core.exe", "easytier-cli.exe", "wintun.dll", "Packet.dll")
  $missingEt = @()
  foreach ($f in $requiredEt) {
    if (-not (Test-Path (Join-Path $etDir $f))) {
      $missingEt += $f
    }
  }
  if ($missingEt.Count -eq 0) {
    Pass "EasyTier required files present in $etDir"
  } else {
    Fail "Missing EasyTier runtime files in ${etDir}: $($missingEt -join ', ')"
  }

  $scanRoot = if (Test-Path $bundleResDir) { $bundleResDir } else { $etDir }
  $forbidden = @(Get-ChildItem -Path $scanRoot -Recurse -File -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -match '^WinDivert' })
  if ($forbidden.Count -eq 0) {
    Pass "No forbidden WinDivert driver files under $scanRoot"
  } else {
    Fail "Forbidden WinDivert file(s) detected: $(($forbidden | ForEach-Object FullName) -join ', ')"
  }

  $etExe = Join-Path $etDir "easytier-core.exe"
  if (Test-Path $etExe) {
    $verOut = & $etExe --version 2>&1
    if ($LASTEXITCODE -eq 0) {
      Pass "easytier-core.exe --version OK ($($verOut | Select-Object -First 1))"
    } else {
      Fail "easytier-core.exe --version failed with exit code $LASTEXITCODE"
    }
  }
} else {
  Fail "EasyTier runtime directory missing (checked bundle-resources and windows/runtime/easytier)"
}

$easytierRs = Join-Path $windowsDir "daemon\src\easytier.rs"
if (Test-Path $easytierRs) {
  $etCode = Get-Content -Raw $easytierRs
  if ($etCode -match '--enable-kcp-proxy') {
    Fail "BSOD regression: --enable-kcp-proxy found in $easytierRs"
  } else {
    Pass "windows/daemon/src/easytier.rs clean (no --enable-kcp-proxy)"
  }
}

# 3. Secret hygiene (.release-token.local must never be git-tracked)
$gitignorePath = Join-Path $root ".gitignore"
if ((Test-Path $gitignorePath) -and ((Get-Content -Raw $gitignorePath) -match '\.release-token\.local')) {
  Pass ".release-token.local is listed in .gitignore"
} else {
  Fail ".release-token.local is missing from .gitignore"
}

Push-Location $root
try {
  $tracked = & git ls-files -- ".release-token.local" 2>$null
  if ([string]::IsNullOrWhiteSpace($tracked)) {
    Pass ".release-token.local is NOT tracked by git"
  } else {
    Fail "SECURITY: .release-token.local is tracked by git!"
  }
} finally {
  Pop-Location
}

# 4. Installer & PE version verification
$nsisDir = Join-Path $tauriDir "target\release\bundle\nsis"
$expectedInstaller = Join-Path $nsisDir "SteedDesk_${ExpectedVersion}_x64-setup.exe"
$uiExe = Join-Path $tauriDir "target\release\SteedDesk.exe"

if ($RequireInstaller -or (Test-Path $expectedInstaller)) {
  if (Test-Path $expectedInstaller) {
    $instLen = (Get-Item $expectedInstaller).Length
    if ($instLen -ge 5MB) {
      Pass "NSIS installer verified: $expectedInstaller ($([Math]::Round($instLen / 1MB, 2)) MB)"
    } else {
      Fail "NSIS installer suspiciously small ($instLen bytes): $expectedInstaller"
    }
  } else {
    Fail "Expected NSIS installer missing: $expectedInstaller"
  }
}

if ($RequireInstaller -or (Test-Path $uiExe)) {
  if (Test-Path $uiExe) {
    $vi = (Get-Item $uiExe).VersionInfo
    if ($vi.ProductVersion -and $vi.ProductVersion.StartsWith($ExpectedVersion)) {
      Pass "Built SteedDesk.exe PE ProductVersion matches: $($vi.ProductVersion)"
    } else {
      Fail "Built SteedDesk.exe PE ProductVersion mismatch: got '$($vi.ProductVersion)', expected prefix '$ExpectedVersion'"
    }
  } else {
    Fail "Built SteedDesk.exe missing: $uiExe"
  }
}

# 5. Sandbox silent-patch .bak rollback test
$sandbox = Join-Path $env:TEMP ("steeddesk-rollback-verify-" + [Guid]::NewGuid().ToString("N"))
try {
  $installDir = Join-Path $sandbox "install"
  $stageDir = Join-Path $sandbox "stage"
  New-Item -ItemType Directory -Path $installDir, $stageDir -Force | Out-Null

  $f1 = Join-Path $installDir "SteedDesk.exe"
  $f2 = Join-Path $installDir "freedesk-daemon.exe"
  [System.IO.File]::WriteAllText($f1, "ORIGINAL_UI_BINARY_v0.2.3")
  [System.IO.File]::WriteAllText($f2, "ORIGINAL_DAEMON_BINARY_v0.2.3")
  $origHash1 = Get-Sha256Hex $f1
  $origHash2 = Get-Sha256Hex $f2

  $new1 = Join-Path $stageDir "SteedDesk.exe"
  [System.IO.File]::WriteAllText($new1, "PATCHED_UI_BINARY_v0.2.4")
  $new2 = Join-Path $stageDir "freedesk-daemon.exe"

  $swapped = New-Object System.Collections.Generic.List[string]
  $swapFailed = $false
  try {
    foreach ($pair in @(@($f1, $new1), @($f2, $new2))) {
      $dst = $pair[0]
      $src = $pair[1]
      $bak = "$dst.bak"
      if (Test-Path $bak) { Remove-Item $bak -Force }
      if (-not (Test-Path $src)) {
        throw "Simulated mid-patch missing staged binary: $src"
      }
      Move-Item $dst $bak -Force
      $swapped.Add($dst) | Out-Null
      Copy-Item $src $dst -Force
    }
  } catch {
    $swapFailed = $true
    foreach ($dst in $swapped) {
      $bak = "$dst.bak"
      if (Test-Path $bak) {
        if (Test-Path $dst) { Remove-Item $dst -Force }
        Move-Item $bak $dst -Force
      }
    }
  }

  $afterHash1 = Get-Sha256Hex $f1
  $afterHash2 = Get-Sha256Hex $f2
  if ($swapFailed -and $afterHash1 -eq $origHash1 -and $afterHash2 -eq $origHash2) {
    Pass "Sandbox .bak atomic rollback verified (both targets restored byte-for-byte)"
  } else {
    Fail "Sandbox .bak rollback check failed (swapFailed=$swapFailed, hash1Match=$($afterHash1 -eq $origHash1), hash2Match=$($afterHash2 -eq $origHash2))"
  }
} finally {
  if (Test-Path $sandbox) {
    Remove-Item $sandbox -Recurse -Force -ErrorAction SilentlyContinue
  }
}

# 6. Optional live Windows Service + installed PE + Cloudflare control-plane parity check
if ($CheckLive) {
  $svc = Get-Service -Name "FreeDeskService" -ErrorAction SilentlyContinue
  if ($svc -and $svc.Status -eq "Running") {
    Pass "Live service FreeDeskService is Running"
  } else {
    $st = if ($svc) { $svc.Status } else { "NotFound" }
    Fail "Live service FreeDeskService not running (status=$st)"
  }

  $liveUi = "C:\Program Files\SteedDesk\SteedDesk.exe"
  $liveDaemon = "C:\Program Files\SteedDesk\freedesk-daemon.exe"
  if ((Test-Path $liveUi) -and (Test-Path $liveDaemon)) {
    $liveVer = (Get-Item $liveUi).VersionInfo.ProductVersion
    if ($liveVer -and $liveVer.StartsWith($ExpectedVersion)) {
      Pass "Live installed SteedDesk.exe matches expected version: $liveVer"
    } else {
      Fail "Live installed SteedDesk.exe version mismatch: got '$liveVer', expected '$ExpectedVersion'"
    }
  } else {
    Fail "Live installed binaries missing under C:\Program Files\SteedDesk"
  }

  $healthRaw = & curl.exe --noproxy "*" -sS --max-time 15 "$($ApiUrl.TrimEnd('/'))/api/health" 2>&1
  if ($LASTEXITCODE -eq 0 -and ($healthRaw -match '"ok"\s*:\s*true')) {
    Pass "Cloudflare /api/health OK"
  } else {
    Fail "Cloudflare /api/health failed: $healthRaw"
  }

  $latestRaw = & curl.exe --noproxy "*" -sS --max-time 15 "$($ApiUrl.TrimEnd('/'))/api/updates/latest?platform=windows&arch=x64" 2>&1
  if ($LASTEXITCODE -eq 0) {
    try {
      $latestObj = $latestRaw | ConvertFrom-Json
      if ($latestObj.release -and $latestObj.release.version -eq $ExpectedVersion) {
        Pass "Cloudflare latest release matches: v$($latestObj.release.version) (Build $($latestObj.release.build))"
      } else {
        $gotV = if ($latestObj.release) { $latestObj.release.version } else { "none" }
        Fail "Cloudflare latest release mismatch: got '$gotV', expected '$ExpectedVersion'"
      }
    } catch {
      Fail "Cloudflare /api/updates/latest returned invalid JSON: $latestRaw"
    }
  } else {
    Fail "Cloudflare /api/updates/latest request failed: $latestRaw"
  }
}

Write-Host ""
if ($failures.Count -gt 0) {
  Write-Host "=== VERIFICATION FAILED ($($failures.Count) error(s)) ===" -ForegroundColor Red
  foreach ($f in $failures) {
    Write-Host "  - $f" -ForegroundColor Red
  }
  exit 1
}

Write-Host "=== ALL RELEASE CHECKS PASSED ===" -ForegroundColor Green
exit 0
