//! A test job inside a VM: what SuperCI's network gives it and what it refuses, a `check:` line each.
//! Usage: superci-vm-check SERVER (an address on the computer the test lets through, which sends what it has).
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

fn main() {
    let server: SocketAddr = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("SERVER");
    let again = TcpStream::connect("169.254.169.254:80").and_then(|mut s| {
        s.write_all(b"GET /superci/config HTTP/1.1\r\n\r\n")?;
        let mut b = String::new();
        s.read_to_string(&mut b)?;
        Ok(b.lines().next().unwrap_or_default().to_string())
    });
    println!("check: config again: {}", again.unwrap_or_else(|e| e.to_string()));
    let elsewhere = SocketAddr::new(server.ip(), server.port() ^ 1);
    for to in ["192.168.1.1:80".parse().unwrap(), "10.255.0.1:80".parse().unwrap(), elsewhere] {
        let r = TcpStream::connect_timeout(&to, Duration::from_secs(3));
        println!("check: {to} {}", if r.is_ok() { "open" } else { "refused" });
    }
    let dns = UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        s.send_to(b"superci.dev", "10.0.2.2:53")?;
        let mut b = [0; 512];
        let (n, from) = s.recv_from(&mut b)?;
        Ok(format!("{} from {from}", String::from_utf8_lossy(&b[..n])))
    });
    println!("check: dns: {}", dns.unwrap_or_else(|e| e.to_string()));
    let start = Instant::now();
    let got = TcpStream::connect_timeout(&server, Duration::from_secs(3)).map(|mut s| {
        let mut b = vec![0; 1 << 20];
        let mut n = 0;
        while let Ok(k @ 1..) = s.read(&mut b) { n += k }
        n
    });
    let secs = start.elapsed().as_secs_f64();
    match got {
        Ok(n) => println!("check: download {} MB in {secs:.2} s = {:.0} MB/s", n >> 20, (n >> 20) as f64 / secs),
        Err(e) => println!("check: download failed: {e}"),
    }
}
