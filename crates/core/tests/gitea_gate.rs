//! What stands before Docker on a Gitea job's machine (`gitea_gate.py`), as it runs: a Docker and a control plane that
//! stand in, each on this computer.
#![cfg(unix)]
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};

struct Gate { child: std::process::Child, dir: std::path::PathBuf, /** What reached Docker. */ docker: Arc<Mutex<Vec<String>>>, /** What the control plane says, in turn (the last one on). */ said: Arc<Mutex<Vec<(u16, String)>>>, asked: Arc<Mutex<Vec<String>>> }
impl Drop for Gate { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); let _ = std::fs::remove_dir_all(&self.dir); } }

/// A request's head, read to its end.
fn head(s: &mut impl Read) -> String {
    let (mut all, mut b) = (vec![], [0u8; 1]);
    while !all.ends_with(b"\r\n\r\n") { if s.read(&mut b).unwrap_or(0) == 0 { break } all.push(b[0]); }
    String::from_utf8_lossy(&all).to_string()
}

fn gate(said: &[(u16, &str)], waits: &str) -> Gate {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    // (Short: a socket's path may be 104 characters.)
    let dir = std::path::PathBuf::from("/tmp").join(format!("sgate-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).unwrap();
    let (docker, asked): (Arc<Mutex<Vec<String>>>, Arc<Mutex<Vec<String>>>) = Default::default();
    let said = Arc::new(Mutex::new(said.iter().map(|(s, t)| (*s, t.to_string())).collect::<Vec<_>>()));
    let door = UnixListener::bind(dir.join("docker")).unwrap();
    let seen = docker.clone();
    std::thread::spawn(move || for mut c in door.incoming().flatten() {
        let seen = seen.clone();
        std::thread::spawn(move || {
            let h = head(&mut c);
            seen.lock().unwrap().push(h.clone());
            // A hijacked connection, as `docker attach` makes: both ways until either ends.
            if h.contains("Upgrade: tcp") {
                let _ = c.write_all(b"HTTP/1.1 101 UPGRADED\r\n\r\n");
                let mut b = [0u8; 64];
                while let Ok(n) = c.read(&mut b) { if n == 0 { break } let _ = c.write_all(&b[..n].to_ascii_uppercase()); }
                return
            }
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK");
        });
    });
    let plane = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let link = format!("http://{}/gitea/check?gt=7&t=abc", plane.local_addr().unwrap());
    let (s, a) = (said.clone(), asked.clone());
    std::thread::spawn(move || for mut c in plane.incoming().flatten() {
        a.lock().unwrap().push(head(&mut c).lines().next().unwrap_or_default().to_string());
        let (status, text) = { let mut s = s.lock().unwrap(); if s.len() > 1 { s.remove(0) } else { s[0].clone() } };
        let _ = c.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).as_bytes());
    });
    let child = std::process::Command::new("python3").arg("-c").arg(superci_core::gitea::GATE).arg(dir.join("gate")).arg(link)
        .env("SUPERCI_GATE_DOCKER", dir.join("docker")).env("SUPERCI_GATE_WAITS", waits).env("no_proxy", "127.0.0.1").spawn().unwrap();
    for _ in 0..200 { if UnixStream::connect(dir.join("gate")).is_ok() { break } std::thread::sleep(std::time::Duration::from_millis(50)) }
    Gate { child, dir, docker, said, asked }
}

fn send(g: &Gate, request: &str) -> String {
    let mut c = UnixStream::connect(g.dir.join("gate")).unwrap();
    c.write_all(request.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    out
}

const PULL: &str = "POST /v1.43/images/create?fromImage=x HTTP/1.1\r\nHost: docker\r\nContent-Length: 0\r\n\r\n";

#[test]
fn nothing_but_whether_docker_is_up_reaches_it_before_the_job_may_run() {
    let g = gate(&[(200, "no: the queue takes no forks")], "5");
    // Asked with another request behind it, on the same connection: that one is not passed on.
    let up = send(&g, &format!("GET /_ping HTTP/1.1\r\nHost: docker\r\nConnection: keep-alive\r\n\r\n{PULL}"));
    assert!(up.starts_with("HTTP/1.1 200") && g.asked.lock().unwrap().is_empty(), "{up}");
    assert!(g.docker.lock().unwrap().iter().all(|h| h.starts_with("GET /_ping ") && h.contains("Connection: close")), "{:?}", g.docker.lock().unwrap());
    // One with a body, or an upgrade, said to come with it: neither is.
    send(&g, &format!("GET /v1.43/version HTTP/1.1\r\nHost: docker\r\nContent-Length: {}\r\nUpgrade: tcp\r\n\r\n{PULL}", PULL.len()));
    for not_up in [PULL, "GET /v1.43/containers/json HTTP/1.1\r\nHost: docker\r\n\r\n", "POST /_ping HTTP/1.1\r\nHost: docker\r\n\r\n", "GET /_ping/../containers/json HTTP/1.1\r\nHost: docker\r\n\r\n", "nonsense\r\n\r\n"] {
        let no = send(&g, not_up);
        assert!(no.starts_with("HTTP/1.1 403") && no.contains("SuperCI did not run this job: the queue takes no forks"), "{no}");
    }
    let docker = g.docker.lock().unwrap().clone();
    assert!(docker.len() == 2 && docker[1].starts_with("GET /v1.43/version ") && !docker[1].contains("Upgrade") && !docker[1].contains("Content-Length"), "{docker:?}");
    // Asked once: its answer is kept.
    assert_eq!(*g.asked.lock().unwrap(), ["POST /gitea/check?gt=7&t=abc HTTP/1.1"]);
}

#[test]
fn a_job_that_may_run_has_docker_whole() {
    // (Not known at first, and a control plane that fails: asked again.)
    let g = gate(&[(200, "not known yet: its runner has no job"), (500, "x"), (200, "ok")], "20");
    assert!(send(&g, PULL).starts_with("HTTP/1.1 200"));
    assert_eq!(g.asked.lock().unwrap().len(), 3);
    assert!(send(&g, PULL).starts_with("HTTP/1.1 200") && g.asked.lock().unwrap().len() == 3);
    // Attached both ways, as a step's output is.
    let mut c = UnixStream::connect(g.dir.join("gate")).unwrap();
    c.write_all(b"POST /v1.43/containers/x/attach HTTP/1.1\r\nHost: docker\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n").unwrap();
    assert!(head(&mut c).starts_with("HTTP/1.1 101"));
    c.write_all(b"hello").unwrap();
    let mut b = [0u8; 5];
    c.read_exact(&mut b).unwrap();
    assert_eq!(&b, b"HELLO");
}

#[test]
fn a_control_plane_that_says_neither_lets_nothing_through() {
    for said in [(503, "down"), (200, "not known yet: its runner has no job"), (200, "")] {
        let g = gate(&[said], "1");
        let no = send(&g, PULL);
        assert!(no.starts_with("HTTP/1.1 403") && g.docker.lock().unwrap().is_empty(), "{no}");
        // Not kept: once it says so, the job has Docker.
        *g.said.lock().unwrap() = vec![(200, "ok".into())];
        assert!(send(&g, PULL).starts_with("HTTP/1.1 200"));
    }
}
