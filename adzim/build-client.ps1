#Requires -Version 7
<#
.SYNOPSIS
  Build AiClient for Windows: "PremiereAI (Client)" (this repo) and "VectorAI (Client)" (the vektorkraf-adzim repo),
  ChatGPT only, in one installer for clients.

.DESCRIPTION
  Produces in dist\aiclient\:
    AiClient\                       the two apps, ready to run (each: launcher exe, engine, adzim\, tools\)
    AiClient-<version>.zip          the same, zipped
    AiClient-Setup-<version>.exe    a per-user installer (Inno Setup 6), no admin rights, Start menu shortcuts
    latest.json                     for the public release repo (Adzimmm/aiclient-releases): the apps' update check

  Each app gets its own tools\ (codex.exe, uv.exe, ffmpeg.exe, downloaded from their GitHub releases), so a client
  needs nothing installed. Python comes on the first start (uv downloads it). Each client signs in to their own
  ChatGPT account with the app's "Log in" button.

  Needs: Rust (MSVC toolchain), git, and Inno Setup 6 (winget install JRSoftware.InnoSetup) for the installer.

.EXAMPLE
  pwsh adzim\build-client.ps1 -Version 1.0
  pwsh adzim\build-client.ps1 -Version 1.1 -Notes "Faster export" -SkipBuild
#>
param(
  [Parameter(Mandatory)] [string] $Version,
  [string] $Notes = '',
  # the VectorAI fork; its adzim\build-client-part.ps1 stages "VectorAI (Client)" (skipped with a warning if missing)
  [string] $VectorRepo = (Join-Path $PSScriptRoot '..\..\vektorkraf-adzim'),
  [switch] $SkipBuild,
  [switch] $SkipTools
)
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Name = 'PremiereAI (Client)'
$Target = 'x86_64-pc-windows-msvc'
$Out = Join-Path $Root 'dist\aiclient'
$Stage = Join-Path $Out 'AiClient'
$App = Join-Path $Stage $Name
$Cache = Join-Path $Out 'cache'
$UpdateUrl = 'https://raw.githubusercontent.com/Adzimmm/aiclient-releases/main/latest.json'
$ReleasePage = 'https://github.com/Adzimmm/aiclient-releases/releases/latest'

function Invoke-Native([string] $What, [scriptblock] $Block) {
  Write-Output "==> $What"
  & $Block
  if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}

# ---- build
if (-not $SkipBuild) {
  Push-Location $Root
  try {
    Invoke-Native 'rustup target' { rustup target add $Target }
    # Static CRT: clients need no VC++ redistributable (as packaging\windows\package.ps1 does), for this target only
    $flagVar = 'CARGO_TARGET_' + ($Target.ToUpper() -replace '-', '_') + '_RUSTFLAGS'
    $oldFlags = [Environment]::GetEnvironmentVariable($flagVar)
    [Environment]::SetEnvironmentVariable($flagVar, '-C target-feature=+crt-static')
    try {
      Invoke-Native 'cargo build (PremiereAI)' { cargo build --release --locked -p filmcraft -p filmcraft-cli -p aiclient-hub --target $Target }
      Invoke-Native 'cargo build (launcher)' { cargo build --release --manifest-path adzim\launcher\Cargo.toml --target $Target }
    } finally { [Environment]::SetEnvironmentVariable($flagVar, $oldFlags) }
  } finally { Pop-Location }
}
$Bin = Join-Path $Root "target\$Target\release"
$Launcher = Join-Path $Root "adzim\launcher\target\$Target\release\aiclient-launcher.exe"
foreach ($f in @((Join-Path $Bin 'filmcraft.exe'), (Join-Path $Bin 'filmcraft-cli.exe'), (Join-Path $Bin 'aiclient-hub.exe'), $Launcher)) {
  if (-not (Test-Path -LiteralPath $f)) { throw "missing $f (build first, without -SkipBuild)" }
}

