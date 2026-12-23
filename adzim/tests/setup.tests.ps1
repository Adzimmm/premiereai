#Requires -Version 7
<#
.SYNOPSIS
  The light setup, for real but under another name and AppId ("AI Suite Test"): an old setup's apps, tools, files and
  shortcuts stay through the update, and uninstalling takes the apps away and leaves what is not AI Suite's.

  pwsh adzim\tests\setup.tests.ps1 [-Work <empty folder>]      needs Inno Setup 6 and dist\windows\AI Suite\AI Suite.exe
#>
param(
  [string] $Work = (Join-Path ([IO.Path]::GetTempPath()) "ai-suite-setup-test-$PID"),
  [string] $Suite = (Join-Path $PSScriptRoot '..\..\dist\windows\AI Suite')
)
$ErrorActionPreference = 'Stop'
$failed = 0
function Check([string] $What, [bool] $Ok) {
  if ($Ok) { Write-Host "ok      $What" } else { Write-Host "FAILED  $What" -ForegroundColor Red; $script:failed++ }
}
function Run([string] $Exe, [string[]] $With) {
  $p = Start-Process -FilePath $Exe -ArgumentList $With -PassThru -Wait
  if ($p.ExitCode -ne 0) { throw "$Exe ended with $($p.ExitCode)" }
}
function Put([string] $Path, [string] $Text = 'x') {
  New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
  [IO.File]::WriteAllText($Path, $Text)
}
function Get-Files([string] $Dir) {
  Get-ChildItem -LiteralPath $Dir -Recurse -Force -File | Where-Object { $_.Name -notmatch '^unins|^AI Suite\.exe$|^LICENSE|^NOTICE' } |
    ForEach-Object { "$([IO.Path]::GetRelativePath($Dir, $_.FullName)) $((Get-FileHash -LiteralPath $_.FullName).Hash)" } | Sort-Object
}
function New-Shortcut([string] $Lnk, [string] $To) {
  $s = (New-Object -ComObject WScript.Shell).CreateShortcut($Lnk); $s.TargetPath = $To; $s.Save()
}

