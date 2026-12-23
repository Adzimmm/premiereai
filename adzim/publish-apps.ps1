#Requires -Version 7.5
<#
.SYNOPSIS
  Publish one app of AI Suite (or several, the tools, the launcher) without touching the others: its zip goes into the
  one release AI Suite reads, and only its entry in suite.json changes (SUITE-FORMAT.md, section 1).

.DESCRIPTION
  Without -Publish it publishes nothing: it reads the public list, puts the new files in dist\windows\packages\ and says
  what would change.
    <App>-<commit>.zip            the app's folder, its files at the top of the zip
    <App>-icon-<sha256>.png       its picture in AI Suite
    tools-<commit>.zip            the tools the apps share
    suite.json                    the new list
    RELEASE-NOTES.md              the text of the release's page, made from the list

  With -Publish: the zip, the icon, then suite.json last, into the release "suite" of Adzimmm/AI-Suite, which is always
  the latest one. A file that is there already is not sent again. Files no longer in the list stay, for people who are
  downloading them at that moment; the script names them, and you remove them some days later.

  It stops, with nothing public changed, when: the public list can't be read; the build is not newer than the public one;
  a repo has changes that are not committed, or the app was built with some; a sign-in, a key, a link, a path of this PC
  or the address of a private repo is in the folder; a file is too big; someone else published in the meantime.

.PARAMETER Apps
  The apps to publish, by name; "tools" for the shared tools.

.PARAMETER Launcher
  AI Suite itself: dist\windows\AI-Suite-Setup-<version>.exe. AI Suite then says that a newer one is out.

.PARAMETER All
  Everything in dist\windows\ that is newer than what is public.

.PARAMETER TextOnly
  Only the names, texts and icons (adzim\apps.json) of -Apps: no new version, nobody downloads the app again.

.PARAMETER FirstTime
  Start the release "suite", once: from the list that is public now, with every package in it (those not on this PC are
  downloaded from the release they are in).

.PARAMETER StampTools
  Only write AI Suite\tools\build.json (which tools these are). build-windows.ps1 uses it.

.EXAMPLE
  pwsh adzim\publish-apps.ps1 -Apps PhotoAI
  pwsh adzim\publish-apps.ps1 -Apps PhotoAI -Publish
