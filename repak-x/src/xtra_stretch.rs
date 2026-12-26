//! Temporary mode changes belong to a separate process so the app can exit at any point.
use std::{
    io::{BufRead, Read, Write},
    mem::{size_of, zeroed},
    process::Stdio,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Devices::Display::*, Foundation::{ERROR_INSUFFICIENT_BUFFER, HWND}, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

type Device = [u16; 32];
type Size = [u32; 2];
type Source = (i32, u32, u32);
type Layout = std::collections::BTreeMap<Source, [i32; 2]>;

fn source_key(mode: &DISPLAYCONFIG_MODE_INFO) -> Source {
    (mode.adapterId.HighPart, mode.adapterId.LowPart, mode.id)
}
const GUARD: &str = "--repakxtra-display-guard";
static LAUNCH: AtomicU64 = AtomicU64::new(0);
// Stopping the display guard does not relinquish a pending launch's game setting.
static GAME_MODE: Mutex<Option<u64>> = Mutex::new(None);
static DISPLAY: Mutex<()> = Mutex::new(());
static BEFORE_STRETCH: Mutex<Option<Config>> = Mutex::new(None);
/// The stretch waiting for Rivals to open.
static WAITING: Mutex<Option<(u64, Size)>> = Mutex::new(None);
const WINDOWS_SCALES: QUERY_DISPLAY_CONFIG_FLAGS = QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_MODE_AWARE;
const TIMEOUT: Duration = Duration::from_secs(15);
const GAME_START: Duration = Duration::from_secs(120);
const GAME_LOAD: Duration = Duration::from_secs(120);
/// What the helper says as it goes, in this order. Anything else it says goes to the log.
const CHANGED: &str = "changed";
const READY: &str = "ready";
const OPENED: &str = "opened";
const FILLED: &str = "filled";
const BACK: &str = "back";

// The source is the desktop surface. Leave the target signal and its exact timings alone.
#[derive(Clone)]
struct Config {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

fn same_id(a: windows_sys::Win32::Foundation::LUID, b: windows_sys::Win32::Foundation::LUID) -> bool {
    a.HighPart == b.HighPart && a.LowPart == b.LowPart
}

impl Config {
    fn read() -> Option<Self> {
        Self::query(QDC_ONLY_ACTIVE_PATHS)
    }

    fn query(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> Option<Self> {
        // A display that connects between the two calls makes the buffers too small, so size them again.
        for _ in 0..8 {
            unsafe {
                let (mut n, mut m) = (0, 0);
                if GetDisplayConfigBufferSizes(flags, &mut n, &mut m) != 0 {
                    return None;
                }
                let mut paths = vec![zeroed(); n as usize];
                let mut modes = vec![zeroed(); m as usize];
                match QueryDisplayConfig(
                    flags,
                    &mut n,
                    paths.as_mut_ptr(),
                    &mut m,
                    modes.as_mut_ptr(),
                    null_mut(),
                ) {
                    0 => {
                        paths.truncate(n as usize);
                        modes.truncate(m as usize);
                        return Some(Self { paths, modes });
                    }
                    ERROR_INSUFFICIENT_BUFFER => {}
                    _ => return None,
                }
            }
        }
        None
    }

    fn submit(&self, action: u32) -> bool {
        let (Ok(paths), Ok(modes)) = (self.paths.len().try_into(), self.modes.len().try_into()) else {
            return false;
        };
        unsafe {
            SetDisplayConfig(
                paths,
                self.paths.as_ptr(),
                modes,
                self.modes.as_ptr(),
                SDC_USE_SUPPLIED_DISPLAY_CONFIG | action,
            ) == 0
        }
    }

    fn source_index(&self, i: usize) -> Option<usize> {
        let src = self.paths.get(i)?.sourceInfo;
        // A cloned source would also change the other screen.
        if self
            .paths
            .iter()
            .enumerate()
            .any(|(j, p)| j != i && p.sourceInfo.id == src.id && same_id(p.sourceInfo.adapterId, src.adapterId))
        {
            return None;
        }
        let index = unsafe { src.Anonymous.modeInfoIdx } as usize;
        let mode = self.modes.get(index)?;
        (mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE
            && mode.id == src.id
            && same_id(mode.adapterId, src.adapterId))
        .then_some(index)
    }

    fn size(&self, i: usize) -> Option<Size> {
        let m = unsafe { self.modes[self.source_index(i)?].Anonymous.sourceMode };
        Some([m.width, m.height])
    }

    fn target_index(&self, i: usize) -> Option<usize> {
        let t = self.paths.get(i)?.targetInfo;
        let idx = unsafe { t.Anonymous.modeInfoIdx } as usize;
        let mode = self.modes.get(idx)?;
        (mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_TARGET
            && mode.id == t.id
            && same_id(mode.adapterId, t.adapterId))
        .then_some(idx)
    }

    fn resized(&self, i: usize, [w, h]: Size, scaling: DISPLAYCONFIG_SCALING) -> Option<Self> {
        let mut next = self.clone();
        let mode = unsafe { &mut next.modes[self.source_index(i)?].Anonymous.sourceMode };
        mode.width = w;
        mode.height = h;
        next.paths[i].targetInfo.scaling = scaling;
        Some(next)
    }

    fn layout(&self) -> Layout {
        self.modes.iter().filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE).map(|m| {
            let p = unsafe { m.Anonymous.sourceMode.position };
            (source_key(m), [p.x, p.y])
        }).collect()
    }

    fn move_sources(&mut self, mut place: impl FnMut(Source, [i32; 2]) -> [i32; 2]) {
        for mode in self.modes.iter_mut().filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) {
            let key = source_key(mode);
            let p = unsafe { &mut mode.Anonymous.sourceMode.position };
            [p.x, p.y] = place(key, [p.x, p.y]);
        }
    }

    // Walk the shared edges so displays attached through a neighbor travel with it.
    fn connected_layout(&self, resize: Option<(Source, Size)>) -> Option<Layout> {
        let screens: Vec<_> = self.modes.iter().filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE).map(|m| {
            let s = unsafe { m.Anonymous.sourceMode };
            let (x, y) = (i64::from(s.position.x), i64::from(s.position.y));
            (source_key(m), [x, y, x + i64::from(s.width), y + i64::from(s.height)])
        }).collect();
        let primary = screens.iter().position(|(_, r)| r[0] == 0 && r[1] == 0)?;
        let root = match resize {
            Some((key, _)) => screens.iter().position(|(k, _)| *k == key)?,
            None => primary,
        };
        let mut shifts = vec![None; screens.len()];
        shifts[root] = Some([0i64; 2]);
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(i) = queue.pop_front() {
            let (key, a) = screens[i];
            for (j, &(_, b)) in screens.iter().enumerate() {
                if i == j { continue; }
                let x = a[2].min(b[2]) - a[0].max(b[0]);
                let y = a[3].min(b[3]) - a[1].max(b[1]);
                if x > 0 && y > 0 { return None; }
                if shifts[j].is_some() || !((x == 0 && y > 0) || (x > 0 && y == 0)) { continue; }
                let mut shift = shifts[i]?;
                if let Some((_, size)) = resize.filter(|(source, _)| *source == key) {
                    if a[2] == b[0] { shift[0] += i64::from(size[0]) - (a[2] - a[0]); }
                    if a[3] == b[1] { shift[1] += i64::from(size[1]) - (a[3] - a[1]); }
                }
                shifts[j] = Some(shift);
                queue.push_back(j);
            }
        }
        // Windows keeps the primary anchored at (0, 0), even if the game is to its left.
        let [px, py] = shifts[primary]?;
        let mut layout = Layout::new();
        for ((key, [x, y, ..]), shift) in screens.into_iter().zip(shifts) {
            let [dx, dy] = shift?;
            layout.insert(key, [(x + dx - px).try_into().ok()?, (y + dy - py).try_into().ok()?]);
        }
        Some(layout)
    }

    fn connected(&self) -> bool {
        self.connected_layout(None).is_some()
    }

    fn stretch(&self, i: usize, size: Size) -> Option<Self> {
        self.resize_connected(i, size, DISPLAYCONFIG_SCALING_STRETCHED)
    }

    fn resize_connected(&self, i: usize, size: Size, scaling: DISPLAYCONFIG_SCALING) -> Option<Self> {
        let mut next = self.resized(i, size, scaling)?;
        if next.connected() { return Some(next); }
        let key = source_key(&self.modes[self.source_index(i)?]);
        let layout = self.connected_layout(Some((key, size)))?;
        next.move_sources(|key, pos| layout.get(&key).copied().unwrap_or(pos));
        if next.connected() { return Some(next); }

        // A new neighbor can cross the restored edge without touching the smaller display.
        let mut next = self.resized(i, size, scaling)?;
        let s = unsafe { self.modes[self.source_index(i)?].Anonymous.sourceMode };
        let shift = |p: i32, start: i32, old: u32, new: u32| {
            let edge = i64::from(start) + i64::from(old);
            let side = i64::from(i64::from(p) >= edge) - i64::from(0 >= edge);
            let delta = side * (i64::from(new) - i64::from(old));
            (i64::from(p) + delta).try_into().unwrap_or(p)
        };
        next.move_sources(|_, [x, y]| [
            shift(x, s.position.x, s.width, size[0]),
            shift(y, s.position.y, s.height, size[1]),
        ]);
        next.connected().then_some(next)
    }

    /// Where a "virtual mode aware" read keeps the desktop image and the panel of one display. None when Windows can't scale for it.
    fn picture(&self, target: &DISPLAYCONFIG_PATH_TARGET_INFO) -> Option<(usize, DISPLAYCONFIG_2DREGION, DISPLAYCONFIG_SCALING)> {
        let path = self.paths.iter().find(|p| p.targetInfo.id == target.id && same_id(p.targetInfo.adapterId, target.adapterId))?;
        if path.flags & DISPLAYCONFIG_PATH_SUPPORT_VIRTUAL_MODE == 0 { return None; }
        // Two 16-bit mode indexes: the desktop image, then the target.
        let packed = unsafe { path.targetInfo.Anonymous.Anonymous._bitfield };
        let (image, panel) = ((packed & 0xffff) as usize, (packed >> 16) as usize);
        let kind = |i: usize, kind| self.modes.get(i).filter(|m| m.infoType == kind);
        kind(image, DISPLAYCONFIG_MODE_INFO_TYPE_DESKTOP_IMAGE)?;
        let panel = kind(panel, DISPLAYCONFIG_MODE_INFO_TYPE_TARGET)?;
        Some((image, unsafe { panel.Anonymous.targetMode.targetVideoSignalInfo.activeSize }, path.targetInfo.scaling))
    }

    /// Shrinks only the desktop inside a picture that already covers the panel, so bars set in the graphics software play no part.
    fn drawn_by_windows(&self, mut live: Self, target: &DISPLAYCONFIG_PATH_TARGET_INFO, [w, h]: Size) -> Option<Self> {
        let (image, panel, scaling) = live.picture(target)?;
        let info = unsafe { &mut live.modes[image].Anonymous.desktopImageInfo };
        if !image_fills(info, panel, scaling) { return None; }
        (info.DesktopImageClip.right, info.DesktopImageClip.bottom) = (w.try_into().ok()?, h.try_into().ok()?);
        for mode in live.modes.iter_mut().filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) {
            let key = source_key(mode);
            mode.Anonymous = self.modes.iter().find(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE && source_key(m) == key)?.Anonymous;
        }
        Some(live)
    }

    fn apply(&self, target: &DISPLAYCONFIG_PATH_TARGET_INFO, size: Size) -> bool {
        Self::query(WINDOWS_SCALES).and_then(|live| self.drawn_by_windows(live, target, size))
            .is_some_and(|c| c.submit(SDC_APPLY | SDC_VIRTUAL_MODE_AWARE)) || self.submit(SDC_APPLY)
    }

    /// For a helper that was killed before it could: stretch is never saved, so Windows still holds the display settings from before it.
    fn put_back(&self) -> bool {
        let sent = unsafe { SetDisplayConfig(0, null(), 0, null(), SDC_APPLY | SDC_USE_DATABASE_CURRENT) } == 0;
        sent && Config::read().is_some_and(|now| self.same_sizes(&now))
    }

    /// Every display connected in both shows the desktop at the same size.
    fn same_sizes(&self, now: &Self) -> bool {
        (0..self.paths.len()).all(|i| {
            let t = self.paths[i].targetInfo;
            now.paths.iter().position(|p| p.targetInfo.id == t.id && same_id(p.targetInfo.adapterId, t.adapterId)).is_none_or(|j| self.size(i) == now.size(j))
        })
    }

    fn find(&self, device: &Device) -> Option<usize> {
        let size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>().try_into().ok()?;
        self.paths.iter().position(|p| unsafe {
            let mut name: DISPLAYCONFIG_SOURCE_DEVICE_NAME = zeroed();
            name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            DisplayConfigGetDeviceInfo(&mut name.header) == 0 && name.viewGdiDeviceName == *device
        })
    }
}

