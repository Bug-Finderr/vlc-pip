. "$PSScriptRoot\common.ps1"
Assert-VlcClosed

Remove-Version2
if (Test-Path $pipDir) { Set-PluginPath -remove }
Remove-IfPresent $pipDir, $menuEntry

Write-Host "Uninstalled."