#>
param(
  [string[]] $Apps = @(),
  [switch] $Launcher,
  [switch] $All,
  [switch] $TextOnly,
  [switch] $Publish,
  [switch] $FirstTime,
  [switch] $StampTools,
  [string] $Catalog = (Join-Path $PSScriptRoot 'apps.json'),
  [string] $Repos = (Join-Path $PSScriptRoot '..\..'),
  [string] $Suite = (Join-Path $PSScriptRoot '..\dist\windows\AI Suite'),
  [string] $Out = (Join-Path $PSScriptRoot '..\dist\windows\packages'),
  [string] $TestHooks   # tests\publish.tests.ps1: a script that takes the place of the GitHub functions below
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false   # exit codes are looked at here, with a reason for each
$Repo = 'Adzimmm/AI-Suite'
$Tag = 'suite'
$SuiteName = 'AI Suite'
$MaxAsset = 2GB       # GitHub's limit for one file, and update.rs's
$MaxUnpacked = 8GB    # update.rs's
$MaxIcon = 512KB
$VerifyTries = 12; $VerifyWait = 5
$Suite = (Resolve-Path -LiteralPath $Suite).Path
$Dist = Split-Path $Suite
$ToolsDir = Join-Path $Suite 'tools'

function Write-Utf8([string] $Path, [string] $Text) { [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($false)) }
function Get-Sha([string] $File) { return (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant() }
# times stay the text they are
function Read-Json([string] $Text) { return ConvertFrom-Json $Text -AsHashtable -DateKind String }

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
  if ((Test-Path -LiteralPath $file) -and (Read-Json (Get-Content -Raw -LiteralPath $file)).commit -eq $commit) { return }
  $now = [datetime]::UtcNow
  $build = [ordered]@{
    version = $now.ToString('yyyy.M.d', [cultureinfo]::InvariantCulture); commit = $commit
    built = $now.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", [cultureinfo]::InvariantCulture); app_name = 'tools'
  }
  Write-Utf8 $file ($build | ConvertTo-Json -Compress)
  Write-Host "==> tools $($build.version)"
}
if ($StampTools) { Set-ToolsBuild; return }

# ---- GitHub: everything that goes over the network is in these functions, and only the last six change anything
function Invoke-Gh([string] $What, [string[]] $GhArgs) {
  $said = & gh @GhArgs 2>&1
  if ($LASTEXITCODE -ne 0) { throw "${What}: $($said -join ' ')" }
  return ($said | Where-Object { $_ -isnot [Management.Automation.ErrorRecord] }) -join "`n"
}
# A release's draft flag and files, or nothing when there is no such release. No connection is an error, not "nothing".
function Get-Release([string] $Name) {
  try { return Read-Json (Invoke-Gh "read the release $Name" @('release', 'view', $Name, '-R', $Repo, '--json', 'isDraft,assets')) }
  catch { if ("$_" -match 'release not found') { return $null }; throw }
}
function Get-LatestTag {
  try { return (Read-Json (Invoke-Gh 'read the latest release' @('api', "repos/$Repo/releases/latest"))).tag_name }
  catch { if ("$_" -match 'HTTP 404') { return $null }; throw }
}
function Save-Asset([string] $Name, [string] $File, [string] $To) {
  Invoke-Gh "download $File" @('release', 'download', $Name, '-R', $Repo, '-p', $File, '-O', $To, '--clobber') | Out-Null
}
# What AI Suite itself reads
function Get-PublicList {
  return [Text.Encoding]::UTF8.GetString((Invoke-WebRequest "https://github.com/$Repo/releases/latest/download/suite.json" -Headers @{ 'Cache-Control' = 'no-cache' } -TimeoutSec 30).RawContentStream.ToArray())
}
function New-DraftRelease([string] $Notes) {
  Invoke-Gh "new draft release $Tag" @('release', 'create', $Tag, '-R', $Repo, '--draft', '--title', $SuiteName, '--notes-file', $Notes) | Out-Null
}
function Send-Asset([string] $File) { Invoke-Gh "upload $File" @('release', 'upload', $Tag, $File, '--clobber', '-R', $Repo) | Out-Null }
function Get-RenameHelp($Asset, [string] $To) { return "gh api -X PATCH $($Asset.apiUrl -replace '^https://api\.github\.com/', '') -f name=$To" }
function Rename-Asset($Asset, [string] $To) {
  Invoke-Gh "rename $($Asset.name) to $To" @('api', '-X', 'PATCH', ($Asset.apiUrl -replace '^https://api\.github\.com/', ''), '-f', "name=$To") | Out-Null
}
function Set-Latest { Invoke-Gh "make $Tag public" @('release', 'edit', $Tag, '-R', $Repo, '--draft=false', '--latest') | Out-Null }
function Set-Notes([string] $File) { Invoke-Gh 'the text of the release' @('release', 'edit', $Tag, '-R', $Repo, '--notes-file', $File) | Out-Null }
if ($TestHooks) { . $TestHooks }

# ---- what may go out
$cat = Read-Json (Get-Content -Raw -LiteralPath $Catalog)
$Repos = (Resolve-Path -LiteralPath $Repos).Path
$publicRepos = ($cat.public_repos | ForEach-Object { [regex]::Escape($_) }) -join '|'
# where the repos are on this PC (also as JSON writes it), and the owner's repos that are not public
$private = [regex]::new("(?:$(($Repos, $Repos.Replace('\', '/'), $Repos.Replace('\', '\\') | ForEach-Object { [regex]::Escape($_) }) -join '|'))|github\.com[/:]Adzimmm/(?!(?:$publicRepos)(?![A-Za-z0-9_-]))[A-Za-z0-9_.-]+", 'IgnoreCase, CultureInvariant')
$homePath = [regex]::new([regex]::Escape($env:USERPROFILE), 'IgnoreCase, CultureInvariant')

function Assert-Clean([string] $Dir) {
  $all = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force)
  $bad = @($all | Where-Object {
      ($_.PSIsContainer -and $_.Name -in '.codex', '.claude', '.git', '.ssh') -or
      (-not $_.PSIsContainer -and ($_.Name -in 'auth.json', '.credentials.json', 'credentials.json', '.claude.json', '.env' -or
        ($_.Extension -in '.pem', '.key', '.pfx', '.p12' -and $_.Name -ne 'cacert.pem')))
    })
  if ($bad) { throw "A sign-in or a key is in ${Dir}, so nothing is published: $($bad.FullName -join ', ')" }
  $links = @($all | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint })
  if ($links) { throw "A link is in ${Dir}: $($links.FullName -join ', ')" }
}
# Programs as well as texts: rustc writes source paths into them unless told not to (build-windows.ps1 does)
function Assert-NotPrivate([string] $Dir) {
  foreach ($f in Get-ChildItem -LiteralPath $Dir -Recurse -Force -File) {
    $text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($f.FullName))
    $m = $private.Match($text)
    if ($m.Success) { throw "$($f.FullName) holds '$($m.Value)': a path of this PC or a private repo. Build it again with build-windows.ps1." }
    if ($homePath.IsMatch($text)) { Write-Warning "$($f.Name) holds the path of your user folder" }
  }
}

