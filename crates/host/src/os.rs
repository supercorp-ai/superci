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

/// `new` put in the place of a program that may run now. (On Windows the file of a running program cannot be replaced,
/// only renamed: it is, and goes once nothing runs on it, see `replaced_programs_gone`.)
pub fn put_program(new: &Path, at: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if at.exists() {
        let was = at.with_extension(format!("{REPLACED}{}", std::process::id()));
        std::fs::rename(at, &was)?;
        return std::fs::rename(new, at).inspect_err(|_| { let _ = std::fs::rename(&was, at); })
    }
    std::fs::rename(new, at)
}
#[cfg(windows)]
const REPLACED: &str = "replaced-";

/// What `put_program` renamed to make room for the program at `at`, taken away where nothing runs on it any more.
#[cfg(windows)]
pub fn replaced_programs_gone(at: &Path) {
    for e in at.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        if e.path().extension().is_some_and(|x| x.to_string_lossy().starts_with(REPLACED)) { let _ = std::fs::remove_file(e.path()); }
    }
}

/// The columns and rows of this process's terminal, where it has one.
pub fn screen() -> Option<(u16, u16)> {
    #[cfg(unix)]
    {
        let mut s: libc::winsize = unsafe { std::mem::zeroed() };
        // SAFETY: a size of this function's own.
        (unsafe { libc::ioctl(1, libc::TIOCGWINSZ as _, &mut s) } == 0).then_some((s.ws_col, s.ws_row)).filter(|s| s.0 > 0)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{GetConsoleScreenBufferInfo, GetStdHandle, CONSOLE_SCREEN_BUFFER_INFO, STD_OUTPUT_HANDLE};
        let mut s: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        (unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut s) } != 0).then(|| ((s.srWindow.Right - s.srWindow.Left + 1) as u16, (s.srWindow.Bottom - s.srWindow.Top + 1) as u16))
    }
}

/// This process's terminal as it was, put back when this goes.
pub struct Raw {
    #[cfg(unix)]
    was: Option<libc::termios>,
    #[cfg(windows)]
    was: [Option<u32>; 2],
}

/// Has each key come here as it is pressed, and nothing of it shown by the terminal itself.
pub fn raw() -> Raw {
    #[cfg(unix)]
    {
        let mut t: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: settings of this function's own, read from and given to its own terminal.
        if unsafe { libc::tcgetattr(0, &mut t) } != 0 { return Raw { was: None } }
        let was = t;
        unsafe { libc::cfmakeraw(&mut t); libc::tcsetattr(0, libc::TCSANOW, &t); }
        Raw { was: Some(was) }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::*;
        let set = |which, to: &dyn Fn(u32) -> u32| {
            let (h, mut was) = (unsafe { GetStdHandle(which) }, 0);
            // SAFETY: this process's own console.
            (unsafe { GetConsoleMode(h, &mut was) } != 0).then(|| { unsafe { SetConsoleMode(h, to(was)); } was })
        };
        Raw { was: [
            set(STD_INPUT_HANDLE, &|m| (m & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT)) | ENABLE_VIRTUAL_TERMINAL_INPUT),
            set(STD_OUTPUT_HANDLE, &|m| m | ENABLE_VIRTUAL_TERMINAL_PROCESSING | ENABLE_PROCESSED_OUTPUT),
        ] }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(t) = &self.was { unsafe { libc::tcsetattr(0, libc::TCSANOW, t); } }
        #[cfg(windows)]
        for (which, was) in [windows_sys::Win32::System::Console::STD_INPUT_HANDLE, windows_sys::Win32::System::Console::STD_OUTPUT_HANDLE].into_iter().zip(self.was) {
            if let Some(m) = was { unsafe { windows_sys::Win32::System::Console::SetConsoleMode(windows_sys::Win32::System::Console::GetStdHandle(which), m); } }
        }
    }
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