$app = Join-Path $Work 'app'; $old = Join-Path $Work 'old'; $mine = Join-Path $Work 'mine'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'AI Suite Test'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{5D0C9B1E-7A44-4B53-9C0F-2F6E8A1D3C70}_is1'
$realKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{B7D4E2A9-3C61-4F8E-A0D5-1E9C7F42A6B3}_is1'
function Get-Real { if (Test-Path $realKey) { Get-ItemProperty $realKey | Select-Object * -ExcludeProperty PS* | ConvertTo-Json -Compress } else { 'none' } }
if ((Test-Path $app) -or (Test-Path $key)) { throw 'a test install is there already: uninstall AI Suite Test first' }
$real = Get-Real
$quiet = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/TASKS=""'
try {
  # ---- a setup of the old kind (0.23.x): tick boxes, the apps and tools inside, unticked apps removed
  Put "$old\AI Suite.exe" 'old launcher'
  foreach ($n in 'PhotoAI', 'WordAI', 'GridAI') {
    Put "$old\$n\$n.exe" "$n program"; Put "$old\$n\adzim\build.json" "{""app_name"":""$n""}"; Put "$old\$n\adzim\icon.ico" 'icon'
  }
  Put "$old\tools\uv.exe" 'uv'; Put "$old\tools\build.json" '{}'; Put "$old\tools\python\python.exe" 'python'
  $c = 'PhotoAI', 'WordAI', 'GridAI'
  $iss = @"
[Setup]
AppId={{5D0C9B1E-7A44-4B53-9C0F-2F6E8A1D3C70}
AppName=AI Suite Test
AppVersion=0.23.3
DefaultDirName={localappdata}\Programs\AI Suite Test
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=$Work
OutputBaseFilename=old-setup
ArchitecturesInstallIn64BitMode=x64compatible
[Types]
Name: "full"; Description: "All apps"
Name: "custom"; Description: "Choose"; Flags: iscustom
[Components]
$(($c | ForEach-Object { "Name: ""$($_.ToLower())""; Description: ""$_""; Types: full custom" }) -join "`r`n")
[Files]
Source: "$old\AI Suite.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "$old\tools\*"; DestDir: "{app}\tools"; Flags: recursesubdirs ignoreversion
$(($c | ForEach-Object { "Source: ""$old\$_\*""; DestDir: ""{app}\$_""; Components: $($_.ToLower()); Flags: recursesubdirs ignoreversion" }) -join "`r`n")
[InstallDelete]
$(($c | ForEach-Object { "Type: filesandordirs; Name: ""{app}\$_""; Check: not WizardIsComponentSelected('$($_.ToLower())')" }) -join "`r`n")
[UninstallDelete]
$(($c + 'tools', '.updates' | ForEach-Object { "Type: filesandordirs; Name: ""{app}\$_""" }) -join "`r`n")
[Tasks]
Name: "desktopicon"; Description: "AI Suite on the desktop"
[Icons]
Name: "{autoprograms}\AI Suite Test\AI Suite"; Filename: "{app}\AI Suite.exe"
$(($c | ForEach-Object { "Name: ""{autoprograms}\AI Suite Test\$_""; Filename: ""{app}\$_\$_.exe""; IconFilename: ""{app}\$_\adzim\icon.ico""; Components: $($_.ToLower())" }) -join "`r`n")
"@
  [IO.File]::WriteAllText("$Work\old.iss", $iss)
  $iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
  & $iscc /Q "$Work\old.iss" | Out-Host
  if ($LASTEXITCODE) { throw 'the old setup did not compile' }
  Run "$Work\old-setup.exe" ($quiet + '/COMPONENTS="photoai,wordai"' + "/DIR=""$app""")
  Check 'the old setup put in the ticked apps only' ((Test-Path "$app\PhotoAI\PhotoAI.exe") -and -not (Test-Path "$app\GridAI"))

  # ---- what the PC has by the time of the update
  Put "$app\PhotoAI\added by an update.dll" 'new'                       # AI Suite updated PhotoAI
  Put "$app\ChartAI\ChartAI.exe" 'chart'; Put "$app\ChartAI\adzim\build.json" '{}'   # and installed an app no setup knows
  New-Shortcut "$menu\ChartAI.lnk" "$app\ChartAI\ChartAI.exe"
  Put "$app\.updates\part" 'half a download'
  Put "$app\My songs\one.txt" 'mine'                                    # not AI Suite's: no adzim\build.json
  Put "$mine\project.txt" 'my project'; Put "$mine\adzim\build.json" '{}'
  New-Item -ItemType Junction -Path "$app\Linked" -Target $mine | Out-Null            # a link that looks like an app
  New-Item -ItemType Junction -Path "$app\ChartAI\out" -Target $mine | Out-Null       # and one inside an app
  New-Shortcut "$menu\Other.lnk" "$env:WINDIR\notepad.exe"
  $before = Get-Files $app
  $links = (Get-ChildItem $menu).Name

  # ---- the update
  & "$PSScriptRoot\..\build-windows.ps1" -Setup -TestSetup -Suite $Suite -Out "$Work\new" 6>$null
  $new = Get-Item "$Work\new\AI-Suite-Test-Setup-*.exe"
  Check "the setup is small ($([math]::Round($new.Length / 1MB, 1)) MB)" ($new.Length -lt 15MB)
  Run $new.FullName ($quiet + "/LOG=""$Work\update.log""")   # no /DIR: it must find the old folder itself
  Check 'the launcher is the new one' ((Get-FileHash "$app\AI Suite.exe").Hash -eq (Get-FileHash "$Suite\AI Suite.exe").Hash)
  Check 'apps, tools and the user''s files are as they were' (-not (Compare-Object $before (Get-Files $app)))
  Check 'every shortcut is still there' (-not (Compare-Object $links (Get-ChildItem $menu).Name))
  Check 'one entry in Windows'' list of apps' ((Get-ItemProperty $key).DisplayVersion -ne '0.23.3')
  Run $new.FullName ($quiet + "/LOG=""$Work\again.log""")
  Check 'installing it again changes nothing' (-not (Compare-Object $before (Get-Files $app)))

  # ---- uninstall
  Run "$app\unins000.exe" ('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=""$Work\uninstall.log""")
  $wait = [datetime]::Now.AddSeconds(20); while ((Test-Path "$app\unins000.exe") -and [datetime]::Now -lt $wait) { Start-Sleep -Milliseconds 200 }
  $gone = 'PhotoAI', 'WordAI', 'ChartAI', 'tools', '.updates', 'AI Suite.exe' | Where-Object { Test-Path "$app\$_" }
  Check "the apps, tools and launcher are gone $gone" (-not $gone)
  Check 'a folder that is not an app stays' (Test-Path "$app\My songs\one.txt")
  Check 'what a link points to stays' ((Get-Content "$mine\project.txt") -eq 'my project' -and (Test-Path "$mine\adzim\build.json"))
  Check 'only the shortcut to another program stays' (((Get-ChildItem $menu).Name -join ',') -eq 'Other.lnk')
  Check 'Windows no longer lists it' (-not (Test-Path $key))

  # ---- a PC that never had the old setup: a tools folder that is not AI Suite's
  foreach ($ours in $false, $true) {
    $app2 = Join-Path $Work "fresh-$ours"
    Run $new.FullName ($quiet + "/DIR=""$app2""")
    Put "$app2\tools\uv.exe" 'uv'; if ($ours) { Put "$app2\tools\build.json" '{}' } else { Put "$app2\tools\hammer.txt" 'mine' }
    Run "$app2\unins000.exe" ('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
    $wait = [datetime]::Now.AddSeconds(20); while ((Test-Path "$app2\unins000.exe") -and [datetime]::Now -lt $wait) { Start-Sleep -Milliseconds 200 }
    if ($ours) { Check 'the shared tools go' (-not (Test-Path "$app2\tools")) } else { Check 'a tools folder that is not AI Suite''s stays' (Test-Path "$app2\tools\hammer.txt") }
  }
} finally {
  if (Test-Path "$app\unins000.exe") { Start-Process "$app\unins000.exe" '/VERYSILENT', '/SUPPRESSMSGBOXES' -Wait }
  if (Test-Path $menu) { Remove-Item -LiteralPath $menu -Recurse -Force }
  foreach ($l in "$app\Linked", "$app\ChartAI\out") { if (Test-Path $l) { [IO.Directory]::Delete($l) } }   # the link, not what it points to
  Check 'the real AI Suite of this PC is as it was' ((Get-Real) -eq $real)
}
Write-Host "Logs: $Work"
if ($failed) { Write-Host "$failed failed" -ForegroundColor Red; exit 1 }
Write-Host 'All passed'
