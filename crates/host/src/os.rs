//! What differs between the systems this program serves on (Linux, a Mac, Windows): how a job's process is started
//! apart from the service, ended and told ended; the room on a disk; a sparse file; this program started again.
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use crate::faults::Step;

/// The person's home folder: HOME (on Windows, USERPROFILE where HOME is not set).
pub fn home() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    #[cfg(windows)]
    return var("HOME").or_else(|| var("USERPROFILE"));
    #[cfg(not(windows))]
    var("HOME")
}

/// `p` made one that runs (on Windows any file does).
pub fn executable(p: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)) }
    #[cfg(windows)]
    { let _ = p; Ok(()) }
}

/// Started apart from this process, so it outlives it (an update, a restart) and is ended whole: in a process group of
/// its own; on Windows, out of any job object this one is in (the Task Scheduler's), where that is allowed, with no
/// window of its own.
pub fn spawn_apart(command: &mut Command) -> std::io::Result<Child> {
    #[cfg(unix)]
    { use std::os::unix::process::CommandExt; command.process_group(0).spawn() }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).spawn()
            // (A job object that lets none break away: started in it.)
            .or_else(|_| command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW).spawn())
    }
}

/// Whether a child of this process has ended (not waited for: its id stays its own, so ending its group later ends no
/// other process's).
pub fn exited(child: &Child) -> bool {
    #[cfg(unix)]
    {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: waitid(2) on this process's child, not reaping it; nothing said of it while it runs (its id stays 0).
        unsafe { libc::waitid(libc::P_PID, child.id() as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT); info.si_pid() != 0 }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: a wait of no time on the child's own handle, open while `child` is.
        unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(child.as_raw_handle(), 0) == windows_sys::Win32::Foundation::WAIT_OBJECT_0 }
    }
}

/// Ends a job's process and what it started: its process group; on Windows the process, whose job object ends its VM
/// with it (see `vm::run`).
pub fn end(pid: i32) {
    #[cfg(unix)]
    // SAFETY: a signal to the job's own process group.
    unsafe { libc::kill(-pid, libc::SIGKILL); }
    #[cfg(windows)]
    // SAFETY: a handle opened to end the process, closed after.
    unsafe {
        use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid as u32);
        if !h.is_null() { TerminateProcess(h, 1); windows_sys::Win32::Foundation::CloseHandle(h); }
    }
}

/// A process this one started before it was updated in place, ended: waited for, so it leaves nothing behind (on
/// Windows nothing is left).
pub fn reap(pid: i32) {
    #[cfg(unix)]
    // SAFETY: waitpid(2) without waiting.
    unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG); }
    #[cfg(windows)]
    let _ = pid;
}

/// The room free on the disk a path is on, in GB.
pub fn free_gb(at: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        // (A path with a NUL in it is none: statvfs then fails.)
        let at = std::ffi::CString::new(at.as_os_str().as_encoded_bytes()).unwrap_or_default();
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: statvfs(3) with a NUL-ended path and a structure to fill.
        (unsafe { libc::statvfs(at.as_ptr(), &mut s) } == 0).then(|| (s.f_bavail as u64 * s.f_frsize as u64) >> 30)
    }
    #[cfg(windows)]
    {
        let mut free = 0u64;
        // SAFETY: a NUL-ended wide path and one number to fill.
        (unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide(at).as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } != 0).then_some(free >> 30)
    }
}

/// What a file takes on its disk, in bytes (less than its length where it is sparse).
pub fn on_disk(path: &Path, meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    { let _ = path; std::os::unix::fs::MetadataExt::blocks(meta) * 512 }
    #[cfg(windows)]
    {
        let mut high = 0u32;
        // SAFETY: a NUL-ended wide path and the high half to fill.
        let low = unsafe { windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW(wide(path).as_ptr(), &mut high) };
        if low == u32::MAX && std::io::Error::last_os_error().raw_os_error() != Some(0) { return meta.len() }
        (u64::from(high) << 32) | u64::from(low)
    }
}

/// A new file this long, sparse (what is not written takes no room: so on Linux and a Mac already; on Windows, marked so
/// before its length is set).
pub fn sparse(path: &Path, len: u64) -> std::io::Result<std::fs::File> {
    let f = std::fs::File::create(path).step()?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        let mut n = 0u32;
        // SAFETY: FSCTL_SET_SPARSE on an open file, with no buffers.
        let ok = unsafe { windows_sys::Win32::System::IO::DeviceIoControl(f.as_raw_handle(), windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut n, std::ptr::null_mut()) };
        if ok == 0 { return Err(std::io::Error::last_os_error()) }
    }
    f.set_len(len).step()?;
    Ok(f)
}

/// This program started again in this process's place, with the same arguments (an update): on Linux and a Mac in
/// this very process (exec); on Windows a new process, apart, this one then ending (the new one waits for this one's
/// hold on its folder: see `serve`). Returns only when it could not be.
pub fn again(exe: &Path) -> std::io::Error {
    #[cfg(unix)]
    { use std::os::unix::process::CommandExt; Command::new(exe).args(std::env::args_os().skip(1)).exec() }
    #[cfg(windows)]
    match spawn_apart(Command::new(exe).args(std::env::args_os().skip(1))) {
        Ok(_) => std::process::exit(0),
        Err(e) => e,
    }
}

/// A folder only this user may open (0700 on Unix, from when it is made; one there before is made so).
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)] std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir).step()?;
    #[cfg(unix)] std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).step()?;
    Ok(())
}

/// A file only this user may read (0600 on Unix, from when it is made), written anew.
pub fn private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)] std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path).and_then(|mut f| std::io::Write::write_all(&mut f, bytes)).step()
}

/// This program's output and errors written to the end of `log` from now on (a service's, on Windows: Task Scheduler
/// keeps none). Left as they are when it cannot be opened.
#[cfg(windows)]
pub fn log_to(log: &Path) {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(log) else { return };
    let h = f.into_raw_handle();
    // SAFETY: the file's handle, kept open for the process's life, made its output and errors.
    unsafe { SetStdHandle(STD_OUTPUT_HANDLE, h); SetStdHandle(STD_ERROR_HANDLE, h); }
}

/// The computer's memory in MB.
#[cfg(windows)]
pub fn memory_mb() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a structure of its size to fill.
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut m) != 0).then_some(m.ullTotalPhys >> 20)
    }
}

/// A path as Windows' wide functions take it: UTF-16, NUL-ended.
#[cfg(windows)]
pub fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}
