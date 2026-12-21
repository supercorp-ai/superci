//! SuperCI for Windows' native library: one call in, one answer out, both UTF-8 JSON (see `superci_app_model::api`).
//! `superci_call` answers; what it answers is freed with `superci_free`. Calls may come from any thread, at once.
use std::ffi::{c_char, CStr, CString};
use std::sync::OnceLock;
use superci_app_model::api::App;
use superci_app_model::Resources;

static APP: OnceLock<App> = OnceLock::new();

/// This computer's CPUs and memory (GB).
fn machine() -> Resources {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
    Resources { cpus, memory_gb: (memory_bytes() >> 30) as u32 }
}

#[cfg(windows)]
fn memory_bytes() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a zeroed MEMORYSTATUSEX with its length set, as GlobalMemoryStatusEx asks.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 { 0 } else { m.ullTotalPhys }
}
#[cfg(not(windows))]
fn memory_bytes() -> u64 { 0 }

fn app() -> &'static App {
    APP.get_or_init(|| {
        let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(std::path::Path::to_path_buf)).unwrap_or_default();
        let computer = std::env::var("COMPUTERNAME").unwrap_or_default();
        App::windows(|k| std::env::var(k).ok(), &dir, &computer, machine(), env!("CARGO_PKG_VERSION"))
    })
}

/// Answers one call: `request`, a NUL-ended UTF-8 JSON object. The answer is the caller's, freed with `superci_free`.
///
/// # Safety
/// `request` is null or points to a NUL-ended string that lives through the call.
#[no_mangle]
pub unsafe extern "C" fn superci_call(request: *const c_char) -> *mut c_char {
    let asked = if request.is_null() { String::new() } else { unsafe { CStr::from_ptr(request) }.to_string_lossy().into_owned() };
    let answer = app().call(&asked);
    CString::new(answer).unwrap_or_else(|_| CString::from(c"{\"error\":\"an answer with a NUL\"}")).into_raw()
}

/// Frees an answer of `superci_call`.
///
/// # Safety
/// `answer` is null or one `superci_call` gave, freed once.
#[no_mangle]
pub unsafe extern "C" fn superci_free(answer: *mut c_char) {
    if !answer.is_null() { drop(unsafe { CString::from_raw(answer) }) }
}
