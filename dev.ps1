# Live dev copy: the real app (your library, the real backend) from the folder as it is, uncommitted edits included.
#   .\dev.ps1    starts it; interface edits show about a second after a save, Rust edits rebuild and reopen the app.
#                Stop it with Ctrl+C in this window (or close the app window).
# The first start compiles a debug build (several minutes); later starts reuse it. It marks itself (amber "xtra",
# "dev build" in the version line). It is the real app: mods, Setup and %APPDATA%\repakxtra are the stable copy's, and loadouts
# and settings are shared both ways with it, the newest save winning (custom/devStorage.ts). The app runs one copy at a
# time: close the stable repakxtra first. Before a PR, a real .\build.ps1 -Test is still the final check.
#   .\dev.ps1 -Sandbox   the same app on a fresh PC, for trying first-launch setup: its settings, WebView storage, desktop
#                and preview kit live in %LOCALAPPDATA%\repakxtra-sandbox (emptied at each start, -Keep keeps it), the game
#                it finds is an empty fake one there, and Blender counts as missing until a simulated install. The
#                bypass, Project Galacta and the preview kit install for real, into the sandbox. Your library is never touched.
#   .\dev.ps1 -Sandbox -Installs   with a fake Epic and a fake Loading Bay install beside it, to try the install picker.
param([switch]$Sandbox, [switch]$Keep, [switch]$Installs)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$env:VITE_REPAKXTRA_TEST = ''
$env:REPAKXTRA_BUILD = 'dev'
# vswhere: the .NET NativeAOT linker step calls it to find MSVC
$env:PATH = "$env:USERPROFILE\.cargo\bin;${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer;$env:PATH"

