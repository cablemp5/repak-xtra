//! Temporary mode changes belong to a separate process so the app can exit at any point.
use std::{
    io::{Read, Write},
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
use windows_sys::Win32::{Devices::Display::*, Foundation::HWND, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

type Device = [u16; 32];
type Size = [u32; 2];
const GUARD: &str = "--repakxtra-display-guard";
static LAUNCH: AtomicU64 = AtomicU64::new(0);
static DISPLAY: Mutex<()> = Mutex::new(());
static BEFORE_STRETCH: Mutex<Option<Config>> = Mutex::new(None);
const TIMEOUT: Duration = Duration::from_secs(15);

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
        unsafe {
            let (mut n, mut m) = (0, 0);
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut m) != 0 {
                return None;
            }
            let mut paths = vec![zeroed(); n as usize];
            let mut modes = vec![zeroed(); m as usize];
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut n,
                paths.as_mut_ptr(),
                &mut m,
                modes.as_mut_ptr(),
                null_mut(),
            ) != 0
            {
                return None;
            }
            paths.truncate(n as usize);
            modes.truncate(m as usize);
            Some(Self { paths, modes })
        }
    }

    fn submit(&self, action: u32) -> bool {
        unsafe {
            SetDisplayConfig(
                self.paths.len() as u32,
                self.paths.as_ptr(),
                self.modes.len() as u32,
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

    fn find(&self, device: &Device) -> Option<usize> {
        self.paths.iter().position(|p| unsafe {
            let mut name: DISPLAYCONFIG_SOURCE_DEVICE_NAME = zeroed();
            name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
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
                        .resized(i, size, DISPLAYCONFIG_SCALING_STRETCHED)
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

struct Window {
    pid: u32,
    area: i64,
    device: Option<Device>,
}
impl Window {
    fn still_on(&self, device: Device) -> bool {
        // A minimized game has no visible client area.
        self.area == 0 || self.device == Some(device)
    }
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
            let area = i64::from(r.right) * i64::from(r.bottom);
            let mut info: MONITORINFOEXW = zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if area > found.area
                && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL), &mut info.monitorInfo) != 0
                && ClientToScreen(hwnd, &mut origin) != 0
            {
                found.area = area;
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
        area: 0,
        device: None,
    };
    unsafe {
        EnumWindows(Some(visit), &mut w as *mut Window as isize);
    }
    w
}

fn monitor(pid: u32) -> Option<Device> {
    game_window(pid).device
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
            size: size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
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

struct Session {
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

    fn matches(&self, size: Size, scaling: DISPLAYCONFIG_SCALING, check_signal: bool) -> Option<bool> {
        let config = Config::read()?;
        let i = self.index(&config)?;
        let t = config.paths[i].targetInfo;
        Some(
            config.size(i)? == size
                && t.scaling == scaling
                && (!check_signal
                    || (same_timing(&self.timing, &config.modes[config.target_index(i)?])
                        && signal(t)? == self.signal)),
        )
    }

    fn revert(&self, config: &Config, verified: bool) -> Option<Config> {
        // Rebuild from the live layout so a hotplug or a user change elsewhere survives.
        let i = self.index(config)?;
        let mut next = config.resized(i, self.original, self.target.scaling)?;
        if !verified {
            next.modes[config.target_index(i)?] = self.timing;
            next.paths[i].targetInfo.refreshRate = self.target.refreshRate;
        }
        Some(next)
    }

    fn owns(&self, config: &Config) -> Option<bool> {
        let i = self.index(config)?;
        Some(config.size(i)? == self.request && config.paths[i].targetInfo.scaling == DISPLAYCONFIG_SCALING_STRETCHED)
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
                    state.header.size = size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>() as u32;
                    state.header.adapterId = t.adapterId;
                    state.header.id = t.id;
                    state.Anonymous.value = u32::from(self.signal.hdr != 0);
                    if DisplayConfigSetDeviceInfo(&state.header) != 0 {
                        return Some(false);
                    }
                }
            }
        }
        self.matches(self.original, self.target.scaling, !verified)
    }
}

struct Restore {
    session: Session,
    verified: bool,
}

impl Drop for Restore {
    fn drop(&mut self) {
        if self.session.restore(self.verified) != Some(true) {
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
    let text:Vec<_>=format!("Keep {w} × {h} on the Rivals monitor for this session? Your desktop also stretches. Choose Yes within 15 seconds or the previous resolution will return.\0").encode_utf16().collect();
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

fn keep(confirmed: bool, elapsed: Duration, alive: bool) -> bool {
    alive && (confirmed || elapsed < TIMEOUT)
}

const UNSUPPORTED: i32 = 3;
const BORDERLESS: i32 = 4;
const SIGNAL_CHANGED: i32 = 5;

fn guard(request: Size, pid: u32) -> Option<i32> {
    crate::xtra_capture::per_monitor_dpi();
    let (tx, rx) = std::sync::mpsc::channel();
    let closed = tx.clone();
    thread::spawn(move || {
        let _ = std::io::stdin().read_exact(&mut [0]);
        let _ = closed.send(false);
    });
    if crate::game_start_info()?.1 != pid {
        return None;
    }
    let device = monitor(pid)?;
    let config = Config::read()?;
    let i = config.find(&device)?;
    let Some(original) = config.size(i) else { return Some(UNSUPPORTED) };
    let target = config.paths[i].targetInfo;
    let timing = config.modes[config.target_index(i)?];
    let signal = signal(target)?;
    let Some(request) = select(original, request, |size| {
        config
            .resized(i, size, DISPLAYCONFIG_SCALING_STRETCHED)
            .is_some_and(|c| c.submit(SDC_VALIDATE))
    }) else { return Some(UNSUPPORTED) };
    let selected = config.resized(i, request, DISPLAYCONFIG_SCALING_STRETCHED)?;
    if rx.try_recv().is_ok() || monitor(pid) != Some(device) {
        return None;
    }
    if !selected.submit(SDC_APPLY) {
        return Some(UNSUPPORTED);
    }
    let mut restore = Restore {
        session: Session {
            target,
            timing,
            original,
            request,
            signal,
        },
        verified: false,
    };
    let applied = Instant::now();
    if !restore
        .session
        .matches(request, DISPLAYCONFIG_SCALING_STRETCHED, true)?
    {
        return Some(SIGNAL_CHANGED);
    }
    restore.verified = true;
    // Borderless Rivals must follow the new desktop size before we offer to keep it.
    while monitor(pid) != Some(device) {
        if applied.elapsed() >= Duration::from_secs(4) || rx.recv_timeout(Duration::from_millis(100)).is_ok() {
            return Some(BORDERLESS);
        }
    }
    let start = Instant::now();
    thread::spawn(move || {
        let _ = tx.send(ask(request));
    });
    let mut confirmed = false;
    loop {
        if !keep(
            confirmed,
            start.elapsed(),
            crate::game_start_info().is_some_and(|p| p.1 == pid) && game_window(pid).still_on(device),
        ) {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(if confirmed { 1500 } else { 250 })) {
            Ok(true) if start.elapsed() < TIMEOUT => confirmed = true,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            _ => break,
        }
    }
    Some(0)
}

pub fn helper() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(GUARD)) {
        return false;
    }
    let mut bytes = [0; 12];
    if std::io::stdin().read_exact(&mut bytes).is_ok() {
        let number = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        std::process::exit(guard([number(0), number(4)], number(8)).unwrap_or(2));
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
    let id = LAUNCH.fetch_add(1, Ordering::AcqRel) + 1;
    request
        .filter(|_| crate::game_start_info().is_none())
        .map(|size| (id, size))
}

fn wait_for_pid(id: u64, mut poll: impl FnMut() -> (Duration, Option<u32>), mut pause: impl FnMut()) -> Option<u32> {
    while LAUNCH.load(Ordering::Acquire) == id {
        let (elapsed, pid) = poll();
        if elapsed >= Duration::from_secs(90) { return None; }
        if pid.is_some() { return pid; }
        pause();
    }
    None
}

pub fn launch(app: tauri::AppHandle, (id, request): (u64, Size), pid: Option<u32>) {
    thread::spawn(move || {
        use tauri::Emitter;
        crate::xtra_capture::per_monitor_dpi();
        if LAUNCH.load(Ordering::Acquire) != id { return; }
        let pid = pid.or_else(|| {
            // The launch record has already been restored. Slow launchers get a separate, cancellable wait.
            let start = Instant::now();
            let _ = app.emit("stretch-wait", (id, true));
            let found = wait_for_pid(id, || (start.elapsed(), crate::game_start_info().map(|p| p.1)),
                || thread::park_timeout(Duration::from_millis(500)));
            let _ = app.emit("stretch-wait", (id, false));
            found
        });
        let Some(pid) = pid else {
            if LAUNCH.load(Ordering::Acquire) == id {
                let _ = app.emit("stretch-unavailable", "Rivals didn’t start within two minutes. Launch again to use stretch.");
            }
            return;
        };
        // Let the previous helper finish restoring before the new one snapshots the display.
        let _display = DISPLAY.lock().unwrap_or_else(|e| e.into_inner());
        let result = watch(id, request, pid);
        BEFORE_STRETCH.lock().unwrap_or_else(|e| e.into_inner()).take();
        let reason = match result {
            Ok(0) => return,
            Ok(UNSUPPORTED) => "The monitor running Rivals doesn’t support this stretch. Try a different ratio or an unmirrored display.",
            Ok(BORDERLESS) => "Rivals didn’t fill the game monitor. Set the game to Borderless and launch again.",
            Ok(SIGNAL_CHANGED) => "The display driver changed scaling, timing, or color settings. Try a different resolution.",
            _ => "Windows couldn’t verify the game display. Check your display settings before retrying.",
        };
        if LAUNCH.load(Ordering::Acquire) == id {
            let _ = app.emit("stretch-unavailable", reason);
        }
    });
}

fn watch(id: u64, [w, h]: Size, pid: u32) -> Result<i32, ()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(90) && LAUNCH.load(Ordering::Acquire) == id {
        if crate::game_start_info().is_none_or(|p| p.1 != pid) {
            return Ok(0);
        }
        if monitor(pid).is_some() {
            *BEFORE_STRETCH.lock().unwrap_or_else(|e| e.into_inner()) = Config::read();
            let mut child = crate::hidden_command(std::env::current_exe().map_err(|_| ())?)
                .arg(GUARD)
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|_| ())?;
            let mut pipe = child.stdin.take().ok_or(())?;
            for value in [w, h, pid] {
                pipe.write_all(&value.to_le_bytes()).map_err(|_| ())?;
            }
            while LAUNCH.load(Ordering::Acquire) == id {
                if let Some(status) = child.try_wait().map_err(|_| ())? {
                    return status.code().ok_or(());
                }
                thread::park_timeout(Duration::from_millis(250));
            }
            drop(pipe);
            child.wait().map_err(|_| ())?;
            return Ok(0);
        }
        thread::park_timeout(Duration::from_millis(500));
    }
    if LAUNCH.load(Ordering::Acquire) == id { Ok(BORDERLESS) } else { Err(()) }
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
        assert_eq!(prepare(None), None);
        assert_ne!(LAUNCH.load(Ordering::Acquire), cancelled);
        assert!(watch(prior, [16, 10], 0).is_err());
        let id = LAUNCH.load(Ordering::Acquire);
        cancel_stretch(Some(prior));
        let mut seen = 0;
        let slow = wait_for_pid(id, || {
            seen += 1;
            (Duration::from_secs(seen*20), (seen==3).then_some(123))
        }, || {});
        assert_eq!(slow, Some(123));
        assert_eq!(wait_for_pid(id, || (Duration::from_secs(90),None), || panic!()),None);
        assert_eq!(wait_for_pid(id, || (Duration::ZERO,None), || cancel_stretch(Some(id))),None);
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
        let mut session = Session {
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
        assert_eq!(session.owns(&changed), Some(false));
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
    fn windowed_play_ends_stretch_but_minimizing_does_not() {
        let mut window = Window { pid: 1, area: 0, device: None };
        assert!(window.still_on([1; 32]));
        window.area = 1280 * 720;
        assert!(!window.still_on([1; 32]));
        window.device = Some([1; 32]);
        assert!(window.still_on([1; 32]));
        assert!(!window.still_on([2; 32]));
    }

    #[test]
    fn confirmation_never_outlives_the_game() {
        assert!(keep(false, Duration::from_secs(14), true));
        assert!(!keep(false, TIMEOUT, true));
        assert!(keep(true, TIMEOUT, true));
        assert!(!keep(true, TIMEOUT, false));
    }
}
