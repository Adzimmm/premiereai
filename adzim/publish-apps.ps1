#Requires -Version 7
<#
.SYNOPSIS
  Make the packages AI Suite updates each app from (apps\aiclient-hub\src\update.rs), and suite.json, the list of them.

.DESCRIPTION
  From dist\windows\AI Suite\ (made by build-windows.ps1) into dist\windows\packages\:
    <App>-<commit>.zip    the app's folder, its files at the top of the zip
    tools-<commit>.zip    the tools the apps share
    suite.json            each package's version, commit, build time, sizes and SHA-256
  The setup (dist\windows\AI-Suite-Setup-<version>.exe), when it is there, is listed as "AI Suite": AI Suite only says
  that a newer one is out and opens the release's page.

  Nothing is published without -Release. AI Suite reads the repo's latest release only, so that release needs every
  package: a later release without suite.json (one for the Mac, say) hides the updates until the next -Release.

.PARAMETER Release
  Upload everything to this release's tag, suite.json last. A release that does not exist is made as a draft, for you to
  publish once you have looked at it.

.PARAMETER StampTools
  Only write AI Suite\tools\build.json (which tools these are). build-windows.ps1 needs it before it makes the setup, or
  the installed tools have no version to compare.

.EXAMPLE
  pwsh adzim\publish-apps.ps1
  pwsh adzim\publish-apps.ps1 -Release v0.23.0
#>
param(
  [string] $Suite = (Join-Path $PSScriptRoot '..\dist\windows\AI Suite'),
  [string] $Out = (Join-Path $PSScriptRoot '..\dist\windows\packages'),
  [string] $Release,
  [switch] $StampTools
)
$ErrorActionPreference = 'Stop'
$Repo = 'Adzimmm/AI-Suite'
$MaxAsset = 2GB   # GitHub's limit for one file, and update.rs's
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Suite = (Resolve-Path -LiteralPath $Suite).Path
$ToolsDir = Join-Path $Suite 'tools'

# No Claude or ChatGPT sign-in, and no link (update.rs refuses them), in what goes to other PCs
function Assert-Clean([string] $Dir) {
  $all = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force)
  $bad = @($all | Where-Object {
      ($_.PSIsContainer -and $_.Name -in '.codex', '.claude') -or
      (-not $_.PSIsContainer -and $_.Name -in 'auth.json', '.credentials.json', 'credentials.json', '.claude.json')
    })
  if ($bad) { throw "A sign-in is in ${Dir}, so nothing is packaged: $($bad.FullName -join ', ')" }
  $links = @($all | Where-Object LinkType -in 'SymbolicLink', 'Junction')
  if ($links) { throw "A link is in ${Dir}: $($links.FullName -join ', ')" }
}

function ConvertTo-Utc($Time) {   # ConvertFrom-Json turns an ISO time into a date
  if ($Time -is [datetime]) { return $Time.ToUniversalTime().ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", [cultureinfo]::InvariantCulture) }
  return [string] $Time
}

function Write-Utf8([string] $Path, [string] $Text) { [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($false)) }

# The tools come from three projects: their "commit" is a hash of what is in the folder, so the same tools stay the same
# version however often they are copied, and a rebuild with nothing new is no update.
function Set-ToolsBuild {
  foreach ($f in 'uv.exe', 'codex.exe') { if (-not (Test-Path -LiteralPath (Join-Path $ToolsDir $f))) { throw "no $f in $ToolsDir" } }
  $file = Join-Path $ToolsDir 'build.json'
  $names = @(Get-ChildItem -LiteralPath $ToolsDir -Recurse -Force -File | Where-Object FullName -ne $file | ForEach-Object { [IO.Path]::GetRelativePath($ToolsDir, $_.FullName) })
  [Array]::Sort($names, [StringComparer]::Ordinal)
  $lines = $names | ForEach-Object { "$_ $((Get-FileHash -LiteralPath (Join-Path $ToolsDir $_) -Algorithm SHA256).Hash)" }
  $sum = [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($lines -join "`n"))
  $commit = [Convert]::ToHexString($sum).ToLowerInvariant().Substring(0, 40)
  if ((Test-Path -LiteralPath $file) -and (Get-Content -Raw -LiteralPath $file | ConvertFrom-Json).commit -eq $commit) { return }
  $now = [datetime]::UtcNow
  $build = [ordered]@{ version = $now.ToString('yyyy.M.d', [cultureinfo]::InvariantCulture); commit = $commit; built = ConvertTo-Utc $now; app_name = 'tools' }
  Write-Utf8 $file ($build | ConvertTo-Json -Compress)
  Write-Host "==> tools $($build.version)"
}

if ($StampTools) { Set-ToolsBuild; return }

Assert-Clean $Suite
if (Test-Path -LiteralPath $ToolsDir) { Set-ToolsBuild } else { Write-Warning "no tools folder in ${Suite}: no tools package" }

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path -LiteralPath $Out).Path
Get-ChildItem -LiteralPath $Out -File | Where-Object { $_.Name -match '^[A-Za-z]+-[0-9a-f]{8}\.zip$' -or $_.Name -eq 'suite.json' } | Remove-Item

