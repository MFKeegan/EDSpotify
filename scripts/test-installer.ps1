# Installs, updates and uninstalls the built setup in a temporary folder.
# Meant for CI: it would replace the shortcuts of a real install.
$ErrorActionPreference = 'Stop'
$setup = Get-ChildItem "$PSScriptRoot\..\dist\EDSpotify-Setup-*.exe" |
    Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $setup) { throw 'Build the installer first' }
$dir = Join-Path ([IO.Path]::GetTempPath()) 'EDSpotify installer test'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'EDSpotify.lnk'
if (Test-Path $link) { throw 'EDSpotify is already installed here' }

function Assert($ok, $what) {
    if (-not $ok) { throw "Failed: $what" }
    Write-Host "ok: $what"
}
function Install {
    $p = Start-Process $setup.FullName "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$dir`"" -PassThru -Wait
    Assert ($p.ExitCode -eq 0) 'setup succeeded'
}

Install
Assert ((Test-Path "$dir\EDSpotify.exe") -and (Test-Path $link)) 'program and shortcut installed'
Add-Content "$dir\config.ini" '; mine'
Install
Assert (Select-String '^; mine' "$dir\config.ini" -Quiet) 'settings kept on update'
$p = Start-Process "$dir\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES' -PassThru -Wait
Assert ($p.ExitCode -eq 0) 'uninstall succeeded'
for ($i = 0; $i -lt 20 -and (Test-Path $dir); $i++) { Start-Sleep -Milliseconds 500 }
Assert (-not (Test-Path $dir) -and -not (Test-Path $link)) 'nothing left behind'
