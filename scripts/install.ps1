. "$PSScriptRoot\common.ps1"
Assert-VlcClosed

$root = Split-Path $PSScriptRoot
$dll = "$root\libpip_plugin.dll"
if (Test-Path "$root\plugin\Cargo.toml") {
    cargo build --release --manifest-path "$root\plugin\Cargo.toml"
    if ($LASTEXITCODE) { throw "build failed" }
    $dll = "$root\plugin\target\release\libpip_plugin.dll"
}

Remove-Version2
New-Item -ItemType Directory -Force $pipDir, (Split-Path $menuEntry) | Out-Null
Copy-Item $dll "$pipDir\libpip_plugin.dll"
Copy-Item "$root\extension\pip.lua" $menuEntry
Set-PluginPath

Write-Host "Installed. Play a video in VLC, then press Ctrl+Alt+P or use View > PiP Mode."
