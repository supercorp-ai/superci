//! Images made and looked into by hand, on the computer they are for (`superci-host images …`, what `superci images`
//! runs there): a folder tried as it is on the disk, before it is pushed. What is made is kept as a job's is, so the
//! job that asks for it after the push finds it.
use crate::faults::Step;
use crate::images::{self, Here};
use crate::{Args, Fail, Result};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use superci_core::job_image::{named, Named};
use superci_core::listener::{Recipe, Stop};
use superci_job::local::Disk;

fn stop(s: Stop) -> Fail { Fail::Failed(match &s.file { Some((f, at)) => format!("{f}, line {at}: {}", s.why), None => if s.title == "The job's image" { s.why } else { format!("{}: {}", s.title, s.why) } }) }

pub fn run(args: &Args) -> Result<()> {
    let word = |n: usize| args.words.get(n).map(String::as_str);
    if let (Some("here"), Some(name)) = (word(1), word(2)) { return on_this(name) }
    let folder = crate::folder(args).ok_or_else(|| Fail::Failed("Say the folder: --folder=…".into()))?;
    match (word(1), word(2)) {
        (Some("build"), Some(name)) => build(args, &folder, name).map(|_| ()),
        (Some("shell"), Some(name)) => shell(args, &folder, name),
        (Some("list"), None) => store(args, &folder).map(|own| println!("{}", serde_json::to_string_pretty(&list(&own, &folder)).unwrap_or_default())),
        (Some("delete"), Some(id)) => delete(args, &folder, id),
        (Some("delete"), None) if args.get("of").is_some() => delete_of(&folder, args.get("of").unwrap_or_default()),
        _ => Err(Fail::Usage("images build NAME | shell NAME | list | delete ID | delete --of=macos (or x64)".into())),
    }
}

/// An image's lines on this very machine, as a step of a job has them (`superci_job::step`): never on a person's own.
fn on_this(name: &str) -> Result<()> {
    let job = superci_job::step::Job::of(std::env::vars()).ok_or_else(|| Fail::Usage("images here NAME: only as a step of a job, on its runner (uses: supercorp-ai/superci/image). On your own computer: images build NAME".into()))?;
    superci_job::step::run(name, job, &superci_job::step::Machine::here(), &superci_job::step::shown).map_err(Fail::Failed)
}

/// Whose images: the CI's that `--plane` names, or the only one this computer is in; its own people's where it is in
/// none.
fn store(args: &Args, folder: &Path) -> Result<PathBuf> {
    let joined = crate::joins(folder);
    let of = |host: &str| crate::own(folder, "images", host);
    match (args.get("plane").map(|p| p.trim_end_matches('/')), joined.as_slice()) {
        (Some(p), all) => all.iter().find(|k| k.plane.trim_end_matches('/') == p).map(|k| of(&k.host)).ok_or_else(|| Fail::Failed(format!("This computer is not in the CI at {p}."))),
        (None, []) => Ok(of(images::HERE)),
        (None, [one]) => Ok(of(&one.host)),
        (None, all) => Err(Fail::Usage(format!("This computer is in several CIs, each with images of its own. Say which: {}", all.iter().map(|k| format!("--plane={}", k.plane)).collect::<Vec<_>>().join(" or ")))),
    }
}

