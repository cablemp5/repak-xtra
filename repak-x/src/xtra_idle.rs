//! repakxtra: the game's lists kept in memory go when the game starts and after ten minutes without use, never while something holds one. The next use reads them again
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Drops what a module keeps and nobody holds. True when something is still held, so it is asked again.
type Release = fn() -> bool;

static LISTS: Timer = Timer::new(Duration::from_secs(600), Duration::from_secs(60), &[
    crate::xtra_preview_read::release, // before the index it holds
    crate::xtra_iostore_read::release,
    crate::xtra_broken::release,
    crate::xtra_soundmerge::release,
]);

/// Makes or hands out a kept list: its ten minutes start when it is there. A game that started while it was made found nothing to let go.
pub(crate) fn keep<T>(list: impl FnOnce() -> T) -> T {
    LISTS.keep(list)
}

/// The game needs the memory now.
pub(crate) fn game_started() {
    // the updater's first, since it holds the lists
    crate::xtra_vfx_engine::release();
    let_go();
}

/// Lets the lists go now, those still held a minute after.
pub(crate) fn let_go() {
    LISTS.now();
    crate::xtra_uat_cli::reset_idle();
}

struct Timer {
    /// when the lists go. None: nothing is kept, and no thread waits
    due: Mutex<Option<Instant>>,
    sooner: Condvar,
    idle: Duration,
    again: Duration,
    kept: &'static [Release],
}

impl Timer {
    const fn new(idle: Duration, again: Duration, kept: &'static [Release]) -> Timer {
        Timer { due: Mutex::new(None), sooner: Condvar::new(), idle, again, kept }
    }

    fn due(&self) -> MutexGuard<'_, Option<Instant>> {
        self.due.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn used(&'static self) {
        if self.due().replace(Instant::now() + self.idle).is_none() {
            std::thread::spawn(|| self.wait());
        }
    }

    fn keep<T>(&'static self, list: impl FnOnce() -> T) -> T {
        self.used();
        let list = list();
        self.used();
        list
    }

    fn now(&self) {
        if let Some(due) = self.due().as_mut() {
            *due = Instant::now();
            self.sooner.notify_all();
        }
    }

    fn wait(&self) {
        loop {
            let mut due = self.due();
            while let Some(left) = due.map(|d| d.saturating_duration_since(Instant::now())).filter(|left| !left.is_zero()) {
                due = self.sooner.wait_timeout(due, left).unwrap_or_else(|e| e.into_inner()).0;
            }
            let asked = *due;
            drop(due);
            let held = self.kept.iter().fold(false, |held, release| release() | held);
            let mut due = self.due();
            if *due != asked {
                continue; // used meanwhile
            }
            if !held {
                *due = None;
                return;
            }
            *due = Some(Instant::now() + self.again);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    static LIST: Mutex<Option<Arc<u8>>> = Mutex::new(None);
    fn release() -> bool {
        let mut list = LIST.lock().unwrap();
        let held = list.as_ref().is_some_and(|l| Arc::strong_count(l) > 1);
        if !held { *list = None }
        held
    }
    fn until(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < end, "{what}");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_kept_list_goes_when_the_game_starts_but_never_while_it_is_held() {
        static T: Timer = Timer::new(Duration::from_secs(600), Duration::from_millis(5), &[release]);
        T.now();
        assert!(T.due().is_none(), "nothing kept: nothing waits");
        let list = Arc::new(1);
        *LIST.lock().unwrap() = Some(list.clone());
        T.used();
        let first = T.due().unwrap();
        T.used();
        assert!(T.due().unwrap() >= first, "a use starts the time again");
        T.now();
        until("a held list is asked for again", || T.due().is_some_and(|d| d < first && d > Instant::now() - Duration::from_secs(1)));
        assert!(LIST.lock().unwrap().is_some(), "held: kept");
        drop(list);
        until("let go: it goes, and the thread ends", || T.due().is_none());
        assert!(LIST.lock().unwrap().is_none());
        // the next use keeps one again, and time alone lets it go
        static SOON: Timer = Timer::new(Duration::from_millis(5), Duration::from_millis(5), &[release]);
        *LIST.lock().unwrap() = Some(Arc::new(2));
        SOON.used();
        until("unused: it goes by itself", || SOON.due().is_none());
        assert!(LIST.lock().unwrap().is_none());
    }

    #[test]
    fn a_list_made_while_the_game_starts_still_goes() {
        static MADE: Mutex<Option<u8>> = Mutex::new(None);
        static T: Timer = Timer::new(Duration::from_secs(600), Duration::from_millis(5), &[|| { *MADE.lock().unwrap() = None; false }]);
        T.keep(|| {
            T.now();
            until("nothing there yet: the wait ends", || T.due().is_none());
            *MADE.lock().unwrap() = Some(1);
        });
        assert!(T.due().is_some(), "the list is there and nothing waits to let it go");
        T.now();
        until("let go", || T.due().is_none());
        assert!(MADE.lock().unwrap().is_none());
    }

    /// This process's own memory in MB.
    #[cfg(windows)]
    fn memory() -> usize {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn K32GetProcessMemoryInfo(process: *mut std::ffi::c_void, out: *mut usize, size: u32) -> i32;
        }
        // PROCESS_MEMORY_COUNTERS_EX on 64 bit: 10 words, the last the private bytes
        let mut out = [0usize; 10];
        // SAFETY: the buffer is as long as the size says
        assert!(unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), out.as_mut_ptr(), 80) } != 0);
        out[9] >> 20
    }

    /// REPAKXTRA_PAKS is the game's Paks folder, read only.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs the game"]
    fn the_games_lists_give_their_memory_back_and_read_the_same_again() {
        use crate::xtra_iostore_read::Index;
        let Some(paks) = std::env::var_os("REPAKXTRA_PAKS").map(std::path::PathBuf::from) else { return };
        let key = crate::xtra_iostore_read::aes_key();
        let read = || {
            let at = Instant::now();
            let index = Index::game(&paks, &key).unwrap();
            let stock = Index::stock(&paks, &key).is_ok();
            let assets = crate::xtra_broken::game_assets(&paks).is_some();
            eprintln!("read in {:.2} s", at.elapsed().as_secs_f32());
            (index, stock, assets)
        };
        let empty = memory();
        let (index, stock, assets) = read();
        let full = memory();
        game_started();
        until("asked while held", || LISTS.due().is_some_and(|d| d > Instant::now() && d < Instant::now() + Duration::from_secs(61)));
        assert!(Arc::ptr_eq(&index, &Index::game(&paks, &key).unwrap()), "held: the same one");
        drop(index);
        game_started();
        until("let go", || LISTS.due().is_none());
        eprintln!("before {empty} MB, with the lists {full} MB, let go {} MB", memory());
        assert_eq!((stock, assets), { let (_, stock, assets) = read(); (stock, assets) });
    }
}