fn presets([width, height]: Size) -> Vec<Size> {
    let mut result = Vec::new();
    for (a, b) in [(8, 5), (4, 3)] {
        for h in [
            height, 2160, 1600, 1440, 1200, 1080, 1050, 1024, 960, 900, 800, 768, 720, 600,
        ] {
            if h > height || h % b != 0 {
                continue;
            }
            let unit = h / b;
            let size = [unit * a, unit * b];
            if size[0] >= 800 && size[1] >= 600 && size[0] <= width && a * height < b * width && !result.contains(&size)
            {
                result.push(size);
            }
        }
    }
    result
}

fn select(current: Size, request: Size, accepts: impl Fn(Size) -> bool) -> Option<Size> {
    presets(current).into_iter().find(|&[w, h]| {
        let matches = match request {
            [16, 10] => w * 5 == h * 8,
            [4, 3] => w * 3 == h * 4,
            exact => [w, h] == exact,
        };
        matches && accepts([w, h])
    })
}

// Settings must measure against the desktop the next launch will start from.
fn settings_config(original: &Mutex<Option<Config>>, read: impl FnOnce() -> Option<Config>) -> Option<Config> {
    original.lock().unwrap_or_else(|e| e.into_inner()).clone().or_else(read)
}

#[tauri::command]
pub async fn stretch_modes() -> Result<Vec<Vec<Size>>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let config = settings_config(&BEFORE_STRETCH, Config::read).ok_or("Windows couldn't check the connected displays.")?;
        let mut result = Vec::new();
        for i in 0..config.paths.len() {
            let Some(current) = config.size(i).filter(|_| config.target_index(i).is_some()) else {
                result.push(Vec::new());
                continue;
            };
            let sizes = presets(current)
                .into_iter()
                .filter(|&size| {
                    config
                        .stretch(i, size)
                        .is_some_and(|c| c.submit(SDC_VALIDATE))
                })
                .collect();
            result.push(sizes);
        }
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

const MODE_KEYS: [&str; 3] = ["FullscreenMode", "LastConfirmedFullscreenMode", "PreferredFullscreenMode"];
/// Rivals may save the stretched size, which a return to Fullscreen would then use.
const SIZE_KEYS: [&str; 4] = ["ResolutionSizeX", "ResolutionSizeY", "LastUserConfirmedResolutionSizeX", "LastUserConfirmedResolutionSizeY"];

fn display_line(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.trim().split_once('=')?;
    (MODE_KEYS.contains(&key) || SIZE_KEYS.contains(&key)).then_some((key, value))
}

fn saved_value<'a>(settings: &'a str, key: &str) -> Option<&'a str> {
    settings.lines().filter_map(display_line).find(|(k, _)| *k == key).map(|(_, value)| value)
}

/// Exclusive fullscreen (0) fills the monitor like Borderless (1) does, but draws at its own size whatever the desktop is.
fn borderless(settings: &str) -> bool {
    saved_value(settings, MODE_KEYS[0]).is_none_or(|mode| mode == "1")
}

fn with_display(settings: &str, value: impl Fn(&str) -> Option<String>) -> String {
    settings.split_inclusive('\n').map(|line| match display_line(line).and_then(|(key, _)| Some((key, value(key)?))) {
        Some((key, value)) => format!("{key}={value}{}", line.strip_prefix(line.trim_end()).unwrap_or_default()),
        None => line.to_owned(),
    }).collect()
}

fn game_settings() -> Option<std::path::PathBuf> {
    Some(dirs::data_local_dir()?.join(r"Marvel\Saved\Config\Windows\GameUserSettings.ini"))
}

/// Unreadable settings never block a stretch.
fn game_borderless() -> bool {
    game_settings().and_then(|file| std::fs::read_to_string(file).ok()).is_none_or(|settings| borderless(&settings))
}

/// Rivals reads its mode when it starts, so a stretched launch sets Borderless and the next one without stretch gives the old mode back.
fn set_game_mode(stretch: bool) {
    let Some(file) = game_settings() else { return };
    if let Err(e) = switch_mode(&file, stretch) {
        log::warn!("[stretch] could not change Rivals' display mode: {e}");
    }
}

fn switch_mode(file: &std::path::Path, stretch: bool) -> std::io::Result<()> {
    let kept = file.with_extension("ini.before-stretch");
    if !stretch && !kept.exists() { return Ok(()); }
    let settings = std::fs::read_to_string(file)?;
    if stretch {
        if borderless(&settings) { return Ok(()); }
        // Kept from an earlier stretched launch: the game has saved the stretched size since, so only the mode is news.
        let earlier = std::fs::read_to_string(&kept).unwrap_or_default();
        let before: String = settings.lines().filter_map(display_line).map(|(key, value)| {
            let value = saved_value(&earlier, key).filter(|_| SIZE_KEYS.contains(&key)).unwrap_or(value);
            format!("{key}={value}\n")
        }).collect();
        crate::xtra_datadir::write_atomic(&kept, &before)?;
        let changed = crate::xtra_datadir::write_atomic(file, &with_display(&settings, |key| MODE_KEYS.contains(&key).then(|| "1".into())));
        // Nothing to give back then, and a copy left behind would undo a mode picked much later.
        if changed.is_err() && earlier.is_empty() { let _ = std::fs::remove_file(kept); }
        return changed;
    }
    // A mode picked in the game since then wins.
    if borderless(&settings) {
        let before = std::fs::read_to_string(&kept)?;
        crate::xtra_datadir::write_atomic(file, &with_display(&settings, |key| saved_value(&before, key).map(str::to_owned)))?;
    }
    std::fs::remove_file(kept)
}

