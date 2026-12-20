//! rustc's twin on an x64 job: Rust's own arm64 rustc of the same version, building for x86_64.
//! rustdoc likewise, by the name it is started as.
//! - Every unit is built with `--target x86_64-unknown-linux-gnu`, as the x64 rustc would build it natively.
//! - `-vV` says the x64 host, so cargo lays out and fingerprints as on x64.
//! - Proc-macros are loaded by the compiler itself, so they are built for arm64 (linked by rust-lld). The libraries
//!   they use are built again for arm64 in `<out-dir>/host/`, each from the command it was first built with.
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

fn arm() -> &'static str {
    static T: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    T.get_or_init(|| if std::env::args().next().unwrap_or_default().ends_with("rustdoc") { "/.arm/rust/bin/rustdoc" } else { "/.arm/rust/bin/rustc" })
}
const X64: &str = "x86_64-unknown-linux-gnu";
const LLD: &str = "/.arm/rust/lib/rustlib/aarch64-unknown-linux-gnu/bin/rust-lld";
const HOST_LIBS: &str = "/.twin/rust-host-libs";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-vV" || a == "-V" || a == "--version") && !args.iter().any(|a| a == "-" || a.ends_with(".rs")) {
        let out = Command::new(arm()).args(&args).output().unwrap_or_else(|e| die(&format!("{}: {e}", arm())));
        let text = String::from_utf8_lossy(&out.stdout).replace("host: aarch64-unknown-linux-gnu", &format!("host: {X64}"));
        let _ = std::io::stdout().write_all(text.as_bytes());
        let _ = std::io::stderr().write_all(&out.stderr);
        exit(out.status.code().unwrap_or(1));
    }
    // (Its sysroot, asked for, is the x64 toolchain's, as the x64 rustc would say: a tool that starts the sysroot's own
    // rustdoc or rustc (supercov's doc tests, wasm-pack's target check) starts the x64 one, so this twin, building for
    // x86_64; the arm64 rustdoc started directly built for aarch64 and found none of the x64 crates.)
    if let Some(x64) = asked_sysroot(&args) {
        let mut a = if args.iter().any(|a| a == "--target" || a.starts_with("--target=")) { vec![] } else { vec!["--target".to_string(), X64.to_string()] };
        a.extend(args.iter().cloned());
        let out = Command::new(arm()).args(&a).stdin(Stdio::inherit()).output().unwrap_or_else(|e| die(&format!("{}: {e}", arm())));
        let text: String = String::from_utf8_lossy(&out.stdout).lines().map(|l| if l == "/.arm/rust" { format!("{x64}\n") } else { format!("{l}\n") }).collect();
        let _ = std::io::stdout().write_all(text.as_bytes());
        let _ = std::io::stderr().write_all(&out.stderr);
        exit(out.status.code().unwrap_or(1));
    }
    if args.iter().any(|a| a == "--target" || a.starts_with("--target=")) { exec(args) }
    // (A proc-macro unit has that crate type alone; cargo's own query of the target names every type with --print.)
    let types = crate_types(&args);
    if !types.is_empty() && types.iter().all(|t| t == "proc-macro") && !args.iter().any(|a| a.starts_with("--print")) {
        exec(host_args(&args, true));
    }
    record(&args);
    let mut a = vec!["--target".to_string(), X64.to_string()];
    // (Rust's x64 rustc links x86_64 programs with its own rust-lld, a default built into that rustc alone.)
    if !args.iter().any(|a| a.contains("linker-features") || a.contains("link-self-contained") || a.contains("linker=")) {
        // (Stable rustc takes no -C linker-features: the same links through cc's own flags.)
        a.extend(["-C".into(), "link-arg=-fuse-ld=lld".into(), "-C".into(), "link-arg=-B/.arm/rust/lib/rustlib/aarch64-unknown-linux-gnu/bin/gcc-ld".into()]);
    }
    a.extend(args);
    exec(a)
}

/// The x64 toolchain's root when the command asks for the sysroot (`--print sysroot`, alone or among other prints):
/// where the x86_64 standard library this twin builds with links to (`<toolchain>/lib/rustlib/x86_64-unknown-linux-gnu`).
fn asked_sysroot(args: &[String]) -> Option<String> {
    let asked = args.iter().enumerate().any(|(i, a)| a == "--print=sysroot" || (a == "--print" && args.get(i + 1).is_some_and(|v| v == "sysroot")));
    if !asked { return None }
    let std = fs::read_link(format!("/.arm/rust/lib/rustlib/{X64}")).ok()?;
    Some(std.parent()?.parent()?.parent()?.to_string_lossy().to_string())
}

fn die(m: &str) -> ! { eprintln!("rustc twin: {m}"); exit(101) }

fn exec(args: Vec<String>) -> ! {
    let e = Command::new(arm()).args(&args).exec();
    die(&format!("{}: {e}", arm()))
}

fn crate_types(args: &[String]) -> Vec<String> {
    let mut t = vec![];
    for (i, a) in args.iter().enumerate() {
        if a == "--crate-type" { if let Some(v) = args.get(i + 1) { t.extend(v.split(',').map(str::to_string)) } }
        else if let Some(v) = a.strip_prefix("--crate-type=") { t.extend(v.split(',').map(str::to_string)) }
    }
    t
}

fn value(args: &[String], flag: &str) -> Option<String> {
    let eq = format!("{flag}=");
    args.iter().enumerate().find_map(|(i, a)| if a == flag { args.get(i + 1).cloned() } else { a.strip_prefix(&eq).map(str::to_string) })
}

