//! The terminal of the person at this computer, given to a shell in a VM: each key as it is pressed goes there, and what
//! the shell says is shown as it is.
use std::io::{Read, Write};
use std::net::TcpStream;
use superci_job::serve::{sized, typed};

/// Until the shell ends. (Not a terminal, a file or a pipe: what is in it is typed, and then its end.)
pub fn on(shell: TcpStream) -> std::io::Result<()> {
    let _raw = crate::os::raw();
    let mut from = shell.try_clone()?;
    // (Two say things to it, each piece whole.)
    let to = std::sync::Arc::new(std::sync::Mutex::new(shell));
    let ends = to.clone();
    let tell = move |piece: Vec<u8>| to.lock().is_ok_and(|mut t| t.write_all(&piece).is_ok());
    let sizes = tell.clone();
    std::thread::spawn(move || {
        let mut b = [0; 4096];
        while let Ok(n) = std::io::stdin().read(&mut b) { if n == 0 || !tell(typed(&b[..n])) { break } }
        // (A terminal's own end is a key like the others; a file's is that no more comes.)
        let _ = ends.lock().map(|t| t.shutdown(std::net::Shutdown::Write));
    });
    std::thread::spawn(move || {
        let mut was = crate::os::screen();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let now = crate::os::screen();
            if let Some(s) = now.filter(|_| now != was) { if !sizes(sized(s)) { break } }
            was = now;
        }
    });
    let mut b = vec![0; 64 << 10];
    let mut out = std::io::stdout();
    while let Ok(n) = from.read(&mut b) { if n == 0 { break } out.write_all(&b[..n])?; out.flush()?; }
    Ok(())
}
