#Requires -Version 7
<#
.SYNOPSIS
  Build the editor's own Windows apps (not the AiClient client builds): PremiereAI (this repo), VectorAI
  (vektorkraf-adzim) and WordAI (wordkraf-adzim), each a folder and a zip to copy to a PC.

.DESCRIPTION
  Produces in dist\windows\:
    PremiereAI\  VectorAI\  WordAI\     ready to run: open <Name>.exe in each folder
    PremiereAI-windows.zip  VectorAI-windows.zip  WordAI-windows.zip

  Each app has the Agent panel with both brains (Claude and ChatGPT), as on the Mac. Its tools\ has uv.exe (Python
  comes on the first start), codex.exe and (PremiereAI) ffmpeg.exe; Claude Code is installed on the PC itself:
    irm https://claude.ai/install.ps1 | iex
  Data: %APPDATA%\<Name>. Finished files: %USERPROFILE%\Adzim\<Name>.

  Needs: Rust (rustup, MSVC toolchain: Visual Studio Build Tools with "Desktop development with C++"), git, and the
  three repos side by side (Developer\filmcraft-adzim, Developer\vektorkraf-adzim, Developer\wordkraf-adzim).

.EXAMPLE
  pwsh adzim\build-windows.ps1
  pwsh adzim\build-windows.ps1 -Apps WordAI -SkipBuild
#>
param(
  [string[]] $Apps = @('PremiereAI', 'VectorAI', 'WordAI'),
  [string] $VectorRepo = (Join-Path $PSScriptRoot '..\..\vektorkraf-adzim'),
  [string] $WordRepo = (Join-Path $PSScriptRoot '..\..\wordkraf-adzim'),
  [switch] $SkipBuild,
  [switch] $SkipTools
)
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Target = 'x86_64-pc-windows-msvc'
$Out = Join-Path $Root 'dist\windows'
$Cache = Join-Path $Root 'dist\aiclient\cache'   # shared with build-client.ps1: the tools are downloaded once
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
if (-not $SkipTools -or -not (Test-Path -LiteralPath (Join-Path $Tools 'codex.exe'))) {
  New-Item -ItemType Directory -Force -Path $Cache, $Tools | Out-Null
  Expand-Exe (Get-ReleaseAsset 'astral-sh/uv' '^uv-x86_64-pc-windows-msvc\.zip$' $Cache) 'uv.exe' $Tools
  $cx = Get-ReleaseAsset 'openai/codex' '^codex-x86_64-pc-windows-msvc(\.exe)?(\.zip)?$' $Cache
  if ($cx -like '*.zip') {
    $tmp = Join-Path $Cache 'codex'; if (-not (Test-Path $tmp)) { Expand-Archive -LiteralPath $cx -DestinationPath $tmp }
    $exe = Get-ChildItem -LiteralPath $tmp -Recurse -File -Filter '*.exe' | Where-Object { $_.Name -like 'codex*' } | Select-Object -First 1
    Copy-Item -LiteralPath $exe.FullName -Destination (Join-Path $Tools 'codex.exe') -Force
  } else { Copy-Item -LiteralPath $cx -Destination (Join-Path $Tools 'codex.exe') -Force }
  $ff = Get-ReleaseAsset 'BtbN/FFmpeg-Builds' '^ffmpeg-master-latest-win64-lgpl\.zip$' $Cache
  Expand-Exe $ff 'ffmpeg.exe' $Tools
  Expand-Exe $ff 'ffprobe.exe' $Tools
}
New-Item -ItemType Directory -Force -Path $Out | Out-Null

# Builds `cargo build` for this target with a static CRT (no VC++ redistributable needed on the PC)
function Invoke-Build([string] $Repo, [string] $What, [string[]] $Pkgs) {
  Push-Location $Repo
  try {
    Invoke-Native 'rustup target' { rustup target add $Target }
    $flagVar = 'CARGO_TARGET_' + ($Target.ToUpper() -replace '-', '_') + '_RUSTFLAGS'
    $old = [Environment]::GetEnvironmentVariable($flagVar)
    [Environment]::SetEnvironmentVariable($flagVar, '-C target-feature=+crt-static')
    try {
      Invoke-Native "cargo build ($What)" { cargo build --release --locked @Pkgs --target $Target }
      Invoke-Native "cargo build ($What launcher)" { cargo build --release --manifest-path adzim\launcher\Cargo.toml --target $Target }
    } finally { [Environment]::SetEnvironmentVariable($flagVar, $old) }
  } finally { Pop-Location }
}

# A fresh <Out>\<Name>\ with adzim\ and tools\
function New-AppDir([string] $Name) {
  $app = Join-Path $Out $Name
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
    client = $false; app_name = $Name; port = $Port; engine = $Engine
  }
  [IO.File]::WriteAllText((Join-Path $Dir 'build.json'), ($b | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))
}

function Copy-Licences([string] $Repo, [string] $App) {
  foreach ($f in 'NOTICE', 'LICENSE-MIT', 'LICENSE-APACHE') {
    $p = Join-Path $Repo $f; if (Test-Path -LiteralPath $p) { Copy-Item -LiteralPath $p -Destination $App }
  }
  $l = Join-Path $Repo 'licenses'; if (Test-Path -LiteralPath $l) { Copy-Item -LiteralPath $l -Destination $App -Recurse }
}

function Save-Zip([string] $Name) {
  $zip = Join-Path $Out "$Name-windows.zip"
  if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip }
  Compress-Archive -Path (Join-Path $Out $Name) -DestinationPath $zip
  Write-Output "Done: $zip"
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
  $th = Join-Path $adz 'three'; New-Item -ItemType Directory -Force -Path $th | Out-Null
  foreach ($f in 'package.json', 'page.html', 'lib.js', 'render.mjs') { Copy-Item -LiteralPath (Join-Path $Root "adzim\three\$f") -Destination $th }
  Push-Location $Root
  try {
    $notes = & (Join-Path $Tools 'uv.exe') run --quiet --no-project --python 3.12 adzim\release_notes.py
    if ($LASTEXITCODE -eq 0) { [IO.File]::WriteAllText((Join-Path $adz 'release-notes.json'), ($notes -join "`n"), [Text.UTF8Encoding]::new($false)) }
  } finally { Pop-Location }
  Copy-Licences $Root $app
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
  foreach ($f in 'kraf_otak.py', 'VEKTORKRAF.md') { Copy-Item -LiteralPath (Join-Path $repo "adzim\$f") -Destination $adz }
  Copy-Licences $repo $app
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
  foreach ($f in 'kraf_otak.py', 'WORDAI.md') { Copy-Item -LiteralPath (Join-Path $repo "adzim\$f") -Destination $adz }
  Copy-Licences $repo $app
  Write-Build $repo $adz 'WordAI' 0 'wordcraft.exe'
  Save-Zip 'WordAI'
}
Write-Output "All done: $Out"
