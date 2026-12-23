#Requires -Version 7.5
<#
.SYNOPSIS
  publish-apps.ps1 against a folder in the place of GitHub, with small stand-in apps: no network, no gh.

  pwsh adzim\tests\publish.tests.ps1
#>
param([string] $Work = (Join-Path ([IO.Path]::GetTempPath()) "ai-suite-publish-test-$PID"))
$ErrorActionPreference = 'Stop'
$script = (Resolve-Path (Join-Path $PSScriptRoot '..\publish-apps.ps1')).Path
$hooks = (Resolve-Path (Join-Path $PSScriptRoot 'publish.hooks.ps1')).Path
$failed = 0
function Check([string] $What, [bool] $Ok, [string] $More = '') {
  if ($Ok) { Write-Host "ok      $What" } else { Write-Host "FAILED  $What  $More" -ForegroundColor Red; $script:failed++ }
}
function Put([string] $Path, [string] $Text = 'x') {
  New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
  [IO.File]::WriteAllText($Path, $Text)
}
function RunGit { git.exe @args 2>&1 | Out-Null; if ($LASTEXITCODE) { throw "git $args" } }
function Get-List { Get-Content -Raw "$hub\suite\suite.json" | ConvertFrom-Json -AsHashtable -DateKind String }
function Get-Entry([string] $Name) { (Get-List).packages | Where-Object { $_.name -eq $Name } }
# where the list says an app's zip is
function Get-Zip([string] $Name) { $e = Get-Entry $Name; "$hub\repos\$($e.repo)\$($e.tag)\$($e.file)" }
function Get-Log { if (Test-Path "$hub\log.txt") { Get-Content "$hub\log.txt" } }

