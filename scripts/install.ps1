. "$PSScriptRoot\common.ps1"
Assert-VlcClosed
if ((Test-Path "$pipDir\pip-helper.exe") -and (Test-Path "$env:TEMP\vlc-pip.state")) {
    Start-Process "$pipDir\pip-helper.exe" daemon
    throw "VLC was last closed in PiP. Open and close it once to restore its window, then run this again."
}

$root = Split-Path $PSScriptRoot
$dll = "$root\libpip_plugin.dll"
if (Test-Path "$root\plugin\Cargo.toml") {
    cargo build --release --manifest-path "$root\plugin\Cargo.toml" --config "$root\plugin\.cargo\config.toml"
    if ($LASTEXITCODE) { throw "build failed" }
    $dll = "$root\plugin\target\release\libpip_plugin.dll"
}

New-Item -ItemType Directory -Force $pipDir, (Split-Path $menuEntry) | Out-Null
Set-PluginPath
Copy-Item $dll "$pipDir\libpip_plugin.dll"
Copy-Item "$root\extension\pip.lua" $menuEntry
Remove-Version2

Write-Host "Installed. Play a video in VLC, then press Ctrl+Alt+P or use View > PiP Mode."
Write-Host "If nothing happens, sign out of Windows and back in once."
