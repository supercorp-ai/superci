//! `superci-host service create|delete`: `serve` started with this computer and kept running (a systemd user unit on
//! Linux, a LaunchAgent on a Mac, a task of the person's in Windows' Task Scheduler, run at sign-in and again whenever it
//! ended), or no longer. Either leaves the jobs' VMs running when it stops or starts `serve` again (their processes are
//! their own: see `job`), so an update or a restart disrupts no job.
use crate::faults::Step;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(not(any(target_os = "macos", windows)))]
const UNIT: &str = "superci-host.service";
/// The task's name in Task Scheduler (in a folder of SuperCI's), and the file kept of it (what it runs: `serves` reads
/// it, as the other systems' service files).
#[cfg(windows)]
const TASK: &str = "SuperCI\\superci-host";
#[cfg(target_os = "macos")]
const AGENT: &str = "dev.superci.host";

/// Where its file goes: the user's systemd units, LaunchAgents, or (on Windows) SuperCI's folder.
#[cfg(target_os = "macos")]
fn file(home: &Path) -> PathBuf { home.join("Library/LaunchAgents").join(format!("{AGENT}.plist")) }
#[cfg(windows)]
fn file(home: &Path) -> PathBuf {
    std::env::var_os("SUPERCI_HOME").filter(|v| !v.is_empty()).map_or_else(|| home.join(".superci"), PathBuf::from).join("superci-host-task.xml")
}
#[cfg(not(any(target_os = "macos", windows)))]
fn file(home: &Path) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map_or_else(|| home.join(".config"), PathBuf::from).join("systemd/user").join(UNIT)
}

/// Runs a system tool; why not, when it failed.
fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new(program).args(args).output().step().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("`{program} {}` failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim())) }
}

/// launchd's domain for the user.
#[cfg(target_os = "macos")]
fn domain() -> String { format!("gui/{}", unsafe { libc::getuid() }) }

/// Writes the service for `serve` of `folder` with these arguments and starts it (again, when it ran: with them now).
pub fn create(home: &Path, exe: &Path, serve: &[String], folder: &Path) -> Result<PathBuf, String> {
    let at = file(home);
    std::fs::create_dir_all(at.parent().unwrap_or(home)).step().map_err(|e| e.to_string())?;
    let program: Vec<String> = std::iter::once(exe.display().to_string()).chain(std::iter::once("serve".to_string())).chain(serve.iter().cloned()).collect();
    start(&at, &program, folder).map(|()| at)
}

/// Its log, in its folder.
pub fn log(folder: &Path) -> PathBuf { folder.join("serve.log") }

/// The service's serves of a folder that run now, by their processes' ids: each holds a file here while it runs
/// (`runs`). The end of its task leaves them: that ends the window-less console they ran in and no more, and one that
/// updated itself is a process apart. One that waits for its turn is among them. (A file nobody holds is what one that
/// ended left: taken away, held meanwhile, so that one starting just now sees that it has to say so again.)
#[cfg(windows)]
fn running(folder: &Path) -> Vec<i32> {
    std::fs::read_dir(folder.join("serves")).into_iter().flatten().flatten().filter_map(|e| {
        let pid = e.file_name().to_str()?.parse().ok()?;
        let held = std::fs::File::open(e.path()).ok()?;
        if let Err(std::fs::TryLockError::WouldBlock) = held.try_lock() { return Some(pid) }
        let _ = std::fs::remove_file(e.path());
        None
    }).collect()
}

/// Whether another of them waits for this one's turn: the task's own, after an update started this one apart from it.
#[cfg(windows)]
pub fn another_waits(folder: &Path) -> bool { running(folder).into_iter().any(|pid| pid != std::process::id() as i32) }

/// This process said to be one of them, for as long as what this gives is kept.
#[cfg(windows)]
pub fn runs(folder: &Path) -> Option<std::fs::File> {
    let at = folder.join("serves").join(std::process::id().to_string());
    (0..100).find_map(|n| {
        if n > 0 { std::thread::sleep(std::time::Duration::from_millis(10)) }
        std::fs::create_dir_all(at.parent()?).ok()?;
        std::fs::File::create(&at).ok().filter(|f| f.try_lock().is_ok() && at.exists())
    })
}

/// Waits, five seconds at most, until as many of its serves run as `ok` says.
#[cfg(windows)]
fn until(folder: &Path, ok: impl Fn(usize) -> bool) {
    for _ in 0..100 { if ok(running(folder).len()) { return } std::thread::sleep(std::time::Duration::from_millis(50)) }
}

/// All of them ended, and gone.
#[cfg(windows)]
fn end_running(folder: &Path) {
    running(folder).into_iter().for_each(crate::os::end);
    until(folder, |n| n == 0);
}