fn saved_monitor(settings: &str) -> Option<String> {
    let value = settings.lines().find_map(|line| line.trim().strip_prefix("MonitorID="))?;
    Some(value.trim_matches('"').replace(r"\\", r"\")).filter(|id| !id.is_empty())
}

fn display_device(card: *const u16, n: u32) -> Option<DISPLAY_DEVICEW> {
    let mut found: DISPLAY_DEVICEW = unsafe { zeroed() };
    found.cb = size_of::<DISPLAY_DEVICEW>().try_into().ok()?;
    (unsafe { EnumDisplayDevicesW(card, n, &mut found, 0) } != 0).then_some(found)
}

/// Where Rivals will open: the monitor in its own settings while that is connected, else the main one.
fn game_display() -> Option<Device> {
    let saved = game_settings().and_then(|file| std::fs::read_to_string(file).ok()).and_then(|settings| saved_monitor(&settings));
    let cards: Vec<_> = (0..).map_while(|n| display_device(null(), n)).filter(|c| c.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0).collect();
    let shows = |card: &&DISPLAY_DEVICEW| (0..).map_while(|n| display_device(card.DeviceName.as_ptr(), n)).any(|monitor| {
        Some(String::from_utf16_lossy(&monitor.DeviceID).trim_end_matches('\0')) == saved.as_deref()
    });
    cards.iter().find(shows).or_else(|| cards.iter().find(|c| c.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0)).map(|c| c.DeviceName)
}

struct Window {
    pid: u32,
    /// Zero while the game has no window or is minimized.
    size: [i32; 2],
    device: Option<Device>,
}
unsafe extern "system" fn visit(hwnd: HWND, data: isize) -> i32 {
    let found = &mut *(data as *mut Window);
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if found.pid == pid
        && IsWindowVisible(hwnd) != 0
        && IsIconic(hwnd) == 0
    {
        let mut r = zeroed();
        let mut origin = zeroed();
        if GetClientRect(hwnd, &mut r) != 0 && r.right >= 640 && r.bottom >= 360 {
            let area = |[w, h]: [i32; 2]| i64::from(w) * i64::from(h);
            let size = [r.right, r.bottom];
            let mut info: MONITORINFOEXW = zeroed();
            let Ok(bytes) = size_of::<MONITORINFOEXW>().try_into() else { return 1 };
            info.monitorInfo.cbSize = bytes;
            if area(size) > area(found.size)
                && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL), &mut info.monitorInfo) != 0
                && ClientToScreen(hwnd, &mut origin) != 0
            {
                found.size = size;
                let bounds = info.monitorInfo.rcMonitor;
                let fills = GetWindowLongW(hwnd, GWL_STYLE) as u32 & (WS_CAPTION | WS_THICKFRAME) == 0
                    && origin.x == bounds.left && origin.y == bounds.top
                    && r.right == bounds.right - bounds.left && r.bottom == bounds.bottom - bounds.top;
                found.device = fills.then_some(info.szDevice);
            }
        }
    }
    1
}

fn game_window(pid: u32) -> Window {
    let mut w = Window {
        pid,
        size: [0; 2],
        device: None,
    };
    unsafe {
        EnumWindows(Some(visit), &mut w as *mut Window as isize);
    }
    w
}

#[derive(PartialEq)]
struct Signal {
    hdr: u32,
    depth: u32,
    rate: (u32, u32),
}

fn signal(t: DISPLAYCONFIG_PATH_TARGET_INFO) -> Option<Signal> {
    unsafe {
        let mut color: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO = zeroed();
        color.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size: size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>().try_into().ok()?,
            adapterId: t.adapterId,
            id: t.id,
        };
        if DisplayConfigGetDeviceInfo(&mut color.header) != 0 || t.refreshRate.Denominator == 0 {
            return None;
        }
        Some(Signal {
            hdr: color.Anonymous.value & 2,
            depth: color.bitsPerColorChannel,
            rate: (t.refreshRate.Numerator, t.refreshRate.Denominator),
        })
    }
}

fn same_timing(a: &DISPLAYCONFIG_MODE_INFO, b: &DISPLAYCONFIG_MODE_INFO) -> bool {
    let (a, b) = unsafe {
        (
            a.Anonymous.targetMode.targetVideoSignalInfo,
            b.Anonymous.targetMode.targetVideoSignalInfo,
        )
    };
    let hz = |f: DISPLAYCONFIG_RATIONAL| (f.Numerator, f.Denominator);
    let size = |s: DISPLAYCONFIG_2DREGION| (s.cx, s.cy);
    a.pixelRate == b.pixelRate
        && hz(a.hSyncFreq) == hz(b.hSyncFreq)
        && hz(a.vSyncFreq) == hz(b.vSyncFreq)
        && size(a.activeSize) == size(b.activeSize)
        && size(a.totalSize) == size(b.totalSize)
        && a.scanLineOrdering == b.scanLineOrdering
        && unsafe { a.Anonymous.videoStandard == b.Anonymous.videoStandard }
}

/// "Identity" is common here: Windows then scales the desktop itself. Only a reported border rules a stretch out.
fn may_fill(reported: DISPLAYCONFIG_SCALING) -> bool {
    !matches!(reported, DISPLAYCONFIG_SCALING_CENTERED | DISPLAYCONFIG_SCALING_ASPECTRATIOCENTEREDMAX)
}

/// The image must cover the surface, and the surface must reach the panel's edges as it is or stretched by the driver.
fn image_fills(image: &DISPLAYCONFIG_DESKTOP_IMAGE_INFO, panel: DISPLAYCONFIG_2DREGION, scaling: DISPLAYCONFIG_SCALING) -> bool {
    let (surface, r) = (image.PathSourceSize, image.DesktopImageRegion);
    let size = (i64::from(surface.x), i64::from(surface.y));
    let panel = (i64::from(panel.cx), i64::from(panel.cy));
    r.left == 0 && r.top == 0 && (r.right, r.bottom) == (surface.x, surface.y)
        && (scaling == DISPLAYCONFIG_SCALING_STRETCHED || size == panel || size == (panel.1, panel.0))
}

/// Where the desktop lands on this panel. A display Windows can't scale for has only its driver's word.
fn fills_panel(config: &Config, target: &DISPLAYCONFIG_PATH_TARGET_INFO) -> bool {
    match config.picture(target) {
        Some((image, panel, scaling)) => image_fills(unsafe { &config.modes[image].Anonymous.desktopImageInfo }, panel, scaling),
        None => config.paths.iter().any(|p| p.targetInfo.id == target.id && same_id(p.targetInfo.adapterId, target.adapterId)
            && p.targetInfo.scaling == DISPLAYCONFIG_SCALING_STRETCHED),
    }
}

/// Names the card and who scales, so a log from hardware nobody here owns still says what happened.
fn describe(device: &Device) -> Option<String> {
    let config = Config::query(WINDOWS_SCALES)?;
    let target = config.paths[config.find(device)?].targetInfo;
    let mut name: DISPLAYCONFIG_ADAPTER_NAME = unsafe { zeroed() };
    name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
        size: size_of::<DISPLAYCONFIG_ADAPTER_NAME>().try_into().ok()?,
        adapterId: target.adapterId,
        id: 0,
    };
    unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
    let path = String::from_utf16_lossy(&name.adapterDevicePath);
    let card = path.trim_start_matches(['\\', '?']).split('&').take(2).collect::<Vec<_>>().join(" ");
    Some(format!("on {card}, scaled by {}, driver scaling {}, fills the screen: {}",
        if config.picture(&target).is_some() { "Windows" } else { "the driver" }, target.scaling, fills_panel(&config, &target)))
}

struct Session {
    before: Layout,
    during: Layout,
    target: DISPLAYCONFIG_PATH_TARGET_INFO,
    timing: DISPLAYCONFIG_MODE_INFO,
    original: Size,
    request: Size,
    signal: Signal,
}

impl Session {
    fn index(&self, config: &Config) -> Option<usize> {
        config.paths.iter().position(|p| {
            let t = p.targetInfo;
            same_id(t.adapterId, self.target.adapterId) && t.id == self.target.id
        })
    }

    fn matches(&self, size: Size, scaling: DISPLAYCONFIG_SCALING, layout: &Layout) -> Option<bool> {
        let config = Config::read()?;
        let i = self.index(&config)?;
        let t = config.paths[i].targetInfo;
        Some(
            config.layout() == *layout && config.size(i)? == size
                && t.scaling == scaling
                && same_timing(&self.timing, &config.modes[config.target_index(i)?])
                && signal(t)? == self.signal,
        )
    }

    fn revert(&self, config: &Config, verified: bool) -> Option<Config> {
        // Rebuild from the live layout so a hotplug or a user change elsewhere survives.
        let i = self.index(config)?;
        let mut next = config.resized(i, self.original, self.target.scaling)?;
        next.move_sources(|key, mut pos| {
            if let (Some(before), Some(during)) = (self.before.get(&key), self.during.get(&key)) {
                for axis in 0..2 {
                    if !verified || pos[axis] == during[axis] {
                        pos[axis] = before[axis];
                    }
                }
            }
            pos
        });
        // A new or moved neighbor may now touch the smaller desktop's edge.
        if !next.connected() {
            next = config.resize_connected(i, self.original, self.target.scaling)?;
        }
        if !verified {
            next.modes[config.target_index(i)?] = self.timing;
            next.paths[i].targetInfo.refreshRate = self.target.refreshRate;
        }
        Some(next)
    }