# one more commit in an app's repo, and a build of it
$clock = [datetime]::new(2026, 12, 1, 0, 0, 0, [DateTimeKind]::Utc)
function Build([string] $Name, [string] $Program = "$Name program", [switch] $NoCommit, [string] $Built) {
  $script:clock = $script:clock.AddMinutes(1)
  if (-not $Built) { $Built = $script:clock.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", [cultureinfo]::InvariantCulture) }
  $repo = "$repos\$($Name.ToLower())-repo"
  if (-not (Test-Path $repo)) { New-Item -ItemType Directory $repo | Out-Null; RunGit -C $repo init -q }
  if (-not $NoCommit) {
    Put "$repo\src.txt" "$script:clock"
    RunGit -C $repo add -A; RunGit -C $repo -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -qm x
  }
  $commit = (git.exe -C $repo rev-parse HEAD).Trim(); $dir = "$suite\$Name"
  if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
  Put "$dir\$Name.exe" $Program; Put "$dir\adzim\agent_boot.py"; Put "$dir\adzim\brain.json" '{}'
  Copy-Item $png "$dir\adzim\icon.png"
  $b = [ordered]@{ version = "1.0.$($script:clock.Minute)"; commit = $commit; repo = ''; built = $Built; app_name = $Name }
  Put "$dir\adzim\build.json" ($b | ConvertTo-Json)
  Put "$dist\built\$Name.json" ([ordered]@{ name = $Name; commit = $commit; agent = 'a' * 40; built = $Built; dirty = @() } | ConvertTo-Json)
}
function Publish([hashtable] $With) {
  try { $script:said = & $script @With -TestHooks $hooks -Catalog $catalog -Repos $repos -Suite $suite -Out $out *>&1 | Out-String; return '' }
  catch { return "$_" }
}
# refused, with these words, and nothing at GitHub was touched but (perhaps) uploads the list does not name
function Refused([string] $What, [string] $Words, [hashtable] $With = @{ Apps = 'PhotoAI'; Publish = $true }) {
  $before = [IO.File]::ReadAllText("$hub\suite\suite.json"); $log = @(Get-Log).Count
  $why = Publish $With
  Check $What ($why -match $Words -and [IO.File]::ReadAllText("$hub\suite\suite.json") -ceq $before -and @(Get-Log).Count -eq $log) "said: $why"
}

$repos = "$Work\repos"; $dist = "$Work\dist"; $suite = "$dist\AI Suite"; $out = "$dist\packages"; $hub = "$Work\hub"; $catalog = "$Work\apps.json"
if (Test-Path $Work) { throw "$Work is there already" }
New-Item -ItemType Directory $repos, $suite, $hub | Out-Null
$Work = (Resolve-Path $Work).Path
$env:FAKE_HUB = $hub
try {
  Add-Type -AssemblyName System.Drawing
  $png = "$Work\icon.png"; $bmp = [Drawing.Bitmap]::new(256, 256); $bmp.Save($png, [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
  Put $catalog (@{ public_repos = @('AI-Suite'); apps = @(
        @{ name = 'PhotoAI'; title = 'Photo AI'; tagline = 'Photos'; description = 'For photos.'; order = 10; repo = 'photoai-repo'; github = 'photoai' }
        @{ name = 'WordAI'; title = 'WordAI'; tagline = 'Texts'; description = 'For texts.'; order = 20; repo = 'wordai-repo'; github = 'wordai' }
        @{ name = 'ChartAI'; title = 'ChartAI'; tagline = 'Charts'; description = 'For charts.'; order = 30; repo = 'chartai-repo'; github = 'chartai'; needs = @() }) } | ConvertTo-Json -Depth 5)
  New-Item -ItemType Directory "$repos\adzim-agent" | Out-Null; RunGit -C "$repos\adzim-agent" init -q
  Build PhotoAI; Build WordAI
  Put "$suite\tools\uv.exe"; Put "$suite\tools\codex.exe"

  # ---- the first time, from a list of the old kind (no revision, no texts), as v0.23.3 has
  New-Item -ItemType Directory "$hub\v0.23.3" | Out-Null; Set-Content "$hub\latest" 'v0.23.3' -NoNewline
  $oldPackages = foreach ($n in 'WordAI', 'tools') {
    Put "$hub\v0.23.3\$n-00000000.zip" "$n zip"
    [ordered]@{ name = $n; version = '0.9'; commit = '0' * 40; built = '2026-11-01T00:00:00Z'; file = "$n-00000000.zip"; size = "$n zip".Length; unpacked = 9; sha256 = (Get-FileHash "$hub\v0.23.3\$n-00000000.zip").Hash.ToLower() }
  }
  Put "$hub\v0.23.3\suite.json" (@{ schema = 1; packages = @($oldPackages) } | ConvertTo-Json -Depth 5)
  Check 'without the rolling release, it says -FirstTime' ((Publish @{ Apps = 'PhotoAI' }) -match '-FirstTime')
  $why = Publish @{ FirstTime = $true; Apps = 'PhotoAI' }
  Check 'a first dry run changes nothing' ($why -eq '' -and -not (Get-Log)) $why
  $why = Publish @{ FirstTime = $true; Apps = 'PhotoAI'; Publish = $true }
  $l = if (Test-Path "$hub\suite\suite.json") { Get-List }
  Check 'the first time: the new release is latest and holds every package' ($why -eq '' -and (Get-Content "$hub\latest") -eq 'suite' -and $l.revision -eq 1 -and $l.packages.Count -eq 3 -and (Test-Path "$hub\suite\tools-00000000.zip")) $why
  Check 'an old entry got its text and icon, and is the same build' ((Get-Entry WordAI).title -eq 'WordAI' -and (Get-Entry WordAI).icon -and (Get-Entry WordAI).commit -eq '0' * 40)
  Check 'the public release was touched last' ((Get-Log)[-2] -eq 'latest' -and (Get-Log)[-3] -like 'rename suite-next*')
  $why = Publish @{ FirstTime = $true; Apps = 'PhotoAI' }
  Check '-FirstTime a second time is refused' ($why -match 'there already')

  # ---- one app
  $l = Get-List; $l.packages[0].later = @{ a = @(1) }; $l.other = 'x'; Put "$hub\suite\suite.json" ($l | ConvertTo-Json -Depth 9)   # fields of a later format
  $before = Get-List
  Refused 'the same build again is refused' 'public already'
  Build PhotoAI; $n = @(Get-Log).Count
  $why = Publish @{ Apps = 'PhotoAI' }
  Check 'a dry run publishes nothing and tells both versions' ($why -eq '' -and @(Get-Log).Count -eq $n -and $said -match '1\.0\.1 \(\w+\) -> 1\.0\.3' -and $said -match 'Nothing was published' -and (Test-Path "$out\suite.json")) "$why $said"
  $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }
  $after = Get-List
  $same = foreach ($p in $before.packages | Where-Object { $_.name -ne 'PhotoAI' }) { ($p | ConvertTo-Json -Depth 9) -ceq ($after.packages | Where-Object { $_.name -eq $p.name } | ConvertTo-Json -Depth 9) }
  Check 'one app changed, the other entries are the same' ($why -eq '' -and $same.Count -eq 2 -and $same -notcontains $false -and (Get-Entry PhotoAI).version -eq '1.0.3') $why
  Check 'the revision went up by one, and unknown fields stay' ($after.revision -eq 2 -and $after.other -eq 'x')
  $log = @(Get-Log)[$n..99]
  Check 'the app''s files into a release of its own repo first, the list last' (($log -replace '-[0-9a-f]{8}', '') -join ',' -eq 'draft Adzimmm/photoai,upload PhotoAI.zip,upload PhotoAI-icon.png,show Adzimmm/photoai,upload suite-next.json,rename suite.json suite-1.json,rename suite-next.json suite.json,notes') ($log -join ',')
  Check 'the zip is where the list says, the release before it stays, and the suite''s release has none' ((Get-FileHash (Get-Zip PhotoAI)).Hash -eq (Get-Entry PhotoAI).sha256 -and (Get-ChildItem "$hub\repos\photoai" -Directory).Count -eq 2 -and -not (Test-Path "$hub\suite\PhotoAI-*"))
  Check 'an AI Suite that can''t get it from there is told to update first' ((Get-Entry PhotoAI).min_suite -eq '0.24.1')

  # ---- a new app, and only a text
  Build ChartAI
  $why = Publish @{ Apps = 'ChartAI'; Publish = $true }
  Check 'a new app is one more entry' ($why -eq '' -and (Get-List).packages.Count -eq 4 -and (Get-Entry ChartAI).icon) $why
  Check 'needs stays a list, also an empty one' ((Get-Content -Raw "$hub\suite\suite.json") -match '"needs": \[\]' -and (Get-Entry PhotoAI).needs -is [array])
  $was = Get-Entry WordAI; (Get-Content -Raw $catalog).Replace('Texts', 'Letters') | Set-Content $catalog
  $why = Publish @{ Apps = 'WordAI'; TextOnly = $true; Publish = $true }
  Check 'a new text is no new version' ($why -eq '' -and (Get-Entry WordAI).tagline -eq 'Letters' -and (Get-Entry WordAI).sha256 -eq $was.sha256) $why

  # ---- an app that is still in the suite's release moves to its own repo, the same build
  $was = Get-Entry WordAI; $n = @(Get-Log).Count
  Put "$hub\no-download"; $why = Publish @{ Apps = 'WordAI'; Move = $true; Publish = $true }
  Check 'a zip nobody can download is not put into the list' ($why -match 'can''t be had' -and -not (Get-Entry WordAI).repo) $why
  Remove-Item "$hub\no-download"
  $why = Publish @{ Apps = 'WordAI'; Move = $true; Publish = $true }; $is = Get-Entry WordAI
  Check 'a moved app is the same build at another place' ($why -eq '' -and $is.repo -eq 'wordai' -and $is.commit -eq $was.commit -and $is.sha256 -eq $was.sha256 -and (Get-FileHash (Get-Zip WordAI)).Hash -eq $was.sha256 -and $said -match 'delete-asset suite WordAI-00000000\.zip') "$why $said"
  Refused 'a second move' 'already' @{ Apps = 'WordAI'; Move = $true; Publish = $true }

  # ---- refused
  Build PhotoAI; Put "$hub\not-pushed"; Refused 'a commit that is not pushed, or a private repo' 'Push it first'; Remove-Item "$hub\not-pushed"
  $l = Get-List; $l.packages += @{ name = 'AI Suite'; version = '0.24.0' }; $keep = Get-Content -Raw "$hub\suite\suite.json"; Put "$hub\suite\suite.json" ($l | ConvertTo-Json -Depth 9)
  Refused 'a public AI Suite that is too old for it' 'publish AI Suite 0\.24\.1'; Put "$hub\suite\suite.json" $keep
  Build PhotoAI -Built '2026-11-30T00:00:00Z'; Refused 'a build from before the public one' 'built later'
  Build PhotoAI; Put "$repos\photoai-repo\new.txt"; Refused 'a repo with changes that are not committed' 'not committed'; Remove-Item "$repos\photoai-repo\new.txt"
  Put "$repos\adzim-agent\half.py"; Refused 'an adzim-agent with changes that are not committed' 'adzim-agent has changes'; Remove-Item "$repos\adzim-agent\half.py"
  $s = "$dist\built\PhotoAI.json"; $t = Get-Content -Raw $s; Put $s ($t -replace '"dirty": \[\]', '"dirty": [" M a.rs"]'); Refused 'a build made with changes that were not committed' 'not committed'
  Put $s ($t -replace '"agent"', '"other"'); Refused 'a record that does not say which adzim-agent' 'which adzim-agent'
  Remove-Item $s; Refused 'a build with no record' 'no record'; Put $s $t
  $public = (Get-Entry PhotoAI).commit; $head = (git.exe -C "$repos\photoai-repo" rev-parse HEAD)
  RunGit -C "$repos\photoai-repo" checkout -q --detach "$public~1"; Build PhotoAI; Refused 'a build that lacks the public one''s commits' 'lacks'
  RunGit -C "$repos\photoai-repo" checkout -q --detach $head; Build PhotoAI
  foreach ($bad in 'auth.json', '.credentials.json', 'sign.pem', '.codex\x') { Put "$suite\PhotoAI\$bad"; Refused "a sign-in or key ($bad)" 'sign-in'; Remove-Item "$suite\PhotoAI\$($bad.Split('\')[0])" -Recurse -Force }
  New-Item -ItemType Junction "$suite\PhotoAI\link" -Target $repos | Out-Null; Refused 'a link' 'link is in'; [IO.Directory]::Delete("$suite\PhotoAI\link")
  Put "$suite\PhotoAI\adzim\a.json" "{""repo"":""$($repos.Replace('\', '\\'))\\photoai-repo""}"; Refused 'a path of this PC in a text' 'path of this PC'
  Put "$suite\PhotoAI\adzim\a.json" 'https://github.com/Adzimmm/secretapp.git'; Refused 'the address of a private repo' 'private repo'
  Put "$suite\PhotoAI\adzim\a.json" 'https://github.com/Adzimmm/AI-Suite/releases'; $n = @(Get-Log).Count
  Check 'the address of a public one is fine' ((Publish @{ Apps = 'PhotoAI' }) -eq '' -and @(Get-Log).Count -eq $n)
  [IO.File]::WriteAllBytes("$suite\PhotoAI\PhotoAI.exe", [byte[]] (0, 255, 1) + [Text.Encoding]::ASCII.GetBytes("$repos\photoai-repo\src\main.rs") + [byte[]] (0, 200)); Refused 'a path of this PC in a program' 'path of this PC'
  Put "$suite\PhotoAI\PhotoAI.exe"
  Put "$hub\limits.ps1" '$MaxAsset = 100'; Refused 'a zip over the limit' 'more than one file may have'
  Put "$hub\limits.ps1" '$MaxUnpacked = 100'; Refused 'too big unpacked' 'more than AI Suite takes'; Remove-Item "$hub\limits.ps1"
  Remove-Item "$suite\PhotoAI\adzim\brain.json"; Refused 'an app without the brain' 'brain\.json'; Put "$suite\PhotoAI\adzim\brain.json" '{}'
  Put "$hub\offline"; Refused 'no connection' 'no connection'; Remove-Item "$hub\offline"
  $good = Get-Content -Raw "$hub\suite\suite.json"
  Put "$hub\suite\suite.json" '{"schema": 1'; Refused 'a public list that can''t be read' 'could not be read'
  Put "$hub\suite\suite.json" '{"schema": 1, "packages": []}'; Refused 'an empty public list' 'could not be read'
  Put "$hub\suite\suite.json" $good
  Set-Content "$hub\latest" 'mac-1.0' -NoNewline; Refused 'another release is the latest' 'latest release is'; Set-Content "$hub\latest" 'suite' -NoNewline
  Check 'an app the catalogue does not have' ((Publish @{ Apps = 'NopeAI' }) -match "no app 'NopeAI'")

  # ---- while the files go up
  Put "$hub\during.ps1" '$f = "$hub\suite\suite.json"; [IO.File]::WriteAllText($f, ([IO.File]::ReadAllText($f) -replace ''"revision": (\d+)'', ''"revision": 99''))'
  $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }
  Check 'someone else''s list is not overwritten' ($why -match 'in the meantime' -and (Get-List).revision -eq 99 -and (Get-Entry PhotoAI).commit -eq $public) $why
  Put "$hub\suite\suite.json" $good
  Put "$hub\no-rename"; $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }
  Check 'the old list comes back when the new one can''t take its place' ($why -match 'old one is back' -and (Get-Content -Raw "$hub\suite\suite.json") -ceq $good) $why
  Remove-Item "$hub\no-rename"; $n = @(Get-Log).Count
  $why = Publish @{ All = $true; Publish = $true }
  $log = @(Get-Log)[$n..99]
  Check 'the next try sends the zip no second time' ($why -eq '' -and (Get-Entry PhotoAI).commit -ne $public -and -not ($log -match 'upload PhotoAI')) "$why $($log -join ',')"
  Check '-All took what was newer (WordAI, tools) and left the rest' ((Get-Entry WordAI).commit -ne '0' * 40 -and (Get-Entry tools).kind -eq 'tools' -and -not ($log -match 'upload ChartAI')) ($log -join ',')
  Check '-All with nothing newer does nothing' ((Publish @{ All = $true; Publish = $true }) -eq '' -and $said -match 'Nothing is newer')

  # ---- GitHub does the rename and its answer gets lost
  $rev = (Get-List).revision
  Build PhotoAI; Put "$hub\lost"; $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }
  Check 'the answer to the first rename lost: it goes on' ($why -eq '' -and (Get-List).revision -eq $rev + 1 -and (Test-Path "$hub\suite\suite-$rev.json")) $why
  Build PhotoAI; Put "$hub\lost-all"; $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }; Remove-Item "$hub\lost-all"
  Check 'every answer lost: it goes on' ($why -eq '' -and (Get-List).revision -eq $rev + 2) $why
  $good = Get-Content -Raw "$hub\suite\suite.json"
  Build PhotoAI; Put "$hub\lost"; Put "$hub\no-rename"; $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }; Remove-Item "$hub\no-rename"
  Check 'the answer lost and the second rename refused: the old list is back' ($why -match 'old one is back' -and (Get-Content -Raw "$hub\suite\suite.json") -ceq $good) $why

  # ---- cut off between the renames, then repaired by hand by uploading the kept list again
  $rev = (Get-List).revision
  Rename-Item "$hub\suite\suite.json" "suite-$rev.json"
  $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }
  Check 'without a list it names the last one and how to put it back' ($why -match "suite-$rev\.json" -and $why -match 'gh api -X PATCH \S+ -f name=suite\.json') $why
  Put "$hub\suite\suite.json" $good
  $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }
  Check 'after such a repair publishing works again, and no list was lost' ($why -eq '' -and (Get-List).revision -eq $rev + 1 -and (Get-Content -Raw "$hub\suite\suite-$rev-2.json") -ceq $good) $why

  # ---- two at the same moment: the other one's list takes the place between this one's two renames
  Build PhotoAI; $theirs = $good -replace '"revision": \d+', '"revision": 77'; Put "$Work\theirs.json" $theirs
  Put "$hub\between.ps1" "Copy-Item '$Work\theirs.json' '$hub\suite\suite.json'"
  $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }
  Check 'the other one''s list stays, and this one says so' ($why -match 'in the meantime' -and (Get-Content -Raw "$hub\suite\suite.json") -ceq $theirs) $why
  $good = (Get-Content -Raw "$hub\suite\suite-$($rev + 1).json"); Remove-Item "$hub\suite\suite.json", "$hub\suite\suite-$($rev + 1).json"; Put "$hub\suite\suite.json" $good

  # ---- the Mac's files in the same release
  $macFiles = 'PhotoAI-1234abcd-mac-arm64.zip', 'AI-Suite-1.0.dmg', 'suite-mac-3.json', 'PhotoAI-icon-aaaaaaaa.png'
  foreach ($f in $macFiles + 'PhotoAI-icon-bbbbbbbb.png') { Put "$hub\suite\$f" }
  Put "$hub\suite\suite-mac.json" '{"schema": 1, "packages": [{"name": "PhotoAI", "file": "PhotoAI-1234abcd-mac-arm64.zip", "icon": "PhotoAI-icon-aaaaaaaa.png"}]}'
  $macHash = { (Get-ChildItem "$hub\suite" | Where-Object { $_.Name -in $macFiles + 'suite-mac.json' } | Get-FileHash).Hash -join ',' }
  $was = & $macHash
  Build PhotoAI; $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }
  $named = [regex]::Matches($said, 'delete-asset suite (\S+)') | ForEach-Object { $_.Groups[1].Value }
  Check 'the Mac''s files are neither changed nor named as unused' ($why -eq '' -and (& $macHash) -eq $was -and -not ($named | Where-Object { $_ -in $macFiles + 'suite-mac.json' })) "$why $($named -join ' ')"
  Check 'an icon neither list uses is named' ($named -contains 'PhotoAI-icon-bbbbbbbb.png' -and $named -contains 'suite-1.json') ($named -join ' ')
  Put "$hub\suite\suite-mac.json" '{'; Build PhotoAI; $why = Publish @{ Apps = 'PhotoAI'; Publish = $true }
  Check 'with a Mac list that can''t be read, no icon is named' ($why -eq '' -and $said -match 'delete-asset' -and $said -notmatch 'delete-asset suite \S+-icon-') $why

  # ---- the zip AI Suite gets, and no trace of this PC in what is public
  $zip = [IO.Compression.ZipFile]::OpenRead((Get-Zip PhotoAI)); $inside = $zip.Entries.FullName; $zip.Dispose()
  Check 'the app''s files are at the top of its zip' ($inside -contains 'PhotoAI.exe' -and ($inside -replace '\\', '/') -contains 'adzim/build.json') ($inside -join ',')
  $texts = (Get-Content -Raw "$hub\suite\suite.json") + (Get-Content -Raw "$hub\notes.md")
  Check 'no repo and no path of this PC in the list or the notes' ($texts -notmatch '-repo' -and $texts -notmatch [regex]::Escape($Work) -and $texts -notmatch 'Users')
} finally {
  $env:FAKE_HUB = $null
  if (-not $failed -and (Test-Path $Work)) { Remove-Item $Work -Recurse -Force }
}
if ($failed) { Write-Host "$failed failed; the files are in $Work" -ForegroundColor Red; exit 1 }
Write-Host 'All passed'