#[cfg(target_os = "macos")]
fn start(at: &Path, program: &[String], folder: &Path) -> Result<(), String> {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let log = log(folder);
    let args: String = program.iter().map(|a| arg(a)).collect();
    // (AbandonProcessGroup: its jobs' VMs outlive it.)
    std::fs::write(at, format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>{AGENT}</string><key>ProgramArguments</key><array>{args}</array><key>RunAtLoad</key><true/><key>KeepAlive</key><true/><key>AbandonProcessGroup</key><true/><key>StandardOutPath</key><string>{log}</string><key>StandardErrorPath</key><string>{log}</string></dict></plist>
"#, log = esc(&log.display().to_string()))).step().map_err(|e| e.to_string())?;
    let _ = run("launchctl", &["bootout", &format!("{}/{AGENT}", domain())]);
    run("launchctl", &["bootstrap", &domain(), &at.to_string_lossy()]).step()
}

/// A task run at the person's sign-in, as the person, with no window (conhost without one: superci-host is a console
/// program), writing to its log itself (`--log`); its jobs' processes break away from it (see `os::spawn_apart`). It is
/// asked for again each minute, which does nothing while it runs (`IgnoreNew`): one that ended, however it did, is back
/// within a minute. (Task Scheduler's own "restart on failure" is for a task it could not start: none that crashed came
/// back by it.) Registered from its file (UTF-16, as Task Scheduler reads it), then started now, the one that ran with
/// what was said before ended first.
#[cfg(windows)]
fn start(at: &Path, program: &[String], folder: &Path) -> Result<(), String> {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) { (Ok(d), Ok(u)) if !d.is_empty() => format!("{d}\\{u}"), (_, Ok(u)) => u, _ => return Err("no USERNAME: whose task is it?".into()) };
    let args: Vec<String> = program.iter().map(|a| arg(a)).chain(std::iter::once(arg(&format!("--log={}", log(folder).display())))).collect();
    let xml = format!(r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>SuperCI: this computer's jobs</Description></RegistrationInfo>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger>
    <TimeTrigger><Repetition><Interval>PT1M</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition><StartBoundary>2026-01-01T00:00:00</StartBoundary><Enabled>true</Enabled></TimeTrigger>
  </Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <Hidden>true</Hidden>
  </Settings>
  <Actions Context="Author"><Exec><Command>conhost.exe</Command><Arguments>--headless {}</Arguments></Exec></Actions>
</Task>
"#, esc(&args.join(" ")), user = esc(&user));
    let bytes: Vec<u8> = [0xFF, 0xFE].into_iter().chain(xml.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    std::fs::write(at, bytes).step().map_err(|e| e.to_string())?;
    let _ = run("schtasks", &["/End", "/TN", TASK]);
    end_running(folder);
    run("schtasks", &["/Create", "/F", "/TN", TASK, "/XML", &at.to_string_lossy()]).step()?;
    run("schtasks", &["/Run", "/TN", TASK]).step()?;
    // (Once it runs: made again right after, it is there to be ended.)
    until(folder, |n| n > 0);
    Ok(())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn start(at: &Path, program: &[String], folder: &Path) -> Result<(), String> {
    let log = log(folder);
    let exec: Vec<String> = program.iter().map(|a| arg(a)).collect();
    // (KillMode=process: its jobs' VMs outlive it.)
    std::fs::write(at, format!("[Unit]\nDescription=SuperCI: this computer's jobs\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nExecStart={}\nRestart=always\nRestartSec=5\nKillMode=process\nStandardOutput=append:{log}\nStandardError=append:{log}\n\n[Install]\nWantedBy=default.target\n", exec.join(" "), log = log.display())).step().map_err(|e| e.to_string())?;
    run("systemctl", &["--user", "daemon-reload"]).step()?;
    run("systemctl", &["--user", "enable", UNIT]).step()?;
    run("systemctl", &["--user", "restart", UNIT]).step()
}

/// The one argument as the service's file has it.
#[cfg(target_os = "macos")]
fn arg(a: &str) -> String { format!("<string>{}</string>", a.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")) }
/// (On Windows quoted as a program's command line is read: backslashes doubled only before a quote.)
#[cfg(windows)]
fn arg(a: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => { out.extend(std::iter::repeat_n('\\', slashes * 2 + 1)); out.push('"'); slashes = 0; continue }
            _ => {}
        }
        if c != '\\' { out.extend(std::iter::repeat_n('\\', slashes)); slashes = 0; out.push(c) }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}
#[cfg(not(any(target_os = "macos", windows)))]
fn arg(a: &str) -> String { format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%")) }

/// Whether the service there serves this folder (an absolute path, as `create` writes it): another folder's is not
/// this one's to stop.
pub fn serves(home: &Path, folder: &Path) -> bool {
    read(&file(home)).is_some_and(|t| t.contains(&arg(&format!("--folder={}", folder.display()))))
}

/// The service's file as text (on Windows UTF-16, its XML's escapes read back).
fn read(at: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        let b = std::fs::read(at).ok()?;
        let units: Vec<u16> = b.get(2..)?.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        Some(String::from_utf16_lossy(&units).replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
    }
    #[cfg(not(windows))]
    std::fs::read_to_string(at).ok()
}

/// Stops the service of `folder` and removes it; whether there was one.
pub fn delete(home: &Path, folder: &Path) -> Result<bool, String> {
    let at = file(home);
    // (None: one that outlived its task is ended all the same.)
    #[cfg(windows)]
    if !at.exists() { end_running(folder) }
    if !at.exists() { return Ok(false) }
    stop(folder)?;
    std::fs::remove_file(&at).step().map_err(|e| e.to_string())?;
    #[cfg(not(any(target_os = "macos", windows)))]
    run("systemctl", &["--user", "daemon-reload"]).step()?;
    Ok(true)
}

#[cfg(target_os = "macos")]
fn stop(_: &Path) -> Result<(), String> { let _ = run("launchctl", &["bootout", &format!("{}/{AGENT}", domain())]); Ok(()) }
#[cfg(not(any(target_os = "macos", windows)))]
fn stop(_: &Path) -> Result<(), String> { run("systemctl", &["--user", "disable", "--now", UNIT]).step() }
/// Ended and taken out of Task Scheduler, and what it ran ended.
#[cfg(windows)]
fn stop(folder: &Path) -> Result<(), String> {
    let _ = run("schtasks", &["/End", "/TN", TASK]);
    let gone = run("schtasks", &["/Delete", "/F", "/TN", TASK]).step();
    end_running(folder);
    gone
}
