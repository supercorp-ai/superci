//! One job's VM, in a process of its own (`superci-host job --dir=…`): started by the service in a process group
//! of its own, it outlives the service, so a service updated or started again finds it running and adopts it (see
//! `Vms::adopt`). Its folder holds what it was given (`job.json`), what the service knows of it (`state.json`), its
//! `lock` (held while it runs), the job's own disk while it runs, and its VM's console.
use crate::faults::Step;
use serde_json::Value;
use std::path::Path;

/// What a job's VM is given, kept in its folder by the service.
pub fn write(dir: &Path, job: &Value) -> std::io::Result<()> {
    std::fs::create_dir_all(dir).step()?;
    std::fs::write(dir.join("job.json"), job.to_string())
}

/// Runs the job in `dir` to its end: the image's disk read-only under a disk of its own (sparse, its size), its
/// script run as root in that root, ended at its longest time.
pub fn run(dir: &Path, kit: Option<&str>) -> Result<String, String> {
    use serde_json::json;
    use std::time::Duration;
    let job: Value = std::fs::read_to_string(dir.join("job.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).ok_or("no job.json")?;
    // A macOS job: in a macOS VM from its image, its script read at the metadata address.
    #[cfg(target_os = "macos")]
    if job["os"] == "macos" {
        // (Its cache node, as a Linux job's; no Docker, so no mirror.)
        let (text, gb) = (|k: &str| job[k].as_str().unwrap_or_default().to_string(), job["cache_gb"].as_u64().unwrap_or(20));
        let forward = vec![(crate::cache::PORT, crate::cache::serve(&text("plane"), Path::new(&text("cache")), gb, true, &dir.join("steps")).step().map_err(|e| format!("its cache: {e}"))?)];
        let ended = crate::macos::run(crate::macos::Boot {
            forward,
            image: job["image"].as_str().unwrap_or_default().into(), dir: dir.to_path_buf(), cpus: job["cpu"].as_u64().unwrap_or(2) as u32, memory_mb: job["memory_mb"].as_u64().unwrap_or(4096),
            script: crate::steps::watched(job["script"].as_str().unwrap_or_default(), true).into_bytes(), most: Duration::from_secs(job["max_minutes"].as_u64().unwrap_or(360) * 60),
        }).step()?;
        return Ok(if ended.over { "its longest time passed".to_string() } else { ended.status })
    }
    let kit = &crate::vm::Kit::find(kit).step()?;
    let own = dir.join("own.raw");
    crate::os::sparse(&own, job["disk_gb"].as_u64().unwrap_or(60) << 30).step().map_err(|e| format!("its disk: {e}"))?;
    let mut config = json!({
        "root": { "base": crate::vm::disk_device(0), "own": crate::vm::disk_device(1) },
        "run": ["/bin/bash", "-c", crate::steps::watched(job["script"].as_str().unwrap_or_default(), false)],
        "env": { "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": "/root" },
    });
    // (A disk whose image boots with its own systemd: booted so, Docker's settings written in before it starts, as the
    // job's script writes them where superci-init alone runs it.)
    if crate::image::boots_systemd(job["disk"].as_str().unwrap_or_default()) {
        config["boot"] = "systemd".into();
        config["docker"] = json!({ "registry-mirrors": [format!("http://169.254.169.254:{}", crate::mirror::PORT)], "insecure-registries": [format!("169.254.169.254:{}", crate::mirror::PORT)], "max-concurrent-downloads": 16 });
    }
    // Its cache node and its Docker Hub mirror (the layers its jobs pulled, kept by digest), at the metadata address.
    let (text, gb) = (|k: &str| job[k].as_str().unwrap_or_default().to_string(), job["cache_gb"].as_u64().unwrap_or(20));
    let forward = vec![
        (crate::cache::PORT, crate::cache::serve(&text("plane"), Path::new(&text("cache")), gb, false, &dir.join("steps")).step().map_err(|e| format!("its cache: {e}"))?),
        (crate::mirror::PORT, crate::mirror::serve(Path::new(&text("registry")), gb).step().map_err(|e| format!("its registry mirror: {e}"))?),
    ];
    let boot = crate::vm::Boot {
        cpus: job["cpu"].as_u64().unwrap_or(2) as u32, memory_mb: job["memory_mb"].as_u64().unwrap_or(4096),
        kernel: crate::kernel::beside(Path::new(job["disk"].as_str().unwrap_or_default())),
        disks: vec![(job["disk"].as_str().unwrap_or_default().into(), true), (own.clone(), false)],
        config: config.to_string().into_bytes(), forward, dir: dir.to_path_buf(),
        most: Duration::from_secs(job["max_minutes"].as_u64().unwrap_or(360) * 60),
        rosetta: job["x64"] == true,
    };
    let ended = crate::vm::run(kit, boot);
    let _ = std::fs::remove_file(&own);
    let ended = ended.step()?;
    Ok(if ended.over { "its longest time passed".to_string() } else { ended.status })
}
