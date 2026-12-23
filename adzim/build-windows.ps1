#Requires -Version 7
<#
.SYNOPSIS
  Build the Windows apps of AI Suite, one or all: each app of adzim\apps.json, the launcher (AI Suite.exe), the tools the
  apps share, and the setup.

.DESCRIPTION
  Produces in dist\windows\, and only what was asked for:
    AI Suite\                         one folder: open AI Suite.exe, then Open any app
      AI Suite.exe                    (-Launcher) lists the apps, installs, opens and updates each
      tools\                          (-Tools) uv, Python, Codex and ffmpeg, once for all the apps
      PremiereAI\  VectorAI\  ...     (-Apps) <Name>.exe in each opens it too
    AI-Suite-Setup-<version>.exe      (-Setup) the installer for another PC, a few MB: AI Suite alone. The apps and tools are
                                        installed from AI Suite (Inno Setup 6: winget install JRSoftware.InnoSetup)
    <Name>-windows.zip                (-Zips) one app on its own, with its own tools\ inside
    built\<Name>.json                 what each was built from; publish-apps.ps1 reads it and does not publish it

  publish-apps.ps1 then puts a build where AI Suite finds it. Nothing here publishes anything.

  An app is one entry in adzim\apps.json: its repo beside this one, its crates, its files (adzim\ADDING-AN-APP.md).
  Each app also gets a copy of the whole brain, adzim-agent\brain (SUITE-FORMAT.md, section 2).

  No sign-in goes into the folders: Claude's and ChatGPT's sign-ins live in the PC's user profile, so each PC starts
  signed out, and the script stops if a sign-in file got in. The paths of this PC are kept out of the programs too.

  tools\ has uv.exe, python\, codex.exe and ffmpeg.exe: an app uses its own tools\ when its folder has one, else the
  suite's, beside its folder. Claude Code is installed on the PC itself: the setup looks for it and offers to
  install it (AI Suite.exe --install-claude), and so does the first Claude sign-in.
  Data: %APPDATA%\<Name>. Finished files: %USERPROFILE%\Adzim\<Name>.

  Needs: Rust (rustup, MSVC toolchain: Visual Studio Build Tools with "Desktop development with C++"), git, and the
  repos side by side in one folder (apps.json names them), with adzim-agent: the brain and the Agent panel.

.PARAMETER Apps
  The apps to build, by name.

.PARAMETER Tools
  Fetch the newest tools. Everyone then downloads them again (about 310 MB) once they are published.

.PARAMETER All
  Every app, the launcher and the setup, and the tools if they are not there yet.

.PARAMETER SkipBuild
  Do not run cargo: put together what the last build left in target\.

.PARAMETER Installers
  Also run each built app's own installer script, <repo>\adzim\installer\build-windows.ps1, when it has one, with
  -App <the app's folder> -Tools <the tools> -Out <dist\windows>.

.PARAMETER TestSetup
  With -Setup: a setup under another name and AppId ("AI Suite Test"), to try on a PC that has the real AI Suite.

.EXAMPLE
  pwsh adzim\build-windows.ps1 -Apps PhotoAI
  pwsh adzim\build-windows.ps1 -Launcher -Setup
  pwsh adzim\build-windows.ps1 -All
