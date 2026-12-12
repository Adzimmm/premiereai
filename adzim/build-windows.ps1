#Requires -Version 7
<#
.SYNOPSIS
  Build the editor's own Windows apps: PremiereAI (this repo), VectorAI
  (vektorkraf-adzim), WordAI (wordkraf-adzim), EffectAI (effectkraf-adzim) and GridAI (gridkraf-adzim), each a folder
  and a zip to copy to a PC.

.DESCRIPTION
  Produces in dist\windows\:
    AILauncher\                         one folder to copy: open AILauncher.exe, then Open any app
      AILauncher.exe                    lists the apps beside it, opens each, and signs out of Claude and ChatGPT
      PremiereAI\  VectorAI\  WordAI\  EffectAI\  GridAI\   each still runs on its own too: <Name>.exe in its folder
    AILauncher-windows.zip              all of it
    AILauncher-Setup-<version>.exe      the installer for another PC: tick the apps to install (Inno Setup 6:
                                        winget install JRSoftware.InnoSetup; without it, only the zips)
    PremiereAI-windows.zip  VectorAI-windows.zip  WordAI-windows.zip  EffectAI-windows.zip  GridAI-windows.zip

  No sign-in goes into the zips: Claude's and ChatGPT's sign-ins live in the PC's user profile, so each PC starts
  signed out, and the script stops if a sign-in file got into the folder.

  Each app has the Agent panel with both brains (Claude and ChatGPT), as on the Mac. Its tools\ has uv.exe (Python
  comes on the first start), codex.exe and (PremiereAI, EffectAI) ffmpeg.exe; Claude Code is installed on the PC itself:
    irm https://claude.ai/install.ps1 | iex
  Data: %APPDATA%\<Name>. Finished files: %USERPROFILE%\Adzim\<Name>.

  Needs: Rust (rustup, MSVC toolchain: Visual Studio Build Tools with "Desktop development with C++"), git, and the
  six repos side by side (Developer\filmcraft-adzim, Developer\vektorkraf-adzim, Developer\wordkraf-adzim,
  Developer\effectkraf-adzim, Developer\gridkraf-adzim, and Developer\adzim-agent: the Agent panel and brain VectorAI,
  WordAI, EffectAI and GridAI share).

.EXAMPLE
  pwsh adzim\build-windows.ps1
  pwsh adzim\build-windows.ps1 -Apps WordAI -SkipBuild
#>
param(
  [string[]] $Apps = @('PremiereAI', 'VectorAI', 'WordAI', 'EffectAI', 'GridAI'),
  [string] $VectorRepo = (Join-Path $PSScriptRoot '..\..\vektorkraf-adzim'),
  [string] $WordRepo = (Join-Path $PSScriptRoot '..\..\wordkraf-adzim'),
  [string] $EffectRepo = (Join-Path $PSScriptRoot '..\..\effectkraf-adzim'),
  [string] $GridRepo = (Join-Path $PSScriptRoot '..\..\gridkraf-adzim'),
  [string] $AgentRepo = (Join-Path $PSScriptRoot '..\..\adzim-agent'),
  [switch] $SkipBuild,
  [switch] $SkipTools
)
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Target = 'x86_64-pc-windows-msvc'
$Out = Join-Path $Root 'dist\windows'
$Suite = Join-Path $Out 'AILauncher'   # AILauncher.exe and the app folders
$Cache = Join-Path $Root 'dist\aiclient\cache'   # the tools, downloaded once (the folder keeps its old name)
$Tools = Join-Path $Cache 'tools'

function Invoke-Native([string] $What, [scriptblock] $Block) {
  Write-Output "==> $What"
  & $Block
  if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}

# ---- the tools the apps carry (downloaded once into the cache)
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
if (-not $SkipTools -or -not (Test-Path -LiteralPath (Join-Path $Tools 'codex-code-mode-host.exe'))) {
  New-Item -ItemType Directory -Force -Path $Cache, $Tools | Out-Null
  Expand-Exe (Get-ReleaseAsset 'astral-sh/uv' '^uv-x86_64-pc-windows-msvc\.zip$' $Cache) 'uv.exe' $Tools
  Save-Codex
  $ff = Get-ReleaseAsset 'BtbN/FFmpeg-Builds' '^ffmpeg-master-latest-win64-lgpl\.zip$' $Cache
  Expand-Exe $ff 'ffmpeg.exe' $Tools
  Expand-Exe $ff 'ffprobe.exe' $Tools
}
New-Item -ItemType Directory -Force -Path $Out, $Suite | Out-Null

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

# A fresh <Suite>\<Name>\ with adzim\ and tools\
function New-AppDir([string] $Name) {
  $app = Join-Path $Suite $Name
  if (Test-Path -LiteralPath $app) { Remove-Item -LiteralPath $app -Recurse -Force }
  New-Item -ItemType Directory -Force -Path (Join-Path $app 'adzim'), (Join-Path $app 'tools') | Out-Null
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

function Save-Zip([string] $Name, [string] $From = (Join-Path $Suite $Name)) {
  $zip = Join-Path $Out "$Name-windows.zip"
  if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip }
  Compress-Archive -Path $From -DestinationPath $zip
  Write-Output "Done: $zip"
}

