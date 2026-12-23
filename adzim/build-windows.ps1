#Requires -Version 7
<#
.SYNOPSIS
  Build the editor's own Windows apps: PremiereAI (this repo), VectorAI
  (vektorkraf-adzim), WordAI (wordkraf-adzim), EffectAI (effectkraf-adzim), GridAI (gridkraf-adzim) and, once their
  repos have adzim\launcher, PhotoAI (fotokraf-adzim) and AudioAI (suarakraf-adzim), each a folder and a zip to copy to
  a PC.

.DESCRIPTION
  Produces in dist\windows\:
    AI Suite\                         one folder to copy: open AI Suite.exe, then Open any app
      AI Suite.exe                    lists the apps beside it, opens each, and signs out of Claude and ChatGPT
      tools\                        uv, Python, Codex and ffmpeg, once for all the apps
      PremiereAI\  VectorAI\  WordAI\  EffectAI\  GridAI\  PhotoAI\  AudioAI\   <Name>.exe in each opens it too
    AI-Suite-windows.zip              all of it
    AI-Suite-Setup-<version>.exe      the installer for another PC: tick the apps to install (Inno Setup 6:
                                        winget install JRSoftware.InnoSetup; without it, only the zips)
    <Name>-windows.zip                one app on its own, with its own tools\ inside

  No sign-in goes into the zips: Claude's and ChatGPT's sign-ins live in the PC's user profile, so each PC starts
  signed out, and the script stops if a sign-in file got into the folder.

  Each app has the Agent panel with both brains (Claude and ChatGPT), as on the Mac. tools\ has uv.exe, python\,
  codex.exe and ffmpeg.exe: an app uses its own tools\ when its folder has one, else the
  suite's, beside its folder. Claude Code is installed on the PC itself: the setup looks for it and offers to
  install it (AI Suite.exe --install-claude), and so does the first Claude sign-in.
  Data: %APPDATA%\<Name>. Finished files: %USERPROFILE%\Adzim\<Name>.

  Needs: Rust (rustup, MSVC toolchain: Visual Studio Build Tools with "Desktop development with C++"), git, and the
  repos side by side (Developer\filmcraft-adzim, Developer\vektorkraf-adzim, Developer\wordkraf-adzim,
  Developer\effectkraf-adzim, Developer\gridkraf-adzim, Developer\fotokraf-adzim, Developer\suarakraf-adzim, and
  Developer\adzim-agent: the Agent panel and brain every app but PremiereAI shares).

.EXAMPLE
  pwsh adzim\build-windows.ps1
  pwsh adzim\build-windows.ps1 -Apps WordAI -SkipBuild
#>
param(
  [string[]] $Apps = @('PremiereAI', 'VectorAI', 'WordAI', 'EffectAI', 'GridAI', 'PhotoAI', 'AudioAI'),
  [string] $VectorRepo = (Join-Path $PSScriptRoot '..\..\vektorkraf-adzim'),
  [string] $WordRepo = (Join-Path $PSScriptRoot '..\..\wordkraf-adzim'),
  [string] $EffectRepo = (Join-Path $PSScriptRoot '..\..\effectkraf-adzim'),
  [string] $GridRepo = (Join-Path $PSScriptRoot '..\..\gridkraf-adzim'),
  [string] $PhotoRepo = (Join-Path $PSScriptRoot '..\..\fotokraf-adzim'),
  [string] $AudioRepo = (Join-Path $PSScriptRoot '..\..\suarakraf-adzim'),
  [string] $AgentRepo = (Join-Path $PSScriptRoot '..\..\adzim-agent'),
  [switch] $SkipBuild,
  [switch] $SkipTools,
  [switch] $SkipZips   # only the folder and the setup (the zips take minutes)
)
$ErrorActionPreference = 'Stop'
$AllApps = 'PremiereAI', 'VectorAI', 'WordAI', 'EffectAI', 'GridAI', 'PhotoAI', 'AudioAI'   # the setup's order
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Target = 'x86_64-pc-windows-msvc'
$Out = Join-Path $Root 'dist\windows'
$Suite = Join-Path $Out 'AI Suite'   # AI Suite.exe and the app folders
$Cache = Join-Path $Root 'dist\aiclient\cache'   # the tools, downloaded once (the folder keeps its old name)
$Tools = Join-Path $Cache 'tools'

function Invoke-Native([string] $What, [scriptblock] $Block) {
  Write-Output "==> $What"
  & $Block
  if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}