fn codegen(args: &[String], key: &str) -> Option<String> {
    let pre = format!("{key}=");
    args.iter().enumerate().find_map(|(i, a)| {
        let v = if a == "-C" { args.get(i + 1)?.as_str() } else { a.strip_prefix("-C")? };
        v.strip_prefix(&pre).map(str::to_string)
    })
}

/// The library's own file stem, `lib<name><extra-filename>`, and its out dir.
fn lib_of(args: &[String]) -> Option<(PathBuf, String)> {
    if !crate_types(args).iter().any(|t| t == "lib" || t == "rlib") { return None }
    let name = value(args, "--crate-name")?;
    let extra = codegen(args, "extra-filename").unwrap_or_default();
    Some((PathBuf::from(value(args, "--out-dir")?), format!("lib{name}{extra}")))
}

/// Each library's command kept, should a proc-macro need it for arm64: `<out-dir>/host/.cmd/<stem>`.
fn record(args: &[String]) {
    let Some((dir, stem)) = lib_of(args) else { return };
    let cmd = dir.join("host/.cmd");
    let _ = fs::create_dir_all(&cmd);
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut s = String::new();
    s.push_str(&cwd.to_string_lossy()); s.push('\0');
    s.push_str(&args.len().to_string()); s.push('\0');
    for a in args { s.push_str(a); s.push('\0') }
    for (k, v) in std::env::vars() { s.push_str(&k); s.push('='); s.push_str(&v); s.push('\0') }
    let tmp = cmd.join(format!(".{stem}.{}", std::process::id()));
    if fs::write(&tmp, s).is_ok() { let _ = fs::rename(&tmp, cmd.join(&stem)); }
}

/// Arguments for an arm64 build: externs and dependency dirs pointed at `host/`, built there first if need be.
fn host_args(args: &[String], link: bool) -> Vec<String> {
    let mut out = vec![];
    let mut deps = vec![];
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let (flag, v, two) = if a == "--extern" || a == "-L" { (a.as_str(), args.get(i + 1).cloned().unwrap_or_default(), true) } else { ("", String::new(), false) };
        if two {
            i += 2;
            if flag == "--extern" {
                let v = match v.split_once('=') {
                    Some((n, p)) if p.ends_with(".rlib") || p.ends_with(".rmeta") => format!("{n}={}", host_lib(Path::new(p)).display()),
                    _ => v,
                };
                out.push("--extern".into()); out.push(v);
            } else {
                if let Some(d) = v.strip_prefix("dependency=") { deps.push(format!("dependency={d}/host")) }
                out.push("-L".into()); out.push(v);
            }
            continue;
        }
        out.push(a.clone());
        i += 1;
    }
    for d in deps { out.push("-L".into()); out.push(d) }
    if link {
        out.extend(["-C".into(), format!("linker={LLD}"), "-C".into(), "linker-flavor=ld.lld".into(), "-L".into(), format!("native={HOST_LIBS}")]);
    }
    out
}

/// The arm64 build of the library at `p` (an x64 .rlib or .rmeta), made from its recorded command if not there yet.
fn host_lib(p: &Path) -> PathBuf {
    let dir = p.parent().unwrap_or(Path::new("."));
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let host = dir.join("host");
    let want = host.join(format!("{stem}.rlib"));
    let ext = p.extension().unwrap_or_default().to_string_lossy().to_string();
    let answer = host.join(format!("{stem}.{ext}"));
    let lock = host.join(format!(".{stem}.lock"));
    loop {
        if fresh(&want, p) { return answer }
        match fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
            Ok(_) => break,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
    let built = (|| {
        if fresh(&want, p) { return Ok(()) }
        let rec = fs::read(host.join(".cmd").join(&stem)).map_err(|e| format!("no command for {stem}: {e}"))?;
        let parts: Vec<String> = rec.split(|b| *b == 0).map(|b| String::from_utf8_lossy(b).to_string()).collect();
        let cwd = parts.first().cloned().unwrap_or_default();
        let n: usize = parts.get(1).and_then(|n| n.parse().ok()).unwrap_or(0);
        let args: Vec<String> = parts[2..2 + n].to_vec();
        let env: HashMap<String, String> = parts[2 + n..].iter().filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string()))).collect();
        let mut a = vec![];
        let mut i = 0;
        while i < args.len() {
            let x = &args[i];
            if x == "--out-dir" { a.push(x.clone()); a.push(format!("{}/host", args.get(i + 1).cloned().unwrap_or_default())); i += 2; continue }
            if let Some(d) = x.strip_prefix("--out-dir=") { a.push(format!("--out-dir={d}/host")); i += 1; continue }
            if x == "--emit" { a.push("--emit=metadata,link".into()); i += 2; continue }
            if x.starts_with("--emit=") { a.push("--emit=metadata,link".into()); i += 1; continue }
            if x == "-C" && args.get(i + 1).is_some_and(|v| v.starts_with("incremental=")) { i += 2; continue }
            if x.starts_with("-Cincremental=") { i += 1; continue }
            if x == "--json" || x == "--error-format" { i += 2; continue }
            if x.starts_with("--json=") || x.starts_with("--error-format=") { i += 1; continue }
            a.push(x.clone());
            i += 1;
        }
        let a = host_args(&a, false);
        let out = Command::new("/.arm/rust/bin/rustc").args(&a).current_dir(&cwd).env_clear().envs(&env).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(format!("{stem} for arm64: {}", String::from_utf8_lossy(&out.stderr))) }
    })();
    let _ = fs::remove_file(&lock);
    if let Err(e) = built { die(&e) }
    answer
}

fn fresh(host: &Path, x64: &Path) -> bool {
    let m = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    match (m(host), m(x64)) { (Some(h), Some(x)) => h >= x, _ => false }
}
