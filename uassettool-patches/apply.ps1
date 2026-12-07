# repakxtra: Use-UatPatches { ... } runs the block with every uassettool-patches\*.patch applied to the UAssetToolRivals
# submodule, and takes them out again afterwards, even when the block fails. Patches left in by a build stopped halfway
# come out first. A patch that no longer applies (the submodule moved on) stops the build: refresh it from the new code.
function Use-UatPatches([scriptblock]$block) {
    $sub = Join-Path $PSScriptRoot '..\UAssetToolRivals'
    $patches = @(Get-ChildItem (Join-Path $PSScriptRoot '*.patch') | Sort-Object Name)
    if (git -C $sub status --porcelain --untracked-files=no) {
        # newest first: later patches edit lines of earlier ones, so an earlier one only comes out after them
        foreach ($p in ($patches | Sort-Object Name -Descending)) {
            # cmd keeps git's expected "does not apply" stderr from becoming a PowerShell 5.1 error
            cmd /c "git -C `"$sub`" apply --reverse --check `"$($p.FullName)`" >nul 2>&1"
            if ($LASTEXITCODE -eq 0) { cmd /c "git -C `"$sub`" apply --reverse --whitespace=nowarn `"$($p.FullName)`"" }
        }
        if (git -C $sub status --porcelain --untracked-files=no) { throw 'UAssetToolRivals has changes that are not repakxtra''s patches: commit or undo them there first.' }
    }
    $applied = @()
    try {
        foreach ($p in $patches) {
            cmd /c "git -C `"$sub`" apply --whitespace=nowarn `"$($p.FullName)`""
            if ($LASTEXITCODE -ne 0) { throw "$($p.Name) no longer applies to UAssetToolRivals: refresh it (uassettool-patches\README.md)." }
            $applied += $p
        }
        & $block
    } finally {
        [array]::Reverse($applied)
        foreach ($p in $applied) { cmd /c "git -C `"$sub`" apply --reverse --whitespace=nowarn `"$($p.FullName)`"" }
    }
}

# What the tools were built from: the submodule's commit and every patch, written as UAssetTool.source beside both
# builds once they are published (dev.ps1, build.ps1). The app keys its saved mod checks on it (xtra_vfx.rs tools_id):
# two builds of the same source differ byte for byte, so keying on the bytes checked every mod again after each rebuild.
function Get-UatSourceId {
    $sub = Join-Path $PSScriptRoot '..\UAssetToolRivals'
    $parts = @(git -C $sub rev-parse HEAD) + @(Get-ChildItem (Join-Path $PSScriptRoot '*.patch') | Sort-Object Name | ForEach-Object { "$($_.Name) $((Get-FileHash $_.FullName).Hash)" })
    $bytes = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes($parts -join "`n"))
    -join ($bytes | ForEach-Object { $_.ToString('x2') })
}
# Its second line: the same without the patches that only change how a mod is packed (*-packaging.patch) or what memory
# the tool keeps (*-memory.patch). The app keys
# its mod checks on that line (xtra_vfx.rs tools_id), so builds that read files the same way (the two editions of one
# version) share them. build.ps1 -SkipTools compares the first line, which still tells the editions apart.
function Get-UatReadId {
    $sub = Join-Path $PSScriptRoot '..\UAssetToolRivals'
    $parts = @(git -C $sub rev-parse HEAD) + @(Get-ChildItem (Join-Path $PSScriptRoot '*.patch') | Where-Object Name -notmatch '-(packaging|memory)\.patch$' | Sort-Object Name | ForEach-Object { "$($_.Name) $((Get-FileHash $_.FullName).Hash)" })
    $bytes = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes($parts -join "`n"))
    -join ($bytes | ForEach-Object { $_.ToString('x2') })
}
# Builds the library and the command line from the patched submodule into a temporary folder, then deletes it: proof that
# a new submodule pin or a patch change still applies and builds. sync-upstream.ps1 runs it before it pushes (CI skips the
# submodule, so CI stays green on a pin that breaks a patch). Throws on the first failure.
function Test-UatBuild {
    $uat = Join-Path $PSScriptRoot '..\UAssetToolRivals\src\UAssetTool' # not $sub: Use-UatPatches has its own
    $out = Join-Path ([IO.Path]::GetTempPath()) "repakxtra-uat-check-$PID"
    # the NativeAOT link step looks for vswhere, which lives in the Visual Studio Installer folder (as in build.ps1)
    $vsInstaller = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer"
    if ($env:PATH -notlike "*$vsInstaller*") { $env:PATH = "$vsInstaller;$env:PATH" }
    $builds = @(
        @('UAssetToolNative.csproj', 'lib'),
        @('UAssetTool.csproj', 'cli', '-p:PublishAot=true', '-p:TrimMode=partial', '-p:PublishSingleFile=false', '-p:IlcOptimizationPreference=Speed')
    )
    try {
        Use-UatPatches {
            foreach ($b in $builds) {
                Remove-Item "$uat\obj", "$uat\bin" -Recurse -Force -ErrorAction SilentlyContinue
                & dotnet publish "$uat\$($b[0])" -c Release -r win-x64 -p:DebugType=none -p:DebugSymbols=false -o "$out\$($b[1])" @($b | Select-Object -Skip 2)
                if ($LASTEXITCODE -ne 0) { throw "UAssetToolRivals\src\UAssetTool\$($b[0]) did not build with the patches applied." }
            }
        }
    } finally {
        Remove-Item "$uat\obj", "$uat\bin", $out -Recurse -Force -ErrorAction SilentlyContinue
    }
    Write-Host 'UAssetTool builds with every patch applied.' -ForegroundColor Green
}
function Write-UatSource {
    $id = "$(Get-UatSourceId)`n$(Get-UatReadId)"
    foreach ($dir in @('target\uassettool', 'target\uassettool-cli')) { [IO.File]::WriteAllText((Join-Path (Join-Path $PSScriptRoot '..') "$dir\UAssetTool.source"), $id) }
}
# Test builds reuse the tools built from the same source (Get-UatSourceId) instead of publishing both again: each source
# keeps both tools in target\uassettool-<id>-<publish>\, so the two editions no longer rebuild over each other. Releases always
# publish fresh tools (build.ps1). An entry appears under its name only once both tools are in it (written aside, then
# renamed), and only the newest three are kept.
# The folder name also carries build.ps1's publish commands and the .NET SDK version, so a changed flag or SDK builds fresh tools
function Get-UatCache([string]$root) {
    $publish = (Select-String -LiteralPath (Join-Path $root 'build.ps1') -Pattern 'dotnet publish' -ErrorAction SilentlyContinue | ForEach-Object Line) -join "`n"
    $publish += "`n$(try { dotnet --version 2>$null } catch { '' })" # no dotnet on PATH: a cache hit still works
    $bytes = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes($publish))
    Join-Path $root "target\uassettool-$(Get-UatSourceId)-$(-join ($bytes[0..3] | ForEach-Object { $_.ToString('x2') }))"
}
# an edited submodule, new untracked files included (the SDK compiles every .cs it finds), is no known source
function Test-UatClean { -not (git -C (Join-Path $PSScriptRoot '..\UAssetToolRivals') status --porcelain -- .) }
function Restore-UatCache([string]$root) {
    if (-not (Test-UatClean)) { return $false }
    $cache = Get-UatCache $root
    $id = Get-UatSourceId
    foreach ($dir in 'uassettool', 'uassettool-cli') {
        $stamp = Get-Content -Raw -LiteralPath "$cache\$dir\UAssetTool.source" -ErrorAction SilentlyContinue
        if ((("$stamp".Trim()) -split "`r?`n")[0] -ne $id) { return $false }
    }
    if (-not (Test-Path -LiteralPath "$cache\uassettool\UAssetTool.dll") -or -not (Test-Path -LiteralPath "$cache\uassettool-cli\UAssetTool.exe")) { return $false }
    # Both old tools go before either new one comes in, so a tool held open by a running copy stops the restore with no
    # mixed pair: at worst a tool is missing, and the next build or dev.ps1 publishes it again
    foreach ($dir in 'uassettool-cli', 'uassettool') {
        $dest = Join-Path $root "target\$dir"
        if (Test-Path -LiteralPath $dest) {
            try { Remove-Item -LiteralPath $dest -Recurse -Force -ErrorAction Stop }
            catch { throw "target\$dir is in use (a dev copy or another program runs a tool from it): close it, then build again. $_" }
        }
    }
    foreach ($dir in 'uassettool', 'uassettool-cli') { Copy-Item -LiteralPath "$cache\$dir" -Destination (Join-Path $root "target\$dir") -Recurse }
    (Get-Item -LiteralPath $cache).LastWriteTime = Get-Date # the newest three are the ones last used
    $true
}
function Save-UatCache([string]$root) {
    if (-not (Test-UatClean)) { return } # tools built with untracked files in the source are not this source id's
    $cache = Get-UatCache $root
    $temp = "$cache.partial-$PID"
    Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $temp | Out-Null
    foreach ($dir in 'uassettool', 'uassettool-cli') { Copy-Item -LiteralPath (Join-Path $root "target\$dir") -Destination "$temp\$dir" -Recurse }
    Remove-Item -LiteralPath $cache -Recurse -Force -ErrorAction SilentlyContinue
    Rename-Item -LiteralPath $temp -NewName (Split-Path $cache -Leaf)
    $entries = @(Get-ChildItem -LiteralPath (Join-Path $root 'target') -Directory | Where-Object Name -match '^uassettool-[0-9a-f]{64}-[0-9a-f]{8}(\.partial-\d+)?$')
    $entries | Where-Object Name -notlike '*.partial-*' | Sort-Object LastWriteTime -Descending | Select-Object -Skip 3 | Remove-Item -Recurse -Force
    # what a stopped build left half written
    $entries | Where-Object { $_.Name -like '*.partial-*' -and $_.LastWriteTime -lt (Get-Date).AddDays(-1) } | Remove-Item -Recurse -Force
}