# ---- the tools the apps share (downloaded once into the cache)
function Get-ReleaseAsset([string] $Repo, [string] $Pattern, [string] $Into) {
  $headers = @{ 'User-Agent' = 'adzim-build' }
  if ($env:GITHUB_TOKEN) { $headers.Authorization = "Bearer $env:GITHUB_TOKEN" }
  $rel = Invoke-RestMethod "https://api.github.com/repos/$Repo/releases/latest" -Headers $headers
  $asset = $rel.assets | Where-Object { $_.name -match $Pattern } | Select-Object -First 1
  if (-not $asset) { throw "no asset matching '$Pattern' in $Repo $($rel.tag_name)" }
  $file = Join-Path $Into $asset.name
  if (-not (Test-Path -LiteralPath $file)) {
    Write-Host "==> download $($asset.name) ($Repo $($rel.tag_name))"
    Invoke-WebRequest $asset.browser_download_url -OutFile $file
  }
  return $file
}
function Expand-Exe([string] $Zip, [string] $Exe, [string] $Into) {
  $tmp = Join-Path $Cache ([IO.Path]::GetFileNameWithoutExtension($Zip))
  if (-not (Test-Path -LiteralPath $tmp)) { Expand-Archive -LiteralPath $Zip -DestinationPath $tmp }
  $found = Get-ChildItem -LiteralPath $tmp -Recurse -File | Where-Object { $_.Name -eq $Exe } | Select-Object -First 1
  if (-not $found) { throw "$Exe not found in $Zip" }
  Copy-Item -LiteralPath $found.FullName -Destination (Join-Path $Into $Exe) -Force
}
# Codex from its full Windows package (codex-package-*.tar.gz), not codex.exe alone: codex.exe runs every MCP tool call
# through codex-code-mode-host.exe, which it looks for beside itself; without it each call fails ("host executable was
# not found") and the ChatGPT brain can do nothing in the app. The sandbox helpers and rg.exe go with it. The release
# tag is in the cached file's name, so a new Codex is fetched when one comes out.
function Save-Codex {
  $headers = @{ 'User-Agent' = 'adzim-build' }
  if ($env:GITHUB_TOKEN) { $headers.Authorization = "Bearer $env:GITHUB_TOKEN" }
  $rel = Invoke-RestMethod 'https://api.github.com/repos/openai/codex/releases/latest' -Headers $headers
  $asset = $rel.assets | Where-Object { $_.name -eq 'codex-package-x86_64-pc-windows-msvc.tar.gz' } | Select-Object -First 1
  if (-not $asset) { throw "no Codex package for Windows in openai/codex $($rel.tag_name)" }
  $tgz = Join-Path $Cache "$($rel.tag_name)-$($asset.name)"
  if (-not (Test-Path -LiteralPath $tgz)) {
    Write-Host "==> download $($asset.name) (openai/codex $($rel.tag_name))"
    Invoke-WebRequest $asset.browser_download_url -OutFile "$tgz.part" -Headers $headers
    Move-Item -LiteralPath "$tgz.part" -Destination $tgz
  }
  $pkg = Join-Path $Cache 'codex-package'
  if (Test-Path -LiteralPath $pkg) { Remove-Item -LiteralPath $pkg -Recurse -Force }
  New-Item -ItemType Directory -Force -Path $pkg | Out-Null
  Invoke-Native 'unpack Codex' { & (Join-Path $env:WINDIR 'System32\tar.exe') -xzf $tgz -C $pkg }
  foreach ($f in 'bin\codex.exe', 'bin\codex-code-mode-host.exe', 'codex-resources\codex-command-runner.exe',
                 'codex-resources\codex-windows-sandbox-setup.exe', 'codex-path\rg.exe') {
    $src = Join-Path $pkg $f
    if (-not (Test-Path -LiteralPath $src)) { throw "the Codex package $($rel.tag_name) has no $f" }
    Copy-Item -LiteralPath $src -Destination $Tools -Force
  }
}
# Python for the Agent's brains (tools\python): uv's own build, so a new PC has nothing to download before its first message.
# Without the parts no brain uses (Tk, tests, C headers); its licence stays beside it.
function Save-Python {
  $dl = Join-Path $Cache 'python-dl'
  Invoke-Native 'Python 3.12' { & (Join-Path $Tools 'uv.exe') python install 3.12 --install-dir $dl --no-bin --no-registry }
  $from = Get-ChildItem -LiteralPath $dl -Directory -Filter 'cpython-3.12.*-windows-x86_64-none' | Sort-Object { [version]($_.Name -split '-')[1] } | Select-Object -Last 1
  if (-not $from) { throw "uv left no Python 3.12 in $dl" }
  $to = Join-Path $Tools 'python'
  if (Test-Path -LiteralPath $to) { Remove-Item -LiteralPath $to -Recurse -Force }
  Copy-Item -LiteralPath $from.FullName -Destination $to -Recurse
  foreach ($d in 'tcl', 'include', 'libs', 'Scripts', 'Lib\test', 'Lib\idlelib', 'Lib\tkinter', 'Lib\turtledemo', 'Lib\ensurepip', 'Lib\site-packages') {
    $p = Join-Path $to $d; if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
  }
  Get-ChildItem -LiteralPath $to -Recurse -File | Where-Object { $_.Extension -eq '.pdb' -or $_.Name -match '^(tcl|tk|_tkinter|_test)' } | Remove-Item -Force
  Get-ChildItem -LiteralPath $to -Recurse -Directory -Filter '__pycache__' | Remove-Item -Recurse -Force
  Invoke-Native 'Python starts' { & (Join-Path $to 'python.exe') -I -B -c 'import ctypes, hashlib, json, socket, ssl, sqlite3, urllib.request, xml.etree.ElementTree, zipfile' }
}
if (-not $SkipTools -or -not (Test-Path -LiteralPath (Join-Path $Tools 'codex-code-mode-host.exe'))) {
  New-Item -ItemType Directory -Force -Path $Cache, $Tools | Out-Null
  Expand-Exe (Get-ReleaseAsset 'astral-sh/uv' '^uv-x86_64-pc-windows-msvc\.zip$' $Cache) 'uv.exe' $Tools
  Save-Codex
  $ff = Get-ReleaseAsset 'BtbN/FFmpeg-Builds' '^ffmpeg-master-latest-win64-lgpl\.zip$' $Cache
  Expand-Exe $ff 'ffmpeg.exe' $Tools
  Expand-Exe $ff 'ffprobe.exe' $Tools
  Save-Python
} elseif (-not (Test-Path -LiteralPath (Join-Path $Tools 'python\python.exe'))) { Save-Python }
New-Item -ItemType Directory -Force -Path $Out, $Suite | Out-Null
$SuiteTools = Join-Path $Suite 'tools'   # one copy for every app
if (Test-Path -LiteralPath $SuiteTools) { Remove-Item -LiteralPath $SuiteTools -Recurse -Force }
Copy-Item -LiteralPath $Tools -Destination $SuiteTools -Recurse
& (Join-Path $PSScriptRoot 'publish-apps.ps1') -Suite $Suite -StampTools   # tools\build.json: AI Suite updates the tools too

