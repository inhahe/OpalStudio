//! The measuring examples' reading of the process's memory.

/// The most memory this process has had in use (its peak working set) and committed so far,
/// in bytes.
#[cfg(windows)]
pub fn peaks() -> (u64, u64) {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_non_paged: usize,
        quota_non_paged: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
    // SAFETY: `c` is a correctly sized PROCESS_MEMORY_COUNTERS, and the handle is the
    // pseudo-handle of this process.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    assert!(ok != 0, "the memory counters could not be read");
    (c.peak_working_set as u64, c.peak_pagefile as u64)
}

#[cfg(not(windows))]
pub fn peaks() -> (u64, u64) {
    (0, 0)
}