$packages = [Collections.Generic.List[object]]::new()
$uploads = [Collections.Generic.List[string]]::new()
function Add-Package([string] $Name, [string] $Version, [string] $Commit, [string] $Built, [string] $Path, [long] $Unpacked) {
  $size = (Get-Item -LiteralPath $Path).Length
  if ($size -ge $MaxAsset) { throw "$Path is $size bytes: GitHub takes less than 2 GB in one file" }
  # what update.rs accepts: a package it would skip must not go out unnoticed
  if ($Name -cnotmatch '^[A-Za-z]+( [A-Za-z]+)*$' -or $Commit -notmatch '^[0-9a-f]{40}$' -or $Version -notmatch '^[0-9A-Za-z.+-]{1,32}$' -or
    $Built -notmatch '^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$') { throw "${Name}'s build.json is not right (version '$Version', commit '$Commit', built '$Built')" }
  $packages.Add([ordered]@{
      name = $Name; version = $Version; commit = $Commit; built = $Built; file = [IO.Path]::GetFileName($Path)
      size = $size; unpacked = $Unpacked; sha256 = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
    })
  $uploads.Add($Path)
  Write-Host ('==> {0} {1}: {2:N0} MB' -f $Name, $Version, ($size / 1MB))
}

function Add-Folder([string] $Name, [string] $Dir, [string] $BuildFile, [string] $Exe) {
  $b = Get-Content -Raw -LiteralPath $BuildFile | ConvertFrom-Json
  if ($b.app_name -cne $Name) { throw "$BuildFile is $($b.app_name)'s, not ${Name}'s" }
  if (-not (Test-Path -LiteralPath (Join-Path $Dir $Exe))) { throw "no $Exe in $Dir" }
  $zip = Join-Path $Out "$Name-$($b.commit.Substring(0, 8)).zip"
  [IO.Compression.ZipFile]::CreateFromDirectory($Dir, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
  $unpacked = (Get-ChildItem -LiteralPath $Dir -Recurse -Force -File | Measure-Object Length -Sum).Sum
  $version = if ($b.pai_version) { $b.pai_version } else { $b.version }   # the version AI Suite shows
  Add-Package $Name $version $b.commit (ConvertTo-Utc $b.built) $zip $unpacked
}

foreach ($dir in Get-ChildItem -LiteralPath $Suite -Directory | Sort-Object Name) {
  $build = Join-Path $dir.FullName 'adzim\build.json'
  if (Test-Path -LiteralPath $build) { Add-Folder $dir.Name $dir.FullName $build "$($dir.Name).exe" }
}
if (-not $packages.Count) { throw "no apps in ${Suite}: run build-windows.ps1 first" }
if (Test-Path -LiteralPath $ToolsDir) { Add-Folder 'tools' $ToolsDir (Join-Path $ToolsDir 'build.json') 'uv.exe' }

$version = (Select-String -Path (Join-Path $Root 'apps\aiclient-hub\Cargo.toml') -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$setup = Join-Path (Split-Path $Suite) "AI-Suite-Setup-$version.exe"
if (Test-Path -LiteralPath $setup) {
  $commit = (git -C $Root rev-parse HEAD).Trim()
  $file = Get-Item -LiteralPath $setup
  Add-Package 'AI Suite' $version $commit (ConvertTo-Utc $file.LastWriteTimeUtc) $setup $file.Length
} else { Write-Warning "no ${setup}: AI Suite itself is not listed" }

$manifest = Join-Path $Out 'suite.json'
Write-Utf8 $manifest ([ordered]@{ schema = 1; packages = $packages } | ConvertTo-Json -Depth 4)
Write-Output "Done: $Out"
if (-not $Release) { Write-Output 'Nothing was published (-Release <tag> does that).'; return }

# ---- upload: the packages first and suite.json last, so the list never names a file that is not there yet
function Invoke-Gh([string] $What, [string[]] $GhArgs) {
  Write-Output "==> $What"
  & gh @GhArgs
  if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}
$json = gh release view $Release -R $Repo --json 'isDraft,assets' 2>$null
if ($LASTEXITCODE -ne 0) {
  $notes = Join-Path (Split-Path $Suite) 'RELEASE-NOTES.md'
  $body = if (Test-Path -LiteralPath $notes) { @('--notes-file', $notes) } else { @('--notes', "AI Suite $version") }
  Invoke-Gh "new draft release $Release" (@('release', 'create', $Release, '-R', $Repo, '--draft', '--title', "AI Suite $version") + $body)
  $json = '{"isDraft":true,"assets":[]}'
}
$there = $json | ConvertFrom-Json
for ($i = 0; $i -lt $uploads.Count; $i++) {
  $p = $packages[$i]
  if ($there.assets | Where-Object { $_.name -eq $p.file -and $_.digest -eq "sha256:$($p.sha256)" }) { Write-Output "==> $($p.file) is there already"; continue }
  Invoke-Gh "upload $($p.file)" @('release', 'upload', $Release, $uploads[$i], '--clobber', '-R', $Repo)
}
Invoke-Gh 'upload suite.json' @('release', 'upload', $Release, $manifest, '--clobber', '-R', $Repo)
if ($there.isDraft) { Write-Output "Draft, not public yet. To publish it: gh release edit $Release -R $Repo --draft=false --latest" }
else { Write-Output "Published to $Repo $Release. The apps see it only while that is the latest release." }