/// Where a file's bytes are on its disk, each part with its length: a Mac's copies share what both hold, so what they
/// take together is what these cover together. None where its disk does not say.
#[cfg(target_os = "macos")]
pub fn parts(path: &Path) -> Option<Vec<(u64, u64)>> {
    use std::os::fd::AsRawFd;
    /// `struct log2phys` (sys/fcntl.h), packed as there.
    #[repr(C, packed(4))]
    struct Place { flags: u32, long: i64, at: i64 }
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len() as i64;
    let (mut all, mut at) = (vec![], 0i64);
    while at < len {
        // SAFETY: an open file's descriptor, and room for what is answered.
        let (from, to) = unsafe { let from = libc::lseek(f.as_raw_fd(), at, libc::SEEK_DATA); (from, if from < 0 { -1 } else { libc::lseek(f.as_raw_fd(), from, libc::SEEK_HOLE) }) };
        // (Nothing written from here on.)
        if from < 0 { break }
        let to = if to < 0 { len } else { to };
        at = from;
        while at < to {
            let mut p = Place { flags: 0, long: to - at, at };
            if unsafe { libc::fcntl(f.as_raw_fd(), libc::F_LOG2PHYS_EXT, &raw mut p) } < 0 || p.long <= 0 { return None }
            all.push((p.at as u64, p.long as u64));
            at += p.long;
        }
    }
    Some(all)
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

/// A copy of a sparse file, as sparse as it is, taken at once where the disk can share what both hold (APFS, Btrfs,
/// XFS); else its written parts are copied. Never half there: put in place whole.
pub fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    let part = to.with_extension("copy");
    let _ = std::fs::remove_file(&part);
    #[cfg(target_os = "macos")]
    {
        let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap_or_default();
        // SAFETY: two NUL-ended paths.
        if unsafe { libc::clonefile(c(from).as_ptr(), c(&part).as_ptr(), 0) } == 0 { return std::fs::rename(&part, to) }
    }
    let source = std::fs::File::open(from).step()?;
    let len = source.metadata().step()?.len();
    let target = sparse(&part, len).step()?;
    // (On Linux by the system itself, which shares them where the disk can.)
    let copied = written(&source, len).and_then(|parts| parts.into_iter().try_for_each(|(at, n)| copy_part(&source, &target, at, n)));
    drop(target);
    copied.and_then(|()| std::fs::rename(&part, to)).inspect_err(|_| { let _ = std::fs::remove_file(&part); })
}

/// The parts of a sparse file that were written: where each begins, and how long it is.
fn written(f: &std::fs::File, len: u64) -> std::io::Result<Vec<(u64, u64)>> {
    let mut parts = vec![];
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: lseek(2) on an open file.
        let seek = |at: u64, how| match unsafe { libc::lseek(f.as_raw_fd(), at as libc::off_t, how) } { -1 => Err(std::io::Error::last_os_error()), n => Ok(n as u64) };
        let mut at = 0;
        while at < len {
            // (No more of it: "no such device or address".)
            let begins = match seek(at, libc::SEEK_DATA).step() { Ok(b) => b, Err(e) if e.raw_os_error() == Some(libc::ENXIO) => break, Err(e) => return Err(e) };
            let ends = seek(begins, libc::SEEK_HOLE).step()?;
            parts.push((begins, ends - begins));
            at = ends;
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Ioctl::{FILE_ALLOCATED_RANGE_BUFFER as Range, FSCTL_QUERY_ALLOCATED_RANGES};
        let mut at = 0;
        while at < len {
            let asked = Range { FileOffset: at as i64, Length: (len - at) as i64 };
            let mut got = [Range { FileOffset: 0, Length: 0 }; 256];
            let (mut n, size) = (0u32, std::mem::size_of::<Range>() as u32);
            // SAFETY: a range asked, and room for 256 to be filled.
            let ok = unsafe { windows_sys::Win32::System::IO::DeviceIoControl(f.as_raw_handle(), FSCTL_QUERY_ALLOCATED_RANGES, (&raw const asked).cast(), size, got.as_mut_ptr().cast(), size * 256, &mut n, std::ptr::null_mut()) } != 0;
            let e = std::io::Error::last_os_error();
            // (More of them than there was room for (ERROR_MORE_DATA): asked again from the last.)
            if !ok && e.raw_os_error() != Some(234) { return Err(e) }
            let got = &got[..(n / size) as usize];
            parts.extend(got.iter().map(|r| (r.FileOffset as u64, (r.Length as u64).min(len - r.FileOffset as u64))));
            match got.last() { Some(r) if !ok => at = (r.FileOffset + r.Length) as u64, _ => break }
        }
    }
    Ok(parts)
}