# ---- the tools every app carries (downloaded once into the cache)
function Get-ReleaseAsset([string] $Repo, [string] $Pattern, [string] $Into) {
  # GitHub's API allows few anonymous calls from shared runners: use the token when there is one (GitHub Actions)
  $headers = @{ 'User-Agent' = 'aiclient-build' }
  if ($env:GITHUB_TOKEN) { $headers.Authorization = "Bearer $env:GITHUB_TOKEN" }
  $rel = Invoke-RestMethod "https://api.github.com/repos/$Repo/releases/latest" -Headers $headers
  $asset = $rel.assets | Where-Object { $_.name -match $Pattern } | Select-Object -First 1
  if (-not $asset) { throw "no asset matching '$Pattern' in $Repo $($rel.tag_name)" }
  $file = Join-Path $Into $asset.name
  if (-not (Test-Path -LiteralPath $file)) {
    Write-Host "==> download $($asset.name) ($Repo $($rel.tag_name))"   # not Write-Output: that would join the return value
    Invoke-WebRequest $asset.browser_download_url -OutFile $file
  }
  return $file
}
function Expand-Exe([string] $Zip, [string] $Exe, [string] $Into) {
  $tmp = Join-Path $Cache ([IO.Path]::GetFileNameWithoutExtension($Zip))
  if (-not (Test-Path -LiteralPath $tmp)) { Expand-Archive -LiteralPath $Zip -DestinationPath $tmp }
  $found = Get-ChildItem -LiteralPath $tmp -Recurse -File | Where-Object { $_.Name -eq $Exe } | Select-Object -First 1
  if (-not $found) { throw "$Exe not found in $Zip" }
  Copy-Item -LiteralPath $found.FullName -Destination (Join-Path $Into $Exe)
}
$Tools = Join-Path $Cache 'tools'
if (-not $SkipTools -or -not (Test-Path -LiteralPath (Join-Path $Tools 'codex.exe'))) {
  New-Item -ItemType Directory -Force -Path $Cache, $Tools | Out-Null
  Expand-Exe (Get-ReleaseAsset 'astral-sh/uv' '^uv-x86_64-pc-windows-msvc\.zip$' $Cache) 'uv.exe' $Tools
  # Codex's Windows build: a zip (or a bare exe) named codex-x86_64-pc-windows-msvc*
  $cx = Get-ReleaseAsset 'openai/codex' '^codex-x86_64-pc-windows-msvc(\.exe)?(\.zip)?$' $Cache
  if ($cx -like '*.zip') {
    $tmp = Join-Path $Cache 'codex'; if (-not (Test-Path $tmp)) { Expand-Archive -LiteralPath $cx -DestinationPath $tmp }
    $exe = Get-ChildItem -LiteralPath $tmp -Recurse -File -Filter '*.exe' | Where-Object { $_.Name -like 'codex*' } | Select-Object -First 1
    Copy-Item -LiteralPath $exe.FullName -Destination (Join-Path $Tools 'codex.exe')
  } else { Copy-Item -LiteralPath $cx -Destination (Join-Path $Tools 'codex.exe') }
  # FFmpeg: the LGPL build (no GPL parts), fine to hand out with its licence
  $ff = Get-ReleaseAsset 'BtbN/FFmpeg-Builds' '^ffmpeg-master-latest-win64-lgpl\.zip$' $Cache
  Expand-Exe $ff 'ffmpeg.exe' $Tools
  Expand-Exe $ff 'ffprobe.exe' $Tools
}