# Builds `cargo build` for this target with a static CRT (no VC++ redistributable needed on the PC)
function Invoke-Build([string] $Repo, [string] $What, [string[]] $Pkgs, [switch] $NoLauncher) {
  Push-Location $Repo
  try {
    Invoke-Native 'rustup target' { rustup target add $Target }
    $flagVar = 'CARGO_TARGET_' + ($Target.ToUpper() -replace '-', '_') + '_RUSTFLAGS'
    $old = [Environment]::GetEnvironmentVariable($flagVar)
    [Environment]::SetEnvironmentVariable($flagVar, '-C target-feature=+crt-static')
    try {
      Invoke-Native "cargo build ($What)" { cargo build --release --locked @Pkgs --target $Target }
      if (-not $NoLauncher) {
        Invoke-Native "cargo build ($What launcher)" { cargo build --release --manifest-path adzim\launcher\Cargo.toml --target $Target }
      }
    } finally { [Environment]::SetEnvironmentVariable($flagVar, $old) }
  } finally { Pop-Location }
}

# A fresh <Suite>\<Name>\ with adzim\ (the tools are the suite's own, beside it)
function New-AppDir([string] $Name) {
  $app = Join-Path $Suite $Name
  if (Test-Path -LiteralPath $app) { Remove-Item -LiteralPath $app -Recurse -Force }
  New-Item -ItemType Directory -Force -Path (Join-Path $app 'adzim') | Out-Null
  return $app
}

function Write-Build([string] $Repo, [string] $Dir, [string] $Name, [int] $Port, [string] $Engine) {
  Push-Location $Repo
  try { $commit = (git rev-parse HEAD).Trim(); $version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value }
  finally { Pop-Location }
  $b = [ordered]@{
    version = $version; commit = $commit; branch = 'adzim'; repo = ''
    built = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    app_name = $Name; port = $Port; engine = $Engine
  }
  [IO.File]::WriteAllText((Join-Path $Dir 'build.json'), ($b | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))
}

function Copy-Licences([string] $Repo, [string] $App) {
  foreach ($f in 'NOTICE', 'LICENSE-MIT', 'LICENSE-APACHE') {
    $p = Join-Path $Repo $f; if (Test-Path -LiteralPath $p) { Copy-Item -LiteralPath $p -Destination $App }
  }
  $l = Join-Path $Repo 'licenses'; if (Test-Path -LiteralPath $l) { Copy-Item -LiteralPath $l -Destination $App -Recurse }
}

function Save-Zip([string] $Name, [string] $From) {
  if ($SkipZips) { return }
  $zip = Join-Path $Out "$Name-windows.zip"
  if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip }
  Compress-Archive -Path $From -DestinationPath $zip
  Write-Output "Done: $zip"
}

# One app's zip works on its own, so it has a tools\ inside: put together in a temporary folder, not in the suite
function Save-AppZip([string] $Name, [switch] $NoFfmpeg) {
  if ($SkipZips) { return }
  $stage = Join-Path ([IO.Path]::GetTempPath()) "ai-suite-zip-$PID"
  $app = Join-Path $stage $Name
  try {
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    Copy-Item -LiteralPath (Join-Path $Suite $Name) -Destination $app -Recurse
    New-Item -ItemType Directory -Force -Path (Join-Path $app 'tools') | Out-Null
    $not = if ($NoFfmpeg) { 'ff*' } else { @() }
    Copy-Item -Path (Join-Path $Tools '*') -Destination (Join-Path $app 'tools') -Exclude $not -Recurse
    Assert-NoSignIn $app
    Save-Zip $Name $app
  } finally { if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force } }
}

# Whether an app that is new on Windows can be built here: its repo and its launcher are there
function Test-Launcher([string] $Name, [string] $Repo) {
  if (Test-Path -LiteralPath (Join-Path $Repo 'adzim\launcher\Cargo.toml')) { return $true }
  Write-Warning "$Name left out: no adzim\launcher in $Repo"
  return $false
}

