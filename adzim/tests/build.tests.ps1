#Requires -Version 7
<#
.SYNOPSIS
  build-windows.ps1 puts together the one app that was asked for, from apps.json, with the whole brain. Small stand-in
  repos and -SkipBuild: no cargo, no network.

  pwsh adzim\tests\build.tests.ps1
#>
param([string] $Work = (Join-Path ([IO.Path]::GetTempPath()) "ai-suite-build-test-$PID"))
$ErrorActionPreference = 'Stop'
$script = (Resolve-Path (Join-Path $PSScriptRoot '..\build-windows.ps1')).Path
$failed = 0
function Check([string] $What, [bool] $Ok, [string] $More = '') {
  if ($Ok) { Write-Host "ok      $What" } else { Write-Host "FAILED  $What  $More" -ForegroundColor Red; $script:failed++ }
}
function Put([string] $Path, [string] $Text = 'x') {
  New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
  [IO.File]::WriteAllText($Path, $Text)
}
function Build([string[]] $Apps) {
  try { $script:said = & $script -Apps $Apps -SkipBuild -Catalog "$Work\apps.json" -Repos "$Work\repos" -Out "$Work\out" *>&1 | Out-String; return '' }
  catch { return "$_" }
}
if (Test-Path $Work) { throw "$Work is there already" }
try {
  function Save-Commit([string] $Repo) { git -C $Repo add -A; git -C $Repo -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -qm x }
  function Get-Dirty { @((Get-Content -Raw "$Work\out\built\PhotoAI.json" | ConvertFrom-Json).dirty) }
  $entry = { param($n) @{ name = $n; repo = "$n-repo"; crates = @($n); engine = "$n-engine.exe"; cli = "$n-cli.exe"; launcher = 'start.exe'; port = 7; icon = 'adzim/logo.png'; files = @('adzim/GUIDE.md', 'adzim/three/page.html') } }
  Put "$Work\apps.json" (@{ apps = @((& $entry 'PhotoAI'), (& $entry 'WordAI')) } | ConvertTo-Json -Depth 5)
  $rel = 'target\x86_64-pc-windows-msvc\release'
  foreach ($n in 'PhotoAI', 'WordAI') {
    $r = "$Work\repos\$n-repo"
    Put "$r\$rel\$n-engine.exe"; Put "$r\$rel\$n-cli.exe"; Put "$r\adzim\launcher\$rel\start.exe"; Put "$r\adzim\launcher\Cargo.toml"
    Put "$r\adzim\logo.png"; Put "$r\adzim\GUIDE.md"; Put "$r\adzim\three\page.html"; Put "$r\Cargo.toml" 'version = "1.2.3"'; Put "$r\NOTICE"
    Put "$r\.gitignore" 'target'; git -C $r init -q; Save-Commit $r
  }
  $brain = "$Work\repos\adzim-agent\brain"
  foreach ($f in 'agent_boot.py', 'kraf_otak.py', 'sounds\done.wav', 'tests\test_x.py', '__pycache__\x.pyc', 'sounds\__pycache__\y.pyc') { Put "$brain\$f" }
  Put "$Work\repos\adzim-agent\.gitignore" '__pycache__'; git -C "$Work\repos\adzim-agent" init -q; Save-Commit "$Work\repos\adzim-agent"
  Put "$Work\out\AI Suite\WordAI\old.txt"; Put "$Work\out\AI Suite\PhotoAI\old.txt"

  Check 'without brain.json it stops, and the old app stays' ((Build PhotoAI) -match 'no brain\.json' -and (Test-Path "$Work\out\AI Suite\PhotoAI\old.txt"))
  Put "$brain\brain.json" '{"version":"1.0.0"}'; Save-Commit "$Work\repos\adzim-agent"
  $why = Build PhotoAI
  $app = "$Work\out\AI Suite\PhotoAI"
  $files = Get-ChildItem $app -Recurse -File | ForEach-Object { [IO.Path]::GetRelativePath($app, $_.FullName).Replace('\', '/') } | Sort-Object
  $want = 'NOTICE', 'PhotoAI.exe', 'PhotoAI-engine.exe', 'adzim/agent_boot.py', 'adzim/brain.json', 'adzim/build.json', 'adzim/GUIDE.md', 'adzim/icon.ico', 'adzim/icon.png',
  'adzim/kraf_otak.py', 'adzim/PhotoAI-cli.exe', 'adzim/sounds/done.wav', 'adzim/three/page.html' | Sort-Object
  Check 'the app has its own files and the whole brain, no tests' ($why -eq '' -and -not (Compare-Object $files $want)) "$why $($files -join ' ')"
  $b = Get-Content -Raw "$app\adzim\build.json" | ConvertFrom-Json
  Check 'build.json is right' ($b.app_name -eq 'PhotoAI' -and $b.version -eq '1.2.3' -and $b.commit -match '^[0-9a-f]{40}$' -and $b.repo -eq '' -and $b.port -eq 7)
  Check 'the other app, the launcher, the tools and the setup were left alone' ((Get-ChildItem "$Work\out\AI Suite").Name.Count -eq 2 -and (Test-Path "$Work\out\AI Suite\WordAI\old.txt") -and -not (Get-ChildItem "$Work\out\*.exe"))
  Check 'an old build with no record is marked, so it is not published' ((Get-Dirty).Count -eq 1 -and (Get-Dirty) -match 'kept a record')
  # ---- a build with its record, and what changed in the repos after the compile
  $r = "$Work\repos\PhotoAI-repo"; $agent = "$Work\repos\adzim-agent"; $mark = "$r\$rel\.ai-suite-built.json"
  $note = { Put $mark (@{ commit = (git -C $r rev-parse HEAD); agent = (git -C $agent rev-parse HEAD); dirty = @() } | ConvertTo-Json) }
  & $note
  Check 'all committed: the build is clean' ((Build PhotoAI) -eq '' -and (Get-Dirty).Count -eq 0) "$(Get-Dirty)"
  Put "$brain\kraf_otak.py" 'half edited'
  Check 'a brain edited after the compile is recorded' ((Build PhotoAI) -eq '' -and (Get-Dirty) -match 'adzim-agent: .*kraf_otak') "$(Get-Dirty)"
  Save-Commit $agent
  Check 'a brain committed after the compile too' ((Build PhotoAI) -eq '' -and (Get-Dirty) -match 'adzim-agent: the programs are of commit') "$(Get-Dirty)"
  & $note; Put "$r\adzim\GUIDE.md" 'half edited'
  Check 'and a file of the app edited after the compile' ((Build PhotoAI) -eq '' -and (Get-Dirty) -match 'GUIDE') "$(Get-Dirty)"
  Save-Commit $r
  Check 'and programs older than the repo' ((Build PhotoAI) -eq '' -and (Get-Dirty) -match 'the programs are of commit') "$(Get-Dirty)"

  # ---- the downloads of the tools, with a stand-in for the network
  $ast = [Management.Automation.Language.Parser]::ParseFile($script, [ref] $null, [ref] $null)
  foreach ($f in $ast.FindAll({ $args[0] -is [Management.Automation.Language.FunctionDefinitionAst] -and $args[0].Name -in 'Get-LatestRelease', 'Get-ReleaseAsset', 'Expand-Exe' }, $true)) { . ([scriptblock]::Create($f.Extent.Text)) }
  $Cache = "$Work\cache"; New-Item -ItemType Directory $Cache, "$Work\tools" | Out-Null
  $net = @{ got = 0; cut = $false; digest = $true }
  function New-Uv([string] $Text) { Put "$Work\uv\uv.exe" $Text; Compress-Archive "$Work\uv\uv.exe" "$Work\web.zip" -Force; $net.time = [datetime]::UtcNow }
  function Invoke-RestMethod {
    $a = @{ name = 'uv.zip'; size = (Get-Item "$Work\web.zip").Length; updated_at = $net.time; browser_download_url = 'web' }
    if ($net.digest) { $a.digest = "sha256:$((Get-FileHash "$Work\web.zip").Hash.ToLower())" }
    return [pscustomobject]@{ tag_name = 'latest'; assets = @([pscustomobject] $a) }
  }
  function Invoke-WebRequest($Url, $OutFile) {
    $net.got++; $b = [IO.File]::ReadAllBytes("$Work\web.zip")
    [IO.File]::WriteAllBytes($OutFile, $(if ($net.cut) { $b[0..20] } else { $b }))
    if ($net.cut -eq 'error') { throw 'connection lost' }
  }
  function Get-Uv { try { Expand-Exe (Get-ReleaseAsset 'x/uv' '^uv\.zip$') 'uv.exe' "$Work\tools"; return Get-Content "$Work\tools\uv.exe" } catch { return "$_" } }
  foreach ($d in $true, $false) {
    $net.digest = $d; $with = if ($d) { 'with a digest' } else { 'without one' }
    New-Uv "one $d"; $net.cut = 'error'; $bad = Get-Uv; $net.cut = 'short'; $short = Get-Uv; $net.cut = $false
    Check "a download that was cut off is not used, $with" ($bad -eq 'connection lost' -and $short -match 'did not arrive whole' -and (Get-Uv) -eq "one $d") "$bad / $short"
    $n = $net.got; $null = Get-Uv
    Check "the same release is not downloaded again, $with" ($net.got -eq $n)
    Start-Sleep -Seconds 1; New-Uv "two, newer $d"
    Check "a new release under the same name and tag is, $with" ((Get-Uv) -eq "two, newer $d" -and $net.got -eq $n + 1)
  }

  Check 'names with a comma are two apps' ((Build 'PhotoAI,WordAI') -eq '' -and (Test-Path "$Work\out\AI Suite\WordAI\WordAI.exe"))
  Check 'an unknown name is refused' ((Build NopeAI) -match "no app 'NopeAI'")
  Check 'nothing asked for is refused' ((Build @()) -match 'nothing to build')
  Put "$brain\auth.json"; Check 'a sign-in file is refused, and the last app stays' ((Build PhotoAI) -match 'sign-in' -and (Test-Path "$app\PhotoAI.exe"))
} finally {
  if (-not $failed -and (Test-Path $Work)) { Remove-Item $Work -Recurse -Force }
}
if ($failed) { Write-Host "$failed failed; the files are in $Work" -ForegroundColor Red; exit 1 }
Write-Host 'All passed'