# The app's repo as it is now, and as it was when the app was built (built\<Name>.json, from build-windows.ps1)
function Assert-Committed([string] $Name, [string] $Folder, $Build, $Public) {
  $stampFile = Join-Path $Dist "built\$Name.json"
  if (-not (Test-Path -LiteralPath $stampFile)) { throw "${Name}: no record of its build ($stampFile). Build it again with build-windows.ps1." }
  $stamp = Read-Json (Get-Content -Raw -LiteralPath $stampFile)
  if ($stamp.commit -ne $Build.commit -or $stamp.built -ne $Build.built) { throw "${Name}: $stampFile is of another build. Build it again." }
  if (@($stamp.dirty).Count) { throw "$Name was built with changes that are not committed ($($stamp.dirty -join '; ')). Commit, then build it again." }
  $dir = Join-Path $Repos $Folder
  $from = @($dir)
  if ($Name -ne $SuiteName) {   # an app has the brain and the Agent panel in it
    if (-not $stamp.agent) { throw "${Name}: its record does not say which adzim-agent it has. Build it again with build-windows.ps1." }
    $from += Join-Path $Repos 'adzim-agent'
  }
  foreach ($d in $from) {
    $dirty = @(git -C $d status --porcelain)
    if ($LASTEXITCODE -ne 0) { throw "${Name}: git status failed in $d" }
    if ($dirty.Count) { throw "${Name}: $d has changes that are not committed ($($dirty -join '; '))" }
  }
  git -C $dir cat-file -e "$($Build.commit)^{commit}" 2>$null
  if ($LASTEXITCODE -ne 0) { throw "${Name}: its commit $($Build.commit) is not in $dir" }
  if ($Public) {
    git -C $dir cat-file -e "$($Public.commit)^{commit}" 2>$null
    if ($LASTEXITCODE -ne 0) { Write-Warning "${Name}: the public one's commit is not in $dir, so only the build times are compared"; return $stamp }
    git -C $dir merge-base --is-ancestor $Public.commit $Build.commit
    if ($LASTEXITCODE -ne 0) { throw "${Name}: the public one ($($Public.commit.Substring(0, 8))) has commits that this build ($($Build.commit.Substring(0, 8))) lacks" }
  }
  return $stamp
}

function Assert-Newer([string] $Name, $Build, $Public) {
  if (-not $Public) { return }
  if ($Public.commit -eq $Build.commit) { throw "$Name $($Build.version): this commit is public already. Commit the change in its repo, then build it again." }
  if ([string]::CompareOrdinal($Build.built, $Public.built) -le 0) { throw "${Name}: the public one was built later ($($Public.built)) than this one ($($Build.built))" }
}

# What update.rs accepts: an entry it would skip must not go out unnoticed
function New-Entry([string] $Name, [string] $Kind, $Build, [string] $Path, [long] $Unpacked) {
  $size = (Get-Item -LiteralPath $Path).Length
  if ($size -ge $MaxAsset) { throw "$Path is $size bytes: more than one file may have" }
  if ($Unpacked -gt $MaxUnpacked) { throw "$Name is $Unpacked bytes unpacked: more than AI Suite takes" }
  if ($Name.Length -gt 40 -or $Name -cnotmatch '^[A-Za-z]+( [A-Za-z]+)*$' -or $Build.commit -cnotmatch '^[0-9a-f]{40}$' -or
    $Build.version -notmatch '^[0-9A-Za-z.+-]{1,32}$' -or $Build.built -notmatch '^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$') {
    throw "${Name}'s build.json is not right (version '$($Build.version)', commit '$($Build.commit)', built '$($Build.built)')"
  }
  return [ordered]@{
    name = $Name; kind = $Kind; version = $Build.version; commit = $Build.commit; built = $Build.built
    file = [IO.Path]::GetFileName($Path); size = $size; unpacked = $Unpacked; sha256 = Get-Sha $Path
  }
}

# The files to send, by name in the release
$uploads = [ordered]@{}

