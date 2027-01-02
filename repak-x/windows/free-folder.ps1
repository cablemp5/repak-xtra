# Runs from setup's private temp folder before it copies. The app's own helpers can outlive it by a few seconds and hold
# files setup replaces, so only programs inside the install folder are stopped. Exit 3 prints a file that stays in use.
param([Parameter(Mandatory)][string]$Install, [Parameter(Mandatory)][string]$App)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath($Install).TrimEnd('\') + '\'
if (-not (Test-Path -LiteralPath $root -PathType Container)) { exit 0 }
# only where the app ships its helpers, the folder itself or data\, never another program's python in a subfolder
function Test-Inside($p) { try { $f = [IO.Path]::GetFullPath($p); $f.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) -and ($f.Substring($root.Length) -notmatch '\\' -or $f.Substring($root.Length) -match '^data\\') } catch { $false } }
# setup is 32-bit: Get-Process can't read a 64-bit program's path from here, Win32_Process can
$filter = (@('python', 'pythonw', 'Cue4Export', 'vgmstream-cli', 'uassettool-cli') | ForEach-Object { "Name='$_.exe'" }) -join ' OR '
# only in a folder this app's setup installed (an unzipped copy has no uninstall.exe), never someone else's Python
$ours = (Test-Path -LiteralPath ($root + "$App.exe")) -and (Test-Path -LiteralPath ($root + 'uninstall.exe'))
$ids = @(Get-WmiObject Win32_Process -Filter $filter | Where-Object { $ours } | Where-Object { Test-Inside $_.ExecutablePath } | ForEach-Object { [int]$_.ProcessId })
if ($ids) {
    Stop-Process -Id $ids -Force -ErrorAction SilentlyContinue
    Wait-Process -Id $ids -Timeout 10 -ErrorAction SilentlyContinue
}
# The app's own exe has its own check after this one. uninstall.exe may be the running uninstaller. Logs stay as they are
$skip = @("$App.exe", 'uninstall.exe')
$logs = $root + 'Logs\'
# a linked folder (junction or symlink) is someone else's files, never walked into
function Get-Files($dir) {
    foreach ($i in Get-ChildItem -LiteralPath $dir -Force -ErrorAction SilentlyContinue) {
        if ($i.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
        if ($i.PSIsContainer) { Get-Files $i.FullName } else { $i }
    }
}
function Find-Held {
    foreach ($f in Get-Files $root) {
        $rel = $f.FullName.Substring($root.Length)
        if ($rel -match '\\' -and $rel -notmatch '^data\\') { continue } # setup writes only the folder itself and data\
        if ($f.FullName.StartsWith($logs, [StringComparison]::OrdinalIgnoreCase)) { continue }
        if ($f.DirectoryName.TrimEnd('\') + '\' -ieq $root -and $skip -contains $f.Name) { continue }
        if ($f.IsReadOnly) { continue } # setup replaces read-only files itself
        try { [IO.File]::Open($f.FullName, 'Open', 'ReadWrite', 'ReadWrite').Dispose() }
        catch { return $f.FullName.Substring($root.Length) }
    }
}
# a folder setup never installed to (a new folder, or one picked by hand) holds nothing of the app's to free
if (-not $ours) { exit 0 }
# an antivirus reading a file lets go within seconds
$deadline = (Get-Date).AddSeconds(15)
do {
    $held = Find-Held
    if (-not $held) { exit 0 }
    Start-Sleep -Milliseconds 500
} while ((Get-Date) -lt $deadline)
try {
    New-Item -ItemType Directory -Force -Path $logs | Out-Null
    Add-Content -LiteralPath ($logs + 'setup.log') -Value ("{0:u} setup stopped: {1} is in use" -f (Get-Date), $held)
} catch { }
$held
exit 3