/// How images of a system are made here, as this computer's service says it (`status.json`): on its jobs' own image,
/// with their size. Where none runs, the image is made first, as the service would.
fn here(args: &Args, folder: &Path, os: &str) -> Result<Here<'static>> {
    let macos = os == "macos";
    let status: Value = std::fs::read(folder.join("status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut says = status["makes"][os].clone();
    let there = |v: &Value| v["bases"].as_object().is_some_and(|b| b.values().any(|p| p.as_str().is_some_and(|p| Path::new(p).exists())));
    if !there(&says) {
        #[cfg(not(target_os = "macos"))]
        if macos { return Err(Fail::Failed("macOS images are made on a Mac. `superci runs create` runs the workflow on one of your CI's, with the files as they are here.".into())) }
        if os == "windows" { return Err(Fail::Failed("Windows images are made where their jobs run. `superci runs create` runs the workflow there, with the files as they are here.".into())) }
        eprintln!("What images are made on is not on this computer yet: made first, once.");
        let o = std::env::current_exe().step().and_then(|me| {
            let mut c = std::process::Command::new(me);
            c.arg(["disk", "macos"][macos as usize]).arg(format!("--folder={}", folder.display())).args(["image", "kit"].iter().filter_map(|f| args.get(f).map(|v| format!("--{f}={v}"))));
            c.stderr(std::process::Stdio::inherit()).output()
        }).step().map_err(|e| Fail::Failed(e.to_string()))?;
        let at = if o.status.success() { String::from_utf8_lossy(&o.stdout).lines().last().unwrap_or_default().trim().to_string() } else { String::new() };
        if at.is_empty() { return Err(Fail::Failed("It could not be made.".into())) }
        says = makes(macos, folder, Path::new(&at), crate::github_name(crate::image_of(args)), 0, 0, args.get("kit"));
    }
    let (cpus, memory_mb) = (std::thread::available_parallelism().map_or(2, |n| n.get()) as u32, crate::memory_mb());
    let free = crate::free_gb(folder).unwrap_or(0).saturating_sub(crate::DISK_KEPT_GB);
    let number = |k: &str, else_: u64| says[k].as_u64().filter(|n| *n > 0).unwrap_or(else_);
    Ok(Here {
        macos, arch: crate::arch(), folder: folder.into(), stores: vec![store(args, folder)?], bases: says["bases"].as_object().cloned().unwrap_or_default(), xcodes: Value::Null, repo: String::new(),
        cpu: number("cpu", u64::from(cpus / 2).clamp(1, 8)) as u32, memory_mb: number("memory_mb", (memory_mb / 2).clamp(2048, 16 << 10)), kit: says["kit"].as_str().map(str::to_string),
        most_gb: free, places: number("places", 1) as u32, job: images::BY_HAND.into(),
    })
}

/// What a service says of how it makes images of a system (see `here`): `image`, its jobs' disk or Mac's image.
pub fn makes(macos: bool, folder: &Path, image: &Path, on: Option<&str>, cpu: u32, memory_mb: u64, kit: Option<&str>) -> Value {
    let bases: serde_json::Map<String, Value> = if macos { images::macs(image).into_iter().map(|(n, p)| (n, p.display().to_string().into())).collect() } else { linux_bases(folder, image, on, crate::arch()) };
    json!({ "bases": bases, "cpu": cpu, "memory_mb": memory_mb, "kit": kit })
}

/// What Linux images are made on here, by SuperCI's names: the disk of this computer's jobs (`on`: what that is of), and
/// GitHub's small image, made when one asks for it.
pub fn linux_bases(folder: &Path, image: &Path, on: Option<&str>, arch: &str) -> serde_json::Map<String, Value> {
    [on.map(|n| (n, image.to_path_buf())), Some((images::SLIM, images::slim(folder, arch)))].into_iter().flatten().map(|(n, p)| (n.to_string(), p.display().to_string().into())).collect()
}

/// Reads what an image is: a folder's here, or one of SuperCI's own.
fn recipe(args: &Args, name: &str) -> Result<(Recipe, String, String)> {
    let from = args.get("path").map(PathBuf::from).or_else(|| std::env::current_dir().ok()).ok_or_else(|| Fail::Failed("this folder is gone".into()))?;
    let (disk, name, its) = match named(name) {
        Ok(n @ Named::Ready(_)) => (Disk::none(), name.to_string(), n),
        _ => {
            let (disk, name) = Disk::find(&from, name).map_err(Fail::Failed)?;
            if let Some(why) = superci_core::job_image::own_name_refused(&name) { return Err(Fail::Failed(why)) }
            (disk, name.clone(), Named::Own(name))
        }
    };
    Ok((superci_job::net::done(superci_core::listener::read(&disk, &its)).map_err(stop)?, name, disk.repo))
}

/// Whether the person asked it to stop: Ctrl-C, their terminal closed, or the program ended.
static STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Heard while an image is made (`on`); after that they end this program as any other.
fn heard(on: bool) {
    #[cfg(unix)]
    {
        extern "C" fn told(_: libc::c_int) { STOPPED.store(true, std::sync::atomic::Ordering::Relaxed) }
        for s in [libc::SIGINT, libc::SIGHUP, libc::SIGTERM] { unsafe { libc::signal(s, if on { told as *const () as libc::sighandler_t } else { libc::SIG_DFL }); } }
    }
    let _ = on;
}

/// Makes an image from its folder as it is now, its lines and what they say printed as they run; where it is, and a
/// hold on it.
fn build(args: &Args, folder: &Path, name: &str) -> Result<(PathBuf, std::fs::File)> {
    let (recipe, name, repo) = recipe(args, name)?;
    let mut here = here(args, folder, recipe.base.os)?;
    here.repo = repo;
    let recipe = here.recipe(recipe, &name).map_err(stop)?;
    heard(true);
    let began = std::time::Instant::now();
    let (tail, making) = (RefCell::new(None::<(images::Tail, bool)>), RefCell::new(None::<PathBuf>));
    let print = || if let Some((t, base)) = tail.borrow_mut().as_mut() { let mut o = std::io::stdout(); let _ = o.write_all(&if *base { t.steps().into_bytes() } else { t.more() }).and_then(|()| o.flush()); };
    let mut say = |p: &images::Progress, made: &Path| {
        if making.borrow().as_deref() != Some(made) {
            print();
            *making.borrow_mut() = Some(made.into());
            // (An older macOS has no lines: its steps.)
            *tail.borrow_mut() = Some((images::Tail::of(&made.join(if p.of == 0 { "make.log" } else { "log.txt" })), p.of == 0));
        }
    };
    let made = here.made(&recipe, &mut say, &|| { std::thread::sleep(Duration::from_millis(200)); print(); STOPPED.load(std::sync::atomic::Ordering::Relaxed) });
    heard(false);
    print();
    match made {
        Ok(Some(there)) => { println!("{name} is there ({}).", if making.borrow().is_some() { format!("made in {} s", began.elapsed().as_secs()) } else { "made before, nothing in it changed".into() }); Ok(there) }
        Ok(None) => {
            making.borrow().iter().filter_map(|m| std::fs::read_to_string(m.join("pid")).ok().and_then(|pid| pid.parse().ok())).for_each(crate::os::end);
            Err(Fail::Failed(format!("Stopped. The lines of {name} done so far are kept.")))
        }
        Err(s) => { let lined = s.file.is_some(); let (Fail::Failed(why) | Fail::Usage(why)) = stop(s); Err(Fail::Failed(if lined { format!("{why}\nMend that line and run it again: the lines before it are kept. To look inside: superci images shell {name}") } else { why })) }
    }
}

/// What this computer keeps of a CI's images (`own`), and SuperCI's own, as it says them to the CI.
fn list(own: &Path, folder: &Path) -> Vec<Value> { images::said(own).into_iter().chain(images::said(&folder.join("images").join(images::SHARED))).collect() }

fn delete(args: &Args, folder: &Path, id: &str) -> Result<()> {
    let own = store(args, folder)?;
    let all = list(&own, folder);
    let found: Vec<&Value> = all.iter().filter(|i| i["id"].as_str().is_some_and(|x| x == id || (id.len() >= 6 && x.starts_with(id))) || i["name"] == id).collect();
    if found.is_empty() { return Err(Fail::Failed(format!("No image {id} here."))) }
    found.into_iter().try_for_each(|i| {
        let (file, name) = (format!("{}.img", i["id"].as_str().unwrap_or_default()), i["name"].as_str().unwrap_or_default());
        if ![own.join(&file), folder.join("images").join(images::SHARED).join(&file)].iter().filter(|p| p.exists()).all(|p| images::delete(p)) { return Err(Fail::Failed(format!("{name} is in use by a job."))) }
        println!("{name} is deleted. A job that asks for it makes it again.");
        Ok(())
    })
}

/// The image a Mac's macOS or x64 jobs start from, taken away once it takes no more of them: until then it is kept
/// though they are off, as it takes tens of minutes to make, and tens of GB.
fn delete_of(folder: &Path, of: &str) -> Result<()> {
    let (jobs, status, lock) = match of {
        "macos" => ("macOS", "macos_image", folder.join("macos.lock")),
        "x64" => ("x64", "x64_image", folder.join("x64/disk.lock")),
        _ => return Err(Fail::Usage("images delete --of=macos (or x64)".into())),
    };
    let no = |why: String| Err(Fail::Failed(why));
    let read = |p: PathBuf| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
    let in_folder = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    // (The older macOS that images are made on too: beside it.)
    let its: Vec<PathBuf> = in_folder(folder).into_iter().filter(|p| p.file_name().is_some_and(|n| n == of || (of == "macos" && n.to_string_lossy().starts_with("macos-")))).collect();
    if its.is_empty() { return no(format!("No image of {jobs} jobs is here.")) }
    if !read(folder.join("status.json"))[status].is_null() { return no(format!("This Mac takes {jobs} jobs, so their image would be made again. Turn them off first.")) }
    if in_folder(&folder.join("jobs")).iter().any(|d| crate::held(d) && { let j = read(d.join("job.json")); if of == "x64" { j["x64"] == true } else { j["os"] == "macos" } }) { return no(format!("{} {jobs} job runs on it now. Delete it once that is over.", if of == "x64" { "An" } else { "A" })) }
    if std::fs::File::open(lock).is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock))) { return no("It is still being made. Delete it once that is over.".into()) }
    let gb = its.iter().map(|d| crate::size_of(d)).sum::<u64>() as f64 / (1u64 << 30) as f64;
    its.iter().try_for_each(std::fs::remove_dir_all).step().map_err(|e| Fail::Failed(format!("It could not be deleted: {e}.")))?;
    println!("The {jobs} jobs' image is deleted: it took {gb:.0} GB. It is made again when {jobs} jobs are turned on again.");
    Ok(())
}

