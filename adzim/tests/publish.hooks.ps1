# A folder in the place of GitHub, for publish.tests.ps1 (publish-apps.ps1 -TestHooks): $env:FAKE_HUB\<release>\<files>,
# with "latest" (a text file) and, for a draft, <release>.draft. log.txt tells what was changed. during.ps1, when there,
# runs once after the first upload: someone else at work. limits.ps1 may set smaller limits.
$hub = $env:FAKE_HUB
$VerifyTries = 2; $VerifyWait = 0
function Invoke-Gh { throw 'a test must not call gh' }
function Note([string] $What) { Add-Content -LiteralPath "$hub\log.txt" $What }
# each file has an id, as at GitHub: it stays through a rename, and a file sent again gets a new one
function Get-Id([string] $Path) {
  $id = Get-Content -LiteralPath $Path -Stream id -ErrorAction Ignore
  if (-not $id) { $id = [guid]::NewGuid().ToString(); Set-Content -LiteralPath $Path -Stream id $id }
  return $id
}
# the suite's releases are folders of the hub, an app's are <hub>\repos\<repo>\<release>
function Get-Folder([string] $Name, [string] $In) { return $(if ($In -eq $Repo) { "$hub\$Name" } else { "$hub\repos\$($In.Split('/')[1])\$Name" }) }
function Get-Release([string] $Name, [string] $In = $Repo) {
  if (Test-Path "$hub\offline") { throw 'no connection' }
  $folder = Get-Folder $Name $In
  if (-not (Test-Path $folder)) { return $null }
  return @{
    isDraft = Test-Path "$folder.draft"
    assets  = @(Get-ChildItem $folder -File | ForEach-Object { @{ name = $_.Name; digest = "sha256:$(Get-Sha $_.FullName)"; apiUrl = Get-Id $_.FullName } })
  }
}
function Get-LatestTag { if (Test-Path "$hub\latest") { return (Get-Content "$hub\latest") } }
function Save-Asset([string] $Name, [string] $File, [string] $To) { Copy-Item -LiteralPath "$hub\$Name\$File" $To -Force }
function Get-PublicList { return [IO.File]::ReadAllText("$hub\$(Get-Content "$hub\latest")\suite.json") }
function New-DraftRelease([string] $Notes) { New-Item -ItemType Directory "$hub\$Tag" | Out-Null; Set-Content "$hub\$Tag.draft" ''; Note 'draft' }
function Test-PublicCommit([string] $In, [string] $Commit) { return -not (Test-Path "$hub\not-pushed") }
function Get-PublicSize([string] $In, [string] $Name, [string] $File) {
  $folder = Get-Folder $Name $In
  if ((Test-Path "$folder.draft") -or (Test-Path "$hub\no-download")) { throw 'HTTP 404' }
  return (Get-Item "$folder\$File").Length
}
function New-AppRelease([string] $In, [string] $Name, [string] $Title, [string] $Commit, [string] $Notes) {
  $folder = Get-Folder $Name $In
  New-Item -ItemType Directory $folder | Out-Null; Set-Content "$folder.draft" $Commit; Note "draft $In"
}
function Show-AppRelease([string] $In, [string] $Name) { Remove-Item "$(Get-Folder $Name $In).draft"; Note "show $In" }
function Send-Asset([string] $File, [string] $Name = $Tag, [string] $In = $Repo) {
  Copy-Item -LiteralPath $File "$(Get-Folder $Name $In)\" -Force; Note "upload $([IO.Path]::GetFileName($File))"
  if (Test-Path "$hub\during.ps1") { Move-Item "$hub\during.ps1" "$hub\done.ps1"; . "$hub\done.ps1" }
}
# "lost" makes the next rename happen and its answer get lost, "lost-all" every one of them
function Rename-Asset($Asset, [string] $To) {
  $file = Get-ChildItem "$hub\$Tag" -File | Where-Object { (Get-Id $_.FullName) -eq $Asset.apiUrl }
  if (-not $file) { throw 'HTTP 404' }
  if ($file.Name -ne $To) {
    if (Test-Path "$hub\$Tag\$To") { throw 'already_exists' }
    if ((Test-Path "$hub\no-rename") -and $file.Name -like 'suite-next*') { throw 'HTTP 500' }
    Rename-Item -LiteralPath $file.FullName $To; Note "rename $($file.Name) $To"
  }
  if (Test-Path "$hub\between.ps1") { Move-Item "$hub\between.ps1" "$hub\done2.ps1"; . "$hub\done2.ps1" }
  if (Test-Path "$hub\lost") { Remove-Item "$hub\lost"; throw 'HTTP 502' }
  if (Test-Path "$hub\lost-all") { throw 'HTTP 502' }
}
function Set-Latest { Remove-Item "$hub\$Tag.draft"; Set-Content "$hub\latest" $Tag -NoNewline; Note 'latest' }
function Set-Notes([string] $File) { Copy-Item $File "$hub\notes.md"; Note 'notes' }
if (Test-Path "$hub\limits.ps1") { . "$hub\limits.ps1" }
