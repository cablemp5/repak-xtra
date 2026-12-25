# Local builds are TEST ONLY. Stable applications update through the in-app updater.
# .\build.ps1 -Test
# -Release prepares a separate update ZIP and installer; it never replaces an installed stable app.
# -Installer also makes a test build's installer (a release always makes one).
param(
    [switch]$Test,
    [switch]$Release,
    [switch]$SkipTools,
    [switch]$Installer
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
# Windows PowerShell started from a PowerShell 7 shell inherits 7's module folders and can load 7's
# Microsoft.PowerShell.Utility, which 5.1 cannot use (Get-FileHash not recognized): keep 5.1's folders and modules only
if ($PSVersionTable.PSEdition -eq 'Desktop') {
    $env:PSModulePath = ($env:PSModulePath -split ';' | Where-Object { $_ -and ($_ -notmatch 'PowerShell' -or $_ -match 'WindowsPowerShell') }) -join ';'
    Get-Module Microsoft.PowerShell.* | Where-Object { $_.Path -notlike "$PSHOME*" } | ForEach-Object { Remove-Module $_ -Force; Import-Module $_.Name }
}
# Installed copies check "standard" in the update ZIP's name and edition.json
$editionName = 'standard'
$appName = 'repakxtra'
$tagPrefix = 'v'
if (-not $Test -and -not $Release) { throw 'Stable apps update only through the app. Use -Test for local builds, or -Release to prepare separate update artifacts.' }
if ($Test -and $Release) { throw 'Choose -Test or -Release, not both.' }
if ($Release -and $SkipTools) { throw 'Release builds require clean main and freshly built tools.' }
# a release never reads the update move test's local release server (xtra_update.rs fixture)
if ($Release -and ($env:RX_FIXTURE_URL -or $env:RX_FIXTURE_KEY)) { throw 'Clear RX_FIXTURE_URL and RX_FIXTURE_KEY before a release build.' }
if ($Installer -and -not $Test) { throw '-Installer is for test builds: a release always makes its installer.' }

if ($Release) {
    $branch = (git rev-parse --abbrev-ref HEAD)
    $dirty = @(git status --porcelain --untracked-files=no -- . ':!repak-x/gen/schemas')
    if ($branch -ne 'main' -or $dirty) { throw "The stable build comes from a clean main (this is '$branch'$(if ($dirty) { ", with changes in: $(($dirty | ForEach-Object { $_.Substring(3) }) -join ', ')" })). Use .\build.ps1 -Test to try anything else." }
}
if ($Release) {
    git fetch -q origin main
    if ($LASTEXITCODE -ne 0) { throw 'Could not reach GitHub to check main. Nothing was built.' }
    if ((git rev-parse HEAD) -ne (git rev-parse origin/main)) { throw 'Release what GitHub has: run git pull on main first.' }
    $ver = [regex]::Match((Get-Content -Raw repak-x\src\custom\version.ts), "REPAKXTRA_VERSION = '([^']+)'").Groups[1].Value
    if (-not $ver) { throw 'No REPAKXTRA_VERSION in repak-x\src\custom\version.ts.' }
    # cmd merges gh's stderr into its output: PowerShell 5.1 would make that stderr line a fatal error. Only "release not
    # found" means not released yet. Offline, signed out or rate limited must not pass as that.
    $viewed = (cmd /c "gh release view $tagPrefix$ver -R cablemp5/repak-xtra --json tagName 2>&1") -join ' '
    if ($LASTEXITCODE -eq 0) { throw "$tagPrefix$ver is already released: bump REPAKXTRA_VERSION in custom/version.ts (in a PR) first." }
    if ($viewed -notmatch 'release not found') { throw "Could not check whether $tagPrefix$ver is already released (gh: $viewed). Check the connection and gh auth status, then try again." }
    # The published kit (preview-kit.json, what every copy downloads) must be one this version's preview fixes run on
    $minKit = [regex]::Match((Get-Content -Raw repak-x\src\xtra_kit.rs), 'pub const MIN_KIT: u32 = (\d+);').Groups[1].Value
    if (-not $minKit) { throw 'No MIN_KIT in repak-x\src\xtra_kit.rs.' }
    $kitVer = (Get-Content -Raw preview-kit.json | ConvertFrom-Json).version
    if ([int]$kitVer -lt [int]$minKit) { throw "preview-kit.json names kit $kitVer, older than MIN_KIT $minKit (xtra_kit.rs): every copy would get a kit its previews cannot run on. Publish kit $minKit or newer and update preview-kit.json in a PR first." }
    # The notes before the build, not after it: a missing file used to cost a whole build
    $changes = "release-notes\v$ver.md"
    if (-not (Test-Path $changes)) { throw "Write $changes first: one '- ' line per change, like '- Added card zoom to the Loadouts screen'." }
    if (-not @(Get-Content $changes | Where-Object { $_ -match '^\s*[-*]\s+\S' }).Count) { throw "$changes has no '- ' lines." }
    # Installed copies refuse an update whose .sha256 lacks the release key's .sig (xtra_update.rs RELEASE_KEYS)
    if (-not $env:RX_RELEASE_KEY -or -not (Test-Path -LiteralPath $env:RX_RELEASE_KEY)) { throw 'Set RX_RELEASE_KEY to the release private key file first: every copy refuses an unsigned update. Nothing was built.' }
    # Only what CI passed ships: the newest Checks run on main must be this commit's, finished and green
    $head = (git rev-parse HEAD)
    $runs = (cmd /c "gh run list -R cablemp5/repak-xtra --workflow checks.yml --branch main --limit 1 --json headSha,status,conclusion 2>&1") -join ' '
    if ($LASTEXITCODE -ne 0) { throw "Could not read the checks on main (gh: $runs). Check the connection and gh auth status, then try again." }
    $run = @($runs | ConvertFrom-Json)[0]
    if (-not $run -or $run.headSha -ne $head) { throw "The newest check on main is not for $($head.Substring(0, 8)) yet: wait for it to start and pass, then run this again." }
    if ($run.status -ne 'completed' -or $run.conclusion -ne 'success') { throw "The check on main for $($head.Substring(0, 8)) is $($run.status) $($run.conclusion): a release needs it green." }
}
# vswhere: the .NET NativeAOT linker step calls it to find MSVC
$env:PATH = "$env:USERPROFILE\.cargo\bin;${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer;$env:PATH"

function Run([scriptblock]$cmd) { & $cmd; if ($LASTEXITCODE -ne 0) { throw "Failed: $cmd" } }

# A junction can move while a process keeps running from its original target. Probe the files, not process paths.
. .\scripts\build-output.ps1
$link = "dist\repakxtra-Test"
if ($Release) {
    $out = "dist\Repak-X-Release"   # never run from, so a fresh folder holds exactly what ships
    if (-not (Test-BuildOutputAvailable $out)) { throw 'Close the release copy before rebuilding it.' }
    $releasePath = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot $out))
    if (-not $releasePath.StartsWith((Join-Path $PSScriptRoot 'dist') + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Release output escaped dist.' }
    if (Test-Path -LiteralPath $releasePath) { Remove-Item -LiteralPath $releasePath -Recurse -Force }
} elseif ($Test) {
    $out = Get-FreeBuildOutput "dist\Repak-X-Test" "dist\Repak-X-Test-next"
}

# repakxtra's fixes to UAssetToolRivals (uassettool-patches\, see its README): applied for the publish and taken out again,
# so the submodule stays upstream's and this script's clean-main check still passes
. .\uassettool-patches\apply.ps1
if ($SkipTools) {
    foreach ($tool in @('target\uassettool\UAssetTool.dll', 'target\uassettool-cli\UAssetTool.exe')) {
        if (-not (Test-Path -LiteralPath $tool)) { throw "Cannot reuse missing tool: $tool. Build once without -SkipTools." }
    }
    # Both editions build into the same folders from different patch sets: reuse only tools built from this one
    foreach ($dir in 'uassettool', 'uassettool-cli') { # both: a restore stopped by a held tool can leave a mixed pair
        $stamp = Get-Content -Raw -LiteralPath "target\$dir\UAssetTool.source" -ErrorAction SilentlyContinue
        if ((("$stamp".Trim()) -split "`r?`n")[0] -ne (Get-UatSourceId)) { throw 'The built tools come from another source (the other edition, or older patches). Build once without -SkipTools.' }
    }
} elseif (-not $Release -and (Restore-UatCache $PSScriptRoot)) {
    Write-Host 'UAssetTool: reused both tools built from this source (target\uassettool-<source id>-<publish>).'
} else {
# A fresh folder each time, so no file of another edition's or an older build is copied into this one
Remove-Item target\uassettool, target\uassettool-cli -Recurse -Force -ErrorAction SilentlyContinue
Use-UatPatches {
    Remove-Item UAssetToolRivals\src\UAssetTool\obj, UAssetToolRivals\src\UAssetTool\bin -Recurse -Force -ErrorAction SilentlyContinue
    Run { dotnet publish UAssetToolRivals/src/UAssetTool/UAssetToolNative.csproj -c Release -r win-x64 -p:DebugType=none -p:DebugSymbols=false -o target/uassettool }
    # UAssetTool's command line from the same source, native (no .NET install needed): the app runs it for IoStore extracts,
    # which it does in parallel where the library's JSON request goes one package at a time (xtra_uat_cli.rs, 2.8x faster).
    # The native link step looks for vswhere, which lives in the Visual Studio Installer folder
    $vsInstaller = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer'
    if ((Test-Path $vsInstaller) -and ($env:PATH -notlike "*$vsInstaller*")) { $env:PATH = "$vsInstaller;$env:PATH" }
    # TrimMode=partial, as the library's project sets it: a full trim strips the field metadata UAssetAPI copies by
    # reflection (Export.ConvertToChildExport), and packing (create_mod_iostore) then failed on every asset
    Run { dotnet publish UAssetToolRivals/src/UAssetTool/UAssetTool.csproj -c Release -r win-x64 -p:PublishAot=true -p:TrimMode=partial -p:PublishSingleFile=false -p:IlcOptimizationPreference=Speed -p:DebugType=none -p:DebugSymbols=false -o target/uassettool-cli }
}
Write-UatSource
if ($Test) { Save-UatCache $PSScriptRoot } # never a release's step: a cache error must not stop one
}
# A release must say what its tools were built from (xtra_vfx.rs tools_id), or every user's mods are checked again
if ($Release -and -not (Test-Path target\uassettool\UAssetTool.source)) { throw 'target\uassettool has no UAssetTool.source: build once without -SkipTools.' }
Push-Location repak-x
# A release builds exactly the locked versions CI tested (npm ci, cargo --locked)
if ($Release) { Run { npm ci } } else { Run { npm install } }
# Test copies mark themselves green. Release branding is blue.
$env:VITE_REPAKXTRA_TEST = if ($Test) { '1' } else { '' }
$env:REPAKXTRA_BUILD = if ($Test) { 'test' } else { '' }
Run { npm run build }
Pop-Location
$locked = @(if ($Release) { '--locked' }) # @(): an if returns a one-item array as a string, and splatting a string passes each character
# A test copy without an installer builds on the testcopy profile (Cargo.toml: no LTO, the app at opt-level 1 and
# incremental, dependencies at 3), about 3 times faster after an edit. Releases and installers stay on release.
$cargoProfile = if ($Test -and -not $Installer) { 'testcopy' } else { 'release' }
# The Visual C++ runtime goes inside the exe: a PC without Microsoft's redistributable could not open it
$rustFlags = $env:RUSTFLAGS
$env:RUSTFLAGS = "$rustFlags -C target-feature=+crt-static".Trim()
try { Run { cargo build --profile $cargoProfile --target x86_64-pc-windows-msvc --features custom-protocol @locked } }
finally { $env:RUSTFLAGS = $rustFlags }
$readText = { param($file) [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($file)) }
$exeText = & $readText "$PSScriptRoot\target\x86_64-pc-windows-msvc\$cargoProfile\REPAK-X.exe"
# The game files the app carries inside it name their own DLLs, which the game loads, not the app
Get-ChildItem repak-x\resources\utoc-bypass\* -Include *.asi, *.dll | ForEach-Object { $exeText = $exeText.Replace((& $readText $_.FullName), '') }
if ($exeText -cmatch '(VCRUNTIME|MSVCP)\d+(_\d)?\.dll') { throw "The app needs $($Matches[0]), which not every PC has: something linked the Visual C++ runtime as a DLL." }

if (-not (Test-BuildOutputAvailable $out)) { throw 'The selected copy was opened during the build. Close it and run the build again.' }
New-Item -ItemType Directory -Force "$out\data" | Out-Null
[IO.File]::WriteAllText((Join-Path $PSScriptRoot "$out\edition.json"), "{`"edition`":`"$editionName`"}")
# cargo names the exe after upstream's bin (REPAK-X); it ships as repakxtra.exe (Task Manager and Explorer show that
# name). An older build's REPAK-X.exe goes, so a shortcut still pointing at it fails instead of opening a stale copy.
$exeName = 'repakxtra.exe'
Copy-Item target\x86_64-pc-windows-msvc\$cargoProfile\REPAK-X.exe "$out\$exeName" -Force
Remove-Item "$out\UAssetTool.source" -ErrorAction SilentlyContinue # never an older build's stamp beside these tools
Copy-Item target\uassettool\* $out -Recurse -Force
Remove-Item "$out\*.pdb", "$out\UAssetTool.exe", "$out\REPAK-X.exe" -ErrorAction SilentlyContinue
Copy-Item target\uassettool-cli\UAssetTool.exe "$out\uassettool-cli.exe" -Force
Copy-Item repak-x\src\data\character_data.json "$out\data" -Force
& "$PSScriptRoot\repak-x\scripts\stage-preview-reader.ps1" -DataDir "$out\data"
Copy-Item repak-x\src\xtra_wem.NOTICE.md "$out\data\THIRD-PARTY-NOTICES.md" -Force # the Sounds tab's notice for the PCM .wem header it uses ships in the zip (data\ is packed)
if ($Release -or $Installer) {
    # The installer (Tauri's NSIS bundler with repak-x\windows\installer.nsi) holds every file staged above, so it always
    # ships what the zip ships, whatever this edition stages. A test's product is "<app> test": its own folder and Installed
    # apps entry, so trying a test setup never replaces an installed release copy
    $cli = (& repak-x\node_modules\.bin\tauri.cmd --version) -join ''
    if ($cli -ne 'tauri-cli 2.9.5') { throw "repak-x\windows\installer.nsi is the template of tauri-cli 2.9.5, this is '$cli': compare the new CLI's template with it and update both together." }
    $appVer = [regex]::Match((Get-Content -Raw repak-x\src\custom\version.ts), "REPAKXTRA_VERSION = '([^']+)'").Groups[1].Value
    $product = if ($Test) { "$appName test" } else { $appName }
    $brand = "repak-x\windows\$appName"
    $work = New-Item -ItemType Directory -Force target\installer
    # This edition's own license text, or (repakxtra) its notice above the full GPL
    $license = Join-Path $work.FullName 'license.txt'
    $text = if (Test-Path "$brand\license.txt") { Get-Content -Raw "$brand\license.txt" } else { (Get-Content -Raw "$brand\notice.txt") + (Get-Content -Raw LICENSE) }
    [IO.File]::WriteAllText($license, $text, (New-Object Text.UTF8Encoding $true)) # NSIS reads a BOM as UTF-8
    # One line per paragraph: the license box wraps lines itself, so hard breaks would end lines mid-sentence there
    node repak-x\scripts\reflow-license.mjs $license
    if ($LASTEXITCODE) { throw 'Could not reflow the installer license text.' }
    $staged = (Resolve-Path $out).Path
    $resources = [ordered]@{}
    Get-ChildItem -LiteralPath $staged -Recurse -File | Where-Object { $_.FullName -ne (Join-Path $staged $exeName) } |
        ForEach-Object { $resources[$_.FullName] = $_.FullName.Substring($staged.Length + 1).Replace('\', '/') }
    $exeStem = [IO.Path]::GetFileNameWithoutExtension($exeName)
    $overlay = [ordered]@{ productName = $product; mainBinaryName = $exeStem; version = $appVer; bundle = [ordered]@{
        licenseFile = $license; resources = $resources
        windows = @{ nsis = [ordered]@{ sidebarImage = (Resolve-Path "$brand\sidebar.bmp").Path; installerIcon = (Resolve-Path repak-x\icons\RepakIcon.ico).Path } } } }
    $config = Join-Path $work.FullName 'tauri.installer.json'
    [IO.File]::WriteAllText($config, ($overlay | ConvertTo-Json -Depth 8), (New-Object Text.UTF8Encoding $false))
    # The bundler takes the exe under its shipped name from cargo's folder
    Copy-Item target\x86_64-pc-windows-msvc\release\REPAK-X.exe "target\x86_64-pc-windows-msvc\release\$exeName" -Force
    $bundleDir = 'target\x86_64-pc-windows-msvc\release\bundle\nsis'
    Remove-Item $bundleDir -Recurse -Force -ErrorAction SilentlyContinue
    Push-Location repak-x
    Run { node_modules\.bin\tauri.cmd bundle --bundles nsis --target x86_64-pc-windows-msvc --config $config }
    Pop-Location
    $built = @(Get-ChildItem "$bundleDir\*-setup.exe")
    if ($built.Count -ne 1) { throw "The bundler left $($built.Count) installers in $bundleDir, expected 1." }
    $setup = if ($Release) { "dist\repak-xtra-$editionName-v$appVer-windows-setup.exe" } else { "dist\$($product -replace ' ', '-')-setup.exe" }
    # The bundler wrote its bundle type into the exe it packed (3 bytes, same size): the zip ships that exe too, so a
    # Repair (which compares with the zip) never finds an installed copy's exe changed
    Copy-Item "target\x86_64-pc-windows-msvc\release\$exeName" "$out\$exeName" -Force
    # Unpacked with 7-Zip, the installer must hold exactly the staged files, byte for byte (a release cannot skip this)
    $7z = Join-Path $env:ProgramFiles '7-Zip\7z.exe'
    if (Test-Path $7z) {
        $check = Join-Path $env:TEMP "repakxtra-setup-check-$PID"
        Remove-Item $check -Recurse -Force -ErrorAction SilentlyContinue
        try {
            & $7z x -y "-o$check" $built[0].FullName | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "7-Zip could not unpack $setup." }
            $root = (Resolve-Path $check).Path
            # 7-Zip reports the installer's runtime temp variable as its archive member name.
            if (-not (Test-Path -LiteralPath (Join-Path $root '$R8'))) { throw '7-Zip did not extract the staged installer executable as $R8. Check the NSIS archive layout.' }
            Move-Item -LiteralPath (Join-Path $root '$R8') -Destination (Join-Path $root $exeName) -ErrorAction Stop
            $have = @{}
            Get-ChildItem -LiteralPath $root -Recurse -File | Where-Object { $_.FullName -notlike "$root\`$PLUGINSDIR*" -and $_.Name -ne 'uninstall.exe' } |
                ForEach-Object { $have[$_.FullName.Substring($root.Length + 1)] = (Get-FileHash -LiteralPath $_.FullName).Hash }
            $want = @{}
            Get-ChildItem -LiteralPath $staged -Recurse -File | ForEach-Object { $want[$_.FullName.Substring($staged.Length + 1)] = (Get-FileHash -LiteralPath $_.FullName).Hash }
            $wrong = @($want.Keys | Where-Object { $have[$_] -ne $want[$_] }) + @($have.Keys | Where-Object { -not $want.ContainsKey($_) })
            if ($wrong.Count) { throw "$setup does not hold the staged app ($($wrong.Count) files differ or are missing or extra: $(($wrong | Select-Object -First 5) -join ', ')). Nothing to publish." }
        } finally { Remove-Item $check -Recurse -Force -ErrorAction SilentlyContinue }
        Write-Host "Installer: $setup (matches the staged $($want.Count) files)" -ForegroundColor Green
    } elseif ($Release) { throw "A release checks its installer with 7-Zip: install it (7-zip.org) so $7z exists, then build again." }
    else { Write-Host "Installer: $setup (not checked: 7-Zip is not installed)" -ForegroundColor Yellow }
    Copy-Item $built[0].FullName $setup -Force
}
if ($Test) {
    # Remove only the known junction, never its target or an ordinary folder.
    if (Test-Path $link) {
        $junction = Get-Item -LiteralPath $link
        if (-not ($junction.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "$link must be a junction; refusing to replace a folder." }
        [IO.Directory]::Delete($junction.FullName)
    }
    New-Item -ItemType Junction -Path $link -Target (Resolve-Path $out).Path | Out-Null
}
Write-Host "Built: $out\$exeName" -ForegroundColor Green
if ($Release) {
    # Windows' own tar (bsdtar, Windows 10+) writes a zip with forward-slash entries; the in-app updater unzips it over
    # the app folder. By full path: from Git Bash, PATH finds GNU tar first, which ignores -a and writes a tar named .zip
    $zip = "dist\repak-xtra-$editionName-v$ver-windows.zip"
    Remove-Item $zip -ErrorAction SilentlyContinue
    Run { & "$env:SystemRoot\System32\tar.exe" -a -cf $zip -C $out $exeName UAssetTool.dll UAssetTool.source uassettool-cli.exe data edition.json }
    # Unpacked the way the in-app updater does (Windows PowerShell's Expand-Archive): the zip must give back the same app
    $check = Join-Path $env:TEMP "repakxtra-release-check-$PID"
    Remove-Item $check -Recurse -Force -ErrorAction SilentlyContinue
    try {
        & powershell -NoProfile -Command "`$ErrorActionPreference = 'Stop'; Expand-Archive -LiteralPath '$((Resolve-Path $zip).Path)' -DestinationPath '$check' -Force"
        $same = $LASTEXITCODE -eq 0 -and (Test-Path "$check\$exeName") -and
            (Get-FileHash "$check\$exeName").Hash -eq (Get-FileHash "$out\$exeName").Hash
        if (-not $same) { throw "$zip does not unpack to this build: the in-app updater could not install it. Nothing to publish." }
    } finally { Remove-Item $check -Recurse -Force -ErrorAction SilentlyContinue }
    $hash = (Get-FileHash $zip).Hash.ToLower()
    Write-Host "Packed: $zip (SHA-256 $hash)" -ForegroundColor Green
    # Release notes (cable's format, 2026-10-17): a Downloads table (the zip and its checksum) and a Changelog of short
    # lines from release-notes\v<ver>.md. No version bump line, generated "What's changed", PR or author lines
    $name = Split-Path $zip -Leaf
    $sum = "$zip.sha256"
    [IO.File]::WriteAllText((Join-Path $PWD $sum), "$hash  $name`n")
    # The installer beside the zip: new installs and every update from this release on use it, older copies take the zip
    $setupName = Split-Path $setup -Leaf
    $setupHash = (Get-FileHash $setup).Hash.ToLower()
    $setupSum = "$setup.sha256"
    [IO.File]::WriteAllText((Join-Path $PWD $setupSum), "$setupHash  $setupName`n")
    foreach ($s in $sum, $setupSum) { Run { node repak-x\scripts\release-sign.mjs sign $s } }
    $lines = @(Get-Content $changes | Where-Object { $_ -match '^\s*[-*]\s+\S' } | ForEach-Object { '- ' + ($_ -replace '^\s*[-*]\s+', '') })
    $url = "https://github.com/cablemp5/repak-xtra/releases/download/$tagPrefix$ver"
    $notes = "dist\release-notes-$editionName-v$ver.md"
    $scan = 'https://www.virustotal.com/gui/file/'
    $body = @('## Downloads', '', '| File | Use it to | | |', '| :---: | :---: | :---: | :---: |', "| [$setupName]($url/$setupName) | **Install repakxtra** | [checksum]($url/$setupName.sha256) | [VirusTotal]($scan$setupHash) |",
        "| [$name]($url/$name) | Update 1.0.2 or older by hand | [checksum]($url/$name.sha256) | [VirusTotal]($scan$hash) |", '',
        '## Changelog', '') + $lines
    [IO.File]::WriteAllText((Join-Path $PWD $notes), ($body -join "`n") + "`n")
    Write-Host "Notes: $notes" -ForegroundColor Green
    # On the clipboard as one line: a wrapped terminal line copied by hand can pick up a line break and fail to parse
    $releaseFlags = '--latest'
    $publish = "gh release create $tagPrefix$ver $setup $setupSum $setupSum.sig $zip $sum $sum.sig -R cablemp5/repak-xtra --target main $releaseFlags --title `"$appName $ver`" --notes-file $notes"
    Set-Clipboard -Value $publish
    # Both scan links (the notes' and Settings > Is it safe?'s) resolve only once each file has been uploaded once
    $exeHash = (Get-FileHash "$out\$exeName").Hash.ToLower()
    Write-Host "Upload $zip and $setup at https://www.virustotal.com/gui/home/upload so the notes' scan links work: $scan$hash, $scan$setupHash" -ForegroundColor Yellow
    Write-Host "Upload $out\$exeName there too so Settings > Is it safe? finds it: $scan$exeHash" -ForegroundColor Yellow
    Write-Host 'The publish command is on the clipboard: paste it and press Enter:'
    Write-Host "  $publish"
}
if ($Test) { Write-Host 'The app runs one copy at a time: close the stable repakxtra before opening the test one, or you will just get the stable window.' -ForegroundColor Yellow }
