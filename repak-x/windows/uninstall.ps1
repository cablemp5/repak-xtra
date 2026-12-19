# Runs from the uninstaller's private temp folder. Only fixed names below trusted roots are removable.
param(
    [Parameter(Mandatory)][string]$App,
    [Parameter(Mandatory)][string]$Product,
    [Parameter(Mandatory)][string]$Install,
    [ValidateSet('Check','last','other')][string]$Mode = 'Check',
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
    if ($previous -and $previous -ne $exe -and [IO.File]::Exists($previous)) {
        $leaf = [IO.Path]::GetFileName($previous)
        if ($leaf -eq "$App.exe" -or $leaf -notmatch '^repakx[a-z]+\.exe$') { return 'same' }
        $other = 'other'
    }
    foreach ($name in $user.OpenSubKey('Software').GetSubKeyNames()) {
        if ($name -notmatch '^repakx[a-z]+$') { continue }
        $known = $user.OpenSubKey(('Software\' + $name + '\PortableCopies'))
        if (!$known) { continue }
        foreach ($path in $known.GetValueNames()) {
            if ($path -eq $exe -or ![IO.File]::Exists($path)) { continue }
            $leaf = [IO.Path]::GetFileName($path)
            if ($name -eq $App -and $known.GetValue($path) -eq $App) { return 'same' }
            if ($leaf -eq "$App.exe" -or ($name -eq $App -and $leaf -notmatch '^repakx[a-z]+\.exe$')) { return 'same' }
            $other = 'other'
        }
    }
    foreach ($name in $classes.GetSubKeyNames()) {
        if ($name -notmatch '^repakx[a-z]+$') { continue }
        $key = $classes.OpenSubKey("$name\shell\open\command")
        if (!$key -or $key.GetValue('') -notmatch '^"([^"]+\.exe)"') { continue }
        $path = $Matches[1]
        if ($path -eq $exe -or ![IO.File]::Exists($path)) { continue }
        if ($name -eq $App -or [IO.Path]::GetFileName($path) -eq "$App.exe") { return 'same' }
        $other = 'other'
    }
    $move = Join-Path $store 'zip-move.json'
    Assert-PlainPath $move
    if ([IO.File]::Exists($move)) {
        $path = ([IO.File]::ReadAllText($move) | ConvertFrom-Json).exe
        if ($path -and $path -ne $exe -and [IO.File]::Exists($path)) { return 'same' }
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

function Get-GamePath {
    $state = Join-Path $store 'repakxtra-state.json'
    Assert-PlainPath $state
    Assert-PlainPath $gameReceipt
    $path = if ([IO.File]::Exists($state)) { ([IO.File]::ReadAllText($state) | ConvertFrom-Json).game_path }
    if (!$path -and [IO.File]::Exists($gameReceipt)) { $path = [IO.File]::ReadAllText($gameReceipt) }
    if (!$path) { return }
    $path = $path.Replace('/', '\')
    if ($path -notmatch '^[a-z]:\\' -or $path -match '(^|\\)\.\.?(\\|$)') { throw 'Invalid game folder' }
    return [IO.Path]::GetFullPath($path)
}

function Remove-GameFiles {
    $path = Get-GamePath
    if (!$path) { return }
    $mods = $path
    if ($path -match '^(?<mods>.+\\~mods)(?:\\|$)') { $mods = $Matches.mods }
    $folder = Join-Path $mods '.repakxtra-builtin'
    Assert-PlainPath $folder
    $records = Join-Path $store 'repakxtra-builtins.json'
    $ids = @()
    if ($Mode -eq 'last') { $ids += 'skip-intro-movies' }

    Assert-PlainPath $records
    if ([IO.File]::Exists($records)) {
        $saved = [IO.File]::ReadAllText($records) | ConvertFrom-Json
        foreach ($id in $ids) {
            if (!$saved.$id.built_for -and !$saved.$id.built_at) { continue }
            foreach ($rank in '9999999','0000001') {
                foreach ($ext in 'pak','bak_repak','utoc','ucas') {
                    Remove-OwnedFile (Join-Path $folder "repakxtra-$($id)_$($rank)_P.$ext")
                }
            }
        }
    }
    Remove-EmptyFolder $folder
}

function Remove-SavedData {
    if (!$Game) {
        # Retain only the location needed to remove managed game files on a later uninstall.
        $path = Get-GamePath
        if ($path) {
            Remove-OwnedFile $gameReceipt
            [IO.File]::WriteAllText($gameReceipt, $path)
        }
    }
    foreach ($name in 'hero','previews','preview-kit','usmap','mod-class-listings','builtin-cache') {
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
        'repakxtra-mesh-checked-v2.json','repakxtra-vfx-check-scan-v2.json','repakxtra-vfx-checked.json','repakxtra-vfx-layout-v2.json',
        'repakxtra-vfx-outcomes.json','repakxtra-vfx-unjudged.json','repakxtra-safe-off.json','repakxtra-clear-at-start.json',
        'repakxtra-deep-found.json','repakxtra-made-for.json','repakxtra-galacta.json','zip-move.json',
        'preview-rim.json','preview-kit-latest.json','blender.json','hero_cache.json','character_data.json','character_data_last_check.txt',
        'vfx_settings.json','repak_vfx.log','repak_vfx.log.old','install_debug.log','extract_pak_debug.log') {
        Remove-OwnedFile (Join-Path $store $name)
    }
    # A later game cleanup still needs the built-in receipts if game files were kept.
    if ($Game) {
        Remove-OwnedFile (Join-Path $store 'repakxtra-builtins.json')
        Remove-OwnedFile (Join-Path $store 'repakxtra-builtins.json.tmp')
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
    if ($Game) { Remove-GameFiles }
    if ($Game -and $Mode -eq 'last') { Remove-OwnedFile $gameReceipt }
    if ($Data) { Remove-SavedData }
    Remove-EmptyFolder $store
    [Console]::Write('ok')
} catch {
    [Console]::Error.WriteLine("Cleanup stopped at line $($_.InvocationInfo.ScriptLineNumber).")
    exit 1
} finally {
    if ($lock) { $lock.Dispose() }
}