    /// Size alone decides: the player may change the driver's scaling while stretched, and the desktop is still ours to put back.
    fn owns(&self, config: &Config) -> Option<bool> {
        Some(config.size(self.index(config)?)? == self.request)
    }

    fn restore(&self, verified: bool) -> Option<bool> {
        let config = Config::read()?;
        if verified && !self.owns(&config)? {
            return Some(true);
        }
        let next = self.revert(&config, verified)?;
        if !next.submit(SDC_APPLY) {
            return Some(false);
        }
        if !verified {
            let live = Config::read()?;
            let t = live.paths[self.index(&live)?].targetInfo;
            if signal(t)?.hdr != self.signal.hdr {
                unsafe {
                    let mut state: DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE = zeroed();
                    state.header.r#type = DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE;
                    state.header.size = size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>().try_into().ok()?;
                    state.header.adapterId = t.adapterId;
                    state.header.id = t.id;
                    state.Anonymous.value = u32::from(self.signal.hdr != 0);
                    if DisplayConfigSetDeviceInfo(&state.header) != 0 {
                        return Some(false);
                    }
                }
            }
        }
        let now = Config::read()?;
        Some(now.layout() == next.layout() && self.settled(&now, verified, signal))
    }

    // Stretch is never saved, so Windows still holds the display settings from before it.
    fn restore_saved(&self, verified: bool) -> bool {
        let sent = unsafe { SetDisplayConfig(0, null(), 0, null(), SDC_APPLY | SDC_USE_DATABASE_CURRENT) } == 0;
        sent && Config::read().is_some_and(|config| self.settled(&config, verified, signal))
    }

    fn settled(&self, config: &Config, verified: bool, signal: impl Fn(DISPLAYCONFIG_PATH_TARGET_INFO) -> Option<Signal>) -> bool {
        // A disconnected game monitor has nothing left to restore.
        let Some(i) = self.index(config) else { return true };
        let target = config.paths[i].targetInfo;
        config.size(i) == Some(self.original)
            && (verified
                || (target.scaling == self.target.scaling
                    && config.target_index(i).is_some_and(|t| same_timing(&self.timing, &config.modes[t]))
                    && signal(target).as_ref() == Some(&self.signal)))
    }
}

struct Restore {
    session: Session,
    verified: bool,
}

impl Drop for Restore {
    fn drop(&mut self) {
        if self.session.restore(self.verified) == Some(true) || self.session.restore_saved(self.verified) {
            say(BACK);
        } else {
            let message:Vec<_>="Windows could not confirm the original display mode. Check resolution, refresh rate, and HDR in Display settings.\0".encode_utf16().collect();
            unsafe {
                MessageBoxW(
                    null_mut(),
                    message.as_ptr(),
                    null(),
                    MB_OK | MB_ICONWARNING | MB_TOPMOST,
                );
            }
        }
    }
}

fn ask([w, h]: Size) -> bool {
    let text:Vec<_>=format!("Keep {w} × {h} on the Rivals monitor for this session? Your desktop also stretches. Choose Yes within 15 seconds or the previous resolution will return.\n\nIf you see black bars, set scaling to Stretched or Full-screen in your graphics software.\0").encode_utf16().collect();
    let title: Vec<_> = "repakxtra\0".encode_utf16().collect();
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND,
        ) == IDYES
    }
}

const UNSUPPORTED: i32 = 3;
const BORDERLESS: i32 = 4;
const SIGNAL_CHANGED: i32 = 5;
const DECLINED: i32 = 6;
const FULLSCREEN: i32 = 7;
const BARS: i32 = 8;
const NO_GAME: i32 = 9;
const OTHER_MONITOR: i32 = 10;

/// One stretched session, from Launch to the game closing.
#[derive(Default)]
struct Play {
    opened: bool,
    filled: bool,
    elsewhere: bool,
    /// When the window last sat right, moved to another monitor, or the process appeared.
    since: Duration,
}

impl Play {
    /// Rivals shows its window while it still loads and can't follow the screen yet, so only a mismatch that lasts ends the stretch.
    fn ended(&mut self, now: Duration, window: Option<&Window>, device: &Device) -> Option<i32> {
        let Some(window) = window else {
            return if self.opened { Some(0) } else { (now >= GAME_START).then_some(NO_GAME) };
        };
        if !self.opened { (self.opened, self.since) = (true, now); }
        if window.device == Some(*device) || (self.filled && window.size == [0; 2]) {
            (self.filled, self.since) = (true, now);
            return None;
        }
        let elsewhere = window.device.is_some();
        // The long wait for a loading game must not count against a window that only just moved.
        if elsewhere && !self.elsewhere { self.since = now; }
        self.elsewhere = elsewhere;
        let limit = if self.filled || elsewhere { TIMEOUT } else { GAME_LOAD };
        (now.saturating_sub(self.since) >= limit).then_some(if self.filled { 0 } else if elsewhere { OTHER_MONITOR } else { BORDERLESS })
    }
}

fn say(line: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

fn guard(request: Size) -> Option<i32> {
    crate::xtra_capture::per_monitor_dpi();
    let (tx, rx) = std::sync::mpsc::channel();
    let closed = tx.clone();
    thread::spawn(move || {
        let _ = std::io::stdin().read_exact(&mut [0]);
        let _ = closed.send(false);
    });
    if crate::game_start_info().is_some() {
        return None;
    }
    let device = game_display()?;
    let config = Config::read()?;
    let i = config.find(&device)?;
    let Some(original) = config.size(i) else { return Some(UNSUPPORTED) };
    let target = config.paths[i].targetInfo;
    let timing = config.modes[config.target_index(i)?];
    let signal = signal(target)?;
    let Some(request) = select(original, request, |size| {
        config
            .stretch(i, size)
            .is_some_and(|c| c.submit(SDC_VALIDATE))
    }) else { return Some(UNSUPPORTED) };
    let selected = config.stretch(i, request)?;
    if rx.try_recv().is_ok() {
        return Some(0);
    }
    let mut restore = Restore {
        session: Session {
            before: config.layout(),
            during: selected.layout(),
            target,
            timing,
            original,
            request,
            signal,
        },
        verified: false,
    };
    if !selected.apply(&target, request) {
        // A refusal leaves the screen alone, and setting it again would only flicker.
        if restore.session.matches(original, target.scaling, &restore.session.before) == Some(true) { std::mem::forget(restore); }
        return Some(UNSUPPORTED);
    }
    say(CHANGED);
    let live = Config::read()?;
    let scaling = live.paths[restore.session.index(&live)?].targetInfo.scaling;
    let confirmed = Config::query(WINDOWS_SCALES).is_some_and(|c| fills_panel(&c, &target));
    say(&format!("{original:?} to {request:?} {}", describe(&device).unwrap_or_else(|| "on a display that could not be read".into())));
    if !confirmed && !may_fill(scaling) {
        return Some(BARS);
    }
    if !restore.session.matches(request, scaling, &restore.session.during)? {
        return Some(SIGNAL_CHANGED);
    }
    restore.verified = true;
    // The signal is unchanged by now, so a picture that fills the panel leaves nothing to ask.
    if !confirmed {
        thread::spawn(move || {
            let _ = tx.send(ask(request));
        });
        if rx.recv_timeout(TIMEOUT) != Ok(true) { return Some(DECLINED); }
    }
    say(READY);
    let (start, mut play) = (Instant::now(), Play::default());
    loop {
        let window = crate::game_start_info().map(|(_, pid)| game_window(pid));
        let (opened, filled) = (play.opened, play.filled);
        let ended = play.ended(start.elapsed(), window.as_ref(), &device);
        if play.opened && !opened { say(OPENED); }
        if play.filled && !filled {
            say(&format!("the game filled the stretched screen {} s after Launch", start.elapsed().as_secs()));
            if !game_borderless() { return Some(FULLSCREEN); }
            say(FILLED);
        }
        if ended.is_some() {
            if let Some(window) = window { say(&format!("the game window ended at {:?}", window.size)); }
            return ended;
        }
        if rx.recv_timeout(Duration::from_millis(if play.filled { 1500 } else { 500 })).is_ok() { return Some(0); }
    }
}

pub fn helper() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(GUARD)) {
        return false;
    }
    let mut bytes = [0; 8];
    if std::io::stdin().read_exact(&mut bytes).is_ok() {
        let number = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        std::process::exit(guard([number(0), number(4)]).unwrap_or(2));
    }
    true
}

#[tauri::command]
pub fn cancel_stretch(id: Option<u64>) {
    if let Some(id) = id {
        let _ = LAUNCH.compare_exchange(id, id.wrapping_add(1), Ordering::AcqRel, Ordering::Acquire);
    } else {
        LAUNCH.fetch_add(1, Ordering::AcqRel);
    }
}

pub fn prepare(request: Option<Size>) -> Option<(u64, Size)> {
    let mut owner = GAME_MODE.lock().unwrap_or_else(|e| e.into_inner());
    let running = crate::game_start_info().is_some();
    // A running game would write its own copy over this.
    if !running { set_game_mode(request.is_some()); }
    let next = next_launch(request, running);
    if next.is_some() || running || request.is_none() { *owner = next.map(|(id, _)| id); }
    next
}

pub fn launch_failed(id: u64) {
    let mut owner = GAME_MODE.lock().unwrap_or_else(|e| e.into_inner());
    cancel_stretch(Some(id));
    rollback_mode(&mut owner, id, || crate::game_start_info().is_some(), || set_game_mode(false));
}

