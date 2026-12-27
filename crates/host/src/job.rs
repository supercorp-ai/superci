//! One job's VM, in a process of its own (`superci-host job --dir=…`): started by the service in a process group
//! of its own, it outlives the service, so a service updated or started again finds it running and adopts it (see
//! `Vms::adopt`). Its folder holds what it was given (`job.json`), what the service knows of it (`state.json`), its
//! `lock` (held while it runs), the job's own disk while it runs, and its VM's console.
use crate::faults::Step;
use serde_json::Value;
use std::path::Path;

/// What a job's VM is given, kept in its folder by the service: this user's alone, as it has the runner's one-time
/// registration in it (and the folder, the job's own disk).
pub fn write(dir: &Path, job: &Value) -> std::io::Result<()> {
    crate::os::private_dir(dir)?;
    crate::os::private_file(&dir.join("job.json"), job.to_string().as_bytes())
}

/// Runs the job in `dir` to its end: the image's disk read-only under a disk of its own (sparse, its size), its
/// script run as root in that root, ended at its longest time.
pub fn run(dir: &Path, kit: Option<&str>) -> Result<String, String> {
    use serde_json::json;
    use std::time::Duration;
    let job: Value = std::fs::read_to_string(dir.join("job.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).ok_or("no job.json")?;
    // A job with an image of its own: taken here, its image made unless it is there, before its VM is started; nothing
    // more to do where that cannot be (GitHub was told why).
    let ready = match job["own"].is_object() {
        true => match crate::images::ready(&job, dir).step()? { Ok(r) => Some(r), Err(said) => return Ok(said) },
        false => None,
    };
    // (What its VM asks for then: the job and its runner's registration, for GitHub's worker there.)
    let served = ready.as_ref().map(|r| r.serve(&job)).transpose().step()?;
    let script = match &served { Some((_, word)) => crate::images::told(job["script"].as_str().unwrap_or_default(), word), None => job["script"].as_str().unwrap_or_default().to_string() };
    let asks = served.as_ref().map(|(at, _)| (crate::images::PORT, *at));
    let done = |ended: Result<String, String>| ready.iter().fold(ended, |ended, r| r.done(ended));
    // A macOS job: in a macOS VM from its image, its script read at the metadata address.
    #[cfg(target_os = "macos")]
    if job["os"] == "macos" {
        // (Its cache node, as a Linux job's; no Docker, so no mirror.)
        let (text, gb) = (|k: &str| job[k].as_str().unwrap_or_default().to_string(), job["cache_gb"].as_u64().unwrap_or(20));
        let mut forward = vec![(crate::cache::PORT, crate::cache::serve(&text("plane"), Path::new(&text("cache")), gb, true, &dir.join("steps")).step().map_err(|e| format!("its cache: {e}"))?)];
        forward.extend(asks);
        let image = ready.as_ref().map_or_else(|| job["image"].as_str().unwrap_or_default().into(), |r| r.image.clone());
        let ended = crate::macos::run(crate::macos::Boot {
            forward,
            image, dir: dir.to_path_buf(), cpus: job["cpu"].as_u64().unwrap_or(2) as u32, memory_mb: job["memory_mb"].as_u64().unwrap_or(4096),
            script: crate::steps::watched(&script, true).into_bytes(), most: Duration::from_secs(job["max_minutes"].as_u64().unwrap_or(360) * 60),
        }).step();
        return done(ended.map(|e| if e.over { "its longest time passed".to_string() } else { e.status }))
    }
    let kit = &crate::vm::Kit::find(kit).step()?;
    let own = dir.join("own.raw");
    crate::os::sparse(&own, job["disk_gb"].as_u64().unwrap_or(60) << 30).step().map_err(|e| format!("its disk: {e}"))?;
    let mut config = json!({
        "root": { "base": crate::vm::disk_device(0), "own": crate::vm::disk_device(1) },
        "run": ["/bin/bash", "-c", crate::steps::watched(&script, false)],
        "env": { "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": "/root" },
    });
    // (Its image between the two, only read; GitHub's small one is what the VM starts from itself, alone or under another.)
    let disk = ready.as_ref().and_then(|r| r.on.clone()).unwrap_or_else(|| job["disk"].as_str().unwrap_or_default().into());
    let layer = ready.as_ref().filter(|r| r.on.is_none() || !r.image.is_dir()).map(|r| (r.image.clone(), true));
    layer.iter().for_each(|_| config["root"]["layer"] = crate::vm::disk_device(2).into());
    // (A disk whose image boots with its own systemd: booted so, Docker's settings written in before it starts, as the
    // job's script writes them where superci-init alone runs it.)
    if crate::image::boots_systemd(&disk.to_string_lossy()) {
        config["boot"] = "systemd".into();
        config["docker"] = json!({ "registry-mirrors": [format!("http://169.254.169.254:{}", crate::mirror::PORT)], "insecure-registries": [format!("169.254.169.254:{}", crate::mirror::PORT)], "max-concurrent-downloads": 16 });
    }
    // Its cache node and its Docker Hub mirror (the layers its jobs pulled, kept by digest), at the metadata address.
    let (text, gb) = (|k: &str| job[k].as_str().unwrap_or_default().to_string(), job["cache_gb"].as_u64().unwrap_or(20));
    let mut forward = vec![
        (crate::cache::PORT, crate::cache::serve(&text("plane"), Path::new(&text("cache")), gb, false, &dir.join("steps")).step().map_err(|e| format!("its cache: {e}"))?),
        (crate::mirror::PORT, crate::mirror::serve(Path::new(&text("registry")), gb).step().map_err(|e| format!("its registry mirror: {e}"))?),
    ];
    forward.extend(asks);
    let boot = crate::vm::Boot {
        cpus: job["cpu"].as_u64().unwrap_or(2) as u32, memory_mb: job["memory_mb"].as_u64().unwrap_or(4096),
        kernel: crate::kernel::beside(&disk),
        disks: [(disk, true), (own.clone(), false)].into_iter().chain(layer).collect(),
        config: config.to_string().into_bytes(), forward, dir: dir.to_path_buf(),
        most: Duration::from_secs(job["max_minutes"].as_u64().unwrap_or(360) * 60),
        rosetta: job["x64"] == true,
    };
    let ended = crate::vm::run(kit, boot);
    let _ = std::fs::remove_file(&own);
    done(ended.step().map(|e| if e.over { "its longest time passed".to_string() } else { e.status }))
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_jobs_folder_and_what_it_is_given_are_its_users_alone() {
        let jobs = std::env::temp_dir().join(format!("superci-host-job-{}", std::process::id()));
        let dir = jobs.join("a-job");
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        super::write(&dir, &serde_json::json!({ "script": "one" })).unwrap();
        assert_eq!((mode(&dir), mode(&dir.join("job.json"))), (0o700, 0o600));
        // A folder an older version made: made so too, and its file written anew.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(dir.join("job.json"), std::fs::Permissions::from_mode(0o644)).unwrap();
        super::write(&dir, &serde_json::json!({ "script": "two" })).unwrap();
        assert_eq!((mode(&dir), mode(&dir.join("job.json"))), (0o700, 0o600));
        assert_eq!(std::fs::read_to_string(dir.join("job.json")).unwrap(), r#"{"script":"two"}"#);
        std::fs::remove_dir_all(&jobs).unwrap();
    }
}
