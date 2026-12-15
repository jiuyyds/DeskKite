param(
  [string]$Version = "",
  [long]$Build = 0,
  [ValidateSet("patch", "installer")]
  [string]$Kind = "patch",
  [string]$Notes = "",
  [string]$ApiUrl = "https://freedesk-api.xiaojiu.men",
  [switch]$SkipBuild,
  [switch]$UseProxy,
  [bool]$Mandatory = $true
)

$ErrorActionPreference = "Stop"

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$windowsDir = Split-Path -Parent $PSScriptRoot
$root = Split-Path -Parent $windowsDir
$appDir = Join-Path $windowsDir "app"
$tauriDir = Join-Path $appDir "src-tauri"
$tokenFile = Join-Path $root ".release-token.local"

# 1. Resolve version & monotonic build number
if ([string]::IsNullOrWhiteSpace($Version)) {
  $cargoToml = Get-Content -Raw (Join-Path $root "Cargo.toml")
  if ($cargoToml -match 'version\s*=\s*"([^"]+)"') {
    $Version = $Matches[1]
  } else {
    throw "Failed to parse version from Cargo.toml"
  }
}

if ($Build -le 0) {
  if ($env:STEEDDESK_BUILD -and ($env:STEEDDESK_BUILD -as [long]) -gt 0) {
    $Build = [long]$env:STEEDDESK_BUILD
  } elseif ($env:DESKKITE_BUILD -and ($env:DESKKITE_BUILD -as [long]) -gt 0) {
    $Build = [long]$env:DESKKITE_BUILD
  } else {
    $Build = [long](Get-Date -Format "yyMMddHHmm")
  }
}
$env:STEEDDESK_BUILD = "$Build"
$env:DESKKITE_BUILD = "$Build"

# 2. Load Cloudflare update admin token (never echoed)
$adminToken = $env:STEEDDESK_UPDATE_ADMIN_TOKEN
if ([string]::IsNullOrWhiteSpace($adminToken)) {
  $adminToken = $env:DESKKITE_UPDATE_ADMIN_TOKEN
}
if ([string]::IsNullOrWhiteSpace($adminToken)) {
  if (-not (Test-Path $tokenFile)) {
    throw "Missing admin token. Set STEEDDESK_UPDATE_ADMIN_TOKEN or create $tokenFile"
  }
  $adminToken = (Get-Content -Raw $tokenFile).Trim()
}
if ([string]::IsNullOrWhiteSpace($adminToken)) {
  throw "Admin token is empty."
}

# 3. Build binaries unless -SkipBuild
if (-not $SkipBuild) {
  # Stop any running SteedDesk / DeskKite from workspace target dir to avoid Windows file lock during rebuild
  Get-Process -Name "SteedDesk", "DeskKite" -ErrorAction SilentlyContinue | ForEach-Object {
    try {
      if ($_.Path -and $_.Path.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase)) {
        Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
      }
    } catch {}
  }

  if ($Kind -eq "installer") {
    Write-Host "Building full NSIS installer for v$Version (Build $Build)..."
    & (Join-Path $PSScriptRoot "build-installer.ps1")
    if ($LASTEXITCODE -ne 0) {
      throw "build-installer.ps1 failed ($LASTEXITCODE)"
    }
  } else {
    Write-Host "Building fast patch binaries for v$Version (Build $Build)..."
    Push-Location $root
    try {
      cargo build --release -p freedesk-daemon --bin freedesk-daemon
      if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release -p freedesk-daemon --bin freedesk-daemon failed ($LASTEXITCODE)"
      }
    } finally {
      Pop-Location
    }

    Push-Location $appDir
    try {
      npm run tauri -- build --no-bundle
      if ($LASTEXITCODE -ne 0) {
        throw "tauri build --no-bundle failed ($LASTEXITCODE)"
      }
    } finally {
      Pop-Location
    }
  }
}

# 4. Assemble release artifact
$artifactPath = ""
if ($Kind -eq "patch") {
  $daemonExe = Join-Path $root "target\release\freedesk-daemon.exe"
  $uiExe = Join-Path $tauriDir "target\release\SteedDesk.exe"
  if (-not (Test-Path $daemonExe)) { throw "Missing daemon binary: $daemonExe" }
  if (-not (Test-Path $uiExe)) { throw "Missing UI binary: $uiExe" }

  $stageDir = Join-Path $root "target\release\patch-stage-$Version-b$Build"
  if (Test-Path $stageDir) { Remove-Item $stageDir -Recurse -Force }
  New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
  Copy-Item $daemonExe (Join-Path $stageDir "freedesk-daemon.exe") -Force
  Copy-Item $uiExe (Join-Path $stageDir "SteedDesk.exe") -Force

  $artifactPath = Join-Path $root "target\release\steeddesk-patch-$Version-b$Build.zip"
  if (Test-Path $artifactPath) { Remove-Item $artifactPath -Force }
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  [System.IO.Compression.ZipFile]::CreateFromDirectory(
    $stageDir,
    $artifactPath,
    [System.IO.Compression.CompressionLevel]::Optimal,
    $false
  )
  Remove-Item $stageDir -Recurse -Force
} else {
  $nsisDir = Join-Path $tauriDir "target\release\bundle\nsis"
  $installer = Get-ChildItem $nsisDir -Filter "*-setup.exe" -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending |
    Select-Object -First 1
  if (-not $installer) {
    throw "No *-setup.exe found under $nsisDir"
  }
  $artifactPath = $installer.FullName
}

$shaObj = [System.Security.Cryptography.SHA256]::Create()
try {
  $fs = [System.IO.File]::OpenRead($artifactPath)
  try {
    $sha256 = ([BitConverter]::ToString($shaObj.ComputeHash($fs))).Replace("-", "").ToLowerInvariant()
  } finally {
    $fs.Dispose()
  }
} finally {
  $shaObj.Dispose()
}
$sizeMb = [Math]::Round((Get-Item $artifactPath).Length / 1MB, 2)
$notesB64 = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($Notes))
$mandatoryHeader = if ($Mandatory) { "1" } else { "0" }

Write-Host "Uploading $Kind package ($sizeMb MB, sha256=$($sha256.Substring(0,12))...) to $ApiUrl ..."

$endpoint = "$($ApiUrl.TrimEnd('/'))/api/admin/releases/publish"
$curlArgs = @("--fail-with-body", "-sS", "--http1.1", "--max-time", "180")
if (-not $UseProxy) {
  $curlArgs += @("--noproxy", "*")
}
$curlArgs += @(
  "-X", "POST", $endpoint,
  "-H", "Expect:",
  "-H", "X-Update-Admin-Token: $adminToken",
  "-H", "X-Release-Version: $Version",
  "-H", "X-Release-Build: $Build",
  "-H", "X-Release-Platform: windows",
  "-H", "X-Release-Arch: x64",
  "-H", "X-Release-Kind: $Kind",
  "-H", "X-Release-Sha256: $sha256",
  "-H", "X-Release-Notes-B64: $notesB64",
  "-H", "X-Release-Mandatory: $mandatoryHeader",
  "-H", "Content-Type: application/octet-stream",
  "--data-binary", "@$artifactPath"
)
$response = & curl.exe @curlArgs

if ($LASTEXITCODE -ne 0) {
  throw "Upload failed ($LASTEXITCODE): $response"
}

Write-Host "=== RELEASE PUBLISHED & PUSHED ==="
Write-Host $response