# The app's own logo from its Mac .icns (the 256 px PNG, type ic08): adzim\icon.png for AILauncher's list, and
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
  Copy-Item -Path (Join-Path $Tools '*') -Destination (Join-Path $app 'tools')
  foreach ($f in 'adzim_otak.py', 'whisper_worker.py', 'studio_mcp.py', 'mcp_videokraf.py', 'ADZIM.md', 'STUDIO.md') {
    Copy-Item -LiteralPath (Join-Path $Root "adzim\$f") -Destination $adz
  }
  Copy-Item -LiteralPath (Join-Path $AgentRepo 'brain\agent_jobs.py') -Destination $adz   # long jobs: progress and "continue" (shared)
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
  Save-Zip 'PremiereAI'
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
  Copy-Item -Path (Join-Path $Tools '*') -Destination (Join-Path $app 'tools') -Exclude 'ff*'
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\VEKTORKRAF.md') -Destination $adz
  Copy-Licences $repo $app
  Save-AppLogo (Join-Path $repo 'adzim\brand\VectorAI.icns') $adz
  Write-Build $repo $adz 'VectorAI' 7994 'vectorcraft.exe'
  Save-Zip 'VectorAI'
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
  Copy-Item -Path (Join-Path $Tools '*') -Destination (Join-Path $app 'tools') -Exclude 'ff*'
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\WORDAI.md') -Destination $adz
  Copy-Licences $repo $app
  Save-AppLogo (Join-Path $repo 'adzim\brand\WordAI.icns') $adz
  Write-Build $repo $adz 'WordAI' 0 'wordcraft.exe'
  Save-Zip 'WordAI'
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
  Copy-Item -Path (Join-Path $Tools '*') -Destination (Join-Path $app 'tools')
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\EFFECTAI.md') -Destination $adz
  Copy-Licences $repo $app
  # its logo is a PNG (drawn on Windows), and the .ico beside it
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\brand\EffectAI-256.png') -Destination (Join-Path $adz 'icon.png')
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\brand\EffectAI.ico') -Destination (Join-Path $adz 'icon.ico')
  Write-Build $repo $adz 'EffectAI' 0 'effectcraft.exe'
  Save-Zip 'EffectAI'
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
  Copy-Item -Path (Join-Path $Tools '*') -Destination (Join-Path $app 'tools') -Exclude 'ff*'
  foreach ($f in 'kraf_otak.py', 'agent_jobs.py') { Copy-Item -LiteralPath (Join-Path $AgentRepo "brain\$f") -Destination $adz }   # the shared brain
  Copy-Item -LiteralPath (Join-Path $repo 'adzim\GRIDAI.md') -Destination $adz
  Copy-Licences $repo $app
  Save-AppLogo (Join-Path $repo 'adzim\brand\GridAI.icns') $adz
  Write-Build $repo $adz 'GridAI' 0 'gridcraft.exe'
  Save-Zip 'GridAI'
}

# ---- AILauncher: one window that opens any of the apps beside it (apps\aiclient-hub)
if (-not $SkipBuild) { Invoke-Build $Root 'AILauncher' @('-p', 'aiclient-hub') -NoLauncher }
Copy-Item -LiteralPath (Join-Path $Root "target\$Target\release\aiclient-hub.exe") -Destination (Join-Path $Suite 'AILauncher.exe') -Force
Copy-Licences $Root $Suite
Assert-NoSignIn $Suite
Save-Zip 'AILauncher' $Suite

