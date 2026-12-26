//! An image's lines run on the machine a job has already, as a step of the job: what makes a job with an image of its
//! own run on GitHub's runners too, where a route job may send it, or a fork's pull request. The step is
//! `supercorp-ai/superci/image` (its `action.yml` fetches superci-host, which has this). Where the image is there
//! already, on a machine of SuperCI's, it does nothing.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use superci_core::git::Repo;
use superci_core::job_image::{named, Named, Ready, Shared, Xcode};
use superci_core::listener::{part, read, Folder, Part, Recipe, Source, Stop};

use crate::faults::Step;
use crate::image::{self, Image};
use crate::lines::{self, Place};
use crate::machine::User;
use crate::net::{done, Net};
use crate::report::said;

/// The job this is a step of, as GitHub's environment says it.
pub struct Job { site: String, repo: String, commit: String, token: String, temp: PathBuf, env_file: PathBuf, env: BTreeMap<String, String> }

impl Job {
    /// From the step's own environment. None: this is no step of a job at GitHub, and its lines would change a person's
    /// own computer.
    pub fn of(vars: impl Iterator<Item = (String, String)>) -> Option<Job> {
        let all: BTreeMap<String, String> = vars.collect();
        let of = |k: &str| all.get(k).filter(|v| !v.is_empty()).cloned();
        of("GITHUB_ACTIONS").filter(|v| v == "true")?;
        // (A line finds the machine's own environment, not the job's words and tokens: on a machine started from the image
        // there are none yet. `sudo` has its own ideas of a few.)
        let own = |k: &str| !["GITHUB_", "ACTIONS_", "RUNNER_", "INPUT_", "SUPERCI_", "SUDO_"].iter().any(|p| k.starts_with(p)) && k != "CI";
        Some(Job {
            site: of("GITHUB_SERVER_URL")?, repo: of("GITHUB_REPOSITORY")?, commit: of("GITHUB_SHA")?, token: of("SUPERCI_TOKEN").unwrap_or_default(), temp: of("RUNNER_TEMP")?.into(), env_file: of("GITHUB_ENV")?.into(),
            env: all.iter().filter(|(k, _)| own(k)).map(|(k, v)| (k.clone(), v.clone())).chain(of("SUPERCI_PATH").map(|p| ("PATH".to_string(), p))).collect(),
        })
    }
    fn auth(&self) -> Option<(String, String)> { (!self.token.is_empty()).then(|| ("x-access-token".into(), self.token.clone())) }
}

struct Github<'a> { http: Net, job: &'a Job }

#[async_trait::async_trait(?Send)]
impl Source for Github<'_> {
    async fn own(&self, name: &str) -> Result<Part, Stop> {
        let j = self.job;
        part(&self.http, &Folder { whole: name.into(), repo: Repo { url: format!("{}/{}", j.site, j.repo), auth: j.auth() }, commit: j.commit.clone(), path: format!(".github/images/{name}"), name: j.repo.clone(), own: true }).await
    }
    async fn beside(&self, last: &Part, name: &str) -> Result<Part, Stop> { part(&self.http, &Folder::beside(last, name)?).await }
    /// Another repository's: read as anyone may, else with the token the step was given.
    async fn shared(&self, image: &Shared) -> Result<Part, Stop> {
        let whole = format!("{}@{}", image.path, image.at);
        let (repo, path) = image.places(true).swap_remove(0);
        let mut why = String::new();
        for auth in [None, self.job.auth()] {
            let r = Repo { url: format!("{}/{repo}", self.job.site), auth };
            match r.commit(&self.http, &image.at).await {
                Ok(commit) => return part(&self.http, &Folder { whole, repo: r, commit, path, name: repo, own: false }).await,
                Err(t) => why = t.to_string(),
            }
        }
        Err(Stop::new(format!("{whole} cannot be read: {why}. A private repository of images needs a token that may read it: `with: {{ token: … }}` on this step")))
    }
}