/// A shell in an image, made first unless it is there; in the build that broke, as its line left it, where it did. What
/// is done there is gone after.
fn shell(args: &Args, folder: &Path, name: &str) -> Result<()> {
    let (recipe, name, _) = recipe(args, name)?;
    let here = here(args, folder, recipe.base.os)?;
    let recipe = here.recipe(recipe, &name).map_err(stop)?;
    // (Tried before and broken: looked into, not tried again.)
    let (disk, _held) = match here.broken(&recipe) {
        Some((which, disk, at)) => { eprintln!("{which} as line {at} left it when it failed. What you do here is thrown away; exit ends it."); (disk, None) }
        None => { let (disk, held) = build(args, folder, &name)?; eprintln!("What you do here is thrown away; exit ends it."); (disk, Some(held)) }
    };
    // (Those of shells whose terminal was closed on them, or whose computer went off: gone now.)
    for d in std::fs::read_dir(folder).into_iter().flatten().flatten().filter(|d| d.file_name().to_string_lossy().starts_with("shell-") && !crate::held(&d.path())) { let _ = std::fs::remove_dir_all(d.path()); }
    let dir = folder.join(format!("shell-{}", std::process::id()));
    let _its = crate::os::private_dir(&dir).and_then(|()| std::fs::File::create(dir.join("lock"))).and_then(|f| f.lock().map(|()| f)).step().map_err(|e| Fail::Failed(e.to_string()))?;
    // (Its last words shown and the person's terminal as it was, before this program ends: both on a thread of their own.)
    let (over, is_over) = std::sync::mpsc::channel::<()>();
    let ended = here.shell(&recipe.base.system(), &disk, &std::env::var("TERM").unwrap_or("xterm-256color".into()), crate::os::screen().unwrap_or((80, 24)), &dir, move |c| { let _ = crate::terminal::on(c); drop(over); });
    let _ = is_over.recv_timeout(Duration::from_secs(2));
    let _ = std::fs::remove_dir_all(&dir);
    came_up(ended.step().map_err(Fail::Failed)?)
}

/// Whether a shell's machine was there at all; if not, the last it said.
fn came_up(ended: crate::vm::Ended) -> Result<()> {
    if ended.status.contains("not start") || ended.status == "failed" { return Err(Fail::Failed(format!("Its machine {}: {}", ended.status, ended.console.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" · ")))) }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_shells_machine_that_never_came_up_says_its_last_words() {
        let ended = |status: &str| super::came_up(crate::vm::Ended { status: status.into(), over: false, console: "one\ntwo\nthree\nfour\n".into() });
        assert!(ended("ended").is_ok());
        for bad in ["did not start (no room)", "failed"] { assert!(matches!(ended(bad), Err(crate::Fail::Failed(e)) if e == format!("Its machine {bad}: two · three · four")), "{bad}") }
    }
}
