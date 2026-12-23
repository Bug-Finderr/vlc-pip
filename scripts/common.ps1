$ErrorActionPreference = "Stop"
$pipDir = "$env:APPDATA\vlc\pip"
$menuEntry = "$env:APPDATA\vlc\lua\extensions\pip.lua"

function Assert-VlcClosed {
    if (Get-Process vlc -ErrorAction SilentlyContinue) { throw "Close VLC first, then run this again." }
}

function Remove-IfPresent([string[]]$paths) {
    $paths | Where-Object { Test-Path -LiteralPath $_ } | Remove-Item -Recurse -Force
}

# VLC finds plugins outside its own folder only through this user variable.
function Set-PluginPath([switch]$remove) {
    # VLC cannot read a path with non-ASCII letters, but its short 8.3 form works.
    $short = (New-Object -ComObject Scripting.FileSystemObject).GetFolder($pipDir).ShortPath
    $current = [Environment]::GetEnvironmentVariable("VLC_PLUGIN_PATH", "User")
    $paths = @($current -split ';' | Where-Object { $_ -and $_ -notin $pipDir, $short })
    if (-not $remove) {
        $dir = if ($pipDir -match '[^\x20-\x7E]') { $short } else { $pipDir }
        if ($dir -match '[^\x20-\x7E]') { throw "VLC cannot load plugins from $pipDir" }
        $paths += $dir
    }
    [Environment]::SetEnvironmentVariable("VLC_PLUGIN_PATH", ($paths -join ';'), "User")
}

# Version 2 was a background helper started at login, plus a Lua interface set in vlcrc.
function Remove-Version2 {
    Get-Process pip-helper -ErrorAction SilentlyContinue |
        Where-Object Path -eq "$pipDir\pip-helper.exe" |
        ForEach-Object { $_.Kill(); $_.WaitForExit() }
    Remove-IfPresent @(
        "$pipDir\pip-helper.exe"
        "$env:APPDATA\vlc\lua\intf\pip.lua"
        "$([Environment]::GetFolderPath('Startup'))\VLC PiP Daemon.lnk"
        "$env:TEMP\vlc-pip.state"
        "$env:TEMP\vlc-pip-request.txt"
        "$env:TEMP\vlc-pip-media.txt"
        "$env:TEMP\vlc-pip-daemon.alive"
        "$env:TEMP\vlc-pip-status.json"
        "$env:TEMP\vlc-pip-crash.txt"
    )

    $vlcrc = "$env:APPDATA\vlc\vlcrc"
    if (-not (Test-Path $vlcrc)) { return }
    $text = [IO.File]::ReadAllText($vlcrc)
    if ($text -notmatch '(?m)^lua-intf=pip\s*$') { return }
    $text = $text -replace '(?m)^lua-intf=pip(?=\s*$)', '#lua-intf='
    $text = $text -replace '(?m)^extraintf=luaintf(?=\s*$)', '#extraintf='
    $text = $text -replace '(?m)^(extraintf=.*?):luaintf\b', '$1' -replace '(?m)^extraintf=luaintf:', 'extraintf='
    [IO.File]::WriteAllText($vlcrc, $text)
}