/// This machine, as an image's first line wants one.
pub struct Machine { pub os: &'static str, /** "26", "26.04", "2025". */ pub version: String, pub apps: PathBuf }

impl Machine {
    pub fn here() -> Machine {
        #[cfg(any(windows, target_os = "macos"))]
        let asked = |what: &str, args: &[&str]| std::process::Command::new(what).args(args).stdin(std::process::Stdio::null()).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        #[cfg(target_os = "macos")]
        let (os, version) = ("macos", asked("/usr/bin/sw_vers", &["-productVersion"]).split('.').next().unwrap_or_default().to_string());
        #[cfg(windows)]
        let (os, version) = ("windows", asked("powershell", &["-NoProfile", "-Command", "(Get-CimInstance Win32_OperatingSystem).Caption"]).split_whitespace().find(|w| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit())).unwrap_or_default().to_string());
        #[cfg(not(any(windows, target_os = "macos")))]
        let (os, version) = ("linux", std::fs::read_to_string("/etc/os-release").unwrap_or_default().lines().find_map(|l| l.strip_prefix("VERSION_ID=")).unwrap_or_default().trim_matches('"').to_string());
        Machine { os, version, apps: "/Applications".into() }
    }

    fn app(&self, version: &str) -> PathBuf { self.apps.join(format!("Xcode_{version}.app")) }

    /// Whether what an image is made on is what this machine is; else why not. (One with Xcode is known by that: which
    /// macOS is under it is not in its name.)
    fn is(&self, base: &Ready) -> Result<(), String> {
        let (system, no) = (|os: &str| match os { "macos" => "macOS", "windows" => "Windows Server", _ => "Ubuntu" }, |has: &str| format!("superci/{} is not what this runner is: it {has}. Have the job go to a runner of that kind (`or:` in the route job's list)", base.name));
        if base.os != self.os { return Err(no(&format!("is {} {}", system(self.os), self.version))) }
        if let Xcode::Exact(v) = &base.xcode { return if self.app(v).exists() { Ok(()) } else { Err(no(&format!("has no Xcode {v}"))) } }
        if base.name.starts_with("xcode-") || base.name == "ubuntu-slim" { return Ok(()) }
        if base.version != self.version { return Err(no(&format!("is {} {}", system(self.os), self.version))) }
        Ok(())
    }
}

/// The lines, on this machine: their files from the job's folder for temporary ones, what they say in the step's log.
struct Here<'a> { files: PathBuf, machine: &'a Machine, name: RefCell<String>, line: RefCell<bool>, out: &'a dyn Fn(&str) }

impl Place for Here<'_> {
    fn file(&self, id: &str) -> Result<Box<dyn Read>, String> { std::fs::File::open(self.files.join(id)).map(|f| Box::new(f) as Box<dyn Read>).map_err(said) }
    fn xcode(&self, version: &str) -> Result<Box<dyn Read>, String> { Err(format!("this runner has no Xcode {version}")) }
    fn has_xcode(&self, version: &str, to: &Path) -> bool { to == self.machine.app(version) && to.exists() }
    fn begins(&self, line: usize, of: usize, said: &str) {
        self.ends();
        *self.line.borrow_mut() = true;
        (self.out)(&format!("::group::{} {line}/{of}: {said}\n", self.name.borrow()));
    }
    fn output(&self, text: &str) { (self.out)(text) }
}
impl Here<'_> { fn ends(&self) { if self.line.replace(false) { (self.out)("\n::endgroup::\n") } } }

/// What GitHub reads a step's lines for the next steps from: each variable, whatever its value has in it.
fn environment(image: &Image) -> String {
    image.env.iter().map(|(k, v)| {
        let end = format!("superci_{}", &superci_core::crypto::sha256_hex(v.as_bytes())[..16]);
        format!("{k}<<{end}\n{v}\n{end}\n")
    }).collect()
}

/// Whether this machine was started from that image: a file in it says so.
fn there(name: &str, kept: &Path) -> bool { Image::read(kept).parts.last().is_some_and(|p| p.name == name) }

/// The step's log, as its program writes it: what is said is there at once.
pub fn shown(text: &str) {
    use std::io::Write;
    let mut o = std::io::stdout();
    let _ = o.write_all(text.as_bytes()).and_then(|()| o.flush());
}

