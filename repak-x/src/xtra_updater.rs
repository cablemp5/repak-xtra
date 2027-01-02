//! repakxtra: the update script is fixed text, paths come in by environment variable, and replaced files are backed up first

use std::path::{Path, PathBuf};

static VERIFIED_DOWNLOAD: std::sync::Mutex<Option<(PathBuf, String)>> = std::sync::Mutex::new(None);

pub fn remember_download(path: &Path, digest: String) {
    *VERIFIED_DOWNLOAD.lock().unwrap() = Some((path.to_owned(), digest));
}

/// The digest checked when `path` downloaded: the update script checks the file against it again before using it.
pub fn verified(path: &Path) -> Result<String, String> {
    VERIFIED_DOWNLOAD.lock().unwrap().as_ref().filter(|(p, _)| p == path).map(|(_, digest)| digest.clone())
        .ok_or_else(|| "Download and verify the update before applying it.".into())
}

/// Where downloads land. apply_update only accepts a file directly inside it.
pub fn update_dir() -> PathBuf {
    std::env::temp_dir().join("repakxtra_update")
}

/// What an uninstall leaves of a copy: the Logs it wrote and an interrupted copy's parts. One that cannot be read is a copy.
fn only_leftovers(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut left| left.all(|e| e.is_ok_and(|e| {
        let name = e.file_name();
        name.eq_ignore_ascii_case("Logs") || name.to_string_lossy().ends_with(".repakxtra-part")
            || e.file_type().is_ok_and(|t| t.is_dir()) && only_leftovers(&e.path())
    })))
}

/// A portable copy may share this folder with an installed copy that still needs its backup.
fn require_idle_update(dir: &Path) -> Result<(), String> {
    let state = dir.join("state.json");
    if state.try_exists().map_err(|e| e.to_string())? {
        let app = std::fs::read(&state).ok().and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok())
            .and_then(|record| record["app"].as_str().map(str::to_owned));
        // a copy deleted or moved on a drive that is there would never finish, but an unreadable folder is not gone
        let gone = app.as_deref().map(Path::new).is_some_and(|a| a.ancestors().last().is_some_and(Path::exists)
            && (a.try_exists().is_ok_and(|e| !e) || only_leftovers(a)));
        if gone && std::fs::remove_file(&state).is_ok() { return Ok(()) }
        return Err(format!("Start the copy in {} to finish its previous update, then try again.",
            app.as_deref().unwrap_or("the installation folder")));
    }
    Ok(())
}

/// Repair of any open copy may be using its own download here, so only one from an earlier day goes, and none this app `checked`.
fn repair_needs(entry: &std::fs::DirEntry, name: &str, checked: bool) -> bool {
    let age = || entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    name.starts_with("repair-") && (checked || age().is_none_or(|a| a < std::time::Duration::from_hours(24)))
}