# An app's text and icon (apps.json), on its entry
function Set-Text($Entry) {
  $a = $cat.apps | Where-Object { $_.name -ceq $Entry.name }
  if (-not $a) { return }
  if ("$($a.tagline)".Length -gt 60 -or "$($a.description)".Length -gt 240) { throw "$($a.name): the tagline may have 60 characters and the description 240" }
  foreach ($f in 'title', 'tagline', 'description', 'icon', 'icon_sha256', 'needs', 'min_suite', 'order') { $Entry.Remove($f) }
  foreach ($f in 'title', 'tagline', 'description', 'min_suite', 'order') { if ($null -ne $a[$f]) { $Entry[$f] = $a[$f] } }
  $Entry.needs = @(if ($null -ne $a.needs) { $a.needs } else { 'tools' })
  $png = Join-Path $Suite "$($a.name)\adzim\icon.png"
  if (-not (Test-Path -LiteralPath $png)) { Write-Warning "$($a.name): no $png, so no icon in the list"; return }
  $b = [IO.File]::ReadAllBytes($png)
  if ($b.Length -gt $MaxIcon -or $b.Length -lt 24 -or [Convert]::ToHexString($b[0..7]) -ne '89504E470D0A1A0A') { throw "$png is no PNG of at most 512 KB" }
  $w = ([int] $b[18] -shl 8) + $b[19]; $h = ([int] $b[22] -shl 8) + $b[23]
  if ($w -ne 256 -or $h -ne 256) { throw "$png is $w x $h, not 256 x 256" }
  $Entry.icon_sha256 = Get-Sha $png
  $Entry.icon = "$($a.name -replace ' ', '-')-icon-$($Entry.icon_sha256.Substring(0, 8)).png"
  $copy = Join-Path $Out $Entry.icon
  Copy-Item -LiteralPath $png -Destination $copy -Force
  $uploads[$Entry.icon] = @{ path = $copy; sha256 = $Entry.icon_sha256 }
}

function New-FolderEntry([string] $Name, [string] $Kind, [string] $Dir, $Build, [string] $Exe) {
  if ($Build.app_name -cne $Name) { throw "${Dir}: its build.json is $($Build.app_name)'s, not ${Name}'s" }
  if (-not (Test-Path -LiteralPath (Join-Path $Dir $Exe))) { throw "no $Exe in $Dir" }
  Assert-Clean $Dir
  Assert-NotPrivate $Dir
  $unpacked = (Get-ChildItem -LiteralPath $Dir -Recurse -Force -File | Measure-Object Length -Sum).Sum
  $zip = Join-Path $Out "$($Name -replace ' ', '-')-$($Build.commit.Substring(0, 8)).zip"
  Write-Host "==> zip $Name"
  if (Test-Path -LiteralPath "$zip.part") { Remove-Item -LiteralPath "$zip.part" }
  [IO.Compression.ZipFile]::CreateFromDirectory($Dir, "$zip.part", [IO.Compression.CompressionLevel]::Optimal, $false)
  Move-Item -LiteralPath "$zip.part" -Destination $zip -Force
  $entry = New-Entry $Name $Kind $Build $zip $unpacked
  $uploads[$entry.file] = @{ path = $zip; sha256 = $entry.sha256 }
  return $entry
}

function Get-FolderBuild([string] $Name) {
  $file = if ($Name -eq 'tools') { Join-Path $ToolsDir 'build.json' } else { Join-Path $Suite "$Name\adzim\build.json" }
  if (-not (Test-Path -LiteralPath $file)) { throw "no $file. Build $Name first (build-windows.ps1)." }
  $b = Read-Json (Get-Content -Raw -LiteralPath $file)
  if ($b.pai_version) { $b.version = $b.pai_version }   # the version AI Suite shows
  return $b
}

function New-AppEntry([string] $Name, $Public) {
  $build = Get-FolderBuild $Name
  Assert-Newer $Name $build $Public
  $a = $cat.apps | Where-Object { $_.name -ceq $Name }
  Assert-Committed $Name $a.repo $build $Public | Out-Null
  $dir = Join-Path $Suite $Name
  foreach ($f in 'agent_boot.py', 'brain.json') { if (-not (Test-Path -LiteralPath (Join-Path $dir "adzim\$f"))) { throw "${Name}: no adzim\$f in it. Build it again." } }
  $entry = New-FolderEntry $Name 'app' $dir $build "$Name.exe"
  Set-Text $entry
  return $entry
}

function New-ToolsEntry($Public) {
  Set-ToolsBuild
  $build = Get-FolderBuild 'tools'
  Assert-Newer 'tools' $build $Public
  return New-FolderEntry 'tools' 'tools' $ToolsDir $build 'uv.exe'
}