if (Get-Process repakxtra, REPAK-X -ErrorAction SilentlyContinue) { throw 'Close the running repakxtra first: the app runs one copy at a time.' }
# The backend copies UAssetTool from here into the debug folder (repak-x\build.rs); publish it once if it is missing
$uat = 'target\uassettool\UAssetTool.dll'
$cli = 'target\uassettool-cli\UAssetTool.exe'
# either one missing (a publish that failed halfway), or older than a patch (a new or changed fix)
$stale = { param($f) -not (Test-Path $f) -or (Get-ChildItem uassettool-patches\*.patch | Where-Object LastWriteTime -gt (Get-Item $f).LastWriteTime) }
# or with no source stamp (the app keys its mod checks on it, uassettool-patches\apply.ps1), or built from another patch
# set (the other edition: a patch it has and this one lacks changes no timestamp here)
. .\uassettool-patches\apply.ps1 # with repakxtra's fixes, as build.ps1 builds it
$src = 'target\uassettool-cli\UAssetTool.source'
$was = @(if (Test-Path $src) { ("$(Get-Content -Raw $src)".Trim()) -split "`r?`n" }) # @(): 5.1 unwraps one line to a string
if ((& $stale $uat) -or (& $stale $cli) -or $was[0] -ne (Get-UatSourceId)) {
    Use-UatPatches {
        Remove-Item UAssetToolRivals\src\UAssetTool\obj, UAssetToolRivals\src\UAssetTool\bin -Recurse -Force -ErrorAction SilentlyContinue
        dotnet publish UAssetToolRivals/src/UAssetTool/UAssetToolNative.csproj -c Release -r win-x64 -p:DebugType=none -p:DebugSymbols=false -o target/uassettool
        if ($LASTEXITCODE -ne 0) { throw 'UAssetTool did not build.' }
        # its command line too (xtra_uat_cli.rs falls back to target\uassettool-cli), from the same patched source
        Remove-Item UAssetToolRivals\src\UAssetTool\obj, UAssetToolRivals\src\UAssetTool\bin -Recurse -Force -ErrorAction SilentlyContinue
        dotnet publish UAssetToolRivals/src/UAssetTool/UAssetTool.csproj -c Release -r win-x64 -p:PublishAot=true -p:TrimMode=partial -p:PublishSingleFile=false -p:IlcOptimizationPreference=Speed -p:DebugType=none -p:DebugSymbols=false -o target/uassettool-cli
        if ($LASTEXITCODE -ne 0) { throw 'The UAssetTool command line did not build.' }
    }
    Write-UatSource
} elseif ($was.Count -eq 1) { Write-UatSource } # a stamp from before its second line, the read id the app keys its checks on
# repak-x\build.rs copies these only when it reruns, which an incremental dev build skips: put them beside the debug exe
New-Item -ItemType Directory -Force target\debug\data | Out-Null
Copy-Item target\uassettool\UAssetTool.dll target\debug\ -Force
Copy-Item repak-x\src\data\character_data.json target\debug\data\ -Force
$env:SKIP_UASSET_TOOL_BUILD = '1'
# WebView2's debugging port, on this PC only, so tools can screenshot and click through the dev copy; the stable and test
# copies never open it
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = ('--remote-debugging-port=9223 ' + $env:REPAKXTRA_BROWSER_ARGS).Trim() # REPAKXTRA_BROWSER_ARGS: more arguments, to try a browser flag
if ($Sandbox) {
    $box = Join-Path $env:LOCALAPPDATA 'repakxtra-sandbox'
    if (-not $Keep) { Remove-Item $box -Recurse -Force -ErrorAction SilentlyContinue }
    $game = "$box\Game\MarvelRivals\MarvelGame\Marvel"
    New-Item -ItemType Directory -Force "$box\AppData\Roaming", "$box\AppData\Local", "$box\Desktop", "$game\Binaries\Win64", "$game\Content\Paks" | Out-Null
    # the build tools stay on the real profile; the app (Windows' known folders follow these variables) gets the sandbox
    if (-not $env:CARGO_HOME) { $env:CARGO_HOME = "$env:USERPROFILE\.cargo" }
    if (-not $env:RUSTUP_HOME) { $env:RUSTUP_HOME = "$env:USERPROFILE\.rustup" }
    $env:USERPROFILE = $box
    $env:APPDATA = "$box\AppData\Roaming"
    $env:LOCALAPPDATA = "$box\AppData\Local"
    $env:REPAKXTRA_SANDBOX_GAME = "$game\Content\Paks" # utils.rs find_marvel_rivals, debug builds only
    Remove-Item Env:REPAKXTRA_SANDBOX_INSTALLS -ErrorAction SilentlyContinue
    if ($Installs) {
        $env:REPAKXTRA_SANDBOX_INSTALLS = $box
        $epic = "$box\Epic Games\MarvelRivals"
        foreach ($at in $epic, "$box\Loading Bay Games\Marvel Rivals") {
            New-Item -ItemType Directory -Force "$at\MarvelGame\Marvel\Content\Paks", "$at\MarvelGame\Marvel\Binaries\Win64" | Out-Null
        }
        New-Item -ItemType Directory -Force "$box\EpicManifests" | Out-Null
        # as Epic's launcher writes them: one for each game, here with one cut short beside it
        @{ DisplayName = 'Marvel Rivals'; InstallLocation = $epic } | ConvertTo-Json | Set-Content -Encoding UTF8 "$box\EpicManifests\rivals.item"
        '{ "InstallLocation": "C:\\cut' | Set-Content "$box\EpicManifests\broken.item"
    }
    $env:REPAKXTRA_SANDBOX_BLENDER = '1'                # xtra_kit.rs, debug builds only
    Write-Host "Sandbox: $box"
}
Set-Location repak-x
# Its own port (5180), so it never collides with the browser preview (npm run dev, 5173)
$tauriArgs = @('tauri', 'dev', '--config', 'tauri.dev.conf.json')
npx @tauriArgs
if ($LASTEXITCODE -ne 0) { throw 'The dev copy stopped with an error.' }
