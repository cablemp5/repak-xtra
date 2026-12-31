# Runs from the uninstaller's private temp folder. Only fixed names below trusted roots are removable.
param(
    [Parameter(Mandatory)][string]$App,
    [Parameter(Mandatory)][string]$Product,
    [Parameter(Mandatory)][string]$Install,
    [ValidateSet('Check','last','other','Handler')][string]$Mode = 'Check',
    [string]$Candidate,
    [int]$Game = 0, [int]$Data = 0
)
$ErrorActionPreference = 'Stop'
$profileId = 'com.cablemp5.repakxtra'
$store = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'repakxtra'
$web = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) $profileId
$exe = Join-Path $Install "$App.exe"

function Assert-PlainPath([string]$Path) {
    for ($p = $Path; $p; $p = [IO.Path]::GetDirectoryName($p)) {
        try { $attributes = [IO.File]::GetAttributes($p) }
        catch [IO.FileNotFoundException] { continue }
        catch [IO.DirectoryNotFoundException] { continue }
        if ($attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked path' }
    }
}

function Test-AbsolutePath([string]$Path) {
    return $Path -match '^(?:[a-z]:\\|\\\\(?![?.]\\)[^\\]+\\[^\\]+(?:\\|$))' -and
        $Path -notmatch '(^|\\)\.\.?(\\|$)'
}

# Older portable releases only registered their command. Read the edition from the
# Windows version resource without launching a renamed executable.
function Test-Handler([string]$Path) {
    if (!(Test-AbsolutePath $Path) -or $Path -notmatch '\.exe$') { return $false }
    if (![IO.File]::Exists($Path)) { return $false }
    try {
        Assert-PlainPath $Path
        $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
        return $info.ProductName -eq $App -and $info.FileDescription -eq $App
    } catch { return $false }
}

if ($Mode -eq 'Handler') {
    if (Test-Handler $Candidate) { [Console]::Write('match') }
    exit 0
}

# A disconnected drive cannot prove the portable was deleted.
function Test-OriginalVolume([string]$path, [string]$volume) {
    $id, $mount = $volume.Split('|', 2)
    if (!$mount) { $mount = [IO.Path]::GetPathRoot($path) }
    if (!$id -or $mount -notmatch '^[a-z]:\\' -or !$mount.EndsWith('\') -or
        !$path.StartsWith($mount, [StringComparison]::OrdinalIgnoreCase)) { return $false }
    try {
        $actual = & "$env:SystemRoot\System32\mountvol.exe" $mount /L 2>$null
        return $LASTEXITCODE -eq 0 -and $actual -and ([string]$actual).Trim() -eq $id
    } catch { return $false }
}

function Test-KnownCopy([string]$path, [string]$volume = '') {
    if ($path -eq $exe -or !(Test-AbsolutePath $path)) { return $false }
    if ([IO.File]::Exists($path)) { return $true }
    $root = [IO.Path]::GetPathRoot($path)
    if (![IO.Directory]::Exists($root)) { return $true }
    # A drive letter can now point at another disk. For older records only trust
    # absence on the running Windows volume, whose letter cannot be reassigned.
    if (!$volume) { return $root -ne "$env:SystemDrive\" }
    return !(Test-OriginalVolume $path $volume)
}

function Get-Copies {
    $user = [Microsoft.Win32.RegistryKey]::OpenBaseKey('CurrentUser','Registry64')
    $other = 'last'
    $uninstall = $user.OpenSubKey('Software\Microsoft\Windows\CurrentVersion\Uninstall')
    $self = if ($uninstall) { $uninstall.OpenSubKey($Product) }
    if (!$self -or $self.GetValue('UninstallString') -ne ('"' + (Join-Path $Install 'uninstall.exe') + '"')) { return 'same' }
    foreach ($name in $uninstall.GetSubKeyNames()) {
        if ($name -eq $Product -or $name -notmatch '^repakx.+') { continue }
        if ($name -eq $App -or $name -eq "$App test") { return 'same' }
        $other = 'other'
    }
    # A portable launch registers its own callback. The ZIP mover can also remember its source.
    $classes = $user.OpenSubKey('Software\Classes')
    if (!$classes) { return 'same' }
    $previous = $self.GetValue('PreviousCallback')
    if (Test-KnownCopy $previous) {
        $leaf = [IO.Path]::GetFileName($previous)
        if ($leaf -eq "$App.exe" -or $leaf -notmatch '^repakx[a-z]+\.exe$') { return 'same' }
        $other = 'other'
    }
    foreach ($name in $user.OpenSubKey('Software').GetSubKeyNames()) {
        if ($name -notmatch '^repakx[a-z]+$') { continue }
        $known = $user.OpenSubKey(('Software\' + $name + '\PortableCopies'))
        if (!$known) { continue }
        $volumes = $known.OpenSubKey('Volumes')
        foreach ($path in $known.GetValueNames()) {
            $volume = if ($volumes) { $volumes.GetValue($path) }
            if (!(Test-KnownCopy $path $volume)) { continue }
            $leaf = [IO.Path]::GetFileName($path)
            if ($name -eq $App -and ($known.GetValue($path) -eq $App -or (Test-Handler $path))) { return 'same' }
            if ($leaf -eq "$App.exe" -or ($name -eq $App -and $leaf -notmatch '^repakx[a-z]+\.exe$')) { return 'same' }
            $other = 'other'
        }
    }
    foreach ($name in $classes.GetSubKeyNames()) {
        if ($name -notmatch '^repakx[a-z]+$') { continue }
        $key = $classes.OpenSubKey("$name\shell\open\command")
        if (!$key -or $key.GetValue('') -notmatch '^"([^"]+\.exe)"') { continue }
        $path = $Matches[1]
        if (!(Test-KnownCopy $path)) { continue }
        if ($name -eq $App -or [IO.Path]::GetFileName($path) -eq "$App.exe") { return 'same' }
        $other = 'other'
    }
    $move = Join-Path $store 'zip-move.json'
    Assert-PlainPath $move
    if ([IO.File]::Exists($move)) {
        $path = ([IO.File]::ReadAllText($move) | ConvertFrom-Json).exe
        if (Test-KnownCopy $path) { return 'same' }
    }
    return $other
}

function Remove-OwnedFile([string]$Path) {
    Assert-PlainPath $Path
    if ([IO.File]::Exists($Path)) { [IO.File]::Delete($Path) }
}

function Remove-OwnedTree([string]$Path) {
    Assert-PlainPath $Path
    if (![IO.Directory]::Exists($Path)) { return }
    foreach ($child in [IO.Directory]::GetFileSystemEntries($Path)) {
        if ([IO.Directory]::Exists($child)) { Remove-OwnedTree $child }
        else { Remove-OwnedFile $child }
    }
    [IO.Directory]::Delete($Path)
}

function Remove-EmptyFolder([string]$Path) {
    Assert-PlainPath $Path
    if ([IO.Directory]::Exists($Path) -and ![IO.Directory]::GetFileSystemEntries($Path).Length) {
        [IO.Directory]::Delete($Path)
    }
}

$gameReceipt = Join-Path $store 'managed-game-path.txt'
$records = Join-Path $store 'repakxtra-builtins.json'

function Get-SavedGamePaths {
    $state = Join-Path $store 'repakxtra-state.json'
    Assert-PlainPath $state
    Assert-PlainPath $gameReceipt
    $paths = @()
    if ([IO.File]::Exists($gameReceipt)) { $paths += [IO.File]::ReadAllLines($gameReceipt) }
    if ([IO.File]::Exists($state)) {
        try { $current = ([IO.File]::ReadAllText($state) | ConvertFrom-Json).game_path }
        catch { if ($Game) { throw } else { $current = $null } }
        if ($current -is [string] -and $current -and $current -notmatch '[\r\n]') {
            $paths += $current.Replace('/', '\')
        }
    }
    # Every mods folder a built-in went into, also from an install the app was switched away from.
    Assert-PlainPath $records
    if ([IO.File]::Exists($records)) {
        try {
            foreach ($one in ([IO.File]::ReadAllText($records) | ConvertFrom-Json).PSObject.Properties) {
                if ($one.Value.folders) { $paths += @($one.Value.folders.PSObject.Properties | ForEach-Object { $_.Name }) }
            }
        } catch { if ($Game) { throw } }
    }
    foreach ($entry in ($paths | Sort-Object -Unique)) {
        # An invalid old receipt must not block cleanup at the other locations.
        if (!(Test-AbsolutePath $entry)) { continue }
        try { [IO.Path]::GetFullPath($entry) } catch { continue }
    }
}

function Remove-GameFiles([string]$path) {
    # Only touch the game drive when game cleanup was selected.
    if (![IO.Directory]::Exists([IO.Path]::GetPathRoot($path))) {
        $script:result = 'unavailable'
        return
    }
    $mods = $path
    if ($path -match '^(?<mods>.+\\~mods)(?:\\|$)') { $mods = $Matches.mods }
    $folder = Join-Path $mods '.repakxtra-builtin'
    Assert-PlainPath $folder
    $ids = @()
    if ($Mode -eq 'last') { $ids += 'skip-intro-movies', 'attack-or-defend', 'full-color-mvps', 'stretched-hud', 'stretched-view' }

    Assert-PlainPath $records
    if ([IO.File]::Exists($records)) {
        $saved = [IO.File]::ReadAllText($records) | ConvertFrom-Json
        foreach ($id in $ids) {
            if (!$saved.$id.built_for -and !$saved.$id.built_at) { continue }
            foreach ($rank in '9999999','9999998','0000001') {
                foreach ($ext in 'pak','bak_repak','utoc','ucas') {
                    Remove-OwnedFile (Join-Path $folder "repakxtra-$($id)_$($rank)_P.$ext")
                }
            }
        }
    }
    Remove-EmptyFolder $folder
}

function Remove-SavedData {
    if (!$Game -or $result -ne 'ok') {
        # Keep deferred game locations even if a reinstall selects a different folder.
        $paths = @(Get-SavedGamePaths)
        if ($paths.Count) {
            Remove-OwnedFile $gameReceipt
            [IO.File]::WriteAllText($gameReceipt, ($paths -join [Environment]::NewLine))
        }
    }
    foreach ($name in 'hero','previews','preview-kit','usmap','mod-class-listings','mod-notices','mod-package-names','builtin-cache') {
        Remove-OwnedTree (Join-Path $store $name)
    }
    Remove-OwnedTree (Join-Path $web 'EBWebView')
    foreach ($name in 'repakxtra-state.json','repakxtra-state.json.tmp','webview-storage.json','webview-storage.backup.json',
        'webview-storage.json.tmp','webview-storage.backup.json.tmp','repakxtra-mod-classes.json','repakxtra-suspect-mods.json',
        'repakxtra-unreadable-mods.json','preview-kit-download.zip','repakxtra_last_seen_version.txt','sound-merges.json',
        'repakxtra-game-lists.bin','repakxtra-game-lists.prev.bin','repakxtra-game-assets.bin','repakxtra-game-assets.prev.bin',
        'repakxtra-moved-classes.txt',
        'installed_sources.json','repakxtra-activity.json','repakxtra-game-sessions.json','repakxtra-game.json',
        'repakxtra-details-cache.json','repakxtra-game-containers.json','repakxtra-anim-checked.json','repakxtra-layout-checked.json',
        'repakxtra-mesh-checked-v2.json','repakxtra-mesh-unjudged.json','ko-heroes.json','repakxtra-vfx-check-scan-v2.json','repakxtra-vfx-checked.json','repakxtra-vfx-layout-v2.json',
        'repakxtra-vfx-outcomes.json','repakxtra-vfx-unjudged.json','repakxtra-safe-off.json','repakxtra-clear-at-start.json',
        'repakxtra-scan-native.json','repakxtra-scan-pass.json','repakxtra-vfx-checked.native.json','repakxtra-layout-moves.json',
        'repakxtra-moved-objects.json','repakxtra-reading-mod.txt','repakxtra-deep-found.json','repakxtra-made-for.json','repakxtra-mod-families.json','repakxtra-galacta.json','zip-move.json',
        'preview-rim.json','preview-kit-latest.json','blender.json','hero_cache.json','character_data.json','character_data_last_check.txt',
        'vfx_settings.json','repak_vfx.log','repak_vfx.log.old','install_debug.log','extract_pak_debug.log') {
        Remove-OwnedFile (Join-Path $store $name)
    }
    if ([IO.Directory]::Exists($store)) { foreach ($kept in [IO.Directory]::GetFiles($store, 'sound-merges.json.damaged*')) { if ([IO.Path]::GetFileName($kept) -match '^sound-merges\.json\.damaged(?:-\d+)?$') { Remove-OwnedFile $kept } } }
    # A later game cleanup still needs the built-in receipts if game files were kept.
    if ($Game -and $result -eq 'ok') {
        Remove-OwnedFile (Join-Path $store 'repakxtra-builtins.json')
        Remove-OwnedFile (Join-Path $store 'repakxtra-builtins.json.tmp')
        if ([IO.Directory]::Exists($store)) { foreach ($kept in [IO.Directory]::GetFiles($store, 'repakxtra-builtins.json.damaged*')) { if ([IO.Path]::GetFileName($kept) -match '^repakxtra-builtins\.json\.damaged(?:-\d+)?$') { Remove-OwnedFile $kept } } }
    }
    # Keep the carry-over marker so a reinstall cannot import the legacy profile again.
    Remove-EmptyFolder $web
}

try {
    Assert-PlainPath $store
    $copies = Get-Copies
    if ($Mode -eq 'Check') { [Console]::Write($copies); exit 0 }
    if ($copies -ne 'last' -or $Mode -ne 'last') { throw 'Copies changed' }
    $created = $false
    $lock = [Threading.Mutex]::new($true, "$profileId-sim", [ref]$created)
    if (!$created -or [Diagnostics.Process]::GetProcessesByName('Marvel-Win64-Shipping').Length) { throw 'In use' }
    $result = 'ok'
    if ($Game) {
        $failed = $null
        # One folder that cannot be cleaned does not keep the others from it, and all records stay.
        foreach ($path in (Get-SavedGamePaths)) { try { Remove-GameFiles $path } catch { $failed = $_ } }
        if ($failed) { throw $failed }
    }
    if ($Game -and $Mode -eq 'last' -and $result -eq 'ok') { Remove-OwnedFile $gameReceipt }
    if ($Data) { Remove-SavedData }
    Remove-EmptyFolder $store
    [Console]::Write($result)
} catch {
    [Console]::Error.WriteLine("Cleanup stopped at line $($_.InvocationInfo.ScriptLineNumber).")
    exit 1
} finally {
    if ($lock) { $lock.Dispose() }
}