function New-SuiteEntry($Public) {
  $file = Join-Path $Dist "built\$SuiteName.json"
  if (-not (Test-Path -LiteralPath $file)) { throw "no ${file}: run build-windows.ps1 -Launcher -Setup" }
  $build = Read-Json (Get-Content -Raw -LiteralPath $file)
  $setup = Join-Path $Dist "AI-Suite-Setup-$($build.version).exe"
  if (-not (Test-Path -LiteralPath $setup) -or $build.setup -ne (Get-Sha $setup)) { throw "$setup is not there, or not the one made with this AI Suite.exe: run build-windows.ps1 -Setup" }
  if ($Public -and [version] $build.version -le [version] $Public.version) { throw "AI Suite $($build.version) is not newer than the public $($Public.version): raise the version in apps\aiclient-hub\Cargo.toml" }
  Assert-Newer $SuiteName $build $Public
  Assert-Committed $SuiteName 'filmcraft-adzim' $build $Public | Out-Null
  $text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes((Join-Path $Suite 'AI Suite.exe')))
  if ($private.IsMatch($text)) { throw "AI Suite.exe holds '$($private.Match($text).Value)'. Build it again with build-windows.ps1." }
  $entry = New-Entry $SuiteName 'suite' $build $setup (Get-Item -LiteralPath $setup).Length
  $uploads[$entry.file] = @{ path = $setup; sha256 = $entry.sha256 }
  return $entry
}

function New-Notes($List) {
  $lines = foreach ($p in $List.packages | Where-Object { $_.name -notin 'tools', $SuiteName } | Sort-Object { if ($null -ne $_.order) { $_.order } else { 1000 } }, { $_.name }) {
    $what = if ($p.tagline) { ": $($p.tagline.Substring(0, 1).ToLowerInvariant())$($p.tagline.Substring(1))" }
    "- **$(if ($p.title) { $p.title } else { $p.name })** $($p.version)$what ($([math]::Round($p.size / 1MB)) MB)"
  }
  $own = $List.packages | Where-Object { $_.name -eq $SuiteName }
  $tools = $List.packages | Where-Object { $_.name -eq 'tools' }
  $shared = if ($tools) { "`nThe first app you install also brings the tools that all the apps share, once ($([math]::Round($tools.size / 1MB)) MB).`n" }
  $get = if ($own) { "download ``$($own.file)`` below ($([math]::Max(1, [math]::Round($own.size / 1MB))) MB)" } else { 'download the setup below' }
  $req = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'SYSTEM-REQUIREMENTS.md'))
  return @"
One small setup, then pick your apps in AI Suite: click **Install** on each app you want.

$($lines -join "`n")
$shared
**Install:** $get and run it. Windows may warn that the publisher is unknown: choose
**More info**, then **Run anyway**. Then open AI Suite and click **Install** on an app.

**You have AI Suite already:** it finds the updates itself, one app at a time. The other files below are what it downloads;
you do not need them.