#>
param(
  [string[]] $Apps = @(),
  [switch] $Launcher,
  [switch] $Setup,
  [switch] $Tools,
  [switch] $All,
  [switch] $SkipBuild,
  [switch] $Zips,
  [switch] $Installers,
  [switch] $TestSetup,
  [string] $Catalog = (Join-Path $PSScriptRoot 'apps.json'),
  [string] $Repos = (Join-Path $PSScriptRoot '..\..'),          # the folder that holds every repo
  [string] $Out = (Join-Path $PSScriptRoot '..\dist\windows'),
  [string] $Suite = (Join-Path $Out 'AI Suite')                 # AI Suite.exe and the app folders
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false   # exit codes are looked at here, with a reason for each
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Repos = (Resolve-Path -LiteralPath $Repos).Path
$AgentRepo = Join-Path $Repos 'adzim-agent'
$Target = 'x86_64-pc-windows-msvc'
New-Item -ItemType Directory -Force -Path $Out, $Suite | Out-Null
$Out = (Resolve-Path -LiteralPath $Out).Path
$Suite = (Resolve-Path -LiteralPath $Suite).Path
$Cache = Join-Path $Root 'dist\aiclient\cache'   # the tools, downloaded once (the folder keeps its old name)
$ToolsCache = Join-Path $Cache 'tools'
$SuiteTools = Join-Path $Suite 'tools'           # one copy for every app
$Stamps = Join-Path $Out 'built'

$known = @((Get-Content -Raw -LiteralPath $Catalog | ConvertFrom-Json).apps)
$Apps = @($Apps | ForEach-Object { $_ -split ',' } | ForEach-Object Trim | Where-Object { $_ })   # "A,B" is one text from another shell
if ($All) { $Apps = @($known.name); $Launcher = $true; $Setup = $true }
$chosen = @(foreach ($n in $Apps) {
    $a = $known | Where-Object name -eq $n
    if (-not $a) { throw "no app '$n' in ${Catalog} (it has $($known.name -join ', '))" }
    $a
  })
if (-not ($chosen -or $Launcher -or $Setup -or $Tools)) { throw 'nothing to build: -Apps <names>, -Launcher, -Setup, -Tools or -All' }

function Invoke-Native([string] $What, [scriptblock] $Block) {
  Write-Host "==> $What"
  & $Block | Out-Host
  if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}
function Write-Utf8([string] $Path, [string] $Text, [bool] $Bom = $false) { [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($Bom)) }

# ---- the tools the apps share (downloaded once into the cache)
function Get-LatestRelease([string] $Repo) {
  $headers = @{ 'User-Agent' = 'adzim-build' }
  if ($env:GITHUB_TOKEN) { $headers.Authorization = "Bearer $env:GITHUB_TOKEN" }
  return Invoke-RestMethod "https://api.github.com/repos/$Repo/releases/latest" -Headers $headers
}
# The newest release's file, in the cache under a name that tells which one it is (its digest, else its release and time):
# some projects give each release's file the same name, and one of them the same tag. It is there only once it is whole.
function Get-ReleaseAsset([string] $Repo, [string] $Pattern) {
  $rel = Get-LatestRelease $Repo
  $asset = $rel.assets | Where-Object { $_.name -match $Pattern } | Select-Object -First 1
  if (-not $asset) { throw "no asset matching '$Pattern' in $Repo $($rel.tag_name)" }
  $sha = if ("$($asset.digest)" -match '^sha256:([0-9a-fA-F]{64})$') { $Matches[1] }
  $time = if ($asset.updated_at -is [datetime]) { $asset.updated_at.ToUniversalTime().ToString('yyyyMMddHHmmss', [cultureinfo]::InvariantCulture) } else { "$($asset.updated_at)" }
  $key = if ($sha) { $sha.Substring(0, 12).ToLowerInvariant() } else { "$($rel.tag_name)-$time" -replace '[^A-Za-z0-9.-]', '' }
  $file = Join-Path $Cache "$key-$($asset.name)"
  $whole = { param($f) (Get-Item -LiteralPath $f).Length -eq $asset.size -and (-not $sha -or (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash -eq $sha) }
  if ((Test-Path -LiteralPath $file) -and (& $whole $file)) { return $file }
  Write-Host "==> download $($asset.name) ($Repo $($rel.tag_name))"
  Invoke-WebRequest $asset.browser_download_url -OutFile "$file.part"
  if (-not (& $whole "$file.part")) { Remove-Item -LiteralPath "$file.part"; throw "$($asset.name) did not arrive whole, or is not the file $Repo published: try again" }
  Move-Item -LiteralPath "$file.part" -Destination $file -Force
  return $file
}
function Expand-Exe([string] $Zip, [string] $Exe, [string] $Into) {
  $tmp = Join-Path $Cache ([IO.Path]::GetFileNameWithoutExtension($Zip))
  if (-not (Test-Path -LiteralPath $tmp)) {
    if (Test-Path -LiteralPath "$tmp.part") { Remove-Item -LiteralPath "$tmp.part" -Recurse -Force }
    Expand-Archive -LiteralPath $Zip -DestinationPath "$tmp.part"
    Move-Item -LiteralPath "$tmp.part" -Destination $tmp
  }
  $found = Get-ChildItem -LiteralPath $tmp -Recurse -File | Where-Object { $_.Name -eq $Exe } | Select-Object -First 1
  if (-not $found) { throw "$Exe not found in $Zip" }
  Copy-Item -LiteralPath $found.FullName -Destination (Join-Path $Into $Exe) -Force
}
# Codex from its full Windows package (codex-package-*.tar.gz), not codex.exe alone: codex.exe runs every MCP tool call
# through codex-code-mode-host.exe, which it looks for beside itself; without it each call fails ("host executable was
# not found") and the ChatGPT brain can do nothing in the app. The sandbox helpers and rg.exe go with it.
function Save-Codex {
  $tgz = Get-ReleaseAsset 'openai/codex' '^codex-package-x86_64-pc-windows-msvc\.tar\.gz$'
  $pkg = Join-Path $Cache 'codex-package'
  if (Test-Path -LiteralPath $pkg) { Remove-Item -LiteralPath $pkg -Recurse -Force }
  New-Item -ItemType Directory -Force -Path $pkg | Out-Null
  Invoke-Native 'unpack Codex' { & (Join-Path $env:WINDIR 'System32\tar.exe') -xzf $tgz -C $pkg }
  foreach ($f in 'bin\codex.exe', 'bin\codex-code-mode-host.exe', 'codex-resources\codex-command-runner.exe',
                 'codex-resources\codex-windows-sandbox-setup.exe', 'codex-path\rg.exe') {
    $src = Join-Path $pkg $f
    if (-not (Test-Path -LiteralPath $src)) { throw "the Codex package $tgz has no $f" }
    Copy-Item -LiteralPath $src -Destination $ToolsCache -Force
  }
}
# Python for the Agent's brains (tools\python): uv's own build, so a new PC has nothing to download before its first message.
# Without the parts no brain uses (Tk, tests, C headers); its licence stays beside it.
function Save-Python {
  $dl = Join-Path $Cache 'python-dl'
  Invoke-Native 'Python 3.12' { & (Join-Path $ToolsCache 'uv.exe') python install 3.12 --install-dir $dl --no-bin --no-registry }
  $from = Get-ChildItem -LiteralPath $dl -Directory -Filter 'cpython-3.12.*-windows-x86_64-none' | Sort-Object { [version]($_.Name -split '-')[1] } | Select-Object -Last 1
  if (-not $from) { throw "uv left no Python 3.12 in $dl" }
  $to = Join-Path $ToolsCache 'python'
  if (Test-Path -LiteralPath $to) { Remove-Item -LiteralPath $to -Recurse -Force }
  Copy-Item -LiteralPath $from.FullName -Destination $to -Recurse
  foreach ($d in 'tcl', 'include', 'libs', 'Scripts', 'Lib\test', 'Lib\idlelib', 'Lib\tkinter', 'Lib\turtledemo', 'Lib\ensurepip', 'Lib\site-packages') {
    $p = Join-Path $to $d; if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
  }
  Get-ChildItem -LiteralPath $to -Recurse -File | Where-Object { $_.Extension -eq '.pdb' -or $_.Name -match '^(tcl|tk|_tkinter|_test)' } | Remove-Item -Force
  Get-ChildItem -LiteralPath $to -Recurse -Directory -Filter '__pycache__' | Remove-Item -Recurse -Force
  Invoke-Native 'Python starts' { & (Join-Path $to 'python.exe') -I -B -c 'import ctypes, hashlib, json, socket, ssl, sqlite3, urllib.request, xml.etree.ElementTree, zipfile' }
}
$cached = Test-Path -LiteralPath (Join-Path $ToolsCache 'codex-code-mode-host.exe')
# an app alone needs none of the tools, but for what is put together with them
$needed = $All -or $Zips -or $Installers -or ($chosen | Where-Object release_notes)
if ($Tools -or ($needed -and -not $cached)) {
  New-Item -ItemType Directory -Force -Path $Cache, $ToolsCache | Out-Null
  Expand-Exe (Get-ReleaseAsset 'astral-sh/uv' '^uv-x86_64-pc-windows-msvc\.zip$') 'uv.exe' $ToolsCache
  Save-Codex
  $ff = Get-ReleaseAsset 'BtbN/FFmpeg-Builds' '^ffmpeg-master-latest-win64-lgpl\.zip$'
  Expand-Exe $ff 'ffmpeg.exe' $ToolsCache
  Expand-Exe $ff 'ffprobe.exe' $ToolsCache
  Save-Python
}
if ($needed -and -not (Test-Path -LiteralPath (Join-Path $ToolsCache 'python\python.exe'))) { Save-Python }
if ($Tools -or ($All -and -not (Test-Path -LiteralPath (Join-Path $SuiteTools 'uv.exe')))) {
  if (Test-Path -LiteralPath $SuiteTools) { Remove-Item -LiteralPath $SuiteTools -Recurse -Force }
  Copy-Item -LiteralPath $ToolsCache -Destination $SuiteTools -Recurse
  & (Join-Path $PSScriptRoot 'publish-apps.ps1') -Suite $Suite -StampTools   # tools\build.json: AI Suite updates the tools too
}

# ---- cargo
# What the programs would otherwise tell of this PC: rustc writes the path of each source file into them (for its panic
# messages), and the linker the .pdb's. A file, not the environment: a path here may hold a space, and the environment
# splits there. Cargo adds these to the flags in a repo's own .cargo\config.toml.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$flags = '-Ctarget-feature=+crt-static',   # no VC++ redistributable needed on the PC
  "--remap-path-prefix=$Repos=src", "--remap-path-prefix=$cargoHome=cargo", '-Clink-arg=/PDBALTPATH:%_PDB%'
$CargoConfig = Join-Path $Out 'cargo-release.toml'
Write-Utf8 $CargoConfig "[target.$Target]`nrustflags = $(ConvertTo-Json -Compress $flags)`n"

# The commit a repo is at, and what in it is not committed
function Get-RepoState([string] $Repo) {
  $commit = git -C $Repo rev-parse HEAD
  if ($LASTEXITCODE -ne 0) { throw "$Repo is no git repo" }
  $dirty = @(git -C $Repo status --porcelain)
  if ($LASTEXITCODE -ne 0) { throw "git status failed in $Repo" }
  return [pscustomobject]@{ commit = $commit.Trim(); dirty = $dirty }
}

# What of a build is not what its commits say: changes that are not committed in the app's repo and in adzim-agent, and
# commits other than those the programs were compiled from ($Agent: '' for AI Suite, which has nothing of adzim-agent)
function Get-Unclean([string] $Repo, [string] $Commit, [string] $Agent) {
  $state = Get-RepoState $Repo
  $state.dirty
  if ($state.commit -ne $Commit) { "the programs are of commit $Commit, and the repo is at $($state.commit)" }
  if (-not $Agent) { return }
  $state = Get-RepoState $AgentRepo
  foreach ($d in $state.dirty) { "adzim-agent: $d" }
  if ($state.commit -ne $Agent) { "adzim-agent: the programs are of commit $Agent, and the repo is at $($state.commit)" }
}

# Builds, and leaves beside the programs what they were built from, for a later -SkipBuild
function Invoke-Build([string] $Repo, [string] $What, [string[]] $Pkgs, $Env, [switch] $NoLauncher) {
  $mark = Join-Path $Repo "target\$Target\release\.ai-suite-built.json"
  if ($SkipBuild) {
    if (Test-Path -LiteralPath $mark) {
      $was = Get-Content -Raw -LiteralPath $mark | ConvertFrom-Json
      if ($was.agent) { return $was }
    }
    return [pscustomobject]@{ commit = (Get-RepoState $Repo).commit; agent = (Get-RepoState $AgentRepo).commit; dirty = @('built before build-windows.ps1 kept a record: build it again without -SkipBuild') }
  }
  if (Test-Path -LiteralPath $mark) { Remove-Item -LiteralPath $mark }
  $commit = (Get-RepoState $Repo).commit
  $agent = (Get-RepoState $AgentRepo).commit
  $check = if ($NoLauncher) { '' } else { $agent }
  $dirty = @(Get-Unclean $Repo $commit $check)
  $old = @{}
  Push-Location $Repo
  try {
    if ($Env) { foreach ($e in $Env.PSObject.Properties) { $old[$e.Name] = [Environment]::GetEnvironmentVariable($e.Name); [Environment]::SetEnvironmentVariable($e.Name, $e.Value) } }
    Invoke-Native 'rustup target' { rustup target add $Target }
    Invoke-Native "cargo build ($What)" { cargo build --release --locked @Pkgs --target $Target --config $CargoConfig }
    if (-not $NoLauncher) {
      Invoke-Native "cargo build ($What launcher)" { cargo build --release --manifest-path adzim\launcher\Cargo.toml --target $Target --config $CargoConfig }
    }
  } finally {
    foreach ($k in $old.Keys) { [Environment]::SetEnvironmentVariable($k, $old[$k]) }
    Pop-Location
  }
  $dirty += @(Get-Unclean $Repo $commit $check)   # again: a compile takes minutes
  $built = [pscustomobject]@{ commit = $commit; agent = $agent; dirty = @($dirty | Select-Object -Unique) }
  Write-Utf8 $mark ($built | ConvertTo-Json)
  return $built
}

function Get-CargoVersion([string] $File) {
  $m = Select-String -LiteralPath $File -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1
  if (-not $m) { throw "no version in $File" }
  return $m.Matches[0].Groups[1].Value
}
function Get-Sha([string] $File) { return (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant() }
# Whether a program tells where the repos are on this PC
function Test-HasPath([string] $File) { return [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($File)).Contains($Repos, 'OrdinalIgnoreCase') }
function Get-Now { return [datetime]::UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", [cultureinfo]::InvariantCulture) }

# built\<Name>.json, for publish-apps.ps1 on this PC only
function Write-Stamp([string] $Name, $From, [string] $Version, [string] $Built) {
  New-Item -ItemType Directory -Force -Path $Stamps | Out-Null
  Write-Utf8 (Join-Path $Stamps "$Name.json") ([ordered]@{ name = $Name; version = $Version; commit = $From.commit; agent = $From.agent; built = $Built; dirty = @($From.dirty)
      exe = Get-Sha (Join-Path $Suite $(if ($Name -eq 'AI Suite') { 'AI Suite.exe' } else { "$Name\$Name.exe" })) } | ConvertTo-Json)
  if ($From.dirty) { Write-Warning "$Name was built with changes that are not committed, so publish-apps.ps1 will not take it" }
}

function Copy-Licences([string] $Repo, [string] $App) {
  foreach ($f in 'NOTICE', 'LICENSE-MIT', 'LICENSE-APACHE') {
    $p = Join-Path $Repo $f; if (Test-Path -LiteralPath $p) { Copy-Item -LiteralPath $p -Destination $App -Force }
  }
  $l = Join-Path $Repo 'licenses'; if (Test-Path -LiteralPath $l) { Copy-Item -LiteralPath $l -Destination $App -Recurse -Force }
}

# The whole brain but its tests: the copy an app falls back on (SUITE-FORMAT.md, section 2)
function Copy-Brain([string] $Adz) {
  $brain = Join-Path $AgentRepo 'brain'
  foreach ($f in 'agent_boot.py', 'brain.json') {
    if (-not (Test-Path -LiteralPath (Join-Path $brain $f) -PathType Leaf)) { throw "no $f in ${brain}: the apps can't start their Agent without it" }
  }
  Get-ChildItem -LiteralPath $brain -Force | Where-Object { $_.Name -notin 'tests', '__pycache__' } | Copy-Item -Destination $Adz -Recurse -Force
  Get-ChildItem -LiteralPath $Adz -Recurse -Force -Directory -Filter '__pycache__' | Remove-Item -Recurse -Force
}

function Save-Zip([string] $Name, [string] $From) {
  $zip = Join-Path $Out "$Name-windows.zip"
  if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip }
  Compress-Archive -Path $From -DestinationPath $zip
  Write-Host "Done: $zip"
}

# One app's zip works on its own, so it has a tools\ inside: put together in a temporary folder, not in the suite
function Save-AppZip([string] $Name, [bool] $Ffmpeg) {
  $stage = Join-Path ([IO.Path]::GetTempPath()) "ai-suite-zip-$PID"
  $app = Join-Path $stage $Name
  try {
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    Copy-Item -LiteralPath (Join-Path $Suite $Name) -Destination $app -Recurse
    New-Item -ItemType Directory -Force -Path (Join-Path $app 'tools') | Out-Null
    $not = if ($Ffmpeg) { @() } else { 'ff*' }
    Copy-Item -Path (Join-Path $ToolsCache '*') -Destination (Join-Path $app 'tools') -Exclude $not -Recurse
    Assert-NoSignIn $app
    Save-Zip $Name $app
  } finally { if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force } }
}

# The app's own logo: adzim\icon.png (256 px) for AI Suite's list and adzim\icon.ico (the same PNG in an .ico) for
# shortcuts. From a PNG, or from the 256 px PNG (type ic08) in the Mac's .icns.
function Save-AppLogo([string] $From, [string] $Adz) {
  if (-not (Test-Path -LiteralPath $From)) { throw "no logo at $From" }
  $b = [IO.File]::ReadAllBytes($From); $png = $null
  if ([IO.Path]::GetExtension($From) -eq '.png') { $png = $b }
  $i = 8
  while (-not $png -and $i + 8 -le $b.Length) {
    $type = [Text.Encoding]::ASCII.GetString($b, $i, 4)
    $len = ([int]$b[$i + 4] -shl 24) -bor ([int]$b[$i + 5] -shl 16) -bor ([int]$b[$i + 6] -shl 8) -bor $b[$i + 7]
    if ($len -le 8) { break }
    if ($type -eq 'ic08') { $png = $b[($i + 8)..($i + $len - 1)] }
    $i += $len
  }
  if (-not $png) { throw "no 256 px image in $From" }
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

# ---- one app: built, put together beside the old one, then swapped with it
function Build-App($A) {
  $name = $A.name
  $repo = Join-Path $Repos $A.repo
  if (-not (Test-Path -LiteralPath (Join-Path $repo 'adzim\launcher\Cargo.toml'))) { throw "${name}: no adzim\launcher in $repo" }
  $cargo = @($A.crates | ForEach-Object { '-p', $_ })
  if ($A.features) { $cargo += '--features', ($A.features -join ',') }
  $from = Invoke-Build $repo $name $cargo $A.env

  $stage = Join-Path $Out "stage\$name"
  if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
  $adz = Join-Path $stage 'adzim'
  New-Item -ItemType Directory -Force -Path $adz | Out-Null
  $unclean = @($from.dirty) + @(Get-Unclean $repo $from.commit $from.agent)
  Copy-Brain $adz   # first: a file of the app's own with the same name wins
  $bin = Join-Path $repo "target\$Target\release"
  Copy-Item -LiteralPath (Join-Path $repo "adzim\launcher\target\$Target\release\$($A.launcher)") -Destination (Join-Path $stage "$name.exe")
  Copy-Item -LiteralPath (Join-Path $bin $A.engine) -Destination $stage
  if ($A.cli) { Copy-Item -LiteralPath (Join-Path $bin $A.cli) -Destination $adz }
  foreach ($f in $A.files) {   # adzim/three/page.html goes to three\page.html
    $to = Join-Path $adz ($f -replace '^adzim/', '')
    New-Item -ItemType Directory -Force -Path (Split-Path $to) | Out-Null
    Copy-Item -LiteralPath (Join-Path $repo $f) -Destination $to -Force
  }
  if ($A.release_notes) {
    Push-Location $repo
    try {
      $notes = & (Join-Path $ToolsCache 'uv.exe') run --quiet --no-project --python 3.12 $A.release_notes
      if ($LASTEXITCODE -eq 0) { Write-Utf8 (Join-Path $adz 'release-notes.json') ($notes -join "`n") } else { Write-Warning "${name}: no release notes" }
    } finally { Pop-Location }
  }
  Copy-Licences $repo $stage
  Save-AppLogo (Join-Path $repo $A.icon) $adz
  if ($A.ico) { Copy-Item -LiteralPath (Join-Path $repo $A.ico) -Destination (Join-Path $adz 'icon.ico') -Force }
  $version = Get-CargoVersion (Join-Path $repo 'Cargo.toml'); $built = Get-Now
  Write-Utf8 (Join-Path $adz 'build.json') ([ordered]@{
      version = $version; commit = $from.commit; branch = 'adzim'; repo = ''; built = $built
      app_name = $name; port = [int] $A.port; engine = $A.engine
    } | ConvertTo-Json -Compress)
  Assert-NoSignIn $stage
  # looked at before and after the files were copied: whatever was edited in between shows in one of the two
  $from.dirty = @($unclean + @(Get-Unclean $repo $from.commit $from.agent) | Select-Object -Unique)

  $app = Join-Path $Suite $name
  if (Test-Path -LiteralPath $app) { Remove-Item -LiteralPath $app -Recurse -Force }
  Move-Item -LiteralPath $stage -Destination $app
  Write-Stamp $name $from $version $built
  Write-Host "Done: $app ($version)"
  if ($Zips) { Save-AppZip $name ([bool] $A.ffmpeg) }
  $own = Join-Path $repo 'adzim\installer\build-windows.ps1'
  if ($Installers) {
    if (Test-Path -LiteralPath $own) { & $own -App $app -Tools $ToolsCache -Out $Out } else { Write-Warning "${name}: no $own" }
  }
}
foreach ($a in $chosen) { Build-App $a }

# ---- AI Suite: one window that installs and opens the apps beside it (apps\aiclient-hub)
$hub = Join-Path $Root 'apps\aiclient-hub'
$version = Get-CargoVersion (Join-Path $hub 'Cargo.toml')
if ($Launcher) {
  $from = Invoke-Build $hub 'AI Suite' @('-p', 'aiclient-hub') -NoLauncher
  Copy-Item -LiteralPath (Join-Path $hub "target\$Target\release\aiclient-hub.exe") -Destination (Join-Path $Suite 'AI Suite.exe') -Force
  Copy-Licences $Root $Suite
  $from.dirty = @(@($from.dirty) + @(Get-Unclean $hub $from.commit '') | Select-Object -Unique)
  Write-Stamp 'AI Suite' $from $version (Get-Now)
  if (Test-HasPath (Join-Path $Suite 'AI Suite.exe')) { Write-Warning 'AI Suite.exe tells the path of the repos on this PC' }
}
if (-not $Setup) { Write-Host "All done: $Suite"; return }

# ---- AI-Suite-Setup-<version>.exe: per user (no admin), AI Suite alone. The apps come from AI Suite (its Install buttons),
# so what an update must not do is touch the app folders, their shortcuts or tools\ that are there already.
$suiteExe = Join-Path $Suite 'AI Suite.exe'
if (-not (Test-Path -LiteralPath $suiteExe)) { throw "no $suiteExe (add -Launcher)" }
# the 3D robot (AI Suite.exe's own icon), for the setup's exe
$ico = (Resolve-Path (Join-Path $hub 'art\robot.ico')).Path
# the wizard's pictures: the robot on the launcher's near-black (the welcome page) and on white (the top of each page),
# each at 100% and 250% so it is sharp on any display scale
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

# ---- the system requirements (adzim\SYSTEM-REQUIREMENTS.md): a page in the setup before it installs
$reqMd = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'SYSTEM-REQUIREMENTS.md'))
$reqTxt = Join-Path $Out 'system-requirements.txt'
$plain = ($reqMd -split "`r?`n" | Where-Object { $_ -notmatch '^\|[-| ]+\|$' } | ForEach-Object {
    ($_ -replace '^#+\s*', '' -replace '\*\*', '' -replace '`', '' -replace '^\|\s*', '' -replace '\s*\|\s*$', '' -replace '\s*\|\s*', ' | ').TrimEnd()
  }) -join "`r`n"
Write-Utf8 $reqTxt "Please check that this PC can run the apps before you install.`r`n`r`n$plain`r`n" $true

# the test setup has its own AppId, name and shortcut folders, so it never meets the AI Suite of this PC
$product, $id, $programs, $desktop = if ($TestSetup) { 'AI Suite Test', '5D0C9B1E-7A44-4B53-9C0F-2F6E8A1D3C70', '{autoprograms}\AI Suite Test', '{autodesktop}\AI Suite Test' }
else { 'AI Suite', 'B7D4E2A9-3C61-4F8E-A0D5-1E9C7F42A6B3', '{autoprograms}', '{autodesktop}' }
$setupName = "$($product -replace ' ', '-')-Setup-$version"
$licences = (Get-ChildItem -LiteralPath $Suite -File | Where-Object Name -in 'NOTICE', 'LICENSE-MIT', 'LICENSE-APACHE' | ForEach-Object {
    "Source: ""$($_.FullName)""; DestDir: ""{app}""; Flags: ignoreversion" }) -join "`r`n"
$year = (Get-Date).Year
$iss = @"
[Setup]
AppId={{$id}
AppName=$product
AppVersion=$version
AppVerName=$product $version
AppPublisher=AI Suite
AppCopyright=Copyright (C) $year AI Suite
VersionInfoVersion=$version
VersionInfoCompany=AI Suite
VersionInfoDescription=$product Setup
VersionInfoProductName=$product
VersionInfoProductVersion=$version
VersionInfoCopyright=Copyright (C) $year AI Suite
WizardStyle=modern
DisableWelcomePage=no
$wizardImages
DefaultDirName={localappdata}\Programs\$product
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=$Out
OutputBaseFilename=$setupName
SetupIconFile=$ico
UninstallDisplayIcon={app}\AI Suite.exe
UninstallDisplayName=$product
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 or later (SYSTEM-REQUIREMENTS.md): on an older Windows the setup says so and stops
MinVersion=10.0
InfoBeforeFile=$reqTxt
CloseApplications=force

[Messages]
WelcomeLabel2=This will install [name/ver] on your computer.%n%nThe apps are not in this setup: open AI Suite and click Install on each app you want.%n%nApps, settings and projects that are already on this PC stay as they are.
ConfirmUninstall=Remove %1, the apps installed in it and their tools?%n%nYour projects, finished files and settings are kept.
UninstalledAll=%1 was removed from your computer. Your projects, finished files and settings were kept.%n%nFiles of yours that were inside an app's own folder are now in the folder Adzim, in your user folder.

[Files]
Source: "$suiteExe"; DestDir: "{app}"; Flags: ignoreversion
$licences

[InstallDelete]
; the suite's old name (AILauncher, up to 0.21.1): an update leaves one program and one set of shortcuts
Type: files; Name: "{app}\AILauncher.exe"
Type: files; Name: "$programs\AILauncher.lnk"
Type: files; Name: "$desktop\AILauncher.lnk"

[Tasks]
Name: "desktopicon"; Description: "AI Suite on the desktop"; GroupDescription: "Shortcuts:"
; only on a PC that has none (Codex, the ChatGPT side, comes from its Install button in AI Suite, or with the first app)
Name: "claude"; Description: "Install Claude Code, which this PC does not have (downloads about 330 MB)"; GroupDescription: "For the Agent with Claude:"; Check: not HasClaude

[Icons]
Name: "$programs\AI Suite"; Filename: "{app}\AI Suite.exe"; WorkingDir: "{app}"
Name: "$desktop\AI Suite"; Filename: "{app}\AI Suite.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
; not fatal: without the internet the setup still finishes, and the first Claude sign-in installs it
Filename: "{app}\AI Suite.exe"; Parameters: "--install-claude"; StatusMsg: "Installing Claude Code (about 330 MB)..."; Tasks: claude; Flags: waituntilterminated
; through Explorer, not started by Setup itself: what Setup starts keeps Setup's RedirectionGuard (on this Windows, despite
; Inno's help), and an app opened from that AI Suite can't start its assistant (uv can't follow its own Python link)
Filename: "{win}\explorer.exe"; Parameters: """{app}\AI Suite.exe"""; Description: "Open AI Suite"; Flags: nowait postinstall skipifsilent

[Code]
{ Claude Code as the apps look for it: where its own installer puts it, or on the PATH (npm's claude.cmd does not count) }
function HasClaude: Boolean;
begin
  Result := FileExists(ExpandConstant('{%USERPROFILE}\.local\bin\claude.exe')) or (FileSearch('claude.exe', GetEnv('PATH')) <> '');
end;

{ AI Suite's own update runs this setup with /REOPEN=<its folder> (run_setup in update.rs) and closes: open it again at the
  end, also when nothing could be installed. Through Explorer, for the reason given above. }
procedure DeinitializeSetup;
var
  Exe: String;
  Code: Integer;
begin
  Exe := ExpandConstant('{param:REOPEN|}');
  if Exe = '' then Exit;
  Exe := AddBackslash(Exe) + 'AI Suite.exe';
  if FileExists(Exe) then Exec(ExpandConstant('{win}\explorer.exe'), '"' + Exe + '"', '', SW_SHOWNORMAL, ewNoWait, Code);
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
  if FileExists(ExpandConstant('{app}\tools\codex.exe')) then
    Codex := 'Codex (ChatGPT): already in AI Suite'
  else if HasCodex then
    Codex := 'Codex (ChatGPT): found on this PC; the apps use the one that AI Suite installs'
  else
    Codex := 'Codex (ChatGPT): not on this PC, install it in AI Suite with one click';
  Result := 'The Agent:' + NewLine + Space + Claude + NewLine + Space + Codex + NewLine + NewLine;
  if MemoDirInfo <> '' then Result := Result + MemoDirInfo + NewLine + NewLine;
  if MemoTasksInfo <> '' then Result := Result + MemoTasksInfo;
end;

{ ---- uninstall: what AI Suite itself put in its folder, which the uninstaller has no list of. Only folders directly in the
  AI Suite folder that are an app's (they hold adzim\build.json), the shared tools (uv.exe and build.json) and .updates. A link is left alone, and
  DelTree does not go through one either. Projects and settings are elsewhere (the user's own folders). }
function IsOurs(Dir, Name: String): Boolean;
begin
  Result := (CompareText(Name, '.updates') = 0) or FileExists(Dir + '\adzim\build.json')
    or ((CompareText(Name, 'tools') = 0) and FileExists(Dir + '\uv.exe') and FileExists(Dir + '\build.json'));
end;

{ an app's shortcuts: those whose program is in the folder that goes }
procedure RemoveShortcuts(Place, Dir: String);
var
  Rec: TFindRec;
  Shell: Variant;
  Lnk, Prog: String;
begin
  if not FindFirst(Place + '\*.lnk', Rec) then Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    repeat
      Lnk := Place + '\' + Rec.Name;
      Prog := Shell.CreateShortcut(Lnk).TargetPath;
      if Pos(Lowercase(Dir) + '\', Lowercase(Prog)) = 1 then DeleteFile(Lnk);
    until not FindNext(Rec);
  except
    Log('Shortcuts in ' + Place + ' could not be read: ' + GetExceptionMessage);
  end;
  FindClose(Rec);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Rec: TFindRec;
  Found: TStringList;
  I: Integer;
  Code: Integer;
  Exe, Dir, Left: String;
begin
  if Step <> usUninstall then Exit;
  { AI Suite removes the apps itself: it first moves the user's own files out of their folders. If it cannot (an app is
    open), nothing is removed at all: what follows deletes whole folders. }
  Exe := ExpandConstant('{app}\AI Suite.exe');
  if FileExists(Exe) and not (Exec(Exe, '--uninstall-all', ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0)) then
  begin
    Log('AI Suite could not remove the apps (' + IntToStr(Code) + ')');
    if not UninstallSilent then
      MsgBox('An app could not be removed, so nothing was changed. Close all the apps and AI Suite, then try again.', mbError, MB_OK);
    Abort;
  end;
  Found := TStringList.Create;
  try
    if FindFirst(ExpandConstant('{app}\*'), Rec) then
    try
      repeat
        Dir := ExpandConstant('{app}\') + Rec.Name;
        if (Rec.Name <> '.') and (Rec.Name <> '..') and (Rec.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0)
          and (Rec.Attributes and `$400 = 0) and IsOurs(Dir, Rec.Name) then Found.Add(Dir);
      until not FindNext(Rec);
    finally
      FindClose(Rec);
    end;
    for I := 0 to Found.Count - 1 do
    begin
      RemoveShortcuts(ExpandConstant('$programs'), Found[I]);
      RemoveShortcuts(ExpandConstant('$desktop'), Found[I]);
      Log('Removing ' + Found[I]);
      if not DelTree(Found[I], True, True, True) then Left := Left + #13#10 + Found[I];
    end;
  finally
    Found.Free;
  end;
  if (Left <> '') and not UninstallSilent then
    MsgBox('Some files are in use and stay on this PC. Close the apps, then delete:' + #13#10 + Left, mbInformation, MB_OK);
end;
"@
$issFile = Join-Path $Out "$($product -replace ' ', '-').iss"
Write-Utf8 $issFile $iss $true
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 not found, so no setup (winget install JRSoftware.InnoSetup)' }
Invoke-Native 'installer (Inno Setup)' { & $iscc /Q $issFile }
$file = Join-Path $Out "$setupName.exe"
Write-Host ('Done: {0} ({1:N1} MB)' -f $file, ((Get-Item -LiteralPath $file).Length / 1MB))
if (-not $TestSetup) {   # which AI Suite.exe is in this setup, for publish-apps.ps1
  $stampFile = Join-Path $Stamps 'AI Suite.json'
  $stamp = if (Test-Path -LiteralPath $stampFile) { Get-Content -Raw -LiteralPath $stampFile | ConvertFrom-Json -AsHashtable }
  if ($stamp -and $stamp.version -eq $version -and $stamp.exe -eq (Get-Sha $suiteExe)) {
    $stamp.setup = Get-Sha $file
    Write-Utf8 $stampFile ($stamp | ConvertTo-Json)
  } else { Write-Warning "AI Suite.exe is not the one -Launcher built for $version, so publish-apps.ps1 will not take this setup" }
}
Write-Host "All done: $Suite"