fn copy_part(from: &std::fs::File, to: &std::fs::File, at: u64, len: u64) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let (mut from, mut to) = (from, to);
    from.seek(SeekFrom::Start(at)).step()?;
    to.seek(SeekFrom::Start(at)).step()?;
    std::io::copy(&mut std::io::BufReader::with_capacity(1 << 20, from.take(len)), &mut to).step().map(|_| ())
}

/// The version an update started this program as: one that is another in fact is not put in place over and over.
pub const STARTED_AS: &str = "SUPERCI_HOST_STARTED_AS";

/// This program started again in this process's place, with the same arguments (an update): on Linux and a Mac in
/// this very process (exec); on Windows a new process, apart, this one then ending (the new one waits for this one's
/// hold on its folder: see `serve`). It is told the version it was started as (`STARTED_AS`). Returns only when it
/// could not be.
pub fn again(exe: &Path, version: &str) -> std::io::Error {
    #[cfg(unix)]
    { use std::os::unix::process::CommandExt; Command::new(exe).args(std::env::args_os().skip(1)).env(STARTED_AS, version).exec() }
    #[cfg(windows)]
    match spawn_apart(Command::new(exe).args(std::env::args_os().skip(1)).env(STARTED_AS, version)) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};

    /// A sparse file's copy has what was written, where it was, and takes no more room; one of nothing is one of nothing.
    #[test]
    fn a_copy_is_whole_and_as_sparse_as_what_it_is_of() {
        let dir = std::env::temp_dir().join(format!("superci-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("from.img"), dir.join("to.img"));
        let mut f = sparse(&from, 64 << 20).unwrap();
        // (More than one piece of a copy at its start, a little in the middle, and nothing from there on.)
        let parts: [(u64, Vec<u8>); 2] = [(0, (0..3u32 << 18).flat_map(u32::to_le_bytes).collect()), (40 << 20, vec![7; 4096])];
        for (at, what) in &parts { f.seek(SeekFrom::Start(*at)).unwrap(); f.write_all(what).unwrap() }
        drop(f);
        std::fs::write(dir.join("to.copy"), "left by one cut short").unwrap();
        copy(&from, &to).unwrap();
        assert!(std::fs::read(&from).unwrap() == std::fs::read(&to).unwrap());
        let room = |p: &Path| on_disk(p, &p.metadata().unwrap());
        assert!(room(&to) <= 8 << 20 && !dir.join("to.copy").exists(), "{} of {}", room(&to), room(&from));
        // (As where a disk can share nothing: what was written, part by part.)
        let source = std::fs::File::open(&from).unwrap();
        let all = written(&source, 64 << 20).unwrap();
        assert!(all.len() >= 2 && all.iter().map(|p| p.1).sum::<u64>() < 8 << 20, "{all:?}");
        let piece = sparse(&dir.join("piece.img"), 64 << 20).unwrap();
        all.iter().for_each(|(at, long)| copy_part(&source, &piece, *at, *long).unwrap());
        assert!(std::fs::read(&from).unwrap() == std::fs::read(dir.join("piece.img")).unwrap());
        assert_eq!(written(&source, 0).unwrap(), []);
        assert!(copy(&dir.join("none"), &to).is_err() && to.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