$req
"@.Replace("`r`n", "`n")
}

# ---- what to publish
$Apps = @($Apps | ForEach-Object { $_ -split ',' } | ForEach-Object Trim | Where-Object { $_ })
if (-not ($Apps -or $Launcher -or $All -or $FirstTime)) { throw 'nothing to publish: -Apps <names>, -Launcher, -All or -FirstTime' }
if ($TextOnly -and ($Launcher -or $All -or -not $Apps)) { throw '-TextOnly goes with -Apps' }
$names = @(foreach ($n in $Apps) {
    if ($n -eq 'tools') { 'tools'; continue }
    $a = $cat.apps | Where-Object { $_.name -eq $n }
    if (-not $a) { throw "no app '$n' in ${Catalog} (it has $(($cat.apps | ForEach-Object name) -join ', '))" }
    $a.name
  })
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path -LiteralPath $Out).Path

# ---- the list that is public now
function Read-List([string] $From) {
  $tmp = Join-Path $Out 'published-suite.json'
  Save-Asset $From 'suite.json' $tmp
  $text = [IO.File]::ReadAllText($tmp)
  $l = Read-Json $text
  if ($l.schema -ne 1 -or $l.packages -isnot [array] -or -not $l.packages.Count) { throw 'it is not a list of packages' }
  return @{ text = $text; list = $l }
}
$release = Get-Release $Tag
$latest = Get-LatestTag
$public = $null
if ($FirstTime) {
  if ($release -and -not $release.isDraft) { throw "the release $Tag is there already: leave -FirstTime out" }
  $latestRelease = if ($latest) { Get-Release $latest }
  if ($latestRelease -and ($latestRelease.assets | Where-Object name -eq 'suite.json')) { $public = Read-List $latest }
  else { Write-Warning 'no public list yet: this starts an empty one' }
} else {
  if (-not $release -or $release.isDraft) { throw "there is no public release '$Tag' yet: the first time needs -FirstTime" }
  if ($latest -ne $Tag) { throw "the latest release is '$latest', not '$Tag', so AI Suite finds no updates. Make it the latest again: gh release edit $Tag -R $Repo --latest" }
  if (-not ($release.assets | Where-Object name -eq 'suite.json')) {
    # a publish that was cut off between the two renames: the last list is there under its other name
    $last = $release.assets | Where-Object name -match '^suite-\d+(-\d+)?\.json$' | Sort-Object { [long] ($_.name -split '[-.]')[1] }, { $_.name.Length }, { $_.name } | Select-Object -Last 1
    $how = if ($last) { "The last one is there as $($last.name). To put it back: $(Get-RenameHelp $last 'suite.json')" } else { "Upload the last list again: gh release upload $Tag suite.json -R $Repo" }
    throw "the release has no suite.json, so AI Suite finds no updates. $how"
  }
  try { $public = Read-List $Tag } catch { throw "The public list could not be read, so nothing is published: $_" }
}
$old = if ($public) { $public.list } else { [ordered]@{ schema = 1; packages = @() } }
$revision = if ($old.revision) { [long] $old.revision } else { 0 }
$byName = @{}; foreach ($p in $old.packages) { $byName[$p.name] = $p }

if ($All) {   # only what differs from the public one: the same commit is no news
  $names = @(@($cat.apps | ForEach-Object name) + 'tools' | Where-Object {
      $dir = Join-Path $Suite $_
      if (-not (Test-Path -LiteralPath $dir)) { return $false }
      if ($_ -eq 'tools') { Set-ToolsBuild }
      $same = $byName[$_] -and $byName[$_].commit -eq (Get-FolderBuild $_).commit
      if ($same) { Write-Host "$_ is public already" }
      -not $same
    })
  $s = Join-Path $Dist "built\$SuiteName.json"
  if ((Test-Path -LiteralPath $s) -and (-not $byName[$SuiteName] -or (Read-Json (Get-Content -Raw -LiteralPath $s)).version -ne $byName[$SuiteName].version)) { $Launcher = $true }
}
if ($Launcher) { $names += $SuiteName }
$names = @($names | Select-Object -Unique)
if (-not $names -and -not $FirstTime) { Write-Host 'Nothing is newer than what is public.'; return }

# ---- the new list: the chosen entries are made anew, every other one is the very one that was read
$made = @{}
foreach ($n in $names) {
  $was = $byName[$n]
  if ($TextOnly) {
    if (-not $was) { throw "$n is not public yet, so it has no text to change" }
    $e = [ordered]@{}; foreach ($k in $was.Keys) { $e[$k] = $was[$k] }
    Set-Text $e
    $made[$n] = $e
  }
  elseif ($n -eq 'tools') { $made[$n] = New-ToolsEntry $was }
  elseif ($n -eq $SuiteName) { $made[$n] = New-SuiteEntry $was }
  else { $made[$n] = New-AppEntry $n $was }
}
if ($FirstTime) {   # a list from before apps.json has no texts and icons
  foreach ($p in $old.packages | Where-Object { -not $made[$_.name] }) {
    $e = [ordered]@{}; foreach ($k in $p.Keys) { $e[$k] = $p[$k] }
    Set-Text $e
    $made[$p.name] = $e
  }
}
$packages = @(foreach ($p in $old.packages) { if ($made[$p.name]) { $made[$p.name] } else { $p } }) +
  @($names | Where-Object { -not $byName[$_] } | ForEach-Object { $made[$_] })
$new = [ordered]@{}; foreach ($k in $old.Keys) { $new[$k] = $old[$k] }   # with what a later format may have added
$new.schema = 1; $new.revision = $revision + 1
$new.updated = [datetime]::UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", [cultureinfo]::InvariantCulture)
$new.Remove('packages'); $new.packages = $packages
$text = $new | ConvertTo-Json -Depth 10

$back = Read-Json $text
foreach ($p in $old.packages | Where-Object { -not $made[$_.name] }) {
  $now = @($back.packages | Where-Object { $_.name -ceq $p.name })
  if ($now.Count -ne 1 -or (ConvertTo-Json $now[0] -Depth 10 -Compress) -cne (ConvertTo-Json $p -Depth 10 -Compress)) { throw "the entry of $($p.name) would change, though it was not asked for" }
}
if ($private.IsMatch($text) -or $homePath.IsMatch($text)) { throw 'the list holds a path of this PC or a private repo' }
if ([Text.Encoding]::UTF8.GetByteCount($text) -gt 1MB) { throw 'the list is over 1 MB, which AI Suite does not read' }
$manifest = Join-Path $Out 'suite.json'
Write-Utf8 $manifest $text
$notes = Join-Path $Out 'RELEASE-NOTES.md'
Write-Utf8 $notes (New-Notes $back)

Write-Host "`nThe list, revision $revision -> $($new.revision):"
foreach ($p in $packages) {
  $was = $byName[$p.name]
  $change = if (-not $was) { "new: $($p.version)" } elseif ($was.commit -ne $p.commit) { "$($was.version) ($($was.commit.Substring(0, 8))) -> $($p.version) ($($p.commit.Substring(0, 8)))" }
  elseif ((ConvertTo-Json $was -Depth 10 -Compress) -cne (ConvertTo-Json $p -Depth 10 -Compress)) { "$($p.version), only its text and icon" } else { "$($p.version), stays" }
  Write-Host ('  {0,-12} {1,7:N1} MB  {2}' -f $p.name, ($p.size / 1MB), $change)
}