# The app's own logo from its Mac .icns (the 256 px PNG, type ic08): adzim\icon.png for AI Suite's list, and
# adzim\icon.ico (the same PNG in an .ico) for the setup's Start menu shortcuts
function Save-AppLogo([string] $Icns, [string] $Adz) {
  if (-not (Test-Path -LiteralPath $Icns)) { Write-Warning "no logo at $Icns"; return }
  $b = [IO.File]::ReadAllBytes($Icns); $i = 8; $png = $null
  while ($i + 8 -le $b.Length) {
    $type = [Text.Encoding]::ASCII.GetString($b, $i, 4)
    $len = ([int]$b[$i + 4] -shl 24) -bor ([int]$b[$i + 5] -shl 16) -bor ([int]$b[$i + 6] -shl 8) -bor $b[$i + 7]
    if ($len -le 8) { break }
    if ($type -eq 'ic08') { $png = $b[($i + 8)..($i + $len - 1)]; break }
    $i += $len
  }
  if (-not $png) { Write-Warning "no 256 px image in $Icns"; return }
  [IO.File]::WriteAllBytes((Join-Path $Adz 'icon.png'), [byte[]] $png)
  $ico = [IO.MemoryStream]::new(); $w = [IO.BinaryWriter]::new($ico)
  $w.Write([uint16] 0); $w.Write([uint16] 1); $w.Write([uint16] 1)              # an icon with one image
  $w.Write([byte] 0); $w.Write([byte] 0); $w.Write([byte] 0); $w.Write([byte] 0)  # 256 x 256 (0 means 256)
  $w.Write([uint16] 1); $w.Write([uint16] 32); $w.Write([uint32] $png.Length); $w.Write([uint32] 22)
  $w.Write([byte[]] $png); $w.Flush()
  [IO.File]::WriteAllBytes((Join-Path $Adz 'icon.ico'), $ico.ToArray())
}

# No Claude or ChatGPT sign-in in what goes to another PC (they belong in that PC's own user profile)
function Assert-NoSignIn([string] $Dir) {
  $bad = Get-ChildItem -LiteralPath $Dir -Recurse -Force -File | Where-Object {
    $_.Name -in 'auth.json', '.credentials.json', 'credentials.json', '.claude.json' -or
    $_.FullName -match '[\\/]\.(codex|claude)[\\/]'
  }
  if ($bad) { throw "A sign-in file is in ${Dir}: $($bad.FullName -join ', ')" }
}

