//! `superci-job`: a job in an image of its own, on the machine that does it (see the library).
use std::path::PathBuf;
use std::process::ExitCode;
use superci_job::cloud;

const HELP: &str = "superci-job: a job in an image of its own, on a SuperCI machine.

  superci-job vm ADDRESS [--user=runner] [--runner=DIR]   what this VM was started for, asked of its computer
  superci-job begin | make | work | sent                  on a cloud's machine: takes the job and starts the machine anew in
                                                          its image; makes what is not kept of it; does the job; waits until
                                                          the image is sent to be kept
  superci-job here [--runner=DIR]                         the same without starting anew: the image's lines run for each job
  superci-job here --container                            in a container of Modal's or Cloudflare's: takes the job, makes what
                                                          its image lacks there and has the disk kept, does the job
  superci-job licenses                                    of what this program carries";

/// Where a machine has GitHub's runner.
const RUNNER: &str = if cfg!(target_os = "macos") { "/Users/runner/actions-runner" } else { "/home/runner" };

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().find_map(|a| a.strip_prefix(&format!("--{name}=")).map(str::to_string));
    let words: Vec<&str> = args.iter().filter(|a| !a.starts_with("--")).map(String::as_str).collect();
    let runner = PathBuf::from(flag("runner").unwrap_or(RUNNER.into()));
    let order = std::path::Path::new(cloud::RUN).join("order.json");
    let done = match words[..] {
        ["vm", at] => { told_to_go(); superci_job::vm::run(at, &flag("user").unwrap_or_else(|| "runner".into()), &runner, leaving) }
        ["here"] if args.iter().any(|a| a == "--container") => superci_job::container::order().and_then(|o| { told_to_go(); superci_job::container::run(o, &runner, leaving) }),
        ["here"] => { told_to_go(); cloud::order(&order).and_then(|o| cloud::here(o, &runner, leaving)) }
        #[cfg(target_os = "linux")]
        ["begin"] => cloud::order(&order).and_then(cloud::begin),
        #[cfg(target_os = "linux")]
        ["make"] => cloud::make(),
        // (Its last word is there for who looks for GitHub's own listener.)
        #[cfg(target_os = "linux")]
        ["work", ..] => { told_to_go(); cloud::work(&runner, leaving) }
        #[cfg(target_os = "linux")]
        ["send"] => cloud::send(),
        #[cfg(target_os = "linux")]
        ["sent"] => { cloud::sent(); Ok(()) }
        #[cfg(target_os = "linux")]
        ["licenses"] => { print!("{}", cloud::LICENSES); Ok(()) }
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
