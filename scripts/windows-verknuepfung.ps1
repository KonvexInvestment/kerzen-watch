# Baut kerzen-watch, kopiert es nach %LOCALAPPDATA%\Programs\kerzen-watch und
# legt Verknüpfungen im Startmenü und auf dem Desktop an. Danach startet es
# per Doppelklick mit dem zuletzt gezeigten Chart, ohne Konsolenfenster.
#
#   powershell -ExecutionPolicy Bypass -File scripts\windows-verknuepfung.ps1
#
# Die Adresse der TWS kommt vom letzten Start mit --host, etwa einmal
#   cargo run --release -p kerzen-watch -- SPY 5m --host <Mac-IP>
# Das Log steht in %APPDATA%\kerzen-watch\kerzen-watch.log.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

cargo build --release -p kerzen-watch
if ($LASTEXITCODE -ne 0) { throw "cargo build fehlgeschlagen" }

$dir = Join-Path $env:LOCALAPPDATA 'Programs\kerzen-watch'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$exe = Join-Path $dir 'kerzen-watch.exe'
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
Copy-Item -Force (Join-Path $target 'release\kerzen-watch.exe') $exe

$shell = New-Object -ComObject WScript.Shell
foreach ($folder in @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop'))) {
    $link = $shell.CreateShortcut((Join-Path $folder 'kerzen-watch.lnk'))
    $link.TargetPath = $exe
    $link.WorkingDirectory = $dir
    $link.Description = 'kerzen-watch: Kerzen-Chart live von der TWS'
    $link.Save()
}
Write-Output "kerzen-watch: $exe, Verknüpfungen im Startmenü und auf dem Desktop"
