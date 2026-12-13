param(
  [switch]$Force
)

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$runtimeDir = Join-Path $root "runtime"
$easytierDir = Join-Path $runtimeDir "easytier"
$moonlightDir = Join-Path $runtimeDir "moonlight"
$sunshineDir = Join-Path $runtimeDir "sunshine"
$tmpDir = Join-Path $runtimeDir "_tmp"

$easytierUrl = "https://github.com/EasyTier/EasyTier/releases/download/v2.6.4/easytier-windows-x86_64-v2.6.4.zip"
$moonlightUrl = "https://github.com/moonlight-stream/moonlight-qt/releases/download/v6.2.0/MoonlightPortable-x64-6.2.0.zip"
$sunshineUrl = "https://github.com/SunshineStream/Sunshine/releases/download/v2026.914.233613/Sunshine-Windows-AMD64-lite.zip"

New-Item -ItemType Directory -Path $easytierDir, $moonlightDir, $sunshineDir, $tmpDir -Force | Out-Null

function Download-File($url, $dest) {
  Write-Host "Downloading $url ..."
  & curl.exe -fL --retry 3 --max-time 300 $url -o $dest
  if ($LASTEXITCODE -ne 0) {
    throw "Download failed ($LASTEXITCODE): $url"
  }
}

$etCore = Join-Path $easytierDir "easytier-core.exe"
$etCli = Join-Path $easytierDir "easytier-cli.exe"
if ($Force -or -not ((Test-Path $etCore) -and (Test-Path $etCli))) {
  $etZip = Join-Path $tmpDir "easytier.zip"
  $etExtract = Join-Path $tmpDir "easytier_extract"
  if (Test-Path $etExtract) { Remove-Item $etExtract -Recurse -Force }
  Download-File $easytierUrl $etZip
  Expand-Archive -Path $etZip -DestinationPath $etExtract -Force

  Get-ChildItem $etExtract -Recurse -File | ForEach-Object {
    Copy-Item $_.FullName (Join-Path $easytierDir $_.Name) -Force
  }
  Write-Host "EasyTier extracted to $easytierDir"
} else {
  Write-Host "EasyTier already present in $easytierDir"
}

$mlExe = Join-Path $moonlightDir "Moonlight.exe"
if ($Force -or -not (Test-Path $mlExe)) {
  $mlZip = Join-Path $tmpDir "moonlight.zip"
  $mlExtract = Join-Path $tmpDir "moonlight_extract"
  if (Test-Path $mlExtract) { Remove-Item $mlExtract -Recurse -Force }
  Download-File $moonlightUrl $mlZip
  Expand-Archive -Path $mlZip -DestinationPath $mlExtract -Force

  # Copy contents from extracted root (handling optional single nested folder)
  $topDirs = @(Get-ChildItem $mlExtract -Directory)
  $topFiles = @(Get-ChildItem $mlExtract -File)
  $sourceRoot = if ($topFiles.Count -eq 0 -and $topDirs.Count -eq 1) { $topDirs[0].FullName } else { $mlExtract }
  Copy-Item (Join-Path $sourceRoot "*") $moonlightDir -Recurse -Force
  Write-Host "Moonlight-Qt Portable extracted to $moonlightDir"
} else {
  Write-Host "Moonlight-Qt Portable already present in $moonlightDir"
}

$sunExe = Join-Path $sunshineDir "sunshine.exe"
if ($Force -or -not (Test-Path $sunExe)) {
  $sunZip = Join-Path $tmpDir "sunshine.zip"
  $sunExtract = Join-Path $tmpDir "sunshine_extract"
  if (Test-Path $sunExtract) { Remove-Item $sunExtract -Recurse -Force }
  Download-File $sunshineUrl $sunZip
  Expand-Archive -Path $sunZip -DestinationPath $sunExtract -Force

  $topDirs = @(Get-ChildItem $sunExtract -Directory)
  $topFiles = @(Get-ChildItem $sunExtract -File)
  $sourceRoot = if ($topFiles.Count -eq 0 -and $topDirs.Count -eq 1) { $topDirs[0].FullName } else { $sunExtract }
  Copy-Item (Join-Path $sourceRoot "*") $sunshineDir -Recurse -Force
  Write-Host "Sunshine Portable extracted to $sunshineDir"
} else {
  Write-Host "Sunshine Portable already present in $sunshineDir"
}

if (Test-Path $tmpDir) {
  Remove-Item $tmpDir -Recurse -Force
}

Write-Host "=== RUNTIME SUMMARY ==="
Get-ChildItem $easytierDir | Select-Object Name, Length | Format-Table -AutoSize
Test-Path $mlExe
Test-Path $sunExe
