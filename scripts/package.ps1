# Creates the portable ZIP and SHA256SUMS.txt in dist\ (after the release build and installer).
# Used by build.bat and .github/workflows/release.yml.
param([Parameter(Mandatory = $true)][string]$Version)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null

# Portable ZIP: one top folder, as AnyCenter's own ZIP installer expects.
$stage = Join-Path $env:TEMP "anycenter-package-$Version"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
$top = Join-Path $stage 'AnyCenter'
New-Item -ItemType Directory -Force $top | Out-Null
Copy-Item (Join-Path $root 'target\release\anycenter.exe') $top
Copy-Item (Join-Path $root 'LICENSE') $top
Set-Content -Path (Join-Path $top 'portable.txt') -Encoding ascii -Value 'AnyCenter keeps its settings and downloads in the AnyCenterData folder next to anycenter.exe while this file exists.'
$zip = Join-Path $dist "AnyCenter-$Version-windows-x64.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $top -DestinationPath $zip
Remove-Item -Recurse -Force $stage

# SHA256SUMS.txt in the usual "<hash>  <name>" format.
$lines = Get-ChildItem $dist -File | Where-Object { $_.Name -ne 'SHA256SUMS.txt' } | Sort-Object Name | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name
}
[System.IO.File]::WriteAllLines((Join-Path $dist 'SHA256SUMS.txt'), $lines)
Write-Host "Packaged $zip"