fn rollback_mode(owner: &mut Option<u64>, id: u64, running: impl FnOnce() -> bool, restore: impl FnOnce()) {
    if owner.take_if(|pending| *pending == id).is_some() && !running() {
        restore();
    }
}

/// None keeps the stretch there is: Rivals takes a while to show, and a second click on Launch must not end what it is about to open in.
fn next_launch(request: Option<Size>, running: bool) -> Option<(u64, Size)> {
    let waiting = *WAITING.lock().unwrap_or_else(|e| e.into_inner());
    if running || request.is_some_and(|size| waiting == Some((LAUNCH.load(Ordering::Acquire), size))) { return None; }
    let id = LAUNCH.fetch_add(1, Ordering::AcqRel) + 1;
    request.map(|size| (id, size))
}

fn stop_waiting(id: u64) {
    WAITING.lock().unwrap_or_else(|e| e.into_inner()).take_if(|(waiting, _)| *waiting == id);
}

fn note(line: &str) {
    log::info!("[stretch] {line}");
    // The log is buffered, and these few lines are what explains a stretch that never showed.
    log::logger().flush();
}

/// Waits for the stretch to land or fail, because Rivals sizes its window to the desktop as it opens and can't follow while loading.
pub fn before_launch(app: tauri::AppHandle, (id, request): (u64, Size)) {
    let (ready, stretched) = std::sync::mpsc::channel();
    *WAITING.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, request));
    thread::spawn(move || {
        use tauri::Emitter;
        note(&format!("{request:?} requested"));
        // Let the previous helper finish restoring before the new one snapshots the display.
        let _display = DISPLAY.lock().unwrap_or_else(|e| e.into_inner());
        let mut seen = Seen::default();
        let result = watch(id, request, &mut seen, |step| {
            let _ = match step {
                Step::Ready => { let _ = ready.send(()); app.emit("stretch-on", ()) }
                Step::Filled => app.emit("stretch-filled", ()),
                Step::Waiting(waiting) => app.emit("stretch-wait", (id, waiting)),
            };
        });
        stop_waiting(id);
        note(&format!("ended with {}", outcome(result)));
        let before = BEFORE_STRETCH.lock().unwrap_or_else(|e| e.into_inner()).take();
        if left_stretched(seen, before.as_ref(), Config::read) {
            seen.back = before.is_some_and(|before| before.put_back());
            note(if seen.back { "the app put the screen back, because the helper couldn't" } else { "the screen could not be put back" });
        }
        let current = LAUNCH.load(Ordering::Acquire) == id;
        match reason(result).filter(|_| current) {
            Some(reason) => { let _ = app.emit("stretch-unavailable", (reason, seen.back)); }
            None => {
                if seen.back { let _ = app.emit("stretch-back", seen.filled); }
                if current && result == Ok(DECLINED) { let _ = app.emit("stretch-declined", ()); }
            }
        }
    });
    let _ = stretched.recv_timeout(TIMEOUT * 2);
}

/// The helper ended without putting the screen back. One killed right after the change never got to say it made one, so the screen is asked too.
fn left_stretched(seen: Seen, before: Option<&Config>, now: impl FnOnce() -> Option<Config>) -> bool {
    !seen.back && (seen.changed || before.is_some_and(|before| now().is_some_and(|now| !before.same_sizes(&now))))
}

/// Why a stretch failed, at most 120 characters: a problem toast cuts longer text to its first sentence, which drops the fix.
fn reason(result: Result<i32, ()>) -> Option<&'static str> {
    Some(match result {
        Ok(0 | DECLINED) => return None,
        Ok(UNSUPPORTED) => "Your game monitor can’t show this shape. Turn on GPU scaling in your graphics software, or stop mirroring it.",
        Ok(FULLSCREEN) => "Rivals stayed in fullscreen, which can’t stretch. Set Display Mode to Borderless in the game, then launch again.",
        Ok(BORDERLESS) => "Rivals didn’t fill the game monitor. Set the game to Borderless and launch again.",
        Ok(SIGNAL_CHANGED) => "Your graphics driver changed more than the shape. Turn on GPU scaling in your graphics software, then launch again.",
        Ok(NO_GAME) => "Rivals didn’t start within two minutes. Launch again to use stretch.",
        Ok(OTHER_MONITOR) => "Rivals opened on a monitor that wasn’t stretched. Pick your monitor in the game’s settings, then launch again.",
        Ok(BARS) => "Your graphics software keeps black bars. Set its scaling to Full-screen or Full panel, then launch again.",
        _ => "Windows couldn’t verify the game display. Check your display settings before retrying.",
    })
}

/// A stretch that never showed leaves no other trace, so the log names how each one ended.
fn outcome(result: Result<i32, ()>) -> String {
    match result {
        Ok(0) => "no problem: kept until the game closed, or canceled".into(),
        Ok(UNSUPPORTED) => "the monitor or driver refusing the size".into(),
        Ok(FULLSCREEN) => "Rivals not in Borderless".into(),
        Ok(BORDERLESS) => "the game window not filling the monitor".into(),
        Ok(SIGNAL_CHANGED) => "the driver changing scaling, timing, or color".into(),
        Ok(BARS) => "the driver keeping black bars".into(),
        Ok(NO_GAME) => "Rivals not starting in time".into(),
        Ok(OTHER_MONITOR) => "Rivals on another monitor".into(),
        Ok(DECLINED) => "the Keep question answered No or not answered in time".into(),
        Ok(code) => format!("helper exit code {code}"),
        Err(()) => "a cancel, or the helper not running".into(),
    }
}

/// How far a stretch got, from what the helper said.
#[derive(Default, Debug, Clone, Copy, PartialEq)]
struct Seen {
    changed: bool,
    filled: bool,
    back: bool,
}

#[derive(Debug, PartialEq)]
enum Step {
    Ready,
    Filled,
    Waiting(bool),
}

fn watch(id: u64, [w, h]: Size, seen: &mut Seen, tell: impl Fn(Step)) -> Result<i32, ()> {
    if LAUNCH.load(Ordering::Acquire) != id { return Err(()); }
    *BEFORE_STRETCH.lock().unwrap_or_else(|e| e.into_inner()) = Config::read();
    let mut child = crate::hidden_command(std::env::current_exe().map_err(|_| ())?)
        .arg(GUARD)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| ())?;
    let mut pipe = child.stdin.take().ok_or(())?;
    for value in [w, h] {
        pipe.write_all(&value.to_le_bytes()).map_err(|_| ())?;
    }
    let out = child.stdout.take().ok_or(())?;
    let (tx, lines) = std::sync::mpsc::channel();
    thread::spawn(move || std::io::BufReader::new(out).lines().map_while(Result::ok).try_for_each(|line| tx.send(line)));
    follow(id, &lines, seen, &tell);
    // The helper puts the screen back when this closes, and says so before it ends.
    drop(pipe);
    let code = child.wait().map_err(|_| ())?.code().ok_or(());
    lines.iter().for_each(|line| hear(&line, seen, &tell));
    code
}

/// Takes in one line from the helper.
fn hear(line: &str, seen: &mut Seen, tell: &impl Fn(Step)) {
    match line {
        CHANGED => seen.changed = true,
        READY => tell(Step::Ready),
        FILLED => { seen.filled = true; tell(Step::Filled); }
        BACK => seen.back = true,
        OPENED => {}
        line => note(line),
    }
}