/// Makes this machine what the image is, for the steps after this one. `out`: the step's log.
pub fn run(name: &str, job: Job, machine: &Machine, out: &dyn Fn(&str)) -> Result<(), String> {
    let mine = job.temp.join("superci-image.json");
    if [Path::new(image::FILE), &mine].iter().any(|f| there(name, f)) { out(&format!("The image {name} is here already.\n")); return Ok(()) }
    let http = Net::default();
    match made(name, &job, machine, http, &mine, out) {
        Ok(image) => {
            let f = &job.env_file;
            std::fs::OpenOptions::new().append(true).create(true).open(f).and_then(|mut f| std::io::Write::write_all(&mut f, environment(&image).as_bytes())).step().map_err(|e| format!("{}: {e}", f.display()))?;
            // (On a machine started from the image these would be up before the job.)
            if let Some(why) = crate::services::up(&image.starts) { out(&format!("::warning::{why}\n")) }
            Ok(())
        }
        Err(stop) => {
            let at = stop.file.as_ref().map(|(f, line)| format!("file={f},line={line},")).unwrap_or_default();
            out(&format!("::error {at}title={}::{}\n", stop.title.replace([',', ':'], " "), stop.why.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A")));
            Err("the image could not be made here".into())
        }
    }
}

fn made(name: &str, job: &Job, machine: &Machine, http: Net, kept: &Path, out: &dyn Fn(&str)) -> Result<Image, Stop> {
    let image = named(name).map_err(Stop::new)?;
    if let Named::Ready(r) = &image { return Err(Stop::new(format!("{} is one of SuperCI's own: a runner has it by its label, and there is nothing to make", r.name))) }
    let recipe: Recipe = done(read(&Github { http, job }, &image))?;
    machine.is(&recipe.base).map_err(|why| recipe.stop(&why))?;
    let files = job.temp.join("superci-image");
    let folders = crate::take::folders(&recipe, &format!("{} {}", recipe.base.name, recipe.day.as_deref().unwrap_or_default()), crate::cloud::arch(), &files, 0)?;
    let user = User { env: Some(job.env.clone()), ..User::find("runner").step().map_err(Stop::new)? };
    // (GitHub's runner has several, and one chosen: the one the image is made on is chosen here.)
    #[cfg(target_os = "macos")]
    if let Xcode::Exact(v) = &recipe.base.xcode {
        let o = std::process::Command::new("/usr/bin/xcode-select").arg("-s").arg(machine.app(v)).output().map_err(|e| Stop::new(format!("xcode-select: {e}")))?;
        if !o.status.success() { return Err(Stop::new(format!("xcode-select: {}", String::from_utf8_lossy(&o.stderr).trim()))) }
    }
    let place = Here { files, machine, name: Default::default(), line: Default::default(), out };
    lines::reaper();
    folders.iter().try_for_each(|f| {
        *place.name.borrow_mut() = f.name.clone();
        let done = lines::make(f, 0, &place, &user, kept);
        place.ends();
        done.map_err(|b| superci_core::listener::broken(&f.name, &f.file, f.own, b.at, &b.why))
    })?;
    let _ = std::fs::remove_dir_all(&place.files);
    Ok(Image::read(kept))
}

#[cfg(test)]
mod tests {
    use super::*;
    use superci_core::job_image::ready;

    fn machine(os: &'static str, version: &str, apps: &Path) -> Machine { Machine { os, version: version.into(), apps: apps.into() } }

    #[test]
    fn an_image_is_made_only_on_a_runner_of_its_kind() {
        let apps = std::env::temp_dir().join(format!("superci-step-{}", std::process::id()));
        std::fs::create_dir_all(apps.join("Xcode_26.3.app")).unwrap();
        let mac = machine("macos", "26", &apps);
        let of = |m: &Machine, name: &str| m.is(&ready(name).unwrap());
        for good in ["macos-26", "macos-26-base", "xcode-26.3", "xcode-27"] { assert_eq!(of(&mac, good), Ok(()), "{good}") }
        assert!(of(&mac, "xcode-26.4").unwrap_err().starts_with("superci/xcode-26.4 is not what this runner is: it has no Xcode 26.4."));
        assert!(of(&mac, "ubuntu-26.04").unwrap_err().contains("it is macOS 26."));
        let ubuntu = machine("linux", "24.04", &apps);
        assert_eq!([of(&ubuntu, "ubuntu-24.04"), of(&ubuntu, "ubuntu-slim")], [Ok(()), Ok(())]);
        assert!(of(&ubuntu, "ubuntu-26.04").unwrap_err().contains("it is Ubuntu 24.04."));
        assert!(of(&machine("windows", "2025", &apps), "ubuntu-26.04").unwrap_err().contains("it is Windows Server 2025."));
        // (An Xcode is there where the image puts it, or nowhere.)
        let log = RefCell::new(String::new());
        let here = Here { files: apps.clone(), machine: &mac, name: Default::default(), line: Default::default(), out: &|t| log.borrow_mut().push_str(t) };
        here.output("what a line says\n");
        assert_eq!(log.take(), "what a line says\n");
        assert_eq!([("26.3", "Xcode_26.3.app"), ("26.3", "another.app"), ("26.4", "Xcode_26.4.app")].map(|(v, to)| here.has_xcode(v, &apps.join(to))), [true, false, false]);
        assert!(here.xcode("26.4").err().unwrap().contains("no Xcode 26.4") && here.file("none").is_err());
        std::fs::remove_dir_all(&apps).unwrap();
        // This one is some machine.
        assert!(!Machine::here().version.is_empty());
    }

    #[test]
    fn a_step_knows_its_job_and_gives_the_next_ones_what_the_image_sets() {
        let vars = |more: &[(&str, &str)]| Job::of([("GITHUB_ACTIONS", "true"), ("GITHUB_SERVER_URL", "https://github.com"), ("GITHUB_REPOSITORY", "acme/app"), ("GITHUB_SHA", "abc"), ("RUNNER_TEMP", "/tmp"), ("GITHUB_ENV", "/tmp/env"), ("PATH", "/bin"), ("SUPERCI_TOKEN", "t"), ("ACTIONS_RUNTIME_TOKEN", "secret"), ("SUDO_USER", "runner"), ("CI", "true")].iter().chain(more).map(|(k, v)| (k.to_string(), v.to_string())));
        let j = vars(&[]).unwrap();
        assert_eq!((j.auth(), vars(&[("SUPERCI_TOKEN", "")]).unwrap().auth()), (Some(("x-access-token".into(), "t".into())), None));
        assert_eq!((j.env.into_iter().collect::<Vec<_>>(), j.token.as_str()), (vec![("PATH".to_string(), "/bin".to_string())], "t"));
        assert_eq!(vars(&[("SUPERCI_PATH", "/opt/mine:/bin")]).unwrap().env["PATH"], "/opt/mine:/bin", "sudo has another");
        for missing in ["GITHUB_ACTIONS", "GITHUB_SERVER_URL", "GITHUB_REPOSITORY", "GITHUB_SHA", "RUNNER_TEMP", "GITHUB_ENV"] { assert!(vars(&[(missing, "")]).is_none(), "{missing}") }
        assert!(vars(&[("GITHUB_ACTIONS", "false")]).is_none() && Job::of(std::iter::empty()).is_none(), "nobody's own computer is changed");
        let image = Image { env: vec![("A".into(), "1".into()), ("B".into(), "two\nlines".into())], ..Image::default() };
        let said = environment(&image);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!((lines[1], lines[4], lines[5]), ("1", "two", "lines"));
        assert!(lines[0].strip_prefix("A<<").is_some_and(|e| e == lines[2]) && lines[3].strip_prefix("B<<").is_some_and(|e| e == lines[6]));
        let kept = std::env::temp_dir().join(format!("superci-step-{}.json", std::process::id()));
        assert!(!there("ios", &kept));
        Image { parts: vec![image::Made { name: "ios".into(), ..Default::default() }], ..Image::default() }.write(&kept).unwrap();
        assert!(there("ios", &kept) && !there("tv", &kept));
        std::fs::remove_file(&kept).unwrap();
    }
}