# ---- PremiereAI: the launcher starts the brain and the app (control port 9877)
if ($Apps -contains 'PremiereAI') {
  if (-not $SkipBuild) { Invoke-Build $Root 'PremiereAI' @('-p', 'filmcraft', '-p', 'filmcraft-cli') }
  $bin = Join-Path $Root "target\$Target\release"
  $app = New-AppDir 'PremiereAI'; $adz = Join-Path $app 'adzim'
  Copy-Item -LiteralPath (Join-Path $Root "adzim\launcher\target\$Target\release\aiclient-launcher.exe") -Destination (Join-Path $app 'PremiereAI.exe')
  Copy-Item -LiteralPath (Join-Path $bin 'filmcraft.exe') -Destination $app
  Copy-Item -LiteralPath (Join-Path $bin 'filmcraft-cli.exe') -Destination $adz
  foreach ($f in 'adzim_otak.py', 'whisper_worker.py', 'studio_mcp.py', 'mcp_videokraf.py', 'ADZIM.md', 'STUDIO.md') {
    Copy-Item -LiteralPath (Join-Path $Root "adzim\$f") -Destination $adz
  }
  # shared with the other apps: long jobs (progress and "continue"), the sign-ins, the attached pictures
  foreach ($f in 'agent_jobs.py', 'agent_login.py', 'agent_pictures.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }
  $th = Join-Path $adz 'three'; New-Item -ItemType Directory -Force -Path $th | Out-Null
  foreach ($f in 'package.json', 'page.html', 'lib.js', 'render.mjs') { Copy-Item -LiteralPath (Join-Path $Root "adzim\three\$f") -Destination $th }
  Push-Location $Root
  try {
    $notes = & (Join-Path $Tools 'uv.exe') run --quiet --no-project --python 3.12 adzim\release_notes.py
    if ($LASTEXITCODE -eq 0) { [IO.File]::WriteAllText((Join-Path $adz 'release-notes.json'), ($notes -join "`n"), [Text.UTF8Encoding]::new($false)) }
  } finally { Pop-Location }
  Copy-Licences $Root $app
  Save-AppLogo (Join-Path $Root 'adzim\brand\PremiereAI.icns') $adz
  Write-Build $Root $adz 'PremiereAI' 9877 'filmcraft.exe'
  Save-AppZip 'PremiereAI'
}

# ---- VectorAI: the launcher opens the control channel (port 7994); the panel starts the brain
if ($Apps -contains 'VectorAI') {
  $repo = (Resolve-Path $VectorRepo).Path
  if (-not $SkipBuild) {
    $env:VECTORCRAFT_BUILD_CHANNEL = 'stable'
    Invoke-Build $repo 'VectorAI' @('-p', 'vectorcraft', '-p', 'vectorcraft-cli')
  }
  $bin = Join-Path $repo "target\$Target\release"
  $app = New-AppDir 'VectorAI'; $adz = Join-Path $app 'adzim'
  Copy-Item -LiteralPath (Join-Path $repo "adzim\launcher\target\$Target\release\aiclient-launcher.exe") -Destination (Join-Path $app 'VectorAI.exe')
  Copy-Item -LiteralPath (Join-Path $bin 'vectorcraft.exe') -Destination $app
  Copy-Item -LiteralPath (Join-Path $bin 'vectorcraft-cli.exe') -Destination $adz
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py', 'agent_login.py', 'agent_pictures.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\VEKTORKRAF.md') -Destination $adz
  Copy-Licences $repo $app
  Save-AppLogo (Join-Path $repo 'adzim\brand\VectorAI.icns') $adz
  Write-Build $repo $adz 'VectorAI' 7994 'vectorcraft.exe'
  Save-AppZip 'VectorAI' -NoFfmpeg
}

# ---- WordAI: no control port (wordcraft-cli mcp finds the window); the panel starts the brain
if ($Apps -contains 'WordAI') {
  $repo = (Resolve-Path $WordRepo).Path
  if (-not $SkipBuild) { Invoke-Build $repo 'WordAI' @('-p', 'wordcraft', '-p', 'wordcraft-cli') }
  $bin = Join-Path $repo "target\$Target\release"
  $app = New-AppDir 'WordAI'; $adz = Join-Path $app 'adzim'
  Copy-Item -LiteralPath (Join-Path $repo "adzim\launcher\target\$Target\release\wordai-launcher.exe") -Destination (Join-Path $app 'WordAI.exe')
  Copy-Item -LiteralPath (Join-Path $bin 'wordcraft.exe') -Destination $app
  Copy-Item -LiteralPath (Join-Path $bin 'wordcraft-cli.exe') -Destination $adz
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py', 'agent_login.py', 'agent_pictures.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\WORDAI.md') -Destination $adz
  Copy-Licences $repo $app
  Save-AppLogo (Join-Path $repo 'adzim\brand\WordAI.icns') $adz
  Write-Build $repo $adz 'WordAI' 0 'wordcraft.exe'
  Save-AppZip 'WordAI' -NoFfmpeg
}

# ---- EffectAI: no control port (effectcraft-cli mcp finds the window); the panel starts the brain
if ($Apps -contains 'EffectAI') {
  $repo = (Resolve-Path $EffectRepo).Path
  if (-not $SkipBuild) { Invoke-Build $repo 'EffectAI' @('-p', 'effectcraft', '-p', 'effectcraft-cli') }
  $bin = Join-Path $repo "target\$Target\release"
  $app = New-AppDir 'EffectAI'; $adz = Join-Path $app 'adzim'
  Copy-Item -LiteralPath (Join-Path $repo "adzim\launcher\target\$Target\release\effectai-launcher.exe") -Destination (Join-Path $app 'EffectAI.exe')
  Copy-Item -LiteralPath (Join-Path $bin 'effectcraft.exe') -Destination $app
  Copy-Item -LiteralPath (Join-Path $bin 'effectcraft-cli.exe') -Destination $adz
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py', 'agent_login.py', 'agent_pictures.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\EFFECTAI.md') -Destination $adz
  Copy-Licences $repo $app
  # its logo is a PNG (drawn on Windows), and the .ico beside it
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\brand\EffectAI-256.png') -Destination (Join-Path $adz 'icon.png')
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\brand\EffectAI.ico') -Destination (Join-Path $adz 'icon.ico')
  Write-Build $repo $adz 'EffectAI' 0 'effectcraft.exe'
  Save-AppZip 'EffectAI'
}

# ---- GridAI: no control port (gridcraft-cli mcp finds the window); the panel starts the brain
if ($Apps -contains 'GridAI') {
  $repo = (Resolve-Path $GridRepo).Path
  if (-not $SkipBuild) { Invoke-Build $repo 'GridAI' @('-p', 'gridcraft', '-p', 'gridcraft-cli') }
  $bin = Join-Path $repo "target\$Target\release"
  $app = New-AppDir 'GridAI'; $adz = Join-Path $app 'adzim'
  Copy-Item -LiteralPath (Join-Path $repo "adzim\launcher\target\$Target\release\gridai-launcher.exe") -Destination (Join-Path $app 'GridAI.exe')
  Copy-Item -LiteralPath (Join-Path $bin 'gridcraft.exe') -Destination $app
  Copy-Item -LiteralPath (Join-Path $bin 'gridcraft-cli.exe') -Destination $adz
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py', 'agent_login.py', 'agent_pictures.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\GRIDAI.md') -Destination $adz
  Copy-Licences $repo $app
  Save-AppLogo (Join-Path $repo 'adzim\brand\GridAI.icns') $adz
  Write-Build $repo $adz 'GridAI' 0 'gridcraft.exe'
  Save-AppZip 'GridAI' -NoFfmpeg
}

# ---- PhotoAI: the launcher opens the control channel (port 9888, or a free one); the panel starts the brain. HEIC as on the Mac
if ($Apps -contains 'PhotoAI' -and (Test-Launcher 'PhotoAI' $PhotoRepo)) {
  $repo = (Resolve-Path $PhotoRepo).Path
  if (-not $SkipBuild) { Invoke-Build $repo 'PhotoAI' @('-p', 'photocraft', '-p', 'photocraft-cli', '--features', 'heif') }
  $bin = Join-Path $repo "target\$Target\release"
  $app = New-AppDir 'PhotoAI'; $adz = Join-Path $app 'adzim'
  Copy-Item -LiteralPath (Join-Path $repo "adzim\launcher\target\$Target\release\photoai-launcher.exe") -Destination (Join-Path $app 'PhotoAI.exe')
  Copy-Item -LiteralPath (Join-Path $bin 'photocraft.exe') -Destination $app
  Copy-Item -LiteralPath (Join-Path $bin 'photocraft-cli.exe') -Destination $adz
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py', 'agent_login.py', 'agent_pictures.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\FOTOKRAF.md') -Destination $adz
  Copy-Licences $repo $app
  Save-AppLogo (Join-Path $repo 'adzim\brand\PhotoAI.icns') $adz
  Write-Build $repo $adz 'PhotoAI' 9888 'photocraft.exe'
  Save-AppZip 'PhotoAI' -NoFfmpeg
}

# ---- AudioAI: the launcher opens the control channel (port 7995, or a free one); the panel starts the brain
if ($Apps -contains 'AudioAI' -and (Test-Launcher 'AudioAI' $AudioRepo)) {
  $repo = (Resolve-Path $AudioRepo).Path
  if (-not $SkipBuild) { Invoke-Build $repo 'AudioAI' @('-p', 'soundcraft', '-p', 'soundcraft-cli') }
  $bin = Join-Path $repo "target\$Target\release"
  $app = New-AppDir 'AudioAI'; $adz = Join-Path $app 'adzim'
  Copy-Item -LiteralPath (Join-Path $repo "adzim\launcher\target\$Target\release\audioai-launcher.exe") -Destination (Join-Path $app 'AudioAI.exe')
  Copy-Item -LiteralPath (Join-Path $bin 'soundcraft.exe') -Destination $app
  Copy-Item -LiteralPath (Join-Path $bin 'soundcraft-cli.exe') -Destination $adz
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py', 'agent_login.py', 'agent_pictures.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\SUARAKRAF.md') -Destination $adz
  Copy-Licences $repo $app
  Save-AppLogo (Join-Path $repo 'adzim\brand\AudioAI.icns') $adz
  Write-Build $repo $adz 'AudioAI' 7995 'soundcraft.exe'
  Save-AppZip 'AudioAI' -NoFfmpeg
}

# ---- AI Suite: one window that opens any of the apps beside it (apps\aiclient-hub)
if (-not $SkipBuild) { Invoke-Build (Join-Path $Root 'apps\aiclient-hub') 'AI Suite' @('-p', 'aiclient-hub') -NoLauncher }
Copy-Item -LiteralPath (Join-Path $Root "apps\aiclient-hub\target\$Target\release\aiclient-hub.exe") -Destination (Join-Path $Suite 'AI Suite.exe') -Force
Copy-Licences $Root $Suite
Assert-NoSignIn $Suite
Save-Zip 'AI-Suite' $Suite

# ---- AI-Suite-Setup-<version>.exe: per user (no admin), a tick box for each app; AI Suite itself always goes in
$version = (Select-String -Path (Join-Path $Root 'apps\aiclient-hub\Cargo.toml') -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$present = @($AllApps | Where-Object { Test-Path -LiteralPath (Join-Path $Suite "$_\$_.exe") })
# an app folder from before the shared tools (not built this time) still works, but makes the setup bigger
$present | Where-Object { Test-Path -LiteralPath (Join-Path $Suite "$_\tools") } | ForEach-Object { Write-Warning "$_ in $Suite still has its own tools: build it again" }
$notHere = (@($AllApps) + 'tools' | ForEach-Object { "\$_" }) -join ','   # these have lines of their own in [Files]
$components = ($present | ForEach-Object { "Name: ""$($_.ToLower())""; Description: ""$_""; Types: full custom" }) -join "`r`n"
$files = (@("Source: ""$Suite\AI Suite.exe""; DestDir: ""{app}""; Flags: ignoreversion",
    "Source: ""$Suite\*""; Excludes: ""$notHere,AI Suite.exe""; DestDir: ""{app}""; Flags: recursesubdirs ignoreversion",
    "Source: ""$SuiteTools\*""; DestDir: ""{app}\tools""; Flags: recursesubdirs ignoreversion") +
  ($present | ForEach-Object { "Source: ""$Suite\$_\*""; DestDir: ""{app}\$_""; Components: $($_.ToLower()); Flags: recursesubdirs ignoreversion" })) -join "`r`n"
$icons = (@("Name: ""{autoprograms}\AI Suite""; Filename: ""{app}\AI Suite.exe""; WorkingDir: ""{app}""",
    "Name: ""{autodesktop}\AI Suite""; Filename: ""{app}\AI Suite.exe""; WorkingDir: ""{app}""; Tasks: desktopicon") +
  ($present | ForEach-Object {
      $logo = if (Test-Path -LiteralPath (Join-Path $Suite "$_\adzim\icon.ico")) { "; IconFilename: ""{app}\$_\adzim\icon.ico""" } else { '' }
      "Name: ""{autoprograms}\$_""; Filename: ""{app}\$_\$_.exe""; WorkingDir: ""{app}\$_""$logo; Components: $($_.ToLower())"
    })) -join "`r`n"
# an app unticked on a later install (a change of mind) is taken away, so AI Suite no longer lists it
$removes = ($present | ForEach-Object { "Type: filesandordirs; Name: ""{app}\$_""; Check: not WizardIsComponentSelected('$($_.ToLower())')" }) -join "`r`n"
# earlier setups gave each app its own tools: an update takes them away (before the files go in), the apps share {app}\tools now
$oldTools = ($present | ForEach-Object { "Type: filesandordirs; Name: ""{app}\$_\tools""" }) -join "`r`n"
# what AI Suite's own updates added, which the uninstaller does not know: the app and tools folders go whole, never {app}
$uninstalls = (@('.updates', 'tools') + $AllApps | ForEach-Object { "Type: filesandordirs; Name: ""{app}\$_""" }) -join "`r`n"
# the 3D robot (AI Suite.exe's own icon), for the setup's exe
$ico = (Resolve-Path (Join-Path $Root 'apps\aiclient-hub\art\robot.ico')).Path
$setupIcon = "SetupIconFile=$ico"
# the wizard's pictures: the robot on the launcher's near-black (the welcome page) and on white (the top of each page),
# each at 100% and 250% so it is sharp on any display scale
$wizardImages = ''
if ($ico) {
  Add-Type -AssemblyName System.Drawing
  $robot = [Drawing.Icon]::new($ico, 256, 256).ToBitmap()
  function Save-WizardImage([string] $Path, [int] $W, [int] $H, [bool] $Big) {
    $bmp = [Drawing.Bitmap]::new($W, $H, [Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.InterpolationMode = 'HighQualityBicubic'; $g.TextRenderingHint = 'AntiAliasGridFit'
    if ($Big) {
      $top = [Drawing.Drawing2D.LinearGradientBrush]::new([Drawing.Point]::new(0, 0), [Drawing.Point]::new($W, $H),
        [Drawing.Color]::FromArgb(0x2f, 0x2a, 0x4c), [Drawing.Color]::FromArgb(0x0c, 0x0c, 0x10))
      $g.FillRectangle($top, 0, 0, $W, $H)
      $s = [int]($W * 0.52); $g.DrawImage($robot, [int](($W - $s) / 2), [int]($H * 0.30), $s, $s)
      $font = [Drawing.Font]::new('Segoe UI Semibold', [float]($W * 0.105), [Drawing.GraphicsUnit]::Pixel)
      $fmt = [Drawing.StringFormat]::new(); $fmt.Alignment = 'Center'
      $g.DrawString('AI Suite', $font, [Drawing.Brushes]::White, [Drawing.RectangleF]::new(0, [float]($H * 0.30 + $s + $W * 0.06), $W, $W * 0.2), $fmt)
    } else {
      $g.Clear([Drawing.Color]::White)
      $g.DrawImage($robot, 0, 0, $W, $H)
    }
    $g.Dispose(); $bmp.Save($Path, [Drawing.Imaging.ImageFormat]::Bmp); $bmp.Dispose()
  }
  $big = @(@(164, 314), @(410, 785)) | ForEach-Object { $p = Join-Path $Out "wizard-$($_[0]).bmp"; Save-WizardImage $p $_[0] $_[1] $true; $p }
  $small = @(55, 138) | ForEach-Object { $p = Join-Path $Out "wizard-small-$_.bmp"; Save-WizardImage $p $_ $_ $false; $p }
  $wizardImages = "WizardImageFile=$($big -join ',')`r`nWizardSmallImageFile=$($small -join ',')"
}
# ---- the system requirements (adzim\SYSTEM-REQUIREMENTS.md): a page in the setup before it installs, and the notes
# for the GitHub release (dist\windows\RELEASE-NOTES.md, for `gh release create --notes-file`)
$reqMd = [IO.File]::ReadAllText((Join-Path $Root 'adzim\SYSTEM-REQUIREMENTS.md'))
$reqTxt = Join-Path $Out 'system-requirements.txt'
$plain = ($reqMd -split "`r?`n" | Where-Object { $_ -notmatch '^\|[-| ]+\|$' } | ForEach-Object {
    ($_ -replace '^#+\s*', '' -replace '\*\*', '' -replace '`', '' -replace '^\|\s*', '' -replace '\s*\|\s*$', '' -replace '\s*\|\s*', ' | ').TrimEnd()
  }) -join "`r`n"
[IO.File]::WriteAllText($reqTxt, "Please check that this PC can run the apps before you install them.`r`n`r`n$plain`r`n", [Text.UTF8Encoding]::new($true))
$appLines = foreach ($a in $present) {
  $b = Join-Path $Suite "$a\adzim\build.json"
  $v = if (Test-Path $b) { (Get-Content -Raw $b | ConvertFrom-Json).version } else { '' }
  "- **$a**$(if ($v) { " $v" })"
}
$notes = @"
# AI Suite $version

One installer for the editor's apps: tick the ones you want, then open AI Suite.

$($appLines -join "`n")

**Install:** download ``AI-Suite-Setup-$version.exe`` below and run it. Windows may warn that the publisher is unknown: choose
**More info**, then **Run anyway**.

$reqMd
"@
[IO.File]::WriteAllText((Join-Path $Out 'RELEASE-NOTES.md'), $notes.Replace("`r`n", "`n"), [Text.UTF8Encoding]::new($false))

$year = (Get-Date).Year
$iss = @"
[Setup]
AppId={{B7D4E2A9-3C61-4F8E-A0D5-1E9C7F42A6B3}
AppName=AI Suite
AppVersion=$version
AppVerName=AI Suite $version
AppPublisher=Adzim
AppCopyright=Copyright (C) $year Adzim
VersionInfoVersion=$version
VersionInfoCompany=Adzim
VersionInfoDescription=AI Suite Setup
VersionInfoProductName=AI Suite
VersionInfoProductVersion=$version
VersionInfoCopyright=Copyright (C) $year Adzim
WizardStyle=modern
DisableWelcomePage=no
$wizardImages
DefaultDirName={localappdata}\Programs\AI Suite
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=$Out
OutputBaseFilename=AI-Suite-Setup-$version
$setupIcon
UninstallDisplayIcon={app}\AI Suite.exe
UninstallDisplayName=AI Suite
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 or later (SYSTEM-REQUIREMENTS.md): on an older Windows the setup says so and stops
MinVersion=10.0
InfoBeforeFile=$reqTxt
CloseApplications=force

[Types]
Name: "full"; Description: "All apps"
Name: "custom"; Description: "Choose the apps"; Flags: iscustom

[Components]
$components

[Files]
$files

[InstallDelete]
; the suite's old name (AILauncher, up to 0.21.1): an update leaves one program and one set of shortcuts
Type: files; Name: "{app}\AILauncher.exe"
Type: files; Name: "{autoprograms}\AILauncher.lnk"
Type: files; Name: "{autodesktop}\AILauncher.lnk"
$removes
; each app's own copy of the tools, from before they shared one
$oldTools

[UninstallDelete]
$uninstalls

[Tasks]
Name: "desktopicon"; Description: "AI Suite on the desktop"; GroupDescription: "Shortcuts:"
; only on a PC that has none (Codex, the ChatGPT side, comes with the apps' tools)
Name: "claude"; Description: "Install Claude Code, which this PC does not have (downloads about 300 MB)"; GroupDescription: "For the Agent with Claude:"; Check: not HasClaude

[Icons]
$icons

[Run]
; not fatal: without the internet the setup still finishes, and the first Claude sign-in installs it
Filename: "{app}\AI Suite.exe"; Parameters: "--install-claude"; StatusMsg: "Installing Claude Code (about 300 MB)..."; Tasks: claude; Flags: waituntilterminated
; through Explorer, not started by Setup itself: what Setup starts keeps Setup's RedirectionGuard (on this Windows, despite
; Inno's help), and an app opened from that AI Suite can't start its assistant (uv can't follow its own Python link)
Filename: "{win}\explorer.exe"; Parameters: """{app}\AI Suite.exe"""; Description: "Open AI Suite"; Flags: nowait postinstall skipifsilent

[Code]
{ Claude Code as the apps look for it: where its own installer puts it, or on the PATH (npm's claude.cmd does not count) }
function HasClaude: Boolean;
begin
  Result := FileExists(ExpandConstant('{%USERPROFILE}\.local\bin\claude.exe')) or (FileSearch('claude.exe', GetEnv('PATH')) <> '');
end;

function HasCodex: Boolean;
begin
  Result := FileSearch('codex.exe', GetEnv('PATH')) <> '';
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo, MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
var
  Claude, Codex: String;
begin
  if HasClaude then
    Claude := 'Claude Code: found on this PC'
  else if WizardIsTaskSelected('claude') then
    Claude := 'Claude Code: not on this PC, will be installed now'
  else
    Claude := 'Claude Code: not on this PC (your first Claude sign-in will install it)';
  if HasCodex then
    Codex := 'Codex (ChatGPT): found on this PC; the apps use the one that comes with AI Suite'
  else
    Codex := 'Codex (ChatGPT): not on this PC, comes with AI Suite';
  Result := 'The Agent:' + NewLine + Space + Claude + NewLine + Space + Codex + NewLine + NewLine;
  if MemoDirInfo <> '' then Result := Result + MemoDirInfo + NewLine + NewLine;
  if MemoComponentsInfo <> '' then Result := Result + MemoComponentsInfo + NewLine + NewLine;
  if MemoTasksInfo <> '' then Result := Result + MemoTasksInfo;
end;
"@
$issFile = Join-Path $Out 'AI-Suite.iss'
[IO.File]::WriteAllText($issFile, $iss, [Text.UTF8Encoding]::new($true))
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) {
  Invoke-Native 'installer (Inno Setup)' { & $iscc /Q $issFile }
  Write-Output "Done: $(Join-Path $Out "AI-Suite-Setup-$version.exe")"
} else {
  Write-Warning 'Inno Setup 6 not found: no setup, only the zips (winget install JRSoftware.InnoSetup)'
}
Write-Output "All done: $Suite (open AI Suite.exe)"
