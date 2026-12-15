//! A job's Docker Hub mirror: the computer keeps the layers its jobs pull (each by its digest, checked as it comes, so
//! one repository's job never gets what another's put there: a layer is the same bytes for all). Docker in the job's
//! VM is pointed here (`registry-mirrors`, at the metadata address); what Docker Hub answers for a name or tag always
//! comes from Docker Hub (anonymously: public images; a private one fails here and Docker asks Docker Hub itself).
use crate::faults::Step;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The metadata address's port it is reached at.
pub const PORT: u16 = 83;
const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";

/// Serves the mirror on 127.0.0.1, its layers kept in `dir` (past their age, or beyond `most_gb`, removed first).
pub fn serve(dir: &Path, most_gb: u64) -> std::io::Result<SocketAddr> {
    std::fs::create_dir_all(dir).step()?;
    crate::cache::tidy(dir, most_gb << 30);
    let l = TcpListener::bind("127.0.0.1:0").step()?;
    let at = l.local_addr().step()?;
    let dir = dir.to_path_buf();
    std::thread::spawn(move || l.incoming().flatten().for_each(|c| {
        let dir = dir.clone();
        std::thread::spawn(move || { let _ = answer(c, &dir); });
    }));
    Ok(at)
}

fn reply(c: &mut TcpStream, status: u16, headers: &str, body: &[u8]) -> std::io::Result<()> {
    write!(c, "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n{headers}\r\n", body.len()).step()?;
    c.write_all(body)
}

/// A repository's name and what is asked of it: `/v2/<name>/manifests/<ref>` or `/v2/<name>/blobs/<digest>`.
fn parse(path: &str) -> Option<(&str, &str, &str)> {
    let rest = path.strip_prefix("/v2/")?;
    let (name, what, at) = rest.rsplit_once("/manifests/").map(|(n, a)| (n, "manifests", a)).or_else(|| rest.rsplit_once("/blobs/").map(|(n, a)| (n, "blobs", a)))?;
    let ok = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/:".contains(&b)) && !s.contains("..");
    (ok(name) && ok(at)).then_some((name, what, at))
}

fn answer(mut c: TcpStream, dir: &Path) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(60))).step()?;
    let mut r = BufReader::new(c.try_clone().step()?);
    let mut line = String::new();
    r.read_line(&mut line).step()?;
    let (method, path) = { let mut w = line.split_whitespace(); (w.next().unwrap_or_default().to_string(), w.next().unwrap_or_default().to_string()) };
    let mut accept = String::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).step()? == 0 || h.trim().is_empty() { break }
        if let Some((k, v)) = h.split_once(':') { if k.trim().eq_ignore_ascii_case("accept") { accept = if accept.is_empty() { v.trim().to_string() } else { format!("{accept}, {}", v.trim()) } } }
    }
    let head = method == "HEAD";
    if method != "GET" && !head { return reply(&mut c, 405, "", b"") }
    if path == "/v2/" || path == "/v2" { return reply(&mut c, 200, "content-type: application/json\r\ndocker-distribution-api-version: registry/2.0\r\n", b"{}") }
    // Docker with containerd's image store says the registry it stands in for (?ns=docker.io): only Docker Hub's is kept.
    let (path, query) = path.split_once('?').unwrap_or((&path, ""));
    if query.split('&').any(|p| p.strip_prefix("ns=").is_some_and(|ns| ns != "docker.io")) { return reply(&mut c, 404, "", b"") }
    let Some((name, what, at)) = parse(path) else { return reply(&mut c, 404, "", b"") };
    let (mut reg, _) = crate::image::Registry::of(&format!("docker.io/{name}"));
    if what == "manifests" {
        let mut got = match reg.get(&format!("manifests/{at}"), if accept.is_empty() { ACCEPT } else { &accept }) { Ok(g) => g, Err(e) => return reply(&mut c, 502, "", e.as_bytes()) };
        let status = got.status().as_u16();
        let header = |k: &str| got.headers().get(k).and_then(|v| v.to_str().ok()).map(|v| format!("{k}: {v}\r\n")).unwrap_or_default();
        let headers = header("content-type") + &header("docker-content-digest");
        let body = got.body_mut().with_config().limit(16 << 20).read_to_vec().unwrap_or_default();
        return if head { write!(c, "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n{headers}\r\n", body.len()) } else { reply(&mut c, status, &headers, &body) }
    }
    // A layer: from the computer when kept, else from Docker Hub, kept as it is given on (only when its digest holds).
    let Some(hex) = at.strip_prefix("sha256:").filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())) else { return reply(&mut c, 404, "", b"") };
    let file = dir.join(format!("sha256-{hex}"));
    if let Ok(mut f) = std::fs::File::open(&file) {
        let _ = f.set_modified(SystemTime::now());
        let size = f.metadata().step()?.len();
        write!(c, "HTTP/1.1 200 X\r\ncontent-length: {size}\r\ncontent-type: application/octet-stream\r\ndocker-content-digest: {at}\r\nconnection: close\r\n\r\n").step()?;
        return if head { Ok(()) } else { std::io::copy(&mut f, &mut c).map(|_| ()) }
    }
    let mut got = match reg.get(&format!("blobs/{at}"), "*/*") { Ok(g) => g, Err(e) => return reply(&mut c, 502, "", e.as_bytes()) };
    if got.status() != 200 { return reply(&mut c, got.status().as_u16(), "", b"") }
    let size = got.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    let Some(size) = size else { return reply(&mut c, 502, "", b"no length") };
    write!(c, "HTTP/1.1 200 X\r\ncontent-length: {size}\r\ncontent-type: application/octet-stream\r\ndocker-content-digest: {at}\r\nconnection: close\r\n\r\n").step()?;
    if head { return Ok(()) }
    let part: PathBuf = file.with_extension(format!("part-{}-{:?}", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
    let mut out = std::fs::File::create(&part).ok();
    let (mut hash, mut buf, mut body, mut held) = (Sha256::new(), vec![0; 1 << 20], got.body_mut().with_config().limit(u64::MAX).reader(), vec![]);
    loop {
        // (Read from the registry and given on to the job a piece behind: either failing, nothing is kept.)
        let given = body.read(&mut buf).and_then(|n| {
            if n == 0 { return Ok(0) }
            hash.update(&buf[..n]);
            // (Not kept when it cannot be written here: given on all the same.)
            out = out.take().and_then(|mut o| o.write_all(&buf[..n]).map(|()| o).ok());
            c.write_all(&std::mem::replace(&mut held, buf[..n].to_vec())).map(|()| n)
        });
        match given { Ok(0) => break, Ok(_) => {}, Err(e) => { drop(out); let _ = std::fs::remove_file(&part); return Err(e) } }
    }
    // (Its last piece given only once it is kept: a job that has it all and asks again finds it here.)
    let kept = if out.is_some() && format!("{:x}", hash.finalize()) == hex { std::fs::rename(&part, &file) } else { std::fs::remove_file(&part) };
    c.write_all(&held).and(kept)
}