# what the release must hold: every file the list names
$need = [ordered]@{}
foreach ($p in $packages) { $need[$p.file] = $p.sha256; if ($p.icon) { $need[$p.icon] = $p.icon_sha256 } }
function Get-Missing($Release) {
  $there = @{}; foreach ($a in $Release.assets) { $there[$a.name] = $a.digest }
  return @($need.Keys | Where-Object { $there[$_] -ne "sha256:$($need[$_])" })
}
$missing = if ($release) { @(Get-Missing $release) } else { @($need.Keys) }
Write-Host "To upload: $(if ($missing) { $missing -join ', ' } else { 'only the list' })"
foreach ($f in $missing | Where-Object { -not $uploads[$_] }) {
  if (-not $FirstTime) { throw "$f is in the public list but not in the release" }
  $local = foreach ($p in (Join-Path $Out $f), (Join-Path $Dist $f)) { if ((Test-Path -LiteralPath $p) -and (Get-Sha $p) -eq $need[$f]) { $p; break } }
  if (-not $local) {
    if (-not $Publish) { Write-Host "  $f is not on this PC: -Publish downloads it from $latest first"; continue }
    Write-Host "==> download $f from $latest"
    $local = Join-Path $Out $f
    Save-Asset $latest $f $local
    if ((Get-Sha $local) -ne $need[$f]) { throw "$f from $latest is not what the list says" }
  }
  $uploads[$f] = @{ path = $local; sha256 = $need[$f] }
}
# The Mac's files are in the same release (SUITE-FORMAT.md, section 4) and are never named here: its list, zips and .dmg have
# other names than these, and an icon stays when the Mac's list uses it, or when that list can't be read.
function Show-Unused($Release) {
  $names = @($Release.assets | ForEach-Object name)
  $icons = '|[A-Za-z-]+-icon-[0-9a-f]{8}\.png'; $mac = @()
  if ($names -contains 'suite-mac.json') {
    try {
      $tmp = Join-Path $Out 'published-suite-mac.json'
      Save-Asset $Tag 'suite-mac.json' $tmp
      $l = Read-Json ([IO.File]::ReadAllText($tmp))
      if ($l.packages -isnot [array]) { throw 'it is not a list of packages' }
      $mac = @($l.packages | ForEach-Object { $_.icon; $_.file })
    } catch { Write-Warning "suite-mac.json could not be read, so unused icons are not named: $_"; $icons = '' }
  }
  $unused = @($names | Where-Object { -not $need.Contains($_) -and $_ -notin $mac -and
      $_ -cmatch "^([A-Za-z-]+-[0-9a-f]{8}\.zip$icons|suite-(\d+(-\d+)?|next-[0-9a-f]{8}|draft-[0-9a-f]{8})\.json|AI-Suite-Setup-.+\.exe)$" })
  if (-not $unused) { return }
  Write-Host "`nNo longer in the list. Someone may be downloading them now, so remove them in some days, one by one:"
  foreach ($u in $unused) { Write-Host "  gh release delete-asset $Tag $u -R $Repo" }
}
if (-not $Publish) {
  Write-Host "`nNothing was published. The files are in $Out. To publish: the same command with -Publish."
  if ($release) { Show-Unused $release }
  return
}

# ---- publish: the files first and the list last, so the list never names a file that is not there
if (-not $release) { Write-Host "==> new draft release $Tag"; New-DraftRelease $notes }
foreach ($f in $missing) {
  if ([IO.Path]::GetFileName($uploads[$f].path) -cne $f) { throw "$($uploads[$f].path) should be named $f" }
  Write-Host "==> upload $f"
  Send-Asset $uploads[$f].path
}
$release = Get-Release $Tag
$left = @(Get-Missing $release)
if ($left) { throw "The upload of $($left -join ', ') did not arrive whole. The public list was not changed; run it again." }
# the new list under another name, so that only two renames, no upload, happen while there is no suite.json
$next = Join-Path $Out "suite-next-$((Get-Sha $manifest).Substring(0, 8)).json"
Copy-Item -LiteralPath $manifest -Destination $next -Force
Write-Host '==> upload the list'
Send-Asset $next
Remove-Item -LiteralPath $next
$release = Get-Release $Tag
$nextAsset = $release.assets | Where-Object name -eq ([IO.Path]::GetFileName($next))
if ($nextAsset.digest -ne "sha256:$(Get-Sha $manifest)") { throw 'The new list did not arrive whole. The public list was not changed; run it again.' }