# ---- AILauncher-Setup-<version>.exe: per user (no admin), a tick box for each app; AILauncher itself always goes in
$version = (Select-String -Path (Join-Path $Root 'Cargo.toml') -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$present = @('PremiereAI', 'VectorAI', 'WordAI', 'EffectAI', 'GridAI') | Where-Object { Test-Path -LiteralPath (Join-Path $Suite "$_\$_.exe") }
$components = ($present | ForEach-Object { "Name: ""$($_.ToLower())""; Description: ""$_""; Types: full custom" }) -join "`r`n"
$files = (@("Source: ""$Suite\AILauncher.exe""; DestDir: ""{app}""; Flags: ignoreversion",
    "Source: ""$Suite\*""; Excludes: ""\PremiereAI,\VectorAI,\WordAI,\EffectAI,\GridAI,AILauncher.exe""; DestDir: ""{app}""; Flags: recursesubdirs ignoreversion") +
  ($present | ForEach-Object { "Source: ""$Suite\$_\*""; DestDir: ""{app}\$_""; Components: $($_.ToLower()); Flags: recursesubdirs ignoreversion" })) -join "`r`n"
$icons = (@("Name: ""{autoprograms}\AILauncher""; Filename: ""{app}\AILauncher.exe""; WorkingDir: ""{app}""",
    "Name: ""{autodesktop}\AILauncher""; Filename: ""{app}\AILauncher.exe""; WorkingDir: ""{app}""; Tasks: desktopicon") +
  ($present | ForEach-Object {
      $logo = if (Test-Path -LiteralPath (Join-Path $Suite "$_\adzim\icon.ico")) { "; IconFilename: ""{app}\$_\adzim\icon.ico""" } else { '' }
      "Name: ""{autoprograms}\$_""; Filename: ""{app}\$_\$_.exe""; WorkingDir: ""{app}\$_""$logo; Components: $($_.ToLower())"
    })) -join "`r`n"
# an app unticked on a later install (a change of mind) is taken away, so AILauncher no longer lists it
$removes = ($present | ForEach-Object { "Type: filesandordirs; Name: ""{app}\$_""; Check: not WizardIsComponentSelected('$($_.ToLower())')" }) -join "`r`n"
# the robot icon build.rs drew for AILauncher.exe, for the setup's own exe
$ico = Get-ChildItem -LiteralPath (Join-Path $Root "target\$Target\release\build") -Recurse -Filter 'ailauncher.ico' -ErrorAction SilentlyContinue |
  Sort-Object LastWriteTime | Select-Object -Last 1 -ExpandProperty FullName
$setupIcon = if ($ico) { "SetupIconFile=$ico" } else { '' }
# the wizard's pictures: the robot on the launcher's dark purple (the welcome page) and on white (the top of each page),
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
        [Drawing.Color]::FromArgb(0x3d, 0x20, 0x46), [Drawing.Color]::FromArgb(0x1b, 0x1a, 0x21))
      $g.FillRectangle($top, 0, 0, $W, $H)
      $s = [int]($W * 0.52); $g.DrawImage($robot, [int](($W - $s) / 2), [int]($H * 0.30), $s, $s)
      $font = [Drawing.Font]::new('Segoe UI Semibold', [float]($W * 0.105), [Drawing.GraphicsUnit]::Pixel)
      $fmt = [Drawing.StringFormat]::new(); $fmt.Alignment = 'Center'
      $g.DrawString('AILauncher', $font, [Drawing.Brushes]::White, [Drawing.RectangleF]::new(0, [float]($H * 0.30 + $s + $W * 0.06), $W, $W * 0.2), $fmt)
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
# AILauncher $version

One installer for the editor's apps: tick the ones you want, then open AILauncher.

$($appLines -join "`n")

**Install:** download ``AILauncher-Setup-$version.exe`` below and run it. Windows may warn that the publisher is unknown: choose
**More info**, then **Run anyway**.

$reqMd
"@
[IO.File]::WriteAllText((Join-Path $Out 'RELEASE-NOTES.md'), $notes.Replace("`r`n", "`n"), [Text.UTF8Encoding]::new($false))

$year = (Get-Date).Year
$iss = @"
[Setup]
AppId={{B7D4E2A9-3C61-4F8E-A0D5-1E9C7F42A6B3}
AppName=AILauncher
AppVersion=$version
AppVerName=AILauncher $version
AppPublisher=Adzim
AppCopyright=Copyright (C) $year Adzim
VersionInfoVersion=$version
VersionInfoCompany=Adzim
VersionInfoDescription=AILauncher Setup
VersionInfoProductName=AILauncher
VersionInfoProductVersion=$version
VersionInfoCopyright=Copyright (C) $year Adzim
WizardStyle=modern
DisableWelcomePage=no
$wizardImages
DefaultDirName={localappdata}\Programs\AILauncher
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=$Out
OutputBaseFilename=AILauncher-Setup-$version
$setupIcon
UninstallDisplayIcon={app}\AILauncher.exe
UninstallDisplayName=AILauncher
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
$removes

[Tasks]
Name: "desktopicon"; Description: "AILauncher on the desktop"; GroupDescription: "Shortcuts:"

[Icons]
$icons

[Run]
; through Explorer, not started by Setup itself: what Setup starts keeps Setup's RedirectionGuard (on this Windows, despite
; Inno's help), and an app opened from that AILauncher can't start its assistant (uv can't follow its own Python link)
Filename: "{win}\explorer.exe"; Parameters: """{app}\AILauncher.exe"""; Description: "Open AILauncher"; Flags: nowait postinstall skipifsilent
"@
$issFile = Join-Path $Out 'AILauncher.iss'
[IO.File]::WriteAllText($issFile, $iss, [Text.UTF8Encoding]::new($true))
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) {
  Invoke-Native 'installer (Inno Setup)' { & $iscc /Q $issFile }
  Write-Output "Done: $(Join-Path $Out "AILauncher-Setup-$version.exe")"
} else {
  Write-Warning 'Inno Setup 6 not found: no setup, only the zips (winget install JRSoftware.InnoSetup)'
}
Write-Output "All done: $Suite (open AILauncher.exe)"
