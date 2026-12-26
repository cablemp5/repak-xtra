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
function Old([string]$name, [int]$days) { New-Item -ItemType Directory -Force "$root\target\$name" | Out-Null; (Get-Item "$root\target\$name").LastWriteTime = (Get-Date).AddDays(-$days) }
try {
    # the cache reads the real submodule's state: a build stopped with its patches in makes every case below miss
    Assert (Test-UatClean) 'UAssetToolRivals has changes (a stopped build left patches in?): run build.ps1 or dev.ps1 once, then this test.'
    New-Item -ItemType Directory -Force $root | Out-Null
    [IO.File]::WriteAllText("$root\build.ps1", "Run { dotnet publish a.csproj -p:TrimMode=partial }")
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
    Tools 'other edition' "other-source`nread-id"
    $held = [IO.File]::Open("$root\target\uassettool-cli\UAssetTool.exe", 'Open', 'Read', 'None') # a running copy holds the tool
    $stopped = $false
    try { Restore-UatCache $root | Out-Null } catch { $stopped = $true } finally { $held.Dispose() }
    Assert $stopped 'A tool held open must stop the restore.'
    Assert (-not (Test-Path "$root\target\uassettool-cli\uassettool-cli")) 'A held tool must never get the cache copied inside its folder.'
    Assert ((Get-Content -Raw "$root\target\uassettool\UAssetTool.dll") -eq 'dll other edition') 'A stopped restore must leave the library with its own command line, not a mixed pair.'
    Tools 'other edition' "other-source`nread-id"
    $held = [IO.File]::Open("$root\target\uassettool\UAssetTool.dll", 'Open', 'Read', 'None') # the library held this time
    $stopped = $false
    try { Restore-UatCache $root | Out-Null } catch { $stopped = $true } finally { $held.Dispose() }
    Assert $stopped 'A held library must stop the restore.'
    Assert (-not (Test-Path "$root\target\uassettool-cli\UAssetTool.exe")) 'A held library must not end up beside the cached command line.'
    [IO.File]::WriteAllText("$root\build.ps1", "Run { dotnet publish a.csproj -p:TrimMode=full }")
    Assert ((Get-UatCache $root) -ne $cache) 'A changed publish command must use another entry.'
    Assert (-not (Restore-UatCache $root)) 'A changed publish command must not reuse the old tools.'
    [IO.File]::WriteAllText("$root\build.ps1", "Run { dotnet publish a.csproj -p:TrimMode=partial }")
    Remove-Item "$cache\uassettool-cli\UAssetTool.exe"
    Assert (-not (Restore-UatCache $root)) 'An entry missing the command line must not restore.'
    Tools 'built' "$id`nread-id"; Save-UatCache $root
    [IO.File]::WriteAllText("$cache\uassettool\UAssetTool.source", "older-source`nread-id")
    Assert (-not (Restore-UatCache $root)) 'An entry stamped with another source must not restore.'
    $hex = { param($n) ('{0:x64}' -f $n) + '-0000000' + $n }
    foreach ($n in 1..4) { Old "uassettool-$(& $hex $n)" $n }
    Old "uassettool-$(& $hex 5).partial-42" 2
    Old "uassettool-$(& $hex 6).partial-43" 0
    Tools 'built' "$id`nread-id"; Save-UatCache $root
    $kept = @(Get-ChildItem "$root\target" -Directory | Where-Object Name -match '^uassettool-[0-9a-f]{64}-[0-9a-f]{8}$')
    Assert ($kept.Count -eq 3 -and ($kept.FullName -contains $cache)) "Pruning must keep the newest three, this one included (kept $($kept.Count))."
    Assert (-not (Test-Path "$root\target\uassettool-$(& $hex 5).partial-42")) 'A day-old partial entry must go.'
    Assert (Test-Path "$root\target\uassettool-$(& $hex 6).partial-43") 'A fresh partial entry (a build still saving) must stay.'
    # Exercise the standalone build with a fake publisher and no real tools.
    New-Item -ItemType Directory -Path "$root\scripts", "$root\UAssetToolRivals\src\UAssetTool", "$root\temp_build" | Out-Null
    New-Item -ItemType File -Path "$root\UAssetToolRivals\src\UAssetTool\UAssetToolNative.csproj" | Out-Null
    Copy-Item "$PSScriptRoot\Build-Submodule.ps1" "$root\scripts"
    [IO.File]::WriteAllText("$root\temp_build\UAssetTool.dll", 'stale')
    function dotnet {
        $global:LASTEXITCODE = $publishExit
        if (!$publishExit) {
            $out = $args[-1]
            New-Item -ItemType Directory -Force -Path $out | Out-Null
            [IO.File]::WriteAllText("$out\UAssetTool.dll", 'plain')
        }
    }
    Push-Location
    try {
        $publishExit = 1
        $failed = $false
        try { & "$root\scripts\Build-Submodule.ps1" } catch { $failed = $true }
        Assert ($failed -and (Get-Content "$root\target\uassettool\UAssetTool.dll") -eq 'dll built') 'A failed publish must leave the stamped pair intact.'
        $publishExit = 0
        & "$root\scripts\Build-Submodule.ps1"
        Assert ((Get-Content "$root\target\uassettool\UAssetTool.dll") -eq 'plain') 'The standalone build did not copy its output.'
        foreach ($dir in 'uassettool', 'uassettool-cli') { Assert (-not (Test-Path "$root\target\$dir\UAssetTool.source")) 'A plain DLL must invalidate the patched pair.' }
    } finally { Pop-Location }
    Write-Output 'UAssetTool cache: empty, save, restore, held command line, held library, publish flags, missing tool, other source, and pruning passed.'
} finally {
    $absolute = [IO.Path]::GetFullPath($root)
    if (-not $absolute.StartsWith($targetRoot + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Fixture cleanup escaped target.' }
    if (Test-Path -LiteralPath $absolute) { Remove-Item -LiteralPath $absolute -Recurse -Force }
}
