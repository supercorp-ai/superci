//! `superci-job`: a job in an image of its own, on the machine that does it (see the library).
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "superci-job: a job in an image of its own, on a SuperCI machine.

  superci-job vm ADDRESS [--user=runner] [--runner=DIR]   what this VM was started for, asked of its computer";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().find_map(|a| a.strip_prefix(&format!("--{name}=")).map(str::to_string));
    let words: Vec<&str> = args.iter().filter(|a| !a.starts_with("--")).map(String::as_str).collect();
    let runner = PathBuf::from(flag("runner").unwrap_or_else(|| if cfg!(target_os = "macos") { "/Users/runner/actions-runner" } else { "/home/runner" }.into()));
    let done = match words[..] {
        ["vm", at] => { told_to_go(); superci_job::vm::run(at, &flag("user").unwrap_or_else(|| "runner".into()), &runner, leaving) }
        _ => { eprintln!("{HELP}"); return ExitCode::from(2) }
    };
    match done { Ok(()) => ExitCode::SUCCESS, Err(e) => { eprintln!("superci-job: {e}"); ExitCode::FAILURE } }
}

/// Whether this machine was told to go off: what its job hears before it does.
static LEAVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn leaving() -> bool { LEAVING.load(std::sync::atomic::Ordering::Relaxed) }

fn told_to_go() {
    #[cfg(unix)]
    {
        extern "C" fn told(_: libc::c_int) { LEAVING.store(true, std::sync::atomic::Ordering::Relaxed) }
        for s in [libc::SIGINT, libc::SIGTERM] { unsafe { libc::signal(s, told as *const () as libc::sighandler_t); } }
    }
}
