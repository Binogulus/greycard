//! The machine's memory, for what a model or the editor's worker may
//! keep in it: what it has ([`physical`]) and what it could still give
//! ([`available`]).
//!
//! Asked of the system once per call: `sysconf` on Linux, the Mac, and
//! the other Unixes, `GlobalMemoryStatusEx` on Windows. `None` where
//! the answer is not to be had, and the caller keeps to its smallest
//! use.

/// The bytes of physical memory the machine has, or `None` when the
/// system will not say.
pub fn physical() -> Option<u64> {
    let bytes = query()?;
    (bytes > 0).then_some(bytes)
}

/// The bytes the system could give a process now without swapping:
/// `MemAvailable` on Linux, the share of physical memory
/// `kern.memorystatus_level` says is free on the Mac, `ullAvailPhys`
/// on Windows. [`physical`] where the system has no such reader or it
/// fails.
pub fn available() -> Option<u64> {
    measured_available().or_else(physical)
}

/// [`available`] as the system read it, with no stand-in: `None` where
/// it has no reader or the read failed, for a caller that must not take
/// the whole of the memory for what is free. A zero reading stays
/// `Some(0)` so [`available`] does not mistake memory exhaustion for a
/// failed read.
pub fn measured_available() -> Option<u64> {
    read_available()
}

#[cfg(test)]
thread_local! {
    static TEST_AVAILABLE: std::cell::Cell<Option<Option<u64>>> =
        const { std::cell::Cell::new(None) };
}

fn read_available() -> Option<u64> {
    #[cfg(test)]
    if let Some(answer) = TEST_AVAILABLE.with(std::cell::Cell::get) {
        return answer;
    }
    query_available()
}

#[cfg(unix)]
fn query() -> Option<u64> {
    // SAFETY: `sysconf` reads a system constant and has no
    // preconditions; a name it does not know answers -1.
    let (pages, size) = unsafe {
        (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    let pages = u64::try_from(pages).ok()?;
    let size = u64::try_from(size).ok()?;
    pages.checked_mul(size)
}

#[cfg(windows)]
fn memory_status() -> Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: the struct is plain data, zero is a valid value for each
    // field, and its length is set as the call requires before it.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `status` is a live, writable MEMORYSTATUSEX with its
    // length set.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0).then_some(status)
}

#[cfg(windows)]
fn query() -> Option<u64> {
    memory_status().map(|s| s.ullTotalPhys)
}

#[cfg(not(any(unix, windows)))]
fn query() -> Option<u64> {
    None
}

#[cfg(target_os = "linux")]
fn query_available() -> Option<u64> {
    mem_available(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// The Mac's memory pressure as the share of physical memory free, in
/// percent, read by `sysctlbyname`; the kernel keeps it for its own
/// pressure notifications.
#[cfg(target_os = "macos")]
fn query_available() -> Option<u64> {
    let mut level: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    // SAFETY: the name is a NUL-terminated string, `level` is a live
    // int and `size` its length, and nothing is written to the system.
    let failed = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_level".as_ptr(),
            (&raw mut level).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if failed != 0 || size != std::mem::size_of::<libc::c_int>() {
        return None;
    }
    let level = u64::try_from(level).ok().filter(|&l| l <= 100)?;
    Some(physical()? / 100 * level)
}

#[cfg(windows)]
fn query_available() -> Option<u64> {
    memory_status().map(|s| s.ullAvailPhys)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn query_available() -> Option<u64> {
    None
}

/// `MemAvailable` out of the text of `/proc/meminfo`, in bytes: the
/// kernel's estimate of what could be given without swapping, the
/// reclaimable caches counted in.
#[cfg(any(target_os = "linux", test))]
fn mem_available(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let mut words = line.strip_prefix("MemAvailable:")?.split_whitespace();
        let amount: u64 = words.next()?.parse().ok()?;
        match words.next() {
            Some("kB") => amount.checked_mul(1024),
            None => Some(amount),
            Some(_) => None,
        }
    })
}

#[cfg(test)]
mod tests {
    /// This machine says how much memory it has, and it is more than
    /// a gigabyte and less than a petabyte: a number read in the
    /// right unit.
    #[test]
    fn the_machine_says_how_much_memory_it_has() {
        let bytes = super::physical().expect("the system says");
        assert!(bytes > 1 << 30, "{bytes}");
        assert!(bytes < 1 << 50, "{bytes}");
    }

    /// What it could give is something, and no more than it has.
    #[test]
    fn the_machine_says_what_it_could_give() {
        let available = super::available().expect("the system says");
        let physical = super::physical().expect("the system says");
        assert!(
            available > 0 && available <= physical,
            "{available} of {physical}"
        );
    }

    /// Where the system has a reader (Linux, the Mac, Windows) what it
    /// read is what `available` says; elsewhere nothing is read and
    /// `available` stands the whole memory in for it.
    #[test]
    fn what_is_free_is_measured_or_none() {
        let measured = super::measured_available();
        if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            let read = measured.expect("the system says");
            assert!(read <= super::physical().unwrap());
        } else {
            assert_eq!(measured, None);
            assert_eq!(super::available(), super::physical());
        }
    }

    /// `MemAvailable` read in kilobytes, wherever it sits in the file,
    /// and nothing made of a file without it or a line gone wrong.
    #[test]
    fn mem_available_is_read_from_meminfo() {
        let meminfo = "MemTotal:       65536000 kB\n\
                       MemFree:         7340032 kB\n\
                       MemAvailable:   33554432 kB\n\
                       Buffers:          123456 kB\n";
        assert_eq!(super::mem_available(meminfo), Some(33_554_432 * 1024));
        assert_eq!(
            super::mem_available("MemTotal: 1 kB\nMemFree: 1 kB\n"),
            None
        );
        assert_eq!(super::mem_available("MemAvailable: lots kB\n"), None);
        assert_eq!(super::mem_available("MemAvailable: 12 MB\n"), None);
        assert_eq!(super::mem_available("MemAvailable: 4096\n"), Some(4096));
        assert_eq!(super::mem_available("MemAvailable: 0 kB\n"), Some(0));
        assert_eq!(super::mem_available("MemAvailable: 0\n"), Some(0));
        assert_eq!(super::mem_available("MemAvailableX: 1 kB\n"), None);
    }

    struct RestoreAvailable(Option<Option<u64>>);

    impl Drop for RestoreAvailable {
        fn drop(&mut self) {
            super::TEST_AVAILABLE.with(|cell| cell.set(self.0));
        }
    }

    fn with_query_available<R>(reading: Option<u64>, f: impl FnOnce() -> R) -> R {
        let prev = super::TEST_AVAILABLE.with(|cell| cell.replace(Some(reading)));
        let _restore = RestoreAvailable(prev);
        f()
    }

    /// Zero bytes free is a real reading under memory pressure, not a
    /// failed read: `measured_available` keeps `Some(0)` and `available`
    /// does not stand physical memory in for it. Only a failed read
    /// (`None`) falls back to `physical`.
    #[test]
    fn zero_available_is_preserved_and_does_not_fall_back_to_physical() {
        let physical = super::physical().expect("the system says");
        with_query_available(Some(0), || {
            assert_eq!(super::measured_available(), Some(0));
            assert_eq!(super::available(), Some(0));
        });
        with_query_available(Some(4096), || {
            assert_eq!(super::measured_available(), Some(4096));
            assert_eq!(super::available(), Some(4096));
        });
        with_query_available(None, || {
            assert_eq!(super::measured_available(), None);
            assert_eq!(super::available(), Some(physical));
        });
    }
}