# ---- stage PremiereAI (Client)
if (Test-Path -LiteralPath $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
$Adz = Join-Path $App 'adzim'
New-Item -ItemType Directory -Force -Path $Adz, (Join-Path $App 'tools') | Out-Null
Copy-Item -LiteralPath $Launcher -Destination (Join-Path $App "$Name.exe")
# AiClient.exe at the top: the window clients open first (both apps, Open, and the update check)
Copy-Item -LiteralPath (Join-Path $Bin 'aiclient-hub.exe') -Destination (Join-Path $Stage 'AiClient.exe')
Copy-Item -LiteralPath (Join-Path $Bin 'filmcraft.exe') -Destination $App
Copy-Item -LiteralPath (Join-Path $Bin 'filmcraft-cli.exe') -Destination $Adz
Copy-Item -Path (Join-Path $Tools '*') -Destination (Join-Path $App 'tools')
foreach ($f in 'NOTICE', 'LICENSE-MIT', 'LICENSE-APACHE') { Copy-Item -LiteralPath (Join-Path $Root $f) -Destination $App }
foreach ($f in 'adzim_otak.py', 'whisper_worker.py', 'studio_mcp.py', 'mcp_videokraf.py', 'claude-unlock.sha256', 'ADZIM.md', 'STUDIO.md') {
  Copy-Item -LiteralPath (Join-Path $Root "adzim\$f") -Destination $Adz
}
Copy-Item -LiteralPath (Join-Path $Root 'adzim\styles') -Destination $Adz -Recurse
# its own icon, with a red CLIENT ribbon: the window and taskbar (app-icon.png, read by the engine) and the Start menu
# shortcut (app.ico)
Copy-Item -LiteralPath (Join-Path $Root 'adzim\brand\premiereai-client-256.png') -Destination (Join-Path $Adz 'app-icon.png')
Copy-Item -LiteralPath (Join-Path $Root 'adzim\brand\premiereai-client.ico') -Destination (Join-Path $Adz 'app.ico')
$Ov = Join-Path $Adz 'overlay\src'; New-Item -ItemType Directory -Force -Path $Ov | Out-Null
Copy-Item -LiteralPath (Join-Path $Root 'adzim\overlay\package.json') -Destination (Join-Path $Adz 'overlay')
foreach ($f in 'index.ts', 'lib.tsx', 'Root.tsx') { Copy-Item -LiteralPath (Join-Path $Root "adzim\overlay\src\$f") -Destination $Ov }

# What's new: the same notes as the Mac build (python through uv: nothing else installed)
Push-Location $Root
try {
  $notesJson = & (Join-Path $Tools 'uv.exe') run --quiet --no-project --python 3.12 adzim\release_notes.py
  if ($LASTEXITCODE -ne 0) { throw 'release notes failed' }
  [IO.File]::WriteAllText((Join-Path $Adz 'release-notes.json'), ($notesJson -join "`n"), [Text.UTF8Encoding]::new($false))
  $commit = (git rev-parse HEAD).Trim()
} finally { Pop-Location }

function Write-Build([string] $Dir, [string] $AppName, [int] $Port, [string] $Engine) {
  $b = [ordered]@{
    version = $Version; pai_version = $Version; commit = $commit; branch = 'adzim'; repo = ''
    built = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    client = $true; app_name = $AppName; update_url = $UpdateUrl; port = $Port; engine = $Engine
  }
  [IO.File]::WriteAllText((Join-Path $Dir 'build.json'), ($b | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))
}
Write-Build $Adz $Name 9879 'filmcraft.exe'

# ---- stage VectorAI (Client), from its own repo
$part = Join-Path $VectorRepo 'adzim\build-client-part.ps1'
if (Test-Path -LiteralPath $part) {
  & $part -Stage $Stage -Version $Version -Tools $Tools -UpdateUrl $UpdateUrl -SkipBuild:$SkipBuild
} else {
  Write-Warning "VectorAI (Client) skipped: $part not found"
}

# ---- zip, installer, latest.json
$Zip = Join-Path $Out "AiClient-$Version.zip"
if (Test-Path -LiteralPath $Zip) { Remove-Item -LiteralPath $Zip }
Compress-Archive -Path $Stage -DestinationPath $Zip

$apps = Get-ChildItem -LiteralPath $Stage -Directory | ForEach-Object { $_.Name }
# each app's shortcut shows its own icon (adzim\app.ico, with the red CLIENT ribbon) when it has one
$icons = ($apps | ForEach-Object {
  $ico = if (Test-Path -LiteralPath (Join-Path $Stage "$_\adzim\app.ico")) { "; IconFilename: ""{app}\$_\adzim\app.ico""" } else { '' }
  # straight in the Start menu (not in a folder, where clients didn't find them) and on the desktop
  "Name: ""{autoprograms}\$_""; Filename: ""{app}\$_\$_.exe""; WorkingDir: ""{app}\$_""$ico"
}) -join "`r`n"
# AiClient itself (both apps and the update check): Start menu and desktop
$hubIco = if (Test-Path -LiteralPath (Join-Path $Stage "$Name\adzim\app.ico")) { "; IconFilename: ""{app}\$Name\adzim\app.ico""" } else { '' }
$icons = "Name: ""{autoprograms}\AiClient""; Filename: ""{app}\AiClient.exe""; WorkingDir: ""{app}""$hubIco`r`n" +
  "Name: ""{autodesktop}\AiClient""; Filename: ""{app}\AiClient.exe""; WorkingDir: ""{app}""$hubIco; Tasks: desktopicon`r`n" + $icons
# the last page opens AiClient (ticked); an update from AiClient's own window opens it again (/HUB=1)
$runs = "Filename: ""{app}\AiClient.exe""; WorkingDir: ""{app}""; Description: ""Open AiClient""; Flags: nowait postinstall skipifsilent`r`n" +
  "Filename: ""{app}\AiClient.exe""; WorkingDir: ""{app}""; Flags: nowait; Check: Hub"
$iss = @"
[Setup]
AppId={{6E3B1C7A-5A41-4E0B-9C1E-AD21A1C1E0A1}
AppName=AiClient
AppVersion=$Version
AppPublisher=AdzimKraf
DefaultDirName={localappdata}\Programs\AiClient
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=$Out
OutputBaseFilename=AiClient-Setup-$Version
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayName=AiClient
; Update now (in the apps): the installer runs /SILENT, closes the AiClient apps still open, and reopens the app that
; started it (/RELAUNCH="<app name>")
CloseApplications=force
RestartApplications=no

[Files]
Source: "$Stage\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Tasks]
Name: "desktopicon"; Description: "AiClient on the desktop"; GroupDescription: "Shortcuts:"

[InstallDelete]
; 1.0 put the shortcuts in a Start menu folder (now the AiClient shortcut itself has that name)
Type: filesandordirs; Name: "{autoprograms}\AiClient\*"
Type: dirifempty; Name: "{autoprograms}\AiClient"

[Icons]
$icons

[Run]
Filename: "{app}\{param:relaunch}\{param:relaunch}.exe"; WorkingDir: "{app}\{param:relaunch}"; Flags: nowait; Check: Relaunch
$runs

[Code]
function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:relaunch}') <> '';
end;

function Hub: Boolean;
begin
  Result := ExpandConstant('{param:hub}') <> '';
end;
"@
$IssFile = Join-Path $Out 'AiClient.iss'
[IO.File]::WriteAllText($IssFile, $iss, [Text.UTF8Encoding]::new($true))
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) { Invoke-Native 'installer (Inno Setup)' { & $iscc /Q $IssFile } } else { Write-Warning 'Inno Setup 6 not found: only the zip was made (winget install JRSoftware.InnoSetup)' }

# latest.json: the apps' update check. "installer" (the release asset gh release create v<version> uploads), its
# SHA-256 and size are what Update now downloads and checks before it installs.
$latest = [ordered]@{ version = $Version; url = $ReleasePage; notes = $Notes }
$Setup = Join-Path $Out "AiClient-Setup-$Version.exe"
if (Test-Path -LiteralPath $Setup) {
  $latest.installer = "https://github.com/Adzimmm/aiclient-releases/releases/download/v$Version/AiClient-Setup-$Version.exe"
  $latest.sha256 = (Get-FileHash -LiteralPath $Setup -Algorithm SHA256).Hash
  $latest.size = (Get-Item -LiteralPath $Setup).Length
}
[IO.File]::WriteAllText((Join-Path $Out 'latest.json'), ($latest | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))
Write-Output "Done: $Out ($($apps -join ', '))"