/// Listens until the helper ends or the launch is called off.
fn follow(id: u64, lines: &std::sync::mpsc::Receiver<String>, seen: &mut Seen, tell: &impl Fn(Step)) {
    use std::sync::mpsc::RecvTimeoutError::Disconnected;
    let (start, mut opened, mut told) = (Instant::now(), false, false);
    while LAUNCH.load(Ordering::Acquire) == id {
        match lines.recv_timeout(Duration::from_millis(250)) {
            Ok(line) => {
                if line == OPENED { opened = true; stop_waiting(id); }
                hear(&line, seen, tell);
            }
            Err(Disconnected) => break,
            Err(_) => {}
        }
        let slow = !opened && start.elapsed() > Duration::from_secs(30);
        if slow != told {
            told = slow;
            tell(Step::Waiting(slow));
        }
    }
    if told { tell(Step::Waiting(false)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_size_uses_the_game_monitor_and_pinned_sizes_never_silently_change() {
        assert_eq!(select([2560, 1440], [16, 10], |_| true), Some([2304, 1440]));
        assert_eq!(select([1920, 1080], [16, 10], |_| true), Some([1728, 1080]));
        assert_eq!(select([1920, 1080], [4, 3], |s| s[1] < 1080), Some([1400, 1050]));
        assert_eq!(select([1920, 1080], [4, 3], |s| s[1] < 1050), Some([1280, 960]));
        assert_eq!(select([1920, 1080], [2304, 1440], |_| true), None);
        assert_eq!(select([1920, 1080], [16, 10], |_| false), None);
    }

    #[test]
    fn off_and_a_new_play_supersede_a_pending_launch() {
        let prior = LAUNCH.load(Ordering::Acquire);
        cancel_stretch(None);
        let cancelled = LAUNCH.load(Ordering::Acquire);
        assert_ne!(prior, cancelled);
        assert_eq!(next_launch(None, false), None);
        assert_ne!(LAUNCH.load(Ordering::Acquire), cancelled);
        assert!(watch(prior, [16, 10], &mut Seen::default(), |_| {}).is_err());
        let id = LAUNCH.load(Ordering::Acquire);
        cancel_stretch(Some(prior));
        assert_eq!(LAUNCH.load(Ordering::Acquire), id, "an old Skip button leaves the new launch alone");
        cancel_stretch(Some(id));
        assert_ne!(LAUNCH.load(Ordering::Acquire), id);

        // Launch clicked again before Rivals shows
        let (id, size) = next_launch(Some([4, 3]), false).unwrap();
        *WAITING.lock().unwrap() = Some((id, size));
        assert_eq!(next_launch(Some([4, 3]), false), None);
        assert_eq!(next_launch(Some([4, 3]), true), None, "Rivals is loading");
        assert_eq!(LAUNCH.load(Ordering::Acquire), id, "the first stretch goes on");
        let (other, _) = next_launch(Some([16, 10]), false).unwrap();
        assert_ne!(other, id, "another shape replaces it");
        *WAITING.lock().unwrap() = Some((other, [16, 10]));
        cancel_stretch(Some(other));
        assert!(next_launch(Some([16, 10]), false).is_some(), "a skipped stretch starts again");
        let (last, _) = next_launch(Some([4, 3]), false).unwrap();
        *WAITING.lock().unwrap() = Some((last, [4, 3]));
        stop_waiting(id);
        assert_eq!(next_launch(Some([4, 3]), false), None, "an older one ending says nothing about this one");
        stop_waiting(last);
        assert!(next_launch(Some([4, 3]), false).is_some(), "Rivals opened and closed again");
    }

    #[test]
    fn a_stretched_launch_borrows_borderless_and_gives_the_players_mode_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("GameUserSettings.ini");
        let kept = dir.path().join("GameUserSettings.ini.before-stretch");
        let saved = |a: u8, b: u8| format!("[/Script/Marvel.MarvelGameUserSettings]\r\nResolutionSizeX=1920\r\nResolutionSizeY=1200\r\nFullscreenMode={a}\r\nLastConfirmedFullscreenMode={b}\r\nPreferredFullscreenMode={a}\r\nbUseVSync=False\r\n");
        let read = || std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, saved(0, 0)).unwrap();
        switch_mode(&file, true).unwrap();
        let mut owner = Some(2);
        let restore = || switch_mode(&file, false).unwrap();
        rollback_mode(&mut owner, 1, || false, restore);
        assert_eq!(owner, Some(2));
        rollback_mode(&mut owner, 2, || true, restore);
        assert_eq!(read(), saved(1, 1), "a superseded start or running game keeps its mode");
        owner = Some(3);
        rollback_mode(&mut owner, 3, || false, restore);
        assert_eq!(read(), saved(0, 0), "a failed start gives back Fullscreen");
        for (a, b) in [(0, 0), (2, 0)] {
            std::fs::write(&file, saved(a, b)).unwrap();
            switch_mode(&file, false).unwrap();
            assert_eq!(read(), saved(a, b), "a launch without stretch never touches the mode");
            switch_mode(&file, true).unwrap();
            switch_mode(&file, true).unwrap();
            assert_eq!(read(), saved(1, 1));
            // the game saves the size it ran at
            std::fs::write(&file, saved(1, 1).replace("=1920", "=1600")).unwrap();
            switch_mode(&file, false).unwrap();
            assert_eq!(read(), saved(a, b));
            assert!(!kept.exists());
        }
        // already Borderless: nothing to give back
        std::fs::write(&file, saved(1, 1)).unwrap();
        switch_mode(&file, true).unwrap();
        assert!(!kept.exists());
        // the player picked another mode in the game after the switch
        std::fs::write(&file, saved(0, 0)).unwrap();
        switch_mode(&file, true).unwrap();
        std::fs::write(&file, saved(2, 2)).unwrap();
        switch_mode(&file, false).unwrap();
        assert_eq!(read(), saved(2, 2));
        assert!(!kept.exists());
        // Fullscreen picked again after a stretched launch: the saved size is the stretched one, the kept one is still the player's
        std::fs::write(&file, saved(0, 0)).unwrap();
        switch_mode(&file, true).unwrap();
        std::fs::write(&file, saved(2, 0).replace("=1920", "=1600")).unwrap();
        switch_mode(&file, true).unwrap();
        switch_mode(&file, false).unwrap();
        assert_eq!(read(), saved(2, 0));
        // settings the player made read-only
        let lock = |on| { let mut p = std::fs::metadata(&file).unwrap().permissions(); p.set_readonly(on); std::fs::set_permissions(&file, p).unwrap(); };
        std::fs::write(&file, saved(0, 0)).unwrap();
        lock(true);
        assert!(switch_mode(&file, true).is_err());
        lock(false);
        assert_eq!(read(), saved(0, 0));
        assert!(!kept.exists(), "nothing was changed, so nothing is given back later");
        assert!(borderless(""), "settings without a mode never block a stretch");
    }

    #[test]
    fn a_stretch_is_kept_unasked_only_when_the_picture_covers_the_panel() {
        let image = |[w, h]: [i32; 2], [left, top, right, bottom]: [i32; 4]| DISPLAYCONFIG_DESKTOP_IMAGE_INFO {
            PathSourceSize: windows_sys::Win32::Foundation::POINTL { x: w, y: h },
            DesktopImageRegion: windows_sys::Win32::Foundation::RECTL { left, top, right, bottom },
            DesktopImageClip: windows_sys::Win32::Foundation::RECTL { left: 0, top: 0, right: 1600, bottom: 1200 },
        };
        let panel = DISPLAYCONFIG_2DREGION { cx: 1920, cy: 1200 };
        let (own, driver) = (DISPLAYCONFIG_SCALING_IDENTITY, DISPLAYCONFIG_SCALING_STRETCHED);
        assert!(image_fills(&image([1920, 1200], [0, 0, 1920, 1200]), panel, own), "scaled by Windows");
        assert!(!image_fills(&image([1920, 1200], [160, 0, 1760, 1200]), panel, own), "bars at the sides");
        assert!(!image_fills(&image([1920, 1200], [0, 0, 1600, 1200]), panel, own), "a bar on the right");
        assert!(image_fills(&image([1600, 1200], [0, 0, 1600, 1200]), panel, driver), "scaled by the driver");
        assert!(!image_fills(&image([1600, 1200], [0, 0, 1600, 1200]), panel, own), "a smaller surface nobody scales");
        assert!(image_fills(&image([1200, 1920], [0, 0, 1200, 1920]), panel, own), "a rotated panel");
    }

    #[test]
    fn windows_scales_where_it_can_so_the_drivers_own_setting_never_matters() {
        const PANEL: [i32; 2] = [1920, 1080];
        let full = windows_sys::Win32::Foundation::RECTL { left: 0, top: 0, right: PANEL[0], bottom: PANEL[1] };
        let mut live = displays();
        for (i, p) in live.paths.iter_mut().enumerate() {
            p.flags = DISPLAYCONFIG_PATH_ACTIVE | DISPLAYCONFIG_PATH_SUPPORT_VIRTUAL_MODE;
            p.targetInfo.Anonymous.Anonymous._bitfield = (i as u32 * 2 + 2) | ((i as u32 * 2 + 3) << 16);
            let (mut image, mut panel): (DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_MODE_INFO) = unsafe { (zeroed(), zeroed()) };
            image.infoType = DISPLAYCONFIG_MODE_INFO_TYPE_DESKTOP_IMAGE;
            image.Anonymous.desktopImageInfo = DISPLAYCONFIG_DESKTOP_IMAGE_INFO {
                PathSourceSize: windows_sys::Win32::Foundation::POINTL { x: PANEL[0], y: PANEL[1] }, DesktopImageRegion: full, DesktopImageClip: full,
            };
            panel.infoType = DISPLAYCONFIG_MODE_INFO_TYPE_TARGET;
            panel.Anonymous.targetMode.targetVideoSignalInfo.activeSize = DISPLAYCONFIG_2DREGION { cx: 1920, cy: 1080 };
            live.modes.extend([image, panel]);
        }
        let config = displays();
        let target = config.paths[0].targetInfo;
        let selected = config.stretch(0, [1440, 1080]).unwrap();
        let drawn = selected.drawn_by_windows(live.clone(), &target, [1440, 1080]).unwrap();
        let info = unsafe { drawn.modes[2].Anonymous.desktopImageInfo };
        let edges = |r: windows_sys::Win32::Foundation::RECTL| [r.left, r.top, r.right, r.bottom];
        assert_eq!(edges(info.DesktopImageRegion), [0, 0, 1920, 1080], "the picture still covers the panel");
        assert_eq!(edges(info.DesktopImageClip), [0, 0, 1440, 1080], "from the smaller desktop");
        assert_eq!(unsafe { drawn.modes[0].Anonymous.sourceMode.width }, 1440);
        assert_eq!(drawn.layout(), selected.layout(), "the neighbor moves along");
        assert_eq!(edges(unsafe { drawn.modes[4].Anonymous.desktopImageInfo.DesktopImageClip }), [0, 0, 1920, 1080], "the neighbor keeps its picture");
        assert_eq!(drawn.paths[0].targetInfo.scaling, DISPLAYCONFIG_SCALING_IDENTITY, "nothing left for the driver to scale");
        assert!(fills_panel(&drawn, &target));

        // bars already on screen, or a display only its driver can scale: the driver is asked instead
        let mut bars = live.clone();
        bars.modes[2].Anonymous.desktopImageInfo.DesktopImageRegion.right = 1440;
        assert!(selected.drawn_by_windows(bars, &target, [1440, 1080]).is_none());
        live.paths[0].flags = DISPLAYCONFIG_PATH_ACTIVE;
        assert!(selected.drawn_by_windows(live.clone(), &target, [1440, 1080]).is_none());
        assert!(!fills_panel(&live, &target), "a driver that says nothing about stretching");
        live.paths[0].targetInfo.scaling = DISPLAYCONFIG_SCALING_STRETCHED;
        assert!(fills_panel(&live, &target));
    }

    #[test]
    fn sizes_fit_and_are_strictly_narrower() {
        assert_eq!(presets([1920, 1080])[0], [1728, 1080]);
        assert!(presets([2560, 1440]).contains(&[1920, 1440]));
        assert!(presets([1440, 1080]).is_empty());
        assert!(presets([1920, 1200]).iter().all(|[w, h]| w * 3 == h * 4));
        assert!(presets([1080, 1920]).is_empty());
        for [w, h] in presets([1366, 768]) {
            assert!(w <= 1366 && h <= 768 && (w * 3 == h * 4 || w * 5 == h * 8));
        }
    }

    fn displays() -> Config {
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![unsafe { zeroed() }; 2];
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![unsafe { zeroed() }; 2];
        for (i, (p, m)) in paths.iter_mut().zip(&mut modes).enumerate() {
            p.sourceInfo.id = i as u32;
            p.targetInfo.id = i as u32;
            p.sourceInfo.Anonymous.modeInfoIdx = i as u32;
            m.infoType = DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE;
            m.id = i as u32;
            m.Anonymous.sourceMode.width = 1920;
            m.Anonymous.sourceMode.height = 1080;
            m.Anonymous.sourceMode.position.x = i as i32 * 1920;
            p.targetInfo.scaling = DISPLAYCONFIG_SCALING_IDENTITY;
        }
        Config { paths, modes }
    }

    #[test]
    fn stretch_only_the_game_source_and_restore_it_after_reordering() {
        let c = displays();
        let mut next = c.resized(1, [1440, 1080], DISPLAYCONFIG_SCALING_STRETCHED).unwrap();
        assert_eq!(next.size(0), Some([1920, 1080]));
        assert_eq!(next.size(1), Some([1440, 1080]));
        assert_eq!(next.paths[0].targetInfo.scaling, DISPLAYCONFIG_SCALING_IDENTITY);
        assert_eq!(next.paths[1].targetInfo.scaling, DISPLAYCONFIG_SCALING_STRETCHED);
        assert_eq!(c.size(1), Some([1920, 1080]));
        next.paths.swap(0, 1);
        let mut changed = next.resized(1, [2560, 1440], DISPLAYCONFIG_SCALING_IDENTITY).unwrap();
        changed.modes[1].Anonymous.sourceMode.position.x = 2560;
        let mut session = Session {
            before: c.layout(),
            during: next.layout(),
            target: c.paths[1].targetInfo,
            timing: unsafe { zeroed() },
            original: c.size(1).unwrap(),
            request: [1440, 1080],
            signal: Signal {
                hdr: 0,
                depth: 8,
                rate: (144, 1),
            },
        };
        assert_eq!(session.owns(&changed), Some(true));
        changed.paths[0].targetInfo.scaling = DISPLAYCONFIG_SCALING_CENTERED;
        assert_eq!(session.owns(&changed), Some(true), "the player changed the driver's scaling: still stretched, so still ours to undo");
        let picked = changed.resized(0, [1280, 720], DISPLAYCONFIG_SCALING_STRETCHED).unwrap();
        assert_eq!(session.owns(&picked), Some(false), "a size the player picked stays");
        // a driver that stretches but reports identity: accepted
        assert!(may_fill(DISPLAYCONFIG_SCALING_IDENTITY) && may_fill(DISPLAYCONFIG_SCALING_STRETCHED));
        assert!(!may_fill(DISPLAYCONFIG_SCALING_CENTERED) && !may_fill(DISPLAYCONFIG_SCALING_ASPECTRATIOCENTEREDMAX));
        let same = |_: DISPLAYCONFIG_PATH_TARGET_INFO| Some(Signal { hdr: 0, depth: 8, rate: (144, 1) });
        assert!(session.settled(&c, true, same));
        assert!(!session.settled(&next, true, same), "still stretched");
        assert!(!session.settled(&c, false, same), "timing was never confirmed");
        let mut timed = c.clone();
        session.timing.infoType = DISPLAYCONFIG_MODE_INFO_TYPE_TARGET;
        session.timing.id = 1;
        timed.modes.push(session.timing);
        timed.paths[1].targetInfo.Anonymous.modeInfoIdx = 2;
        assert!(session.settled(&timed, false, same));
        assert!(!session.settled(&timed, false, |_| Some(Signal { hdr: 2, depth: 8, rate: (144, 1) })), "HDR changed");
        timed.paths[1].targetInfo.scaling = DISPLAYCONFIG_SCALING_STRETCHED;
        assert!(session.settled(&timed, true, same), "scaling the player changed meanwhile: the desktop is back all the same");
        assert!(!session.settled(&timed, false, same), "scaling nobody confirmed");
        let mut unplugged = c.clone();
        unplugged.paths.pop();
        assert!(session.settled(&unplugged, true, same));
        changed.paths[0].targetInfo.scaling = DISPLAYCONFIG_SCALING_STRETCHED;
        session.timing.infoType = DISPLAYCONFIG_MODE_INFO_TYPE_TARGET;
        session.timing.id = 1;
        session.target.refreshRate.Numerator = 144;
        changed.modes.push(session.timing);
        changed.modes[2]
            .Anonymous
            .targetMode
            .targetVideoSignalInfo
            .activeSize
            .cx = 1600;
        assert!(!same_timing(&changed.modes[2], &session.timing));
        changed.paths[0].targetInfo.Anonymous.modeInfoIdx = 2;
        changed.paths[0].targetInfo.refreshRate.Numerator = 60;
        let rollback = session.revert(&changed, false).unwrap();
        assert!(same_timing(&rollback.modes[2], &session.timing));
        assert_eq!(rollback.paths[0].targetInfo.refreshRate.Numerator, 144);
        let restored = session.revert(&changed, true).unwrap();
        assert_eq!(restored.paths[0].targetInfo.refreshRate.Numerator, 60);
        assert_eq!(restored.size(0), Some([1920, 1080]));
        assert_eq!(restored.size(1), Some([2560, 1440]));
        assert_eq!(restored.paths[0].targetInfo.scaling, DISPLAYCONFIG_SCALING_IDENTITY);
        changed.paths[0].targetInfo.adapterId.HighPart = 4;
        assert!(session.revert(&changed, true).is_none());
        changed.paths[0].targetInfo.adapterId.HighPart = 0;
        changed.paths[1].sourceInfo = changed.paths[0].sourceInfo;
        assert!(session.revert(&changed, true).is_none());
        assert!(changed
            .resized(0, [1440, 1080], DISPLAYCONFIG_SCALING_STRETCHED)
            .is_none());
        changed.paths[1].sourceInfo.id = 42;
        changed.paths[0].sourceInfo.Anonymous.modeInfoIdx = u32::MAX;
        assert!(changed.size(0).is_none());
    }
    #[test]
    fn neighboring_displays_stay_connected_and_return_to_their_positions() {
        for (peer, expected) in [([1920, 0], [1440, 0]), ([0, 1080], [0, 900]), ([-1920, 0], [-1920, 0])] {
            let mut config = displays();
            config.move_sources(|key, pos| if key.2 == 1 { peer } else { pos });
            assert!(config.connected());
            let next = config.stretch(0, [1440, 900]).unwrap();
            assert_eq!(next.layout()[&(0, 0, 1)], expected);
            assert_eq!(next.size(1), config.size(1));
            let session = Session {
                before: config.layout(), during: next.layout(), target: config.paths[0].targetInfo,
                timing: unsafe { zeroed() }, original: [1920, 1080], request: [1440, 900],
                signal: Signal { hdr: 0, depth: 8, rate: (144, 1) },
            };
            assert_eq!(session.revert(&next, true).unwrap().layout(), config.layout());
            if peer == [1920, 0] {
                let mut moved = next.clone();
                moved.modes[1].Anonymous.sourceMode.position.y = 80;
                assert_eq!(session.revert(&moved, true).unwrap().layout()[&(0, 0, 1)], [1920, 80]);
            }
        }
        let mut left = displays();
        left.move_sources(|_, [x, y]| [x - 1920, y]);
        let next = left.stretch(0, [1440, 1080]).unwrap();
        assert_eq!(next.layout()[&(0, 0, 0)], [-1440, 0]);
        assert_eq!(next.layout()[&(0, 0, 1)], [0, 0]);
        for x in [1800, 2000] {
            let mut broken = displays();
            broken.modes[1].Anonymous.sourceMode.position.x = x;
            assert!(!broken.connected());
        }
    }

    #[test]
    fn restore_makes_room_for_a_new_or_repositioned_display() {
        let pair = displays();
        let live = pair.stretch(0, [1440, 900]).unwrap();
        let mut solo = pair.clone();
        solo.paths.truncate(1);
        solo.modes.truncate(1);
        let mut session = Session {
            before: solo.layout(), during: solo.stretch(0, [1440, 900]).unwrap().layout(),
            target: solo.paths[0].targetInfo, timing: unsafe { zeroed() },
            original: [1920, 1080], request: [1440, 900],
            signal: Signal { hdr: 0, depth: 8, rate: (144, 1) },
        };
        let restored = session.revert(&live, true).unwrap();
        assert_eq!(restored.layout(), pair.layout());
        assert_eq!(restored.size(0), Some([1920, 1080]));
        session.before = pair.layout();
        session.during = live.layout();
        let mut below = live;
        below.move_sources(|key, pos| if key.2 == 1 { [0, 900] } else { pos });
        let restored = session.revert(&below, true).unwrap();
        assert_eq!(restored.layout()[&(0, 0, 1)], [0, 1080]);
        assert_eq!(restored.size(1), pair.size(1));

        // A third display hangs off the right peer, offset across the game's old edge.
        let mut chain = pair.stretch(0, [1440, 900]).unwrap();
        chain.modes[1].Anonymous.sourceMode.width = 1200;
        chain.modes[1].Anonymous.sourceMode.height = 1200;
        let mut third = chain.modes[1];
        third.id = 2;
        third.Anonymous.sourceMode.width = 600;
        third.Anonymous.sourceMode.height = 900;
        third.Anonymous.sourceMode.position.x = 1200;
        third.Anonymous.sourceMode.position.y = 1200;
        chain.modes.push(third);
        let restored = session.revert(&chain, true).unwrap();
        assert_eq!(restored.layout()[&(0, 0, 2)], [1680, 1200]);
        assert!(restored.connected());

        // A screen hanging from an upper neighbor can overlap the expanding game display.
        let mut upper = pair.stretch(0, [1440, 900]).unwrap();
        upper.modes[1].Anonymous.sourceMode.position.x = 1200;
        upper.modes[1].Anonymous.sourceMode.position.y = -1080;
        let mut right = upper.modes[1];
        right.id = 2;
        right.Anonymous.sourceMode.width = 1280;
        right.Anonymous.sourceMode.height = 720;
        right.Anonymous.sourceMode.position.x = 1680;
        right.Anonymous.sourceMode.position.y = 0;
        upper.modes.push(right);
        assert!(upper.connected());
        let restored = session.revert(&upper, true).unwrap();
        assert_eq!(restored.size(0), Some([1920, 1080]));
        assert_eq!(restored.layout()[&(0, 0, 1)], [1200, -1080]);
        assert_eq!(restored.layout()[&(0, 0, 2)], [2160, 0]);
        assert!(restored.connected());
    }

    #[test]
    fn settings_use_the_unstretched_desktop_only_during_play() {
        let saved = Mutex::new(Some(displays()));
        let live = || displays().resized(0, [1728, 1080], DISPLAYCONFIG_SCALING_STRETCHED);
        let settings = || settings_config(&saved, live).unwrap().size(0).unwrap();
        assert_eq!(settings(), [1920, 1080]);
        assert!(presets(settings()).contains(&[1728, 1080]));
        saved.lock().unwrap().take();
        assert_eq!(settings(), [1728, 1080]);
    }

    #[test]
    fn what_the_helper_says_reaches_the_player_in_order() {
        let told = std::cell::RefCell::new(Vec::new());
        let heard = |lines: &[&str]| {
            let mut seen = Seen::default();
            told.borrow_mut().clear();
            lines.iter().for_each(|line| hear(line, &mut seen, &|step| told.borrow_mut().push(step)));
            seen
        };
        assert_eq!(heard(&[CHANGED, "[1920, 1200] to [1600, 1200]", READY, OPENED, FILLED, BACK]), Seen { changed: true, filled: true, back: true });
        assert_eq!(*told.borrow(), [Step::Ready, Step::Filled]);
        // black bars, refused by the driver, or answered No: put back before the player is told it is stretched
        assert_eq!(heard(&[CHANGED, BACK]), Seen { changed: true, filled: false, back: true });
        assert!(told.borrow().is_empty());
        assert_eq!(heard(&[CHANGED, READY]), Seen { changed: true, filled: false, back: false }, "killed: the app puts the screen back");
        assert_eq!(heard(&[]), Seen::default(), "refused before anything changed");
    }

    #[test]
    fn every_failure_says_why_and_an_asked_for_end_says_nothing() {
        let failures = [UNSUPPORTED, BORDERLESS, SIGNAL_CHANGED, FULLSCREEN, BARS, NO_GAME, OTHER_MONITOR];
        let told: std::collections::HashSet<_> = failures.iter().map(|&code| reason(Ok(code)).unwrap()).collect();
        assert_eq!(told.len(), failures.len(), "each has its own reason");
        for crash in [Ok(1), Ok(2), Ok(-1), Err(())] { assert!(reason(crash).is_some_and(|r| !told.contains(r)), "a crash is never silent"); }
        for why in told.iter().copied().chain(reason(Err(()))) { assert!(why.chars().count() <= 120, "the toast would cut the fix off: {why}"); }
        assert!(reason(Ok(0)).is_none() && reason(Ok(DECLINED)).is_none());
        assert!(told.iter().all(|r| !r.contains([';', '\u{2014}']) && !r.contains("back to normal")), "the title says that, only when it is true");
    }

    #[test]
    fn the_screen_counts_as_back_only_at_its_old_size() {
        let before = displays();
        assert!(before.same_sizes(&displays()));
        assert!(!before.same_sizes(&displays().resized(0, [1728, 1080], DISPLAYCONFIG_SCALING_STRETCHED).unwrap()));
        let mut unplugged = displays();
        unplugged.paths.remove(0);
        assert!(before.same_sizes(&unplugged), "a display that is gone has nothing to put back");
        // killed between the change and the word about it
        let small = || displays().resized(0, [1728, 1080], DISPLAYCONFIG_SCALING_STRETCHED);
        let (silent, told) = (Seen::default(), Seen { changed: true, ..Seen::default() });
        assert!(left_stretched(silent, Some(&before), small));
        assert!(!left_stretched(silent, Some(&before), || Some(displays())), "refused before anything changed");
        assert!(left_stretched(told, None, || None) && !left_stretched(Seen { back: true, ..told }, Some(&before), small));
    }

    #[test]
    fn a_stretch_waits_for_a_loading_game_and_ends_with_it() {
        const HERE: Device = [1; 32];
        let window = |size, device| Window { pid: 1, size, device };
        let (loading, full) = (window([1920, 1200], None), window([1600, 1200], Some(HERE)));
        let (gone, small, other) = (window([0; 2], None), window([1280, 720], None), window([1920, 1080], Some([2; 32])));
        let run = |steps: &[(u64, Option<&Window>)]| {
            let mut play = Play::default();
            steps.iter().find_map(|&(at, w)| play.ended(Duration::from_secs(at), w, &HERE).map(|code| (at, code)))
        };
        assert_eq!(run(&[(0, None), (60, None), (119, None)]), None, "a slow launcher");
        assert_eq!(run(&[(0, None), (120, None)]), Some((120, NO_GAME)));
        assert_eq!(run(&[(40, Some(&gone)), (50, Some(&loading)), (150, Some(&loading)), (155, Some(&full)), (4000, Some(&full))]), None, "a slow load");
        assert_eq!(run(&[(40, Some(&loading)), (160, Some(&loading))]), Some((160, BORDERLESS)));
        assert_eq!(run(&[(40, Some(&loading)), (50, None)]), Some((50, 0)), "closed while loading");
        assert_eq!(run(&[(40, Some(&other)), (54, Some(&other)), (55, Some(&other))]), Some((55, OTHER_MONITOR)));
        assert_eq!(run(&[(40, Some(&loading)), (100, Some(&other)), (101, Some(&full)), (900, Some(&full))]), None, "passing over another monitor late in a load");
        assert_eq!(run(&[(40, Some(&loading)), (100, Some(&other)), (114, Some(&other)), (115, Some(&other))]), Some((115, OTHER_MONITOR)));
        assert_eq!(run(&[(40, Some(&full)), (50, Some(&small)), (54, Some(&full)), (60, Some(&small)), (68, Some(&full))]), None, "a mode change in passing");
        assert_eq!(run(&[(40, Some(&full)), (50, Some(&small)), (55, Some(&small))]), Some((55, 0)), "windowed play");
        assert_eq!(run(&[(40, Some(&full)), (900, Some(&gone)), (901, Some(&full)), (902, None)]), Some((902, 0)), "minimized, then closed");
    }

    #[test]
    fn the_monitor_rivals_saved_is_read_the_way_windows_names_it() {
        let saved = r#"MonitorIndex=-1
MonitorID="MONITOR\\GBT2709\\{4d36e96e-e325-11ce-bfc1-08002be10318}\\0002"
ResolutionSizeX=2560"#;
        assert_eq!(saved_monitor(saved).as_deref(), Some(r"MONITOR\GBT2709\{4d36e96e-e325-11ce-bfc1-08002be10318}\0002"));
        assert_eq!(saved_monitor("ResolutionSizeX=2560"), None);
        assert_eq!(saved_monitor("MonitorID=\"\""), None, "a monitor without a name is no match");
        assert!(game_display().is_none_or(|device| device[0] == u16::from(b'\\')), "a display device name");
    }
}
