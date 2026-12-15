param(
  [switch]$Force
)

$ErrorActionPreference = "Stop"

$windowsDir = Split-Path -Parent $PSScriptRoot
$runtimeDir = Join-Path $windowsDir "runtime"
$easytierDir = Join-Path $runtimeDir "easytier"
$tmpDir = Join-Path $runtimeDir "_tmp"

$easytierUrl = "https://github.com/EasyTier/EasyTier/releases/download/v2.6.4/easytier-windows-x86_64-v2.6.4.zip"

New-Item -ItemType Directory -Path $easytierDir, $tmpDir -Force | Out-Null

function Download-File($url, $dest) {
  Write-Host "Downloading $url ..."
  & curl.exe -fL --retry 3 --max-time 600 $url -o $dest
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

if (Test-Path $tmpDir) {
  Remove-Item $tmpDir -Recurse -Force
}

Write-Host "=== RUNTIME SUMMARY ==="
Get-ChildItem $easytierDir | Select-Object Name, Length | Format-Table -AutoSize
