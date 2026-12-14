pub fn light_by_default() -> bool {
    memory().is_none_or(|(total, _)| total <= 4 * 1024 * 1024 * 1024)
}

pub fn exports_allowed(estimated: u64) -> bool {
    memory().is_none_or(|(_, available)| available >= estimated)
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn memory() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // The structure is initialized, correctly sized, and exclusively borrowed for this call.
    let success = unsafe { GlobalMemoryStatusEx(&mut status) };
    (success != 0).then_some((status.ullTotalPhys, status.ullAvailPhys))
}

#[cfg(not(windows))]
fn memory() -> Option<(u64, u64)> {
    None
}
