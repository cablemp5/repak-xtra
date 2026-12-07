# Self-test for the UAssetTool cache (uassettool-patches\apply.ps1 Save-UatCache, Restore-UatCache) in a throwaway
# folder under target\. Run: powershell -NoProfile -File scripts\Test-UatCache.ps1
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\uassettool-patches\apply.ps1')
$targetRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\target'))
$root = Join-Path $targetRoot ('uat-cache-test-' + [Guid]::NewGuid().ToString('N'))
function Assert($condition, [string]$message) { if (-not $condition) { throw $message } }
function Tools([string]$text, [string]$stamp) {
    foreach ($dir in 'uassettool', 'uassettool-cli') { New-Item -ItemType Directory -Force "$root\target\$dir" | Out-Null; [IO.File]::WriteAllText("$root\target\$dir\UAssetTool.source", $stamp) }
    [IO.File]::WriteAllText("$root\target\uassettool\UAssetTool.dll", "dll $text")
    [IO.File]::WriteAllText("$root\target\uassettool-cli\UAssetTool.exe", "cli $text")
}
try {
    $id = Get-UatSourceId
    $cache = Get-UatCache $root
    Assert (-not (Restore-UatCache $root)) 'An empty cache must not restore.'
    Tools 'built' "$id`nread-id"
    Save-UatCache $root
    Assert (Test-Path "$cache\uassettool\UAssetTool.dll") 'Saving must publish the library.'
    Assert (Test-Path "$cache\uassettool-cli\UAssetTool.exe") 'Saving must publish the command line.'
    Assert (-not (Get-ChildItem "$root\target" -Directory -Filter '*.partial-*')) 'No partial entry may stay behind.'
    Tools 'other edition' "other-source`nread-id"
    Assert (Restore-UatCache $root) 'A complete entry for this source must restore.'
    Assert ((Get-Content -Raw "$root\target\uassettool\UAssetTool.dll") -eq 'dll built') 'The library must come back from the cache.'
    Assert ((Get-Content -Raw "$root\target\uassettool-cli\UAssetTool.exe") -eq 'cli built') 'The command line must come back from the cache.'
    Remove-Item "$cache\uassettool-cli\UAssetTool.exe"
    Assert (-not (Restore-UatCache $root)) 'An entry missing the command line must not restore.'
    Tools 'built' "$id`nread-id"; Save-UatCache $root
    [IO.File]::WriteAllText("$cache\uassettool\UAssetTool.source", "older-source`nread-id")
    Assert (-not (Restore-UatCache $root)) 'An entry stamped with another source must not restore.'
    foreach ($n in 1..4) { New-Item -ItemType Directory -Force ("$root\target\uassettool-" + ('{0:x64}' -f $n)) | Out-Null; (Get-Item ("$root\target\uassettool-" + ('{0:x64}' -f $n))).LastWriteTime = (Get-Date).AddDays(-$n) }
    Tools 'built' "$id`nread-id"; Save-UatCache $root
    $kept = @(Get-ChildItem "$root\target" -Directory | Where-Object Name -match '^uassettool-[0-9a-f]{64}$')
    Assert ($kept.Count -eq 3 -and ($kept.FullName -contains $cache)) "Pruning must keep the newest three, this one included (kept $($kept.Count))."
    Write-Output 'UAssetTool cache: empty, save, restore, missing tool, other source, and pruning passed.'
} finally {
    $absolute = [IO.Path]::GetFullPath($root)
    if (-not $absolute.StartsWith($targetRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Fixture cleanup escaped target.' }
    if (Test-Path -LiteralPath $absolute) { Remove-Item -LiteralPath $absolute -Recurse -Force }
}