#[allow(clippy::case_sensitive_file_extension_comparisons)] // the names are lowercased first
pub fn clear_downloads(dir: &Path) -> Result<(), String> {
    require_idle_update(dir)?;
    if !dir.exists() { return Ok(()) }
    // Both editions share the download folder. Keep the file scheduled for the next start.
    let pending = match std::fs::read(dir.join("pending.json")) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes).ok()
            .and_then(|p| p["file"].as_str().map(str::to_ascii_lowercase)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Could not read the pending update: {e}")),
    };
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if pending.as_ref() == Some(&name) || repair_needs(&entry, &name, crate::xtra_repair::has_checked()) { continue }
        if (name.ends_with(".zip") || name.ends_with("-setup.exe") || name.ends_with(".part")) && entry.file_type().map_err(|e| e.to_string())?.is_file() {
            std::fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// a plain file name Windows accepts, so joining it to the update folder cannot leave that folder
pub fn safe_file_name(name: &str) -> bool {
    const RESERVED: [&str; 22] = [
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9",
        "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    !name.is_empty()
        && name.len() <= 200
        && name != "."
        && name != ".."
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && !name.chars().any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
        && !RESERVED.contains(&stem.as_str())
}

/// The downloaded update `path`, if it is a file the app downloaded itself (directly inside update_dir).
pub fn owned_download(path: &Path) -> Result<PathBuf, String> {
    let file = std::fs::canonicalize(path).map_err(|e| format!("Downloaded update file not found: {e}"))?;
    let dir = std::fs::canonicalize(update_dir()).map_err(|e| format!("Downloaded update file not found: {e}"))?;
    if file.parent() == Some(dir.as_path()) && file.is_file() {
        Ok(update_dir().join(file.file_name().unwrap_or_default())) // the plain path, not canonicalize's extended-length form
    } else {
        Err("Only an update repakxtra downloaded itself can be applied".to_string())
    }
}

/// stops only the app's own programs (the shipped names) left running from its folder, by both the dist link and its target
/// Paths come through Get-Item, which spells them in full, so a short 8.3 name matches its long name. A failure here never stops the update
macro_rules! stop_left_tools {
    () => {
        r#"
# The record goes before the backups: with it left and the backups gone, the next start would undo the update into nothing
function Clear-Update {
    Remove-Item -LiteralPath "$state.next", $state -Force -ErrorAction SilentlyContinue
    if (-not (Test-Path -LiteralPath $state) -and -not (Test-Path -LiteralPath "$state.next")) { Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue }
}
# Swaps a side file in whole. Something else can hold the file for a moment (an antivirus reading state.json): a few tries
function Swap-In([string]$from, [string]$to) {
    for ($i = 0; ; $i++) {
        try {
            if (Test-Path -LiteralPath $to) { [IO.File]::Replace($from, $to, [NullString]::Value) } else { [IO.File]::Move($from, $to) }
            return
        } catch { if ($i -ge 20) { throw }; Start-Sleep -Milliseconds 50 }
    }
}
try {
    $long = { param($p) try { (Get-Item -LiteralPath $p -ErrorAction Stop).FullName } catch { $p } }
    $roots = @((& $long $app).TrimEnd('\') + '\')
    $linked = (Get-Item -LiteralPath $app).Target
    if ($linked) { $roots += @($linked | ForEach-Object { (& $long $_).TrimEnd('\') + '\' }) }
    function Left {
        @(Get-Process | Where-Object {
            $p = try { $_.Path } catch { $null }
            if ($p) { $p = & $long $p }
            # only where the app ships them, the folder itself or data\, so a loose copy in Downloads never stops another program's python
            $p -and $shipped -contains (Split-Path $p -Leaf) -and @($roots | Where-Object {
                $p.StartsWith($_, [StringComparison]::OrdinalIgnoreCase) -and ($p.Substring($_.Length) -notmatch '\\' -or $p.Substring($_.Length) -match '^data\\')
            }).Count
        })
    }
    $deadline = (Get-Date).AddSeconds($(if ($env:RX_WAIT) { [int]$env:RX_WAIT } else { 30 }))
    while (@(Left).Count -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
    $stop = @(Left)
    $stop | Stop-Process -Force -ErrorAction SilentlyContinue
    $stop | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
} catch { }
"#
    };
}

/// The app's own update screen (ZipMove.tsx) made small, for when no app window can show. A PC that cannot draw it goes on without.
macro_rules! progress_window {
    () => {
        r##"
$ui = @'
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" Width="488" SizeToContent="Height"
    WindowStyle="None" AllowsTransparency="True" Background="Transparent" ResizeMode="NoResize" WindowStartupLocation="CenterScreen" ShowActivated="False" FontFamily="Segoe UI" FontSize="13">
  <Window.Resources><Style TargetType="Button">
    <Setter Property="Height" Value="32"/><Setter Property="Margin" Value="4,0"/><Setter Property="Cursor" Value="Hand"/><Setter Property="Foreground" Value="#ededed"/>
    <Setter Property="Background" Value="Transparent"/><Setter Property="BorderBrush" Value="#1b1b1b"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
      <Border x:Name="F" Background="{TemplateBinding Background}" BorderBrush="{TemplateBinding BorderBrush}" BorderThickness="1" CornerRadius="8" Padding="16,0">
        <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/></Border>
      <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="F" Property="Opacity" Value="0.85"/></Trigger></ControlTemplate.Triggers>
    </ControlTemplate></Setter.Value></Setter>
  </Style></Window.Resources>
  <Border Background="#0a0a0a" BorderBrush="#1b1b1b" BorderThickness="1" CornerRadius="8">
    <StackPanel Margin="23,32">
      <TextBlock Name="T" Foreground="#ededed" FontSize="18" FontWeight="SemiBold" TextAlignment="Center" TextWrapping="Wrap"/>
      <TextBlock Name="N" Foreground="#8f8f8f" Margin="0,12,0,0" TextAlignment="Center" TextWrapping="Wrap"/>
      <Canvas Name="P" Width="320" Height="4" Margin="0,20,0,0">
        <Canvas.Clip><RectangleGeometry Rect="0,0,320,4" RadiusX="2" RadiusY="2"/></Canvas.Clip>
        <Border Width="320" Height="4" Background="#1c1c1c"/>
        <Border Width="96" Height="4" CornerRadius="2" Background="#346bf1">
          <Border.RenderTransform><TranslateTransform x:Name="X" X="-96"/></Border.RenderTransform>
          <Border.Triggers><EventTrigger RoutedEvent="Border.Loaded"><BeginStoryboard><Storyboard RepeatBehavior="Forever">
            <DoubleAnimationUsingKeyFrames Storyboard.TargetProperty="RenderTransform.X">
              <SplineDoubleKeyFrame KeyTime="0:0:0" Value="-96"/>
              <SplineDoubleKeyFrame KeyTime="0:0:0.75" Value="192" KeySpline="0.42,0 0.58,1"/>
              <SplineDoubleKeyFrame KeyTime="0:0:1.5" Value="384" KeySpline="0.42,0 0.58,1"/>
            </DoubleAnimationUsingKeyFrames>
          </Storyboard></BeginStoryboard></EventTrigger></Border.Triggers>
        </Border>
      </Canvas>
      <TextBlock Name="L" Foreground="#ededed" Margin="0,12,0,0" TextAlignment="Center" TextWrapping="Wrap"/>
      <StackPanel Name="B" Orientation="Horizontal" HorizontalAlignment="Center" Margin="0,16,0,0" Visibility="Collapsed">
        <Button Name="Get" Background="#346bf1" BorderBrush="#346bf1" Foreground="White" Content="Download the setup file" Visibility="Collapsed"/>
        <Button Name="Shut" Content="Close" IsCancel="True"/>
      </StackPanel>
    </StackPanel>
  </Border>
</Window>
'@
function Show-Window([string]$title, [string]$note, [string]$line) {
    if ($env:RX_TEST) { return }
    try {
        $script:win = [hashtable]::Synchronized(@{ ui = $ui; title = $title; note = $note; line = $line; icon = $exe; font = $env:RX_FONT; done = $false })
        $space = [runspacefactory]::CreateRunspace()
        $space.ApartmentState = 'STA'; $space.ThreadOptions = 'ReuseThread'; $space.Open()
        $space.SessionStateProxy.SetVariable('win', $script:win)
        $shell = [powershell]::Create(); $shell.Runspace = $space
        [void]$shell.AddScript({
            Add-Type -AssemblyName PresentationFramework, System.Drawing
            $w = [Windows.Markup.XamlReader]::Parse($win.ui)
            $w.Title = $win.title
            $w.FindName('T').Text = $win.title
            $w.FindName('N').Text = $win.note
            if ($win.font) { $w.FontFamily = New-Object Windows.Media.FontFamily ("file:///" + $win.font.Replace('\', '/') + "/#Geist, Segoe UI") }
            try {
                $icon = [Drawing.Icon]::ExtractAssociatedIcon($win.icon)
                $w.Icon = [Windows.Interop.Imaging]::CreateBitmapSourceFromHIcon($icon.Handle, [Windows.Int32Rect]::Empty, [Windows.Media.Imaging.BitmapSizeOptions]::FromEmptyOptions())
            } catch { }
            $w.Add_MouseLeftButtonDown({ $w.DragMove() })
            $w.Add_Closing({ if (-not $win.done) { $_.Cancel = $true } }) # Alt+F4 would hide an update that goes on
            $tick = New-Object Windows.Threading.DispatcherTimer
            $tick.Interval = [TimeSpan]::FromMilliseconds(100)
            $tick.Add_Tick({ $w.FindName('L').Text = $win.line; if ($win.done) { $tick.Stop(); $w.Close() } })
            $w.FindName('L').Text = $win.line
            $tick.Start()
            [void]$w.ShowDialog()
        })
        [void]$shell.BeginInvoke()
    } catch { }
}
function Set-Line([string]$line) { if ($script:win) { $script:win.line = $line } }
function Hide-Window { if ($script:win) { $script:win.done = $true } }
# The same window with the outcome in place of the bar. A PC that cannot draw it gets Windows' own message
function Show-Message([string]$msg, [string]$link) {
    Hide-Window
    if ($env:RX_TEST) { return }
    try {
        Add-Type -AssemblyName PresentationFramework
        $w = [Windows.Markup.XamlReader]::Parse($ui)
        $w.Title = "$env:RX_NAME update"; $w.ShowActivated = $true
        if ($env:RX_FONT) { $w.FontFamily = New-Object Windows.Media.FontFamily ("file:///" + $env:RX_FONT.Replace('\', '/') + "/#Geist, Segoe UI") }
        $w.FindName('T').Text = "Update didn't finish"
        $w.FindName('N').Text = $msg
        $w.FindName('P').Visibility = 'Collapsed'; $w.FindName('L').Visibility = 'Collapsed'; $w.FindName('B').Visibility = 'Visible'
        $w.Add_MouseLeftButtonDown({ $w.DragMove() })
        $w.FindName('Shut').Add_Click({ $w.Close() })
        if ($link) {
            $w.FindName('N').Text = "$msg You can also install it yourself with the setup file."
            $w.FindName('Get').Visibility = 'Visible'
            $w.FindName('Get').Add_Click({ Start-Process $link; $w.Close() })
        }
        [void]$w.ShowDialog()
    } catch { Add-Type -AssemblyName System.Windows.Forms; [void][Windows.Forms.MessageBox]::Show($msg, "$env:RX_NAME update") }
}
"##
    };
}

/// Shows that window until it is stopped: with_window() ends it, and it ends by itself if the app does.
const WINDOW: &str = concat!("$exe = $env:RX_EXE\n", progress_window!(), r#"
Show-Window $env:RX_TITLE $env:RX_NOTE $env:RX_LINE
Wait-Process -Id ([int]$env:RX_PID) -ErrorAction SilentlyContinue
"#);

/// Runs `work`, with the small window up once it has taken over a second.
pub(crate) fn with_window<T>(title: &str, note: &str, line: &str, work: impl FnOnce() -> T) -> T {
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let (title, note, line) = (title.to_owned(), note.to_owned(), line.to_owned());
    let shown = std::thread::spawn(move || {
        if wait.recv_timeout(std::time::Duration::from_secs(1)) != Err(std::sync::mpsc::RecvTimeoutError::Timeout) { return }
        let child = powershell(WINDOW).env("RX_PID", std::process::id().to_string()).env("RX_TITLE", title).env("RX_NOTE", note).env("RX_LINE", line)
            .env("RX_EXE", std::env::current_exe().unwrap_or_default()).env_remove("RX_TEST").spawn();
        let _ = wait.recv();
        if let Ok(mut child) = child { let _ = child.kill(); let _ = child.wait(); }
    });
    let out = work();
    drop(done);
    let _ = shown.join();
    out
}

const APPLY_ZIP: &str = concat!(r#"
$ErrorActionPreference = 'Stop'
$zip = $env:RX_ZIP; $temp = $env:RX_TEMP; $app = $env:RX_APP; $exe = $env:RX_EXE
"#, progress_window!(), r#"
# RX_TEST: '1' starts nothing and shows nothing, '2' starts the app but shows no message (the tests' stub app)
function Say([string]$msg) { Show-Message $msg }
function Fail([string]$msg) {
    if ($env:RX_TEST -ne '1') { Start-Process -FilePath $exe }
    Say $msg
    exit 1
}
Show-Window "Updating $env:RX_NAME" "Your mods, loadouts, and settings will stay the same.`nThe app will restart automatically." 'Installing...'
$waitFor = [int]$env:RX_PID
while (Get-Process -Id $waitFor -ErrorAction SilentlyContinue) { Start-Sleep -Milliseconds 300 }

$extracted = Join-Path $temp 'extracted'
# what an earlier update or installer run cut off or refused left here would be copied in, or put back, with this one
foreach ($left in @($extracted, (Join-Path $temp 'previous'))) {
    Remove-Item -LiteralPath $left -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $left) { Fail "An earlier update's files are still in use, so nothing was changed. Restart Windows, then update again." }
}
# Hold a read-only handle from the digest check through unpacking so the checked zip cannot be replaced.
try {
    $lock = [IO.File]::Open($zip, 'Open', 'Read', 'Read')
    if ((Get-FileHash -InputStream $lock -Algorithm SHA256).Hash -ne $env:RX_SHA256) { throw 'checksum mismatch' }
} catch { Fail "The update could not be verified, so nothing was changed. Download it again." }
try { Expand-Archive -LiteralPath $zip -DestinationPath $extracted -Force }
catch { Fail "The update could not be unpacked, so nothing was changed. Download it from github.com/cablemp5/repak-xtra/releases" }
$lock.Dispose()

# A zip with one top folder holding the app is used from inside that folder
# Its long path, as Get-ChildItem reports files: a short (8.3) temp path like RUNNER~1 would cut the wrong length below
$src = (Get-Item -LiteralPath $extracted).FullName
$dirs = @(Get-ChildItem -LiteralPath $extracted -Directory)
if ($dirs.Count -eq 1 -and @(Get-ChildItem -LiteralPath $dirs[0].FullName -File | Where-Object { $_.Extension -in '.exe', '.dll' }).Count -gt 0) {
    $src = $dirs[0].FullName
}
if (@(Get-ChildItem -LiteralPath $src -File -Filter '*.exe').Count -eq 0) {
    Fail "The update holds no app, so nothing was changed. Download it from github.com/cablemp5/repak-xtra/releases"
}

# What the app started from its own folder can outlive it and keep its files in use: an .exe name in the update, or the
# app's own
$shipped = @(try { Get-ChildItem -LiteralPath $src -Recurse -File -Filter '*.exe' | ForEach-Object { $_.Name } } catch { }) + @(Split-Path $exe -Leaf)
"#, stop_left_tools!(), r#"

# Copy every file (a repair: only the ones RX_ONLY lists), keeping a backup of each one it replaces
$backup = Join-Path $temp 'previous'
$copied = New-Object System.Collections.Generic.List[string]
$only = @($env:RX_ONLY -split "`n" | Where-Object { $_ })
# Puts every backed up file back and removes the ones the update added. Returns how many could not be
function Restore {
    $failed = 0
    foreach ($rel in $copied) {
        $b = Join-Path $backup $rel
        $dest = Join-Path $app $rel
        $part = "$dest.repakxtra-part"
        Remove-Item -LiteralPath $part -Force -ErrorAction SilentlyContinue
        try {
            # staged and swapped in whole, as the update's copies are: a kill mid-restore never leaves half a file
            if (Test-Path -LiteralPath $b) {
                Copy-Item -LiteralPath $b -Destination $part -Force -ErrorAction Stop
                if (Test-Path -LiteralPath $dest) { [IO.File]::Replace($part, $dest, [NullString]::Value) } else { [IO.File]::Move($part, $dest) }
            }
            elseif (Test-Path -LiteralPath $dest) { Remove-Item -LiteralPath $dest -Force -ErrorAction Stop }
        } catch { $failed++ }
    }
    $failed
}
$broken = 'Download repakxtra again from github.com/cablemp5/repak-xtra/releases'
# What a killed update (power cut, Task Manager) leaves for the app's next start (xtra_updater.rs recover_killed_update):
# this script's process and when it started (a reused process id is not it), the folders, the files it began copying,
# and its phase: copying, copied (every file in), or restoring (putting the previous version back). Written whole to a
# side file and swapped in, so a kill mid-write never leaves a cut-off record
$state = Join-Path $temp 'state.json'
$me = Get-Process -Id $PID
$since = [DateTimeOffset]::new($me.StartTime).ToUnixTimeSeconds()
function Save-State([string]$phase) {
    $next = "$state.next"
    [IO.File]::WriteAllText($next, (@{ pid = $PID; started = $since; phase = $phase; app = $app; src = $src; files = @($copied) } | ConvertTo-Json -Compress))
    Swap-In $next $state
}
$exeName = Split-Path $exe -Leaf
try {
    # The app's exe last: a kill part way leaves the previous exe in place, and it puts the rest back at its next start
    foreach ($f in @(Get-ChildItem -LiteralPath $src -Recurse -File | Sort-Object { $_.Name -ieq $exeName })) {
        $rel = $f.FullName.Substring($src.Length).TrimStart('\')
        if ($only.Count -and $only -notcontains $rel) { continue }
        $dest = Join-Path $app $rel
        if (Test-Path -LiteralPath $dest) {
            $b = Join-Path $backup $rel
            [void][System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($b))
            Copy-Item -LiteralPath $dest -Destination $b -Force
        }
        # Listed before the copy: one that fails part way (disk full, a lock) is put back too
        $copied.Add($rel)
        Save-State 'copying'
        [void][System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($dest))
        # Copied beside it, then swapped in: a kill mid-copy never leaves half a file (half an exe would not start)
        $part = "$dest.repakxtra-part"
        Copy-Item -LiteralPath $f.FullName -Destination $part -Force
        if (Test-Path -LiteralPath $dest) { [IO.File]::Replace($part, $dest, [NullString]::Value) } else { [IO.File]::Move($part, $dest) }
    }
    Save-State 'copied'
} catch {
    $err = $_.Exception.Message
    try { Save-State 'restoring' } catch { } # never what stops the rollback (a full disk can refuse it too)
    $bad = Restore
    # a file that could not go back: 'retry' has the next start (the one Fail opens) put it back, never wait for this script
    # (no record at all rather than 'restoring' with this script still alive: that would make the start below wait for it)
    if (-not $bad) { Remove-Item -LiteralPath $state -Force -ErrorAction SilentlyContinue } else { try { Save-State 'retry' } catch { Remove-Item -LiteralPath $state -Force -ErrorAction SilentlyContinue } }
    if ($bad) { Fail "The update could not be copied ($err), and $bad files could not be put back. $broken" }
    Fail "The update could not be copied ($err). The previous version was kept."
}

# The backups stay until the new version's window has loaded: it writes 'started' (xtra_started_ok). If that never comes
# within 60 s, the new process cannot start, or it exits with an error first, the previous version goes back and starts.
# A clean exit (code 0) before any window is a hand-off to a copy that is already open (one instance at a time): kept
if ($env:RX_TEST -ne '1') {
    Set-Line 'Starting the new version. This can take a few minutes...'
    $marker = Join-Path $temp 'started'
    Remove-Item -LiteralPath $marker -Force -ErrorAction SilentlyContinue
    $new = $null
    try { $new = Start-Process -FilePath $exe -PassThru; $null = $new.Handle } catch { } # the handle keeps its exit code readable
    if ($env:RX_CHECK -eq '1') {
        if ($new) {
            $deadline = (Get-Date).AddSeconds($(if ($env:RX_HEALTH) { [int]$env:RX_HEALTH } else { 60 }))
            while (-not (Test-Path -LiteralPath $marker) -and -not $new.HasExited -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
        }
        $handedOff = $new -and $new.HasExited -and $new.ExitCode -eq 0
        if (-not (Test-Path -LiteralPath $marker) -and -not $handedOff) {
            if ($new) {
                Stop-Process -Id $new.Id -Force -ErrorAction SilentlyContinue
                $null = $new.WaitForExit(10000) # its files stay locked until it is gone
            }
            try { $left = @(Left); $left | Stop-Process -Force -ErrorAction SilentlyContinue; $left | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue } catch { }
            try { Save-State 'restoring' } catch { }
            $bad = Restore
            # the backups stay when a file could not be put back: the next start (opened below) tries again
            if (-not $bad) { Clear-Update } else { try { Save-State 'retry' } catch { Remove-Item -LiteralPath $state -Force -ErrorAction SilentlyContinue } }
            try { Start-Process -FilePath $exe } catch { }
            if ($bad) { Say "The new version did not start, and $bad files of the previous one could not be put back. $broken" }
            else { Say "The new version did not start, so $env:RX_NAME went back to the previous one." }
            exit 2
        }
    }
}

# Leftovers older releases shipped (legacy dds tools, debug symbols, misplaced tool copies). Never on a repair, which
# leaves every file the zip lacks alone
if (-not $only.Count) {
    $tool = Join-Path $app 'uassettool'
    Remove-Item -LiteralPath (Join-Path $tool 'ue4-dds-tools') -Recurse -Force -ErrorAction SilentlyContinue
    Get-ChildItem -LiteralPath $tool -Filter '*.pdb' -File -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
    if ((Test-Path -LiteralPath (Join-Path $src 'UAssetTool.dll')) -and -not (Test-Path -LiteralPath (Join-Path $src 'uassettool'))) {
        Remove-Item -LiteralPath $tool -Recurse -Force -ErrorAction SilentlyContinue
    }
    foreach ($stale in @('UAssetTool.exe', 'tools\UAssetTool.exe', 'tools\uassettool\UAssetTool.exe')) {
        Remove-Item -LiteralPath (Join-Path $app $stale) -Force -ErrorAction SilentlyContinue
    }
}

Clear-Update
"#);

/// runs the installer silently once the app closed. RX_TARGET is this copy's folder if installed (backed up first), else the installed copy's
/// The old copy stays until the new window loads as this edition (RX_EDITION in 'started'), and /NS holds shortcuts back until then
const RUN_INSTALLER: &str = concat!(r#"
$ErrorActionPreference = 'Stop'
$setup = $env:RX_INSTALLER; $temp = $env:RX_TEMP; $app = $env:RX_APP; $exe = $env:RX_EXE; $target = $env:RX_TARGET
"#, progress_window!(), r#"
# RX_TEST: '1' starts nothing and shows nothing, '2' starts the app but shows no message (the tests' stub app)
# -Link: also offers the setup file (RX_LINK), for what an antivirus or a broken start stopped here
function Say([string]$msg, [switch]$Link) { Show-Message $msg $(if ($Link) { $env:RX_LINK }) }
function Fail([string]$msg, [switch]$Link) {
    if ($env:RX_TEST -ne '1') { try { Start-Process -FilePath $exe } catch { } }
    # the zip copy's move (RX_MOVE): the copy started above says it once, on its own card, unless files are left broken
    if ($env:RX_MOVE -ne '1' -or ($broken -and $msg.Contains($broken))) { Say $msg -Link:$Link }
    exit 1
}
Show-Window "Updating $env:RX_NAME" "Your mods, loadouts, and settings will stay the same.`nThe app will restart automatically." 'Installing...'
$waitFor = [int]$env:RX_PID
while (Get-Process -Id $waitFor -ErrorAction SilentlyContinue) { Start-Sleep -Milliseconds 300 }
# The preview reader's programs too: one still running holds a file setup must replace
$shipped = @((Split-Path $exe -Leaf), 'uassettool-cli.exe', 'python.exe', 'Cue4Export.exe', 'vgmstream-cli.exe')
"#, stop_left_tools!(), r#"
$full = { param($p) try { (Get-Item -LiteralPath $p -ErrorAction Stop).FullName.TrimEnd('\') } catch { $p.TrimEnd('\') } }
try { $roots += @((& $full $target) + '\') } catch { } # Left also finds what a failed new copy left running
$inPlace = (& $full $app) -ieq (& $full $target)
# The installed exe's name (installer.nsi's), so a zip copy whose exe was renamed still finds it
$new = Join-Path $target $(if ($env:RX_NEW) { $env:RX_NEW } else { Split-Path $exe -Leaf })
$expectedExe = Split-Path $new -Leaf
# Hold a read-only handle from the digest check through setup exit so the checked file cannot be replaced.
try {
    $lock = [IO.File]::Open($setup, 'Open', 'Read', 'Read')
    if ((Get-FileHash -InputStream $lock -Algorithm SHA256).Hash -ne $env:RX_SHA256) { throw 'checksum mismatch' }
} catch { Fail 'The installer could not be verified. Download the update again.' }
# An install already in the target (this copy, or the one a move lands on) is backed up and put back on a failure, never
# uninstalled. Only an install this run made is uninstalled again
$pending = Join-Path $target ('.repakxtra-installing-' + $env:RX_EDITION + '-' + $expectedExe)
$resume = Test-Path -LiteralPath $pending -PathType Leaf
$keep = $inPlace -or (Test-Path -LiteralPath (Join-Path $target 'uninstall.exe'))
# Logs: what a copy started from here wrote (a move undone, or an uninstalled copy), and a cut-off repair's parts, never
# in the way of a new install
function Test-Leftover($item) {
    if (-not $item.PSIsContainer) { return $item.Name.EndsWith('.repakxtra-part') }
    -not @(Get-ChildItem -LiteralPath $item.FullName -Recurse -Force -File | Where-Object { -not $_.Name.EndsWith('.repakxtra-part') }).Count
}
if (-not $inPlace -and (Test-Path -LiteralPath $target) -and @(Get-ChildItem -LiteralPath $target -Force | Where-Object { $_.Name -ne 'Logs' -and -not (Test-Leftover $_) }).Count) {
    $priorEdition = try { (Get-Content -Raw -LiteralPath (Join-Path $target 'edition.json') | ConvertFrom-Json).edition } catch { $null }
    if ((($priorEdition -or $keep) -and $priorEdition -ne $env:RX_EDITION) -or (-not $keep -and -not $resume)) {
        Fail 'The install folder already contains other files. The current copy was kept.'
    }
}
$backup = Join-Path $temp 'previous'
$kept = @()
# What a cut-off setup (power cut) leaves for the app's next start, as APPLY_ZIP's record (recover_killed_update): every
# backed up file, put back while the phase is copying or restoring, kept once it is copied
$state = Join-Path $temp 'state.json'
if (Test-Path -LiteralPath $state) { Fail 'Start the installed copy to complete its previous update before retrying.' }
$since = [DateTimeOffset]::new((Get-Process -Id $PID).StartTime).ToUnixTimeSeconds()
function Save-State([string]$phase) {
    $next = "$state.next"
    [IO.File]::WriteAllText($next, (@{ pid = $PID; started = $since; phase = $phase; app = $target; src = ''; files = @($kept) } | ConvertTo-Json -Compress))
    Swap-In $next $state
}
if ($keep) {
    try {
        Remove-Item -LiteralPath $backup -Recurse -Force -ErrorAction SilentlyContinue
        # an earlier run's files would be inventoried and put back with this one's
        if (Test-Path -LiteralPath $backup) { throw "an earlier update's files are still in use" }
        # Logs stay out (a held log never stops the update) and stay as the new start leaves them: they say why it did not start
        New-Item -ItemType Directory -Path $backup -Force | Out-Null
        Get-ChildItem -LiteralPath $target -Force | Where-Object { $_.Name -ne 'Logs' } | Copy-Item -Destination $backup -Recurse -Force
        $base = & $full $backup # as Get-ChildItem spells it: a short 8.3 temp path would cut the wrong length
        $kept = @(Get-ChildItem -LiteralPath $base -Recurse -File | ForEach-Object { $_.FullName.Substring($base.Length).TrimStart('\') })
        Save-State 'copying'
    } catch {
        Remove-Item -LiteralPath $state -Force -ErrorAction SilentlyContinue
        Fail "The update could not keep a copy of the current version ($($_.Exception.Message)), so nothing was changed."
    }
} elseif (-not $resume) {
    try {
        [void][IO.Directory]::CreateDirectory($target)
        [IO.File]::Open($pending, 'CreateNew', 'Write', 'None').Dispose()
    } catch { Fail 'The install folder could not be prepared. The current copy was kept.' }
}
# Puts the previous version back: the backed up files that changed, or the new copy uninstalled. Returns how many files
# could not go back (then the record says 'retry', and the next start puts them back)
function Undo {
    $failed = 0
    if ($keep) {
        foreach ($rel in $kept) {
            $b = Join-Path $backup $rel
            $dest = Join-Path $target $rel
            try {
                if ((Test-Path -LiteralPath $dest) -and (Get-FileHash -LiteralPath $dest).Hash -eq (Get-FileHash -LiteralPath $b).Hash) { continue }
                [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
                $part = Join-Path ([IO.Path]::GetDirectoryName($dest)) ([IO.Path]::GetRandomFileName())
                try {
                    Copy-Item -LiteralPath $b -Destination $part -ErrorAction Stop
                    Swap-In $part $dest
                } finally { Remove-Item -LiteralPath $part -Force -ErrorAction SilentlyContinue }
            } catch { $failed++ }
        }
        if ($failed) {
            try { Save-State 'retry' } catch { $env:REPAKXTRA_FINISHED_RESTORE = "$PID/$since" }
        } else { Remove-Item -LiteralPath $state -Force -ErrorAction SilentlyContinue }
    } elseif (Test-Path -LiteralPath (Join-Path $target 'uninstall.exe')) {
        # _?= runs the uninstaller in place, so -Wait waits for it (without it, it copies itself to %TEMP% and returns at
        # once). It then leaves only itself behind
        $uninstaller = Join-Path $target 'uninstall.exe'
        try {
            $result = Start-Process -FilePath $uninstaller -ArgumentList "/S _?=$target" -Wait -PassThru
            if ($result.ExitCode -ne 0) { throw "uninstall exited with $($result.ExitCode)" }
            if (Test-Path -LiteralPath $uninstaller) { Remove-Item -LiteralPath $uninstaller -Force }
            Remove-Item -LiteralPath $pending -Force -ErrorAction SilentlyContinue
            try { [IO.Directory]::Delete($target) } catch { } # only when empty
        } catch { $failed++ } # keep the uninstaller for a retry
    }
    if (-not $keep -and (Test-Path -LiteralPath $new)) { $failed++ }
    $failed
}
$broken = 'Download repakxtra again from github.com/cablemp5/repak-xtra/releases'
$code = $null
try { $code = (Start-Process -FilePath $setup -ArgumentList "/S /NS /EDITIONEXE=$expectedExe /D=$target" -Wait -PassThru).ExitCode } catch { }
$lock.Dispose()
$edition = try { (Get-Content -Raw -LiteralPath (Join-Path $target 'edition.json') | ConvertFrom-Json).edition } catch { $null }
if ($code -ne 0 -or -not (Test-Path -LiteralPath $new) -or $edition -ne $env:RX_EDITION) {
    $bad = Undo
    $why = if ($null -eq $code) { 'setup could not start, an antivirus may have blocked it' } else { "setup ended with $code" }
    if ($bad) { Fail "The update could not be installed ($why), and $bad files could not be put back. $broken" }
    Fail "The update could not be installed ($why). The previous version was kept." -Link
}
if ($keep) { try { Save-State 'copied' } catch { } } # installed: a start from now on is the new version's

# Started, it writes this edition into 'started' once its window has loaded. If that never comes within 60 s, or the
# new copy exits first, the previous version goes back and starts. An already-open copy cannot confirm this installation.
if ($env:RX_TEST -ne '1') {
    Set-Line 'Starting the new version. This can take a few minutes...'
    $env:REPAKXTRA_INSTALL_READY = [guid]::NewGuid().ToString('N')
    $marker = Join-Path $temp ("started-" + $env:REPAKXTRA_INSTALL_READY)
    if (-not $inPlace) { $env:REPAKXTRA_MOVED_FROM = $exe } # the new copy moves the old one's shortcuts once it has loaded
    $started = $null
    try { $started = Start-Process -FilePath $new -PassThru; $null = $started.Handle } catch { }
    $said = { (Get-Content -Raw -LiteralPath $marker -ErrorAction SilentlyContinue) -match "^\s*$($env:RX_EDITION)\s*$" }
    # a question before the window (xtra_identity.rs ask_continue) waits on the user. Its file says 'open' while it shows,
    # then 'answered': the 60 s run from the answer's own time, so a late look (the last poll, a sleep) never cuts them short
    $asking = Join-Path $temp ("asking-" + $env:REPAKXTRA_INSTALL_READY)
    if ($started) {
        $health = if ($env:RX_HEALTH) { [int]$env:RX_HEALTH } else { 60 }
        $deadline = [DateTime]::UtcNow.AddSeconds($health)
        while (-not (Test-Path -LiteralPath $marker) -and -not $started.HasExited) {
            # the clock first, then the file, then its time: the app never removes it, so missing now means missing at $now,
            # and the time read after 'answered' is the answer's. UTC, so a clock change never shortens the wait
            $now = [DateTime]::UtcNow
            if (Test-Path -LiteralPath $asking) {
                $answered = (Get-Content -Raw -LiteralPath $asking -ErrorAction SilentlyContinue) -match 'answered'
                $at = if ($answered) { (Get-Item -LiteralPath $asking -ErrorAction SilentlyContinue).LastWriteTimeUtc }
                $deadline = if ($at) { $at.AddSeconds($health) } else { $now.AddSeconds($health) }
            }
            if ($now -ge $deadline) { break }
            Start-Sleep -Milliseconds 200
        }
    }
    Remove-Item -LiteralPath $asking -Force -ErrorAction SilentlyContinue
    Remove-Item Env:REPAKXTRA_INSTALL_READY -ErrorAction SilentlyContinue
    $ready = & $said
    # a marker held for a moment (a virus scan) reads as nothing: read again for up to 5 s before undoing a good start
    for ($i = 0; -not $ready -and (Test-Path -LiteralPath $marker) -and $i -lt 25; $i++) { Start-Sleep -Milliseconds 200; $ready = & $said }
    # gone now, not with the folder below: the new copy moves its shortcuts once it is (xtra_updater.rs accepted). A
    # moment's hold on it (a virus scan) is waited out for 45 s on a stopwatch, inside the new copy's 90 s wait
    $held = [Diagnostics.Stopwatch]::StartNew()
    while ($ready -and (Test-Path -LiteralPath $marker) -and $held.Elapsed.TotalSeconds -lt 45) {
        Remove-Item -LiteralPath $marker -Force -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath $marker) { Start-Sleep -Milliseconds 200 }
    }
    if (-not $ready) {
        if ($started) {
            Stop-Process -Id $started.Id -Force -ErrorAction SilentlyContinue
            $null = $started.WaitForExit(10000) # its files stay locked until it is gone
        }
        try { $left = @(Left); $left | Stop-Process -Force -ErrorAction SilentlyContinue; $left | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue } catch { }
        if ($keep) { try { Save-State 'restoring' } catch { } }
        $bad = Undo
        Remove-Item Env:REPAKXTRA_MOVED_FROM -ErrorAction SilentlyContinue # the old copy reopens as itself
        try { Start-Process -FilePath $exe } catch { }
        if ($bad) { Say "The new version did not start, and $bad files of the previous one could not be put back. $broken" }
        else { Say "The new version did not start, so $env:RX_NAME went back to the previous one." -Link }
        exit 2
    }
}
if ($resume -or -not $keep) { Remove-Item -LiteralPath $pending -Force -ErrorAction SilentlyContinue }
Clear-Update
"#);

/// The app's font as a file, for the progress window. Outside update_dir(), which a script deletes with this still open.
fn font_dir() -> Option<PathBuf> {
    const GEIST: &[u8] = include_bytes!("custom/fonts/Geist-Variable.ttf");
    let dir = std::env::temp_dir().join("repakxtra-font");
    let file = dir.join("Geist-Variable.ttf");
    if std::fs::metadata(&file).map_or(true, |m| m.len() != GEIST.len() as u64) {
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, GEIST)).ok()?;
    }
    Some(dir)
}

fn powershell(script: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    cmd.env("RX_NAME", crate::xtra_edition::APP_NAME).env("RX_FONT", font_dir().unwrap_or_default());
    // started from PowerShell 7, 5.1 would load its modules and fail on Get-FileHash, so the module path is cleared
    cmd.env_remove("PSModulePath");
    // an installed copy inherits this id otherwise, and a later zip update would write the wrong started marker
    cmd.env_remove("REPAKXTRA_INSTALL_READY");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd
}

/// starts a hidden helper that applies the zip after this process exits, keeping the replaced files until the new window loads
pub fn launch_zip(zip: &Path, digest: &str, app_dir: &Path, exe: &Path, only: &[String]) -> Result<(), String> {
    let temp = zip.parent().ok_or("The update has no folder")?;
    crate::xtra_zip_move::idle()?; // a repair, too
    require_idle_update(temp)?;
    // the kept command line holds uassettool-cli.exe, which the update replaces, so it is stopped first
    crate::xtra_uat_cli::reset();
    powershell(APPLY_ZIP)
        .env("RX_PID", std::process::id().to_string())
        .env("RX_ZIP", zip)
        .env("RX_SHA256", digest)
        .env("RX_TEMP", temp)
        .env("RX_APP", app_dir)
        .env("RX_EXE", exe)
        .env("RX_CHECK", "1")
        .env("RX_ONLY", only.iter().map(|f| f.replace('/', "\\")).collect::<Vec<_>>().join("\n"))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to launch updater: {e}"))
}

/// the new window has loaded, so the waiting update script may drop the previous version's backup
#[tauri::command]
pub fn xtra_started_ok() {
    LOADED.store(true, std::sync::atomic::Ordering::SeqCst);
    let marker = started_marker();
    let said = update_dir().join(&marker);
    started_ok_in(&update_dir(), &marker, || crate::xtra_migrate::after_start(move || accepted(&said, std::time::Duration::from_secs(90))),
        || std::env::remove_var(crate::xtra_migrate::MOVED_FROM));
}

/// A start the zip update script is timing (RX_CHECK): without the started marker it puts the previous version back after 60 s.
static TIMED_START: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// xtra_zip_move::capture(), which reads the launch variables and clears them.
pub(crate) fn note_timed_start(check: Option<&str>) {
    TIMED_START.store(check == Some("1"), std::sync::atomic::Ordering::Relaxed);
}

/// The page reported in, so the script has its answer.
static LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PREPARED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// main() is done with everything that comes before the window. A copy opened meanwhile would take this start over again
pub(crate) fn prepared(identifier: &str) {
    make_way(identifier);
    let _ = PREPARED.set(std::time::Instant::now());
}

/// Only a setup start: handing over to an open copy reads to its script as a failed start, and undoes the install.
fn make_way(identifier: &str) {
    #[cfg(windows)]
    if started_marker() != "started" { crate::xtra_identity::close_open_copy(identifier) }
    #[cfg(not(windows))]
    let _ = identifier;
}

/// main(), first: tells the old version's script, which waits 60 s and cannot be changed, that a slow first start is alive.
pub(crate) fn hold_timed_start(identifier: &str) {
    let marker = started_marker();
    std::env::remove_var("REPAKXTRA_INSTALL_READY"); // a browser or a tool this copy starts must not pass for an updater
    if marker == "started" && std::env::var("RX_CHECK").ok().as_deref() != Some("1") { return }
    std::thread::spawn(move || {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        // the script's clock runs from the process, and an antivirus can hold that long before main()
        let me = Pid::from_u32(std::process::id());
        let mut s = System::new();
        s.refresh_processes_specifics(ProcessesToUpdate::Some(&[me]), true, ProcessRefreshKind::new());
        let began = s.process(me).map(sysinfo::Process::start_time);
        let age = move || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()
            .zip(began).map_or(u64::MAX, |(now, began)| now.as_secs().saturating_sub(began));
        beat(&update_dir(), &marker, age, std::time::Duration::from_secs(1), || {
            LOADED.load(std::sync::atomic::Ordering::SeqCst) || PREPARED.get().is_some_and(|t| t.elapsed() > WINDOW_WAIT)
        });
    });
    make_way(identifier);
}

/// How long a window may take after the work before it, until the script may call the start failed.
const WINDOW_WAIT: std::time::Duration = std::time::Duration::from_secs(180);
/// A zip script's one signal ends its wait for good, so it goes out only near the end of the 60 s: a crash before it is undone.
const ZIP_TELLS_AT: u64 = 40;

fn beat(dir: &Path, marker: &str, age: impl Fn() -> u64, every: std::time::Duration, over: impl Fn() -> bool) {
    while !over() {
        if let Some(id) = marker.strip_prefix("started-") {
            // the script counts its 60 s from this file's time
            let _ = std::fs::write(dir.join(format!("asking-{id}")), b"answered");
        } else if age() >= ZIP_TELLS_AT {
            return started_ok_in(dir, marker, || (), || ());
        }
        std::thread::park_timeout(every);
    }
}

/// A slow answer to a first-start question must not roll the update back (the installer's marker stays the window's: it moves shortcuts).
pub(crate) fn while_asking<T>(ask: impl FnOnce() -> T) -> T {
    let asking = keep_while_asking_in(&update_dir(), TIMED_START.load(std::sync::atomic::Ordering::Relaxed), &started_marker());
    let answer = ask();
    // kept, not removed: the script times the window from this write, however late it looks
    if let Some(f) = asking { let _ = std::fs::write(f, b"answered"); }
    answer
}

/// For an installer start, the file that says the question is open, rewritten once it is answered.
fn keep_while_asking_in(dir: &Path, timed: bool, marker: &str) -> Option<PathBuf> {
    match marker.strip_prefix("started-") {
        Some(id) => { let f = dir.join(format!("asking-{id}")); std::fs::write(&f, b"open").ok().map(|()| f) }
        None => { if timed { started_ok_in(dir, marker, || (), || ()) } None }
    }
}

/// Read once, before hold_timed_start takes the id out of the environment.
fn started_marker() -> String {
    static MARKER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    MARKER.get_or_init(|| match std::env::var("REPAKXTRA_INSTALL_READY") {
        Ok(id) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => format!("started-{id}"),
        _ => "started".to_owned(), // a zip updater, including one from before the installer
    }).clone()
}

/// the installer deletes the marker once it has kept the install, so shortcuts never follow a copy being uninstalled
fn accepted(marker: &Path, within: std::time::Duration) -> bool {
    let end = std::time::Instant::now() + within;
    while marker.exists() {
        if std::time::Instant::now() >= end { return false }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    true
}

/// the marker is written first: without it the script undoes the install and shortcuts point at nothing
fn started_ok_in(dir: &Path, marker: &str, finish: impl FnOnce(), skip: impl FnOnce()) {
    // whole, never read half written: the installer's script checks its text
    let next = dir.join(format!("{marker}.{}.next", std::process::id()));
    let said = dir.is_dir() && std::fs::write(&next, crate::xtra_edition::NAME).is_ok() && std::fs::rename(&next, dir.join(marker)).is_ok();
    if said { finish() } else { let _ = std::fs::remove_file(&next); skip() }
}

#[derive(Debug, PartialEq)]
pub enum Recovery {
    Nothing,
    /// an update is copying or restoring the old version, so this start must not use the app's files
    /// The update starts the app itself once it is done, so this start only exits
    Busy,
    Done(String),
    /// Undone while this start runs the update's exe: the previous exe is back in place, so this start opens it and ends.
    Restart(String),
}

/// a killed update is put back from its backups while the old exe is still in place, kept once the new exe is in, and a killed restore is finished
/// The update folder goes unless a file could not be put back, and the next start tries again
pub fn recover_killed_update() -> Recovery {
    let Some(exe) = std::env::current_exe().ok() else { return Recovery::Nothing };
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name().and_then(|n| n.to_str())) else { return Recovery::Nothing };
    recover_in(&update_dir(), dir, name, |pid, started| {
        use sysinfo::{ProcessRefreshKind, RefreshKind, System};
        // The helper finished its restore but could not write 'retry'. Its error dialog can still be open.
        if std::env::var("REPAKXTRA_FINISHED_RESTORE").ok().as_deref() == Some(&format!("{pid}/{started}")) { return false }
        let s = System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
        // the same process, not another one that got its id after a restart
        s.process(sysinfo::Pid::from_u32(pid)).is_some_and(|p| p.start_time().abs_diff(started) <= 2)
    })
}

/// state.json, else state.json.next, since Replace is not one step on NTFS; a half-written side file is skipped
fn read_state(dir: &Path) -> Option<serde_json::Value> {
    ["state.json", "state.json.next"].iter().find_map(|name| {
        let text = std::fs::read_to_string(dir.join(name)).ok()?;
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
    })
}

/// the record goes before the backups: a folder left half deleted must never undo the finished recovery again
fn clear_update(dir: &Path) {
    for name in ["state.json.next", "state.json"] {
        if std::fs::remove_file(dir.join(name)).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) { return }
    }
    let _ = std::fs::remove_dir_all(dir);
}

fn recover_in(dir: &Path, app: &Path, exe_name: &str, alive: impl Fn(u32, u64) -> bool) -> Recovery {
    recover_state(dir, app, exe_name, alive).unwrap_or(Recovery::Nothing)
}

fn recover_state(dir: &Path, app: &Path, exe_name: &str, alive: impl Fn(u32, u64) -> bool) -> Option<Recovery> {
    // the exe a recovery moved aside while it ran (below) can go once that start has ended
    let mut aside = app.join(exe_name).into_os_string();
    aside.push(".repakxtra-old");
    let _ = std::fs::remove_file(PathBuf::from(aside));
    let state = read_state(dir)?;
    let same = |a: &Path, b: &Path| matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b);
    if !same(Path::new(state["app"].as_str()?), app) { return None } // another install's update
    let phase = state["phase"].as_str()?;
    // 'retry': the script is done, and it opened this start to put back what it could not
    if phase != "retry" && alive(u32::try_from(state["pid"].as_u64()?).ok()?, state["started"].as_u64().unwrap_or_default()) {
        // still at work: after "copied" it is the new version's start check, which this start is
        return Some(if phase == "copied" { Recovery::Nothing } else { Recovery::Busy });
    }
    // only plain relative names, so nothing outside the app folder or the backup is ever touched
    let files: Vec<PathBuf> = state["files"].as_array()?.iter().filter_map(|f| f.as_str()).map(PathBuf::from)
        .filter(|p| p.components().all(|c| matches!(c, std::path::Component::Normal(_)))).collect();
    let src = Path::new(state["src"].as_str().unwrap_or_default());
    let hash = |p: &Path| crate::xtra_update::sha256_file(p).ok();
    let exe_in = src.is_absolute() && files.iter().any(|f| f.as_os_str().eq_ignore_ascii_case(exe_name))
        && hash(&app.join(exe_name)).is_some_and(|h| Some(h) == hash(&src.join(exe_name)));
    if phase == "copied" || (phase == "copying" && exe_in) {
        clear_update(dir);
        return Some(Recovery::Done(format!("A cut-off update had copied every file: kept it ({} files)", files.len())));
    }
    let mut failed = 0;
    let mut restart = false;
    for rel in &files {
        let (b, d) = (dir.join("previous").join(rel), app.join(rel));
        let with = |ext: &str| { let mut p = d.as_os_str().to_owned(); p.push(ext); PathBuf::from(p) };
        let part = with(".repakxtra-part");
        let _ = std::fs::remove_file(&part); // a copy staged when the update was cut off
        let done = if !b.is_file() {
            !d.exists() || std::fs::remove_file(&d).is_ok()
        } else if hash(&d).is_some() && hash(&d) == hash(&b) {
            true // already the previous file (the exe the script had not reached yet)
        } else {
            // the running exe cannot be overwritten but can be renamed, so it is moved aside and this start reopens the old one
            let running = rel.as_os_str().eq_ignore_ascii_case(exe_name);
            // staged first, so the only gap with no exe under its name is between two renames
            let staged = std::fs::copy(&b, &part).is_ok();
            let aside = with(".repakxtra-old");
            let moved = staged && (!running || std::fs::rename(&d, &aside).is_ok());
            let ok = moved && std::fs::rename(&part, &d).is_ok(); // whole, never half a file
            if moved && !ok && running { let _ = std::fs::rename(&aside, &d); }
            if !ok { let _ = std::fs::remove_file(&part); }
            restart |= ok && running;
            ok
        };
        if !done { failed += 1 }
    }
    let said = if failed == 0 {
        clear_update(dir);
        format!("A cut-off update was undone: {} files put back", files.len())
    } else {
        format!("A cut-off update was undone, but {failed} files could not be put back (tried again at the next start)")
    };
    Some(if restart { Recovery::Restart(said) } else { Recovery::Done(said) })
}

/// Only a release copy moves to and updates through the installer. Dev and test copies keep the zip.
pub fn installs_itself() -> bool {
    !cfg!(debug_assertions) && option_env!("REPAKXTRA_BUILD") != Some("test")
}

/// the folder the Installed apps entry names, else the installer's default under LOCALAPPDATA Programs
pub fn install_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}", crate::xtra_edition::APP_NAME);
        let named = RegKey::predef(HKEY_CURRENT_USER).open_subkey(key).and_then(|k| k.get_value::<String, _>("InstallLocation"));
        if let Some(dir) = named.ok().map(|d| d.trim().trim_matches('"').to_string()).filter(|d| !d.is_empty()) {
            return Some(PathBuf::from(dir));
        }
    }
    dirs::data_local_dir().map(|d| d.join("Programs").join(crate::xtra_edition::APP_NAME))
}

/// The version the Installed apps entry names (installer.nsi DisplayVersion).
pub fn installed_version() -> Option<semver::Version> {
    #[cfg(windows)]
    {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}", crate::xtra_edition::APP_NAME);
        let v = RegKey::predef(HKEY_CURRENT_USER).open_subkey(key).and_then(|k| k.get_value::<String, _>("DisplayVersion")).ok()?;
        return semver::Version::parse(v.trim()).ok();
    }
    #[allow(unreachable_code)]
    None
}

/// starts a hidden helper that installs the new copy after this process exits, restoring the old one if that fails
pub fn launch_installer(installer: &Path, app_dir: &Path, exe: &Path) -> Result<(), String> {
    start_installer(installer, app_dir, exe, false)
}

/// the zip copy's move (xtra_zip_move.rs): its reopened copy says a failed install on its own card
pub fn launch_move_installer(installer: &Path, app_dir: &Path, exe: &Path) -> Result<(), String> {
    start_installer(installer, app_dir, exe, true)
}

/// Where the release holds this setup file, offered when it could not run here.
fn setup_link(installer: &Path) -> Option<String> {
    let name = installer.file_name()?.to_str()?;
    let version = semver::Version::parse(name.strip_suffix("-windows-setup.exe")?.rsplit_once("-v")?.1).ok()?;
    (name == crate::xtra_edition::setup_name(&version)).then(|| format!("{}{}{version}/{name}", crate::xtra_update::asset_prefix(), crate::xtra_edition::TAG_PREFIX))
}

fn start_installer(installer: &Path, app_dir: &Path, exe: &Path, moving: bool) -> Result<(), String> {
    let temp = installer.parent().ok_or("The update has no folder")?;
    require_idle_update(temp)?;
    let target = install_dir().ok_or("Could not find the folder for installed apps")?;
    let digest = verified(installer)?;
    crate::xtra_uat_cli::reset();
    powershell(RUN_INSTALLER)
        .env("RX_PID", std::process::id().to_string())
        .env("RX_INSTALLER", installer)
        .env("RX_TEMP", temp)
        .env("RX_APP", app_dir)
        .env("RX_EXE", exe)
        .env("RX_TARGET", target)
        .env("RX_SHA256", digest)
        .env("RX_NEW", format!("{}.exe", crate::xtra_edition::APP_NAME)) // installer.nsi's exe (build.ps1 mainBinaryName)
        .env("RX_EDITION", crate::xtra_edition::NAME)
        .env("RX_MOVE", if moving { "1" } else { "" })
        .env("RX_LINK", setup_link(installer).unwrap_or_default())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to launch updater: {e}"))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::os::windows::process::CommandExt;

    // RX_PID must name a process that has exited. PID 0 is the Windows Idle process.
    fn exited_pid() -> String {
        let mut child = std::process::Command::new("cmd").args(["/d", "/c", "exit"])
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .spawn().unwrap();
        child.wait().unwrap();
        child.id().to_string()
    }

    fn fixture_powershell(script: &str) -> std::process::Command {
        // The fixture's setup and app are batch files, including the old app reopened during rollback.
        powershell(&format!("$PSDefaultParameterValues['Start-Process:NoNewWindow'] = $true\n{script}"))
    }

    #[test]
    fn update_file_names_stay_in_the_update_folder() {
        assert!(safe_file_name("repak-xtra-v0.46.0-windows.zip"));
        for bad in ["", "..", "../a.zip", "a\\b.zip", "C:a.zip", "a.zip:x", "con.zip", "a.zip.", "a.zip "] {
            assert!(!safe_file_name(bad), "{bad}");
        }
    }

    fn zip_with(path: &Path, files: &[(&str, &[u8])]) {
        let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, data) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }

    /// Runs the real script against a made-up install under a folder name full of shell characters.
    fn apply(root: &Path, files: &[(&str, &[u8])]) -> (bool, PathBuf) {
        let (code, app) = run(root, files, "repakxtra.exe", &[("RX_TEST", "1")]);
        (code == Some(0), app)
    }

    /// The same, with the app started from `exe` (a .cmd stub the test writes) and extra environment.
    fn run(root: &Path, files: &[(&str, &[u8])], exe: &str, env: &[(&str, &str)]) -> (Option<i32>, PathBuf) {
        let temp = root.join("update");
        let app = root.join("app");
        fs::create_dir_all(&temp).unwrap();
        fs::create_dir_all(&app).unwrap();
        for (name, data) in [("repakxtra.exe", &b"old exe"[..]), ("keep.txt", b"untouched")] {
            if !app.join(name).exists() {
                fs::write(app.join(name), data).unwrap();
            }
        }
        let zip = temp.join("repak-xtra-v9.9.9-windows.zip");
        zip_with(&zip, files);
        // the update folder under another spelling (CI's short 8.3 temp path), so the script must still copy each file
        let alias = temp.join("..").join("update");
        let code = fixture_powershell(APPLY_ZIP)
            .env("RX_PID", exited_pid())
            .env("RX_SHA256", crate::xtra_update::sha256_file(&zip).unwrap())
            .env("RX_ZIP", alias.join("repak-xtra-v9.9.9-windows.zip"))
            .env("RX_TEMP", &alias)
            .env("RX_APP", &app)
            .env("RX_EXE", app.join(exe))
            .env("RX_WAIT", "2") // a process from the app's folder still running after 2 s is stopped (30 s in the app)
            .envs(env.iter().copied())
            .status()
            .unwrap()
            .code();
        (code, app)
    }

    /// A stand-in app: run.cmd. The old one leaves old-started.txt, a new one reports a loaded window or exits at once.
    const OLD_APP: &[u8] = b"@echo started> \"%~dp0old-started.txt\"\r\n";
    const STARTS: &[u8] = b"@echo ok> \"%RX_TEMP%\\started\"\r\n";
    const EXITS: &[u8] = b"@exit /b 1\r\n";
    const HANDS_OFF: &[u8] = b"@exit /b 0\r\n"; // what a second copy does while one is already open
    const HANGS: &[u8] = b"@ping -n 30 127.0.0.1 >nul\r\n"; // runs but never loads a window

    /// a folder without shell characters, since cmd.exe cannot start a .cmd under a path with an ampersand
    fn plain_root(tag: &str) -> PathBuf {
        let r = std::env::temp_dir().join(format!("repakxtra-updater-{tag}-{}", std::process::id())).join("install");
        let _ = fs::remove_dir_all(r.parent().unwrap());
        fs::create_dir_all(&r).unwrap();
        r
    }

    fn started_app(r: &Path, new_app: &[u8]) -> (Option<i32>, PathBuf) {
        started_app_with(r, new_app, &[])
    }

    fn started_app_with(r: &Path, new_app: &[u8], env: &[(&str, &str)]) -> (Option<i32>, PathBuf) {
        let app = r.join("app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("run.cmd"), OLD_APP).unwrap();
        run(r, &[("repakxtra.exe", b"new exe"), ("run.cmd", new_app), ("added.dll", b"new only")], "run.cmd",
            &[&[("RX_TEST", "2"), ("RX_CHECK", "1")], env].concat())
    }

    #[test]
    fn a_new_version_that_loads_keeps_its_files_and_drops_the_backup() {
        let r = plain_root("starts");
        let (code, app) = started_app(&r, STARTS);
        assert_eq!(code, Some(0));
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"new exe");
        assert_eq!(fs::read(app.join("added.dll")).unwrap(), b"new only");
        assert!(!r.join("update").exists(), "previous and the marker go with the update folder");
        assert!(!app.join("old-started.txt").exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_new_version_that_exits_at_once_is_rolled_back() {
        let r = plain_root("exits");
        let (code, app) = started_app(&r, EXITS);
        assert_eq!(code, Some(2));
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe");
        assert_eq!(fs::read(app.join("run.cmd")).unwrap(), OLD_APP);
        assert_eq!(fs::read(app.join("keep.txt")).unwrap(), b"untouched");
        assert!(!app.join("added.dll").exists(), "a file the update added is removed");
        assert!(!r.join("update").exists());
        // the old app was started: wait for the file it writes (the real signal), at most 10 s
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.join("old-started.txt").exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(app.join("old-started.txt").exists(), "the previous version was started");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_new_version_that_never_loads_is_rolled_back_when_the_wait_ends() {
        let r = plain_root("hangs");
        let (code, app) = started_app_with(&r, HANGS, &[("RX_HEALTH", "3")]);
        assert_eq!(code, Some(2));
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe");
        assert_eq!(fs::read(app.join("run.cmd")).unwrap(), OLD_APP);
        assert!(!app.join("added.dll").exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_first_start_question_answered_after_the_wait_keeps_the_update() {
        // what ask_continue does: the marker first, then a question the user answers after the update's wait
        const ASKS: &[u8] = b"@echo ok> \"%RX_TEMP%\\started\"\r\n@ping -n 6 127.0.0.1 >nul\r\n";
        let r = plain_root("asks");
        let (code, app) = started_app_with(&r, ASKS, &[("RX_HEALTH", "3")]);
        assert_eq!(code, Some(0));
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"new exe");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn only_a_timed_zip_start_writes_the_marker_before_asking() {
        let r = plain_root("asking");
        assert_eq!(keep_while_asking_in(&r, false, "started"), None);
        assert!(fs::read_dir(&r).unwrap().next().is_none(), "an untimed start writes nothing");
        assert_eq!(keep_while_asking_in(&r, true, "started"), None);
        assert_eq!(fs::read(r.join("started")).unwrap(), crate::xtra_edition::NAME.as_bytes());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn an_installer_start_says_it_is_asking_and_leaves_the_marker_to_the_window() {
        let r = plain_root("asking-inst");
        let asking = keep_while_asking_in(&r, true, "started-0123456789abcdef0123456789abcdef");
        assert_eq!(asking.as_deref(), Some(r.join("asking-0123456789abcdef0123456789abcdef").as_path()));
        assert!(asking.unwrap().exists());
        assert!(!r.join("started-0123456789abcdef0123456789abcdef").exists(), "moving shortcuts waits for the window");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn an_installer_start_answered_after_the_wait_keeps_the_install() {
        // what ask_continue does on an installer start: says it is asking, the user answers after the wait, the window loads
        let asks = format!("@echo open> \"%RX_TEMP%\\asking-%REPAKXTRA_INSTALL_READY%\"\r\n@ping -n 9 127.0.0.1 >nul\r\n\
            @echo answered> \"%RX_TEMP%\\asking-%REPAKXTRA_INSTALL_READY%\"\r\n@ping -n 3 127.0.0.1 >nul\r\n{}", String::from_utf8(says_edition()).unwrap());
        let (code, app, target) = install("inst-asks", asks.as_bytes(), crate::xtra_edition::NAME, 0, false);
        assert_eq!(code, Some(0));
        assert!(target.join("run.cmd").is_file(), "installed");
        assert!(!app.join("old-started.txt").exists(), "the old copy is not reopened");
        let _ = fs::remove_dir_all(target.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    #[test]
    fn an_answered_question_still_rolls_back_a_copy_that_never_loads() {
        // the wait runs from the answer: a copy that hangs after it is undone then, not when it finally exits
        let hangs = b"@echo answered> \"%RX_TEMP%\\asking-%REPAKXTRA_INSTALL_READY%\"\r\n@ping -n 120 127.0.0.1 >nul 2>&1\r\n@echo x> \"%RX_APP%\\..\\ended\"\r\n";
        let (code, app, target) = install("inst-answered-hang", hangs, crate::xtra_edition::NAME, 0, false);
        assert_eq!(code, Some(2));
        assert!(!app.with_file_name("ended").exists(), "undone before the copy exits");
        assert!(old_reopened(&app));
        let _ = fs::remove_dir_all(target.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_slow_first_start_tells_the_script_that_waits_for_it() {
        let r = plain_root("beat");
        let once = || { let mut looks = 0; move || { looks += 1; looks > 1 } };
        let run = |marker: &str, age: u64| { let over = std::cell::RefCell::new(once()); beat(&r, marker, || age, std::time::Duration::ZERO, || over.borrow_mut()()) };
        run("started", ZIP_TELLS_AT - 1);
        assert!(fs::read_dir(&r).unwrap().next().is_none(), "a zip start that could still crash keeps its way back");
        run("started", ZIP_TELLS_AT);
        assert!(r.join("started").is_file(), "then it says so before the 60 s end");
        run("started-0123456789abcdef0123456789abcdef", 0);
        assert_eq!(fs::read(r.join("asking-0123456789abcdef0123456789abcdef")).unwrap(), b"answered");
        assert!(!r.join("started-0123456789abcdef0123456789abcdef").exists(), "only the window keeps a setup's install");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_setup_start_slower_than_the_wait_is_kept_while_it_says_it_is_alive() {
        // what beat() does, for longer than the script waits
        let say = "@echo answered> \"%RX_TEMP%\\asking-%REPAKXTRA_INSTALL_READY%\"\r\n@ping -n 3 127.0.0.1 >nul\r\n";
        let slow = format!("{}{}", say.repeat(5), String::from_utf8(says_edition()).unwrap());
        let (code, app, target) = install("inst-slow", slow.as_bytes(), crate::xtra_edition::NAME, 0, false);
        assert_eq!(code, Some(0));
        assert!(!app.join("old-started.txt").exists());
        let _ = fs::remove_dir_all(target.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_blocked_setup_links_to_its_own_release() {
        let v = semver::Version::new(9, 8, 7);
        let name = crate::xtra_edition::setup_name(&v);
        let link = setup_link(&Path::new(r"C:\x").join(&name)).unwrap();
        assert!(link.starts_with("https://github.com/") && link.ends_with(&format!("/{}9.8.7/{name}", crate::xtra_edition::TAG_PREFIX)), "{link}");
        assert_eq!(setup_link(Path::new(r"C:\x\other-v9.8.7-windows-setup.exe")), None);
    }

    #[test]
    fn a_hand_off_to_an_open_copy_keeps_the_update() {
        let r = plain_root("handoff");
        let (code, app) = started_app(&r, HANDS_OFF);
        assert_eq!(code, Some(0));
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"new exe");
        assert!(!r.join("update").exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_repair_copies_only_the_listed_files() {
        let r = root("repair");
        let app = r.join("app");
        fs::create_dir_all(app.join("uassettool")).unwrap();
        fs::write(app.join("uassettool").join("old.pdb"), b"left alone").unwrap();
        let (code, app) = run(&r, &[("repakxtra.exe", b"new exe"), ("UAssetTool.dll", b"fixed"), ("data/x.json", b"{}")],
            "repakxtra.exe", &[("RX_TEST", "1"), ("RX_ONLY", "UAssetTool.dll\ndata\\x.json")]);
        assert_eq!(code, Some(0));
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe", "not listed, not copied");
        assert_eq!(fs::read(app.join("UAssetTool.dll")).unwrap(), b"fixed");
        assert_eq!(fs::read(app.join("data").join("x.json")).unwrap(), b"{}");
        assert!(app.join("uassettool").join("old.pdb").exists(), "a repair cleans up nothing");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    fn root(tag: &str) -> PathBuf {
        let r = std::env::temp_dir().join(format!("repakxtra-updater-{tag}-{}", std::process::id())).join("O'Brien %USERNAME% (x86) $HOME ü & [1]");
        let _ = fs::remove_dir_all(r.parent().unwrap());
        fs::create_dir_all(&r).unwrap();
        r
    }

    #[test]
    fn applies_an_update_under_a_path_with_shell_characters() {
        let r = root("ok");
        let (ok, app) = apply(&r, &[("repakxtra.exe", b"new exe"), ("data/x.json", b"{}")]);
        assert!(ok);
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"new exe");
        assert_eq!(fs::read(app.join("data").join("x.json")).unwrap(), b"{}");
        assert_eq!(fs::read(app.join("keep.txt")).unwrap(), b"untouched");
        assert!(!r.join("update").exists(), "the update folder is cleaned up");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_tool_still_running_from_the_app_folder_is_stopped_before_the_copy() {
        let r = root("busy");
        let app = r.join("app");
        fs::create_dir_all(&app).unwrap();
        // a running exe cannot be overwritten: ping stands in for the command line mid-extract
        let cli = app.join("uassettool-cli.exe");
        fs::copy(r"C:\Windows\System32\PING.EXE", &cli).unwrap();
        let mut busy = crate::hidden_command(&cli).args(["-n", "600", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let (ok, app) = apply(&r, &[("repakxtra.exe", b"new exe"), ("uassettool-cli.exe", b"new cli")]);
        let stopped = busy.try_wait().unwrap().is_some();
        let _ = busy.kill();
        assert!(ok, "the update went in");
        assert!(stopped, "the tool was stopped");
        assert_eq!(fs::read(app.join("uassettool-cli.exe")).unwrap(), b"new cli");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn files_an_earlier_cut_off_update_left_unpacked_are_never_copied_in() {
        let r = root("stale");
        fs::create_dir_all(r.join("update").join("extracted")).unwrap();
        fs::write(r.join("update").join("extracted").join("dropped.dll"), b"from an older release").unwrap();
        let (ok, app) = apply(&r, &[("repakxtra.exe", b"new exe")]);
        assert!(ok);
        assert!(!app.join("dropped.dll").exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_leftover_that_cannot_be_cleared_stops_the_update_before_anything_changes() {
        use std::os::windows::fs::OpenOptionsExt;
        let r = root("stale-locked");
        let left = r.join("update").join("previous"); // unpacking would go ahead: only the guard stops it
        fs::create_dir_all(&left).unwrap();
        fs::write(left.join("dropped.dll"), b"from an older release").unwrap();
        // readable, so only its delete fails (as when a virus scan holds it)
        let lock = fs::OpenOptions::new().read(true).share_mode(1).open(left.join("dropped.dll")).unwrap();
        let (ok, app) = apply(&r, &[("repakxtra.exe", b"new exe")]);
        drop(lock);
        assert!(!ok);
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_backup_an_earlier_run_left_is_never_put_back() {
        let r = plain_root("stale-backup");
        fs::create_dir_all(r.join("update").join("previous")).unwrap();
        fs::write(r.join("update").join("previous").join("added.dll"), b"another install's file").unwrap();
        let (code, app) = started_app(&r, EXITS);
        assert_eq!(code, Some(2));
        assert!(!app.join("added.dll").exists(), "a file the update added goes, never comes back from an old backup");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn shortcuts_wait_until_the_script_has_kept_the_install() {
        let r = plain_root("accepted");
        let marker = r.join("started-x");
        fs::write(&marker, b"x").unwrap();
        assert!(!accepted(&marker, std::time::Duration::from_millis(300)), "a script that rolled back leaves the marker");
        let m = marker.clone();
        let script = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(300)); fs::remove_file(m).unwrap() });
        assert!(accepted(&marker, std::time::Duration::from_secs(10)));
        script.join().unwrap();
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn helper_scripts_never_hand_the_installer_id_to_the_app_they_start() {
        assert!(powershell("").get_envs().any(|(k, v)| k == "REPAKXTRA_INSTALL_READY" && v.is_none()));
    }

    #[test]
    fn a_move_is_finished_only_once_its_marker_is_written() {
        let r = plain_root("marker");
        let run = |marker: &str| {
            let (mut finished, mut skipped) = (false, false);
            started_ok_in(&r, marker, || finished = true, || skipped = true);
            (finished, skipped)
        };
        assert_eq!(run("started-a"), (true, false));
        assert_eq!(fs::read(r.join("started-a")).unwrap(), crate::xtra_edition::NAME.as_bytes());
        fs::create_dir_all(r.join("started-b")).unwrap(); // the marker cannot be put in place
        assert_eq!(run("started-b"), (false, true));
        assert!(fs::read_dir(&r).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".next")));
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn an_update_without_an_app_changes_nothing() {
        let r = root("noapp");
        let (ok, app) = apply(&r, &[("readme.txt", b"hi")]);
        assert!(!ok);
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe");
        assert!(!app.join("readme.txt").exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_failed_copy_puts_the_old_files_back() {
        let r = root("locked");
        // a_first.dat is replaced, then an open handle without sharing makes z_locked.dat fail: a_first.dat goes back
        let app = r.join("app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("a_first.dat"), b"old a").unwrap();
        fs::write(app.join("z_locked.dat"), b"old").unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(app.join("z_locked.dat")).unwrap();
        let (ok, app) = apply(&r, &[("repakxtra.exe", b"new exe"), ("a_first.dat", b"new a"), ("b_added.dat", b"new only"), ("z_locked.dat", b"new")]);
        drop(lock);
        assert!(!ok);
        assert_eq!(fs::read(app.join("a_first.dat")).unwrap(), b"old a", "a file copied before the failure is put back");
        assert!(!app.join("b_added.dat").exists(), "a file it added goes");
        assert_eq!(fs::read(app.join("z_locked.dat")).unwrap(), b"old");
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe");
        assert!(!r.join("update").join("state.json").exists(), "everything went back: nothing left for the next start");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_program_the_app_does_not_ship_survives_the_update() {
        let r = root("foreign");
        let other = r.join("app").join("tools");
        fs::create_dir_all(&other).unwrap();
        // another program started from under the app's folder (a flat zip unpacked into Downloads): never stopped
        let stub = other.join("other-tool.exe");
        fs::copy(r"C:\Windows\System32\PING.EXE", &stub).unwrap();
        let mut foreign = crate::hidden_command(&stub).args(["-n", "600", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let (ok, _) = apply(&r, &[("repakxtra.exe", b"new exe")]);
        let survived = foreign.try_wait().unwrap().is_none();
        let _ = foreign.kill();
        let _ = foreign.wait();
        assert!(ok, "the update went in");
        assert!(survived, "the foreign program kept running");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    /// A made-up killed update: `app` holds what was copied, `previous` the backups, `src` the unpacked update.
    fn killed(tag: &str, phase: &str, files: &[&str]) -> (PathBuf, PathBuf, PathBuf) {
        let r = plain_root(tag);
        let (dir, app) = (r.join("update"), r.join("app"));
        for d in [dir.join("previous"), dir.join("extracted"), app.clone()] { fs::create_dir_all(d).unwrap() }
        fs::write(dir.join("previous").join("a.dll"), b"old a").unwrap();
        fs::write(dir.join("previous").join("repakxtra.exe"), b"old exe").unwrap();
        fs::write(dir.join("extracted").join("repakxtra.exe"), b"new exe").unwrap();
        fs::write(app.join("a.dll"), b"new a").unwrap();
        fs::write(app.join("added.dll"), b"new only").unwrap();
        fs::write(app.join("repakxtra.exe"), b"old exe").unwrap();
        fs::write(app.join("keep.txt"), b"untouched").unwrap();
        let state = serde_json::json!({ "pid": 1, "phase": phase, "app": app, "src": dir.join("extracted"), "files": files });
        fs::write(dir.join("state.json"), state.to_string()).unwrap();
        (r, dir, app)
    }

    #[test]
    fn a_killed_update_is_undone_at_the_next_start() {
        let (r, dir, app) = killed("undo", "copying", &["a.dll", "added.dll", "..\\..\\outside.txt"]);
        let Recovery::Done(said) = recover_in(&dir, &app, "repakxtra.exe", |_, _| false) else { panic!("nothing done") };
        assert!(said.contains("undone"), "{said}");
        assert_eq!(fs::read(app.join("a.dll")).unwrap(), b"old a");
        assert!(!app.join("added.dll").exists(), "a file the update added goes");
        assert_eq!(fs::read(app.join("keep.txt")).unwrap(), b"untouched");
        assert!(!dir.exists(), "the update folder goes");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn a_backup_that_cannot_be_deleted_never_undoes_the_recovery_again() {
        use std::os::windows::fs::OpenOptionsExt;
        for phase in ["copying", "copied"] {
            let (r, dir, app) = killed(&format!("held-{phase}"), phase, &["a.dll"]);
            let held = fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("previous").join("repakxtra.exe")).unwrap();
            assert!(matches!(recover_in(&dir, &app, "repakxtra.exe", |_, _| false), Recovery::Done(_)));
            let kept = fs::read(app.join("a.dll")).unwrap();
            assert_eq!(kept, if phase == "copied" { &b"new a"[..] } else { b"old a" });
            assert_eq!(recover_in(&dir, &app, "repakxtra.exe", |_, _| false), Recovery::Nothing);
            assert_eq!(fs::read(app.join("a.dll")).unwrap(), kept, "{phase}");
            drop(held);
            let _ = fs::remove_dir_all(r.parent().unwrap());
        }
    }

    #[test]
    fn a_script_cut_off_between_the_two_steps_of_the_swap_is_undone_from_its_side_file() {
        // [IO.File]::Replace moved the old state.json aside and was cut off before the new one took its name
        let (r, dir, app) = killed("swap-cut", "copying", &["a.dll", "added.dll"]);
        fs::rename(dir.join("state.json"), dir.join("state.json.next")).unwrap();
        let Recovery::Done(said) = recover_in(&dir, &app, "repakxtra.exe", |_, _| false) else { panic!("nothing done") };
        assert!(said.contains("undone"), "{said}");
        assert_eq!(fs::read(app.join("a.dll")).unwrap(), b"old a");
        assert!(!app.join("added.dll").exists());
        assert!(!dir.exists());
        // a side file cut off while it was written is no record, and state.json (the one before it) is the one used
        let (r2, dir2, app2) = killed("swap-half", "copying", &["a.dll"]);
        fs::write(dir2.join("state.json.next"), b"{\"phase\":\"copy").unwrap();
        assert!(matches!(recover_in(&dir2, &app2, "repakxtra.exe", |_, _| false), Recovery::Done(_)));
        assert_eq!(fs::read(app2.join("a.dll")).unwrap(), b"old a");
        // and with neither readable there is nothing to undo
        let (r3, dir3, app3) = killed("swap-none", "copying", &["a.dll"]);
        fs::remove_file(dir3.join("state.json")).unwrap();
        fs::write(dir3.join("state.json.next"), b"{\"phase\":\"copy").unwrap();
        assert_eq!(recover_in(&dir3, &app3, "repakxtra.exe", |_, _| false), Recovery::Nothing);
        for r in [r, r2, r3] { let _ = fs::remove_dir_all(r.parent().unwrap()); }
    }

    #[test]
    fn download_cleanup_preserves_the_pending_file_only() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        std::fs::write(dir.join("pending.json"), br#"{"file":"prior-setup.exe"}"#).unwrap();
        std::fs::write(dir.join("prior-setup.exe"), b"prior").unwrap();
        std::fs::write(dir.join("unused.zip"), b"unused").unwrap();
        let repair = ["repair-a.zip.1-0.part", "repair-a.zip"].map(|f| dir.join(f));
        for f in &repair { std::fs::write(f, b"a repair download").unwrap(); }
        clear_downloads(dir).unwrap();
        assert!(!dir.join("unused.zip").exists() && repair.iter().all(|f| f.exists()), "Repair may be using them");
        for f in &repair { std::fs::File::options().write(true).open(f).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap(); }
        for e in std::fs::read_dir(dir).unwrap().flatten().filter(|e| repair.contains(&e.path())) {
            let name = e.file_name().to_string_lossy().into_owned();
            assert!(repair_needs(&e, &name, true) && !repair_needs(&e, &name, false), "a checked download stays however long the app is open");
        }
        clear_downloads(dir).unwrap();
        assert_eq!(std::fs::read(dir.join("prior-setup.exe")).unwrap(), b"prior");
        assert!(!repair.iter().any(|f| f.exists()), "left by an earlier day");
    }

    #[test]
    fn cancelling_a_download_preserves_another_copys_recovery() {
        let (r, dir, app) = killed("cancel-journal", "restoring", &["a.dll"]);
        let asset = dir.join("update-setup.exe");
        fs::write(&asset, b"installer").unwrap();
        assert!(clear_downloads(&dir).unwrap_err().contains(&*app.to_string_lossy()));
        assert!(asset.exists());
        assert!(dir.join("state.json").is_file());
        fs::remove_file(dir.join("state.json")).unwrap();
        clear_downloads(&dir).unwrap();
        assert!(!asset.exists());
        assert_eq!(fs::read(dir.join("previous/a.dll")).unwrap(), b"old a");
        fs::remove_dir_all(r.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_killed_update_with_every_file_in_is_kept() {
        for (tag, phase, files) in [("copied", "copied", &["a.dll", "added.dll"][..]), ("exe-in", "copying", &["a.dll", "added.dll", "repakxtra.exe"][..])] {
            let (r, dir, app) = killed(tag, phase, files);
            if tag == "exe-in" { fs::write(app.join("repakxtra.exe"), b"new exe").unwrap() } // the exe, copied last, is in
            let Recovery::Done(said) = recover_in(&dir, &app, "repakxtra.exe", |_, _| false) else { panic!("{tag}: nothing done") };
            assert!(said.contains("kept"), "{tag}: {said}");
            assert_eq!(fs::read(app.join("a.dll")).unwrap(), b"new a", "{tag}");
            assert!(app.join("added.dll").exists(), "{tag}");
            assert!(!dir.exists(), "{tag}");
            let _ = fs::remove_dir_all(r.parent().unwrap());
        }
    }

    #[test]
    fn a_rollback_cut_off_is_always_finished() {
        // killed while putting the previous version back, with the new exe already in: never kept as an update
        let (r, dir, app) = killed("restoring", "restoring", &["a.dll", "added.dll", "repakxtra.exe"]);
        fs::write(app.join("repakxtra.exe"), b"new exe").unwrap();
        fs::write(app.join("a.dll.repakxtra-part"), b"half").unwrap();
        let Recovery::Restart(said) = recover_in(&dir, &app, "repakxtra.exe", |_, _| false) else { panic!("nothing done") };
        assert!(said.contains("undone"), "{said}");
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe");
        assert_eq!(fs::read(app.join("a.dll")).unwrap(), b"old a");
        assert!(!app.join("added.dll").exists() && !app.join("a.dll.repakxtra-part").exists());
        assert!(!dir.exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_rollback_that_finds_the_new_exe_puts_the_old_one_back_and_reopens() {
        let (r, dir, app) = killed("reopen", "restoring", &["a.dll", "repakxtra.exe"]);
        fs::write(app.join("repakxtra.exe"), b"new exe").unwrap(); // the exe this start runs
        let Recovery::Restart(said) = recover_in(&dir, &app, "repakxtra.exe", |_, _| false) else { panic!("no reopen") };
        assert!(said.contains("undone"), "{said}");
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe");
        assert_eq!(fs::read(app.join("repakxtra.exe.repakxtra-old")).unwrap(), b"new exe", "the running one, moved aside");
        assert_eq!(fs::read(app.join("a.dll")).unwrap(), b"old a");
        assert!(!dir.exists());
        // the reopened start clears the moved-aside exe
        assert_eq!(recover_in(&dir, &app, "repakxtra.exe", |_, _| false), Recovery::Nothing);
        assert!(!app.join("repakxtra.exe.repakxtra-old").exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_retry_is_put_back_even_while_the_script_ends() {
        let (r, dir, app) = killed("retry", "retry", &["a.dll"]);
        let Recovery::Done(said) = recover_in(&dir, &app, "repakxtra.exe", |_, _| true) else { panic!("not put back") };
        assert!(said.contains("undone"), "{said}");
        assert_eq!(fs::read(app.join("a.dll")).unwrap(), b"old a");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn the_new_versions_start_during_the_check_is_left_alone() {
        let (r, dir, app) = killed("check", "copied", &["a.dll"]);
        assert_eq!(recover_in(&dir, &app, "repakxtra.exe", |_, _| true), Recovery::Nothing, "the script waits on this start");
        assert!(dir.join("state.json").exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn an_update_still_running_or_for_another_install_is_left_alone() {
        let (r, dir, app) = killed("alive", "copying", &["a.dll"]);
        assert_eq!(recover_in(&dir, &app, "repakxtra.exe", |_, _| true), Recovery::Busy, "its script is still copying: this start waits");
        assert_eq!(recover_in(&dir, &r.join("elsewhere"), "repakxtra.exe", |_, _| false), Recovery::Nothing, "another folder's update");
        assert_eq!(fs::read(app.join("a.dll")).unwrap(), b"new a");
        assert!(dir.join("state.json").exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn the_real_script_killed_mid_copy_is_undone_at_the_next_start() {
        let r = plain_root("kill");
        let (temp, app) = (r.join("update"), r.join("app"));
        fs::create_dir_all(app.join("data")).unwrap();
        fs::create_dir_all(&temp).unwrap();
        fs::write(app.join("repakxtra.exe"), b"old exe").unwrap();
        // many files, so the copy is still under way when it is killed
        let names: Vec<String> = (0..200).map(|i| format!("data/f{i:04}.json")).collect();
        for n in names.iter().step_by(2) { fs::write(app.join(n), b"old").unwrap() }
        let mut files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"new"[..])).collect();
        files.push(("repakxtra.exe", b"new exe"));
        zip_with(&temp.join("u.zip"), &files);
        let mut script = powershell(APPLY_ZIP).env("RX_PID", exited_pid()).env("RX_ZIP", temp.join("u.zip")).env("RX_TEMP", &temp)
            .env("RX_SHA256", crate::xtra_update::sha256_file(&temp.join("u.zip")).unwrap())
            .env("RX_APP", &app).env("RX_EXE", app.join("repakxtra.exe")).env("RX_TEST", "1").spawn().unwrap();
        // the signal: the state file says at least 20 files are under way
        let state = temp.join("state.json");
        let copying = || fs::read_to_string(&state).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok())
            .is_some_and(|v| v["phase"] == "copying" && v["files"].as_array().is_some_and(|f| f.len() >= 20));
        // the bound only ends a stuck run
        let begun = std::time::Instant::now();
        while !copying() && begun.elapsed() < std::time::Duration::from_secs(900) {
            assert!(script.try_wait().unwrap().is_none(), "update helper exited before copying");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = script.kill();
        let _ = script.wait();
        // (a kill between the two steps of the swap leaves the whole record in state.json.next)
        let left = read_state(&temp).map(|v| (v["phase"].clone(), v["files"].as_array().map_or(0, Vec::len)));
        assert!(left.as_ref().is_some_and(|l| l.0 == "copying"), "killed while copying: {left:?} after {:?}", begun.elapsed());
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe", "the exe goes last");
        let Recovery::Done(said) = recover_in(&temp, &app, "repakxtra.exe", |_, _| false) else { panic!("nothing done") };
        assert!(said.contains("undone"), "{said}");
        for (i, n) in names.iter().enumerate() {
            let now = fs::read(app.join(n)).ok();
            assert_eq!(now.as_deref(), if i % 2 == 0 { Some(&b"old"[..]) } else { None }, "{n}");
        }
        assert!(!temp.exists());
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    /// runs RUN_INSTALLER with a stand-in setup.cmd that copies the new app in and exits with the given code
    fn install(tag: &str, new_app: &[u8], edition: &str, exit: u8, in_place: bool) -> (Option<i32>, PathBuf, PathBuf) {
        let (mut script, app, target) = install_start(tag, new_app, edition, &format!("exit /b {exit}"), in_place, &[]);
        (script.wait().unwrap().code(), app, target)
    }

    /// install's start: `end` ends setup.cmd, `installed` is what the target holds before (another installed copy).
    fn install_start(tag: &str, new_app: &[u8], edition: &str, end: &str, in_place: bool, installed: &[(&str, &[u8])])
        -> (std::process::Child, PathBuf, PathBuf) {
        let (script, app, target, ()) = install_start_with(tag, new_app, edition, end, in_place, installed, |_| ());
        (script, app, target)
    }

    /// install_start, with `before` given the update folder just before the script starts (what it returns is kept).
    fn install_start_with<T>(tag: &str, new_app: &[u8], edition: &str, end: &str, in_place: bool, installed: &[(&str, &[u8])],
        before: impl FnOnce(&Path) -> T) -> (std::process::Child, PathBuf, PathBuf, T) {
        let r = plain_root(tag);
        let (temp, payload) = (r.join("update"), r.join("payload"));
        let app = r.join("app");
        let target = if in_place { app.clone() } else { r.join("Programs").join("repakxtra") };
        for d in [&temp, &payload, &app] { fs::create_dir_all(d).unwrap() }
        fs::write(app.join("run.cmd"), OLD_APP).unwrap();
        fs::write(app.join("edition.json"), format!("{{\"edition\":\"{}\"}}", crate::xtra_edition::NAME)).unwrap();
        fs::create_dir_all(&target).unwrap();
        if !installed.is_empty() { fs::copy(app.join("edition.json"), target.join("edition.json")).unwrap(); }
        for (name, data) in installed { fs::write(target.join(name), data).unwrap() }
        fs::write(payload.join("run.cmd"), new_app).unwrap();
        fs::write(payload.join("edition.json"), format!("{{\"edition\":\"{edition}\"}}")).unwrap();
        let setup = temp.join("repak-xtra-setup.cmd");
        fs::write(&setup, format!("@echo off\r\nset \"args=%*\"\r\nset \"dir=%args:*/D=%\"\r\nset \"dir=%dir:~1%\"\r\nmkdir \"%dir%\" 2>nul\r\ncopy /y \"{}\\*\" \"%dir%\\\" >nul\r\n{end}\r\n", payload.display())).unwrap();
        let kept = before(&temp);
        let script = fixture_powershell(RUN_INSTALLER)
            .env("RX_SHA256", crate::xtra_update::sha256_file(&setup).unwrap())
            .env("RX_PID", exited_pid()).env("RX_INSTALLER", &setup).env("RX_TEMP", &temp).env("RX_APP", &app)
            .env("RX_EXE", app.join("run.cmd")).env("RX_TARGET", &target).env("RX_EDITION", crate::xtra_edition::NAME)
            .env("RX_TEST", "2").env("RX_WAIT", "2").env("RX_HEALTH", "5")
            .spawn().unwrap();
        (script, app, target, kept)
    }

    #[test]
    fn a_zip_swapped_after_its_check_is_refused_before_unpacking() {
        let r = plain_root("zip-checksum");
        let (code, app) = run(&r, &[("repakxtra.exe", b"swapped exe")], "repakxtra.exe", &[("RX_TEST", "1"), ("RX_SHA256", &"0".repeat(64))]);
        assert_eq!(code, Some(1));
        assert_eq!(fs::read(app.join("repakxtra.exe")).unwrap(), b"old exe");
        assert!(!r.join("update").join("extracted").exists(), "never unpacked");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_setup_with_a_changed_checksum_is_refused_before_installation() {
        let r = plain_root("inst-checksum");
        let (app, target) = (r.join("old"), r.join("new"));
        fs::create_dir_all(&app).unwrap();
        let setup = r.join("setup.cmd");
        fs::write(&setup, b"@mkdir \"%RX_TARGET%\"\r\n").unwrap();
        let code = fixture_powershell(RUN_INSTALLER).env("RX_PID", exited_pid()).env("RX_INSTALLER", &setup)
            .env("RX_SHA256", "0".repeat(64)).env("RX_TEMP", &r).env("RX_APP", &app)
            .env("RX_EXE", app.join("run.cmd")).env("RX_TARGET", &target).env("RX_TEST", "1").status().unwrap();
        assert_eq!(code.code(), Some(1));
        assert!(!target.exists(), "setup never ran");
        let _ = fs::remove_dir_all(r.parent().unwrap());
    }

    #[test]
    fn a_failed_move_onto_an_installed_copy_puts_that_copy_back() {
        // the user's installed copy is already in the target: a failed move never uninstalls it
        let installed: &[(&str, &[u8])] = &[("run.cmd", b"installed"), ("uninstall.exe", b"its uninstaller"), ("mine.txt", b"user")];
        let (mut script, app, target) = install_start("inst-onto", &says_edition(), crate::xtra_edition::NAME, "exit /b 2", false, installed);
        assert_eq!(script.wait().unwrap().code(), Some(1));
        for (name, data) in installed { assert_eq!(fs::read(target.join(name)).unwrap(), *data, "{name}") }
        assert!(old_reopened(&app));
        let _ = fs::remove_dir_all(target.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_partial_first_install_can_resume_without_deleting_user_files() {
        let edition = crate::xtra_edition::NAME;
        let marker = format!(".repakxtra-installing-{edition}-run.cmd");
        let occupied: &[(&str, &[u8])] = &[(&marker, b""), ("keep.txt", b"user file")];
        let (mut script, app, target) = install_start("inst-partial", &says_edition(), edition, "exit /b 0", false, occupied);
        assert_eq!(script.wait().unwrap().code(), Some(0));
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"user file");
        assert!(!target.join(marker).exists());
        let _ = fs::remove_dir_all(app.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn an_installed_copy_cut_off_mid_setup_is_put_back_at_the_next_start() {
        // setup has written the new files and is still running when the power goes (the script and setup both die)
        let (mut script, app, _) = install_start("inst-cut", b"new", crate::xtra_edition::NAME, "ping -n 60 127.0.0.1 >nul", true, &[]);
        // the signal is the file; the bound only ends a stuck run (the script starts PowerShell, hashes and backs up first)
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(240);
        while fs::read(app.join("run.cmd")).ok().as_deref() != Some(&b"new"[..]) && std::time::Instant::now() < deadline {
            assert!(script.try_wait().unwrap().is_none(), "setup exited before writing the new file");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(fs::read(app.join("run.cmd")).unwrap(), b"new", "setup reached the file replacement");
        kill_with_children(&mut script);
        let temp = app.parent().unwrap().join("update");
        let recovery = recover_in(&temp, &app, "run.cmd", |_, _| false);
        assert!(matches!(&recovery, Recovery::Done(s) | Recovery::Restart(s) if s.contains("undone")), "{recovery:?}");
        assert_eq!(fs::read(app.join("run.cmd")).unwrap(), OLD_APP, "the previous version is back");
        let _ = fs::remove_dir_all(app.parent().unwrap().parent().unwrap());
    }

    /// ends the script before its children, or it sees setup end, roll back, and remove the record the test reads
    fn kill_with_children(script: &mut std::process::Child) {
        use sysinfo::{Pid, ProcessRefreshKind, RefreshKind, System};
        let below = |family: &mut Vec<Pid>| {
            let all = System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
            let mut more = false;
            for (pid, p) in all.processes() {
                if !family.contains(pid) && p.parent().is_some_and(|parent| family.contains(&parent)) {
                    family.push(*pid);
                    more = true;
                }
            }
            (more, all)
        };
        let mut family = vec![Pid::from_u32(script.id())];
        while below(&mut family).0 {}
        let _ = script.kill();
        let _ = script.wait();
        // what the script started goes with it, and so does a child it started in the moment between the two looks
        loop {
            let (more, all) = below(&mut family);
            for pid in &family[1..] {
                if let Some(p) = all.process(*pid) { p.kill(); }
            }
            if !more { break }
        }
    }

    fn says_edition() -> Vec<u8> {
        format!("@echo {}> \"%RX_TEMP%\\started-%REPAKXTRA_INSTALL_READY%\"\r\n", crate::xtra_edition::NAME).into_bytes()
    }

    /// The old app writes old-started.txt when it is opened again: waits for it (the real signal), at most 10 s.
    fn old_reopened(app: &Path) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.join("old-started.txt").exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        app.join("old-started.txt").exists()
    }

    #[test]
    fn a_zip_copy_moves_to_the_installed_copy_once_it_loads_as_this_edition() {
        let (code, app, target) = install("inst-move", &says_edition(), crate::xtra_edition::NAME, 0, false);
        assert_eq!(code, Some(0));
        assert!(target.join("run.cmd").is_file(), "installed");
        assert_eq!(fs::read(app.join("run.cmd")).unwrap(), OLD_APP, "the old copy is kept as it was");
        assert!(!app.join("old-started.txt").exists(), "and not reopened");
        assert!(!target.parent().unwrap().parent().unwrap().join("update").exists(), "the download goes");
        let _ = fs::remove_dir_all(target.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    #[test]
    fn logs_an_undone_move_left_never_block_the_next_one() {
        let (mut script, _, target, ()) = install_start_with("inst-logs", &says_edition(), crate::xtra_edition::NAME, "exit /b 0", false, &[], |temp| {
            let logs = temp.parent().unwrap().join("Programs").join("repakxtra").join("Logs");
            fs::create_dir_all(&logs).unwrap();
            fs::write(logs.join("startup.log"), b"from the start that was undone").unwrap();
            // and a repair cut off before the uninstall
            fs::create_dir_all(logs.parent().unwrap().join("data")).unwrap();
            fs::write(logs.parent().unwrap().join("data").join("a.json.repakxtra-part"), b"half").unwrap();
        });
        assert_eq!(script.wait().unwrap().code(), Some(0));
        assert!(target.join("run.cmd").is_file(), "installed");
        let _ = fs::remove_dir_all(target.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_record_whose_copy_is_gone_never_blocks_updates() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state.json");
        fs::write(&state, serde_json::json!({ "app": dir.path().join("deleted copy") }).to_string()).unwrap();
        require_idle_update(dir.path()).unwrap();
        assert!(!state.exists());
        fs::write(&state, serde_json::json!({ "app": dir.path() }).to_string()).unwrap();
        assert!(require_idle_update(dir.path()).is_err(), "its copy is there: it finishes it");
        // a folder that cannot be checked (access denied, here a name Windows refuses) is not gone
        fs::write(&state, serde_json::json!({ "app": dir.path().join("cannot<check") }).to_string()).unwrap();
        assert!(require_idle_update(dir.path()).is_err());
        assert!(state.exists());
        // uninstalled: the uninstaller leaves the folder when it holds Logs or a cut-off repair's parts
        fs::create_dir_all(dir.path().join("uninstalled").join("Logs")).unwrap();
        fs::write(dir.path().join("uninstalled").join("Logs").join("app.log"), b"log").unwrap();
        fs::create_dir_all(dir.path().join("uninstalled").join("data")).unwrap();
        fs::write(dir.path().join("uninstalled").join("data").join("a.json.repakxtra-part"), b"half").unwrap();
        fs::write(&state, serde_json::json!({ "app": dir.path().join("uninstalled") }).to_string()).unwrap();
        require_idle_update(dir.path()).unwrap();
        assert!(!state.exists());
    }

    #[test]
    fn a_held_log_never_stops_an_installed_copys_update() {
        use std::os::windows::fs::OpenOptionsExt;
        let (mut script, app, _, lock) = install_start_with("inst-held-log", &says_edition(), crate::xtra_edition::NAME, "exit /b 0", true, &[], |temp| {
            let logs = temp.parent().unwrap().join("app").join("Logs");
            fs::create_dir_all(&logs).unwrap();
            fs::write(logs.join("app.log"), b"being written").unwrap();
            fs::OpenOptions::new().write(true).share_mode(0).open(logs.join("app.log")).unwrap()
        });
        let code = script.wait().unwrap().code();
        drop(lock);
        assert_eq!(code, Some(0));
        assert_eq!(fs::read(app.join("run.cmd")).unwrap(), says_edition());
        let _ = fs::remove_dir_all(app.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_preview_still_running_from_an_installed_copy_is_stopped_before_setup() {
        let (mut script, app, _, mut busy) = install_start_with("inst-busy", &says_edition(), crate::xtra_edition::NAME, "exit /b 0", true, &[], |temp| {
            let dir = temp.parent().unwrap().join("app").join(r"data\preview-reader\python");
            fs::create_dir_all(&dir).unwrap();
            fs::copy(r"C:\Windows\System32\PING.EXE", dir.join("python.exe")).unwrap();
            crate::hidden_command(dir.join("python.exe")).args(["-n", "600", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()
        });
        let code = script.wait().unwrap().code();
        let stopped = busy.try_wait().unwrap().is_some();
        let _ = busy.kill();
        assert_eq!(code, Some(0));
        assert!(stopped, "the preview was stopped");
        let _ = fs::remove_dir_all(app.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn another_programs_python_under_the_copy_keeps_running() {
        let (mut script, app, _, mut busy) = install_start_with("inst-other", &says_edition(), crate::xtra_edition::NAME, "exit /b 0", true, &[], |temp| {
            let dir = temp.parent().unwrap().join("app").join(r"other-project\venv\Scripts");
            fs::create_dir_all(&dir).unwrap();
            fs::copy(r"C:\Windows\System32\PING.EXE", dir.join("python.exe")).unwrap();
            crate::hidden_command(dir.join("python.exe")).args(["-n", "600", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()
        });
        let code = script.wait().unwrap().code();
        let running = busy.try_wait().unwrap().is_none();
        let _ = busy.kill();
        let _ = busy.wait();
        assert_eq!(code, Some(0));
        assert!(running, "a python outside the app's own folders was left alone");
        let _ = fs::remove_dir_all(app.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_failed_setup_reopens_the_old_copy() {
        let (code, app, target) = install("inst-fail", &says_edition(), crate::xtra_edition::NAME, 2, false);
        assert_eq!(code, Some(1));
        assert!(old_reopened(&app), "the previous version was started");
        let _ = fs::remove_dir_all(target.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    #[test]
    fn an_installed_copy_of_another_edition_is_never_started() {
        let (code, app, target) = install("inst-edition", &says_edition(), "another", 0, false);
        assert_eq!(code, Some(1));
        assert!(old_reopened(&app));
        let _ = fs::remove_dir_all(target.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_new_copy_that_never_says_its_edition_is_undone() {
        // it starts and writes 'started', but not this edition's name: never taken as loaded
        let (code, app, target) = install("inst-silent", b"@echo wrong> \"%RX_TEMP%\\started-%REPAKXTRA_INSTALL_READY%\"\r\n@exit /b 0\r\n", crate::xtra_edition::NAME, 0, false);
        assert_eq!(code, Some(2));
        assert!(old_reopened(&app));
        let _ = fs::remove_dir_all(target.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    #[test]
    fn an_installed_copy_puts_its_previous_files_back_when_the_new_version_fails() {
        let (code, app, _) = install("inst-inplace", EXITS, crate::xtra_edition::NAME, 0, true);
        assert_eq!(code, Some(2));
        assert_eq!(fs::read(app.join("run.cmd")).unwrap(), OLD_APP, "the backup went back over the installed copy");
        assert!(old_reopened(&app));
        let _ = fs::remove_dir_all(app.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn an_installed_copy_never_takes_files_from_an_earlier_runs_backup() {
        use std::os::windows::fs::OpenOptionsExt;
        let (mut script, app, _, lock) = install_start_with("inst-stale", EXITS, crate::xtra_edition::NAME, "exit /b 0", true, &[], |temp| {
            fs::create_dir_all(temp.join("previous")).unwrap();
            fs::write(temp.join("previous").join("stale.dat"), b"another version's file").unwrap();
            // readable, so only its delete fails (as when a virus scan holds it)
            fs::OpenOptions::new().read(true).share_mode(1).open(temp.join("previous").join("stale.dat")).unwrap()
        });
        let code = script.wait().unwrap().code();
        drop(lock);
        assert_eq!(code, Some(1), "refused before setup");
        assert!(!app.join("stale.dat").exists());
        assert_eq!(fs::read(app.join("run.cmd")).unwrap(), OLD_APP);
        let _ = fs::remove_dir_all(app.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn an_installed_copy_keeps_a_new_version_that_loads() {
        let (code, app, _) = install("inst-inplace-ok", &says_edition(), crate::xtra_edition::NAME, 0, true);
        assert_eq!(code, Some(0));
        assert_eq!(fs::read(app.join("run.cmd")).unwrap(), says_edition());
        assert!(!app.parent().unwrap().join("update").exists());
        let _ = fs::remove_dir_all(app.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn only_files_in_the_update_folder_are_accepted() {
        let inside = update_dir().join(format!("test-{}.zip", std::process::id()));
        fs::create_dir_all(update_dir()).unwrap();
        fs::write(&inside, b"x").unwrap();
        assert_eq!(owned_download(&inside).unwrap(), inside);
        let _ = fs::remove_file(&inside);
        let outside = std::env::temp_dir().join(format!("repakxtra-not-an-update-{}.zip", std::process::id()));
        fs::write(&outside, b"x").unwrap();
        assert!(owned_download(&outside).is_err());
        let _ = fs::remove_file(&outside);
    }
}
