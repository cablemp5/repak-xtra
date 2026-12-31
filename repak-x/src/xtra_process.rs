//! repakxtra: the idle poll needs names, and the start time of the game only. Opening every process to build a System costs more than the check.

use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    name: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> RawHandle;
    fn Process32FirstW(snapshot: RawHandle, entry: *mut ProcessEntry) -> i32;
    fn Process32NextW(snapshot: RawHandle, entry: *mut ProcessEntry) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> RawHandle;
    fn GetProcessTimes(process: RawHandle, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
}

fn matches(name: &[u16], exe: &str) -> bool {
    name.get(exe.len()) == Some(&0)
        && name.iter().zip(exe.bytes()).all(|(&c, b)| u8::try_from(c).is_ok_and(|a| a.eq_ignore_ascii_case(&b)))
}

/// None keeps the usual process check on a failed or incomplete snapshot.
pub fn running(exe: &str) -> Option<bool> {
    let mut found = false;
    each(exe, |_| { found = true; false })?;
    Some(found)
}

/// Every running `exe` as (start in Unix seconds, process ID), 0 for a start that cannot be read. None as in `running`.
pub fn started(exe: &str) -> Option<Vec<(u64, u32)>> {
    let mut found = Vec::new();
    each(exe, |pid| { found.push((start_of(pid).unwrap_or(0), pid)); true })?;
    Some(found)
}

fn start_of(pid: u32) -> Option<u64> {
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    let (mut created, mut exited, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
    // A FILETIME is two u32 halves, low first, so a u64 holds one. The owned handle lives through the read.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() { return None }
        let _owner = OwnedHandle::from_raw_handle(process);
        if GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) == 0 { return None }
    }
    (created / 10_000_000).checked_sub(11_644_473_600)
}

/// Gives `found` the ID of each running `exe` until it answers false. None when the list failed before its end.
fn each(exe: &str, mut found: impl FnMut(u32) -> bool) -> Option<()> {
    const TH32CS_SNAPPROCESS: u32 = 2;
    const ERROR_NO_MORE_FILES: i32 = 18;
    // PROCESSENTRY32W contains only integers. The owned handle lives through the last read.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == -1isize as RawHandle { return None }
        let _owner = OwnedHandle::from_raw_handle(snapshot);
        let mut entry: ProcessEntry = std::mem::zeroed();
        entry.size = std::mem::size_of::<ProcessEntry>().try_into().ok()?;
        if Process32FirstW(snapshot, &mut entry) == 0 { return None }
        loop {
            if matches(&entry.name, exe) && !found(entry.pid) { return Some(()) }
            if Process32NextW(snapshot, &mut entry) == 0 {
                return (std::io::Error::last_os_error().raw_os_error() == Some(ERROR_NO_MORE_FILES)).then_some(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_executable_name_counts() {
        let name: Vec<_> = "Marvel-Win64-Shipping.EXE\0leftover".encode_utf16().collect();
        assert!(matches(&name, "marvel-win64-shipping.exe"));
        assert!(!matches(&name, "marvel-win64-shipping"));
        assert!(!matches(&name, "marvel-win64-shipping.exe.bak"));
        assert!(!matches(&[0x141, 0], "a"));
    }

    #[test]
    fn finds_this_process_and_reaches_the_end() {
        let path = std::env::current_exe().unwrap();
        assert_eq!(running(path.file_name().unwrap().to_str().unwrap()), Some(true));
        assert_eq!(running("no-such-repakxtra-process-42.exe"), Some(false));
        assert_eq!(started("no-such-repakxtra-process-42.exe"), Some(vec![]));
    }

    #[test]
    fn the_start_time_is_the_one_the_usual_check_reads() {
        use sysinfo::{ProcessRefreshKind, RefreshKind, System};
        let path = std::env::current_exe().unwrap();
        let me = std::process::id();
        let s = System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
        let usual = s.process(sysinfo::Pid::from_u32(me)).unwrap().start_time();
        assert!(usual > 0);
        assert!(started(path.file_name().unwrap().to_str().unwrap()).unwrap().contains(&(usual, me)));
    }
}