# someone else may have published while the files went up
$changed = 'Someone published in the meantime, so the list was not changed. Run it again: it starts from the new list.'
if ((Get-LatestTag) -ne $latest) { throw $changed }
if ($public -and (Read-List $(if ($FirstTime) { $latest } else { $Tag })).text -cne $public.text) { throw $changed }

$current = $release.assets | Where-Object name -eq 'suite.json'
# The old list's new name. After a repair by hand one with its revision may be there already: then the next free name.
$kept = if ($FirstTime) { "suite-draft-$([guid]::NewGuid().ToString('N').Substring(0, 8)).json" } else { "suite-$revision.json" }
for ($i = 2; ($release.assets | ForEach-Object name) -contains $kept; $i++) { $kept = "suite-$revision-$i.json" }

# The file that has a name in the release now
function Get-Holder([string] $Name) {
  for ($i = 1; ; $i++) {
    try { return (Get-Release $Tag).assets | Where-Object name -eq $Name }
    catch { if ($i -ge 4) { throw }; Start-Sleep -Seconds ($i * $VerifyWait / 5) }
  }
}
# GitHub may do what it is asked and its answer get lost, so after an error the release itself tells how it went
function Move-Asset($Asset, [string] $To) {
  for ($i = 1; ; $i++) {
    try { Rename-Asset $Asset $To; return } catch { $why = $_ }
    $holder = Get-Holder $To
    if ($holder -and $holder.apiUrl -eq $Asset.apiUrl) { return }
    if ($holder -or $i -ge 4) { throw $why }
    Start-Sleep -Seconds ($i * $VerifyWait / 5)
  }
}
# Puts the old list back when there is none, and says what is public now: 'new', 'old', 'other' (someone else's) or 'none'
function Restore-List {
  try { if ($current -and -not (Get-Holder 'suite.json')) { Move-Asset $current 'suite.json' } } catch { Write-Warning "$_" }
  try { $is = Get-Holder 'suite.json' } catch { return 'none' }
  if (-not $is) { return 'none' }
  if ($is.apiUrl -eq $nextAsset.apiUrl) { return 'new' }
  if ($current -and $is.apiUrl -eq $current.apiUrl) { return 'old' }
  return 'other'
}
function Get-Repair {
  return $(if ($current) { "There may be no public list now. Put the old one back: $(Get-RenameHelp $current 'suite.json')" } else { 'Nothing is public yet: run it again.' })
}
# "suite.json" can be one file only: of two who publish at the same moment, one takes the name and the other stops here
try {
  if ($current) { Move-Asset $current $kept }
  Move-Asset $nextAsset 'suite.json'
} catch {
  $why = $_
  switch (Restore-List) {
    'new' { }   # it did go through
    'old' { throw "The new list could not take its place, and the old one is back: $why" }
    'other' { throw "$changed ($why)" }
    default { throw "The new list could not take its place. $(Get-Repair) ($why)" }
  }
}
if ($FirstTime) { Write-Host "==> make $Tag the latest release"; Set-Latest }

# ---- what AI Suite now gets
$want = Get-Sha $manifest; $seen = $null
for ($i = 1; $i -le $VerifyTries; $i++) {
  try {
    $seen = Get-PublicList
    if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($seen))).ToLowerInvariant() -eq $want) { break }
  } catch { Write-Host "  not yet: $_" }
  $seen = $null
  Start-Sleep -Seconds $VerifyWait
}
if (-not $seen) {
  switch (Restore-List) {
    'old' { throw 'The new list is not in the release any more, and the old one is back. Run it again.' }
    'other' { throw "Someone else published right after this: look at the list, and run it again if need be." }
    'none' { throw "The new list did not stay in the release. $(Get-Repair)" }
  }
}
if (-not $seen) { throw "The new list is in the release, but the public address does not give it yet. Look again in some minutes: https://github.com/$Repo/releases/latest/download/suite.json" }
try { Set-Notes $notes } catch { Write-Warning "The text of the release's page is still the old one: $_" }
Write-Host "Published: revision $($new.revision), https://github.com/$Repo/releases/tag/$Tag"
Show-Unused (Get-Release $Tag)
