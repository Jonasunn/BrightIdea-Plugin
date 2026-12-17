# Builds BrightIdea and packs it as a ReelNotes tab plugin: dist\brightidea-<version>-windows.rnplugin
# (a zip with plugin.json, brightidea.dll and brightidea-helper.exe). Install it in ReelNotes with
# Plugins > Manage plugins > Install from file, or Offer to everyone so everyone at work is
# offered it.
#
# This folder must sit inside the ReelNotes source (private-plugins\brightidea) of the ReelNotes
# version it is for: it is built with that version's plugin-api and compiler.
param([switch]$NoBuild)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
if (-not $NoBuild) {
  cargo build --release --locked
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$stage = Join-Path $root "dist\stage-windows"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
(Get-Content packaging\plugin.json -Raw).Replace("@VERSION@", $version) | Set-Content -Encoding utf8 (Join-Path $stage "plugin.json")
Copy-Item target\release\brightidea.dll, target\release\brightidea-helper.exe $stage

$out = Join-Path $root "dist\brightidea-$version-windows.rnplugin"
if (Test-Path $out) { Remove-Item -Force $out }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($stage, $out)
Remove-Item -Recurse -Force $stage
Write-Host "Plugin: $out"
