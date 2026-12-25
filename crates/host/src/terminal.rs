//! The terminal of the person at this computer, given to a shell in a VM: each key as it is pressed goes there, and what
//! the shell says is shown as it is.
use crate::faults::Step;
use std::io::{Read, Write};
use std::net::TcpStream;
use superci_job::serve::{sized, typed};

/// Until the shell ends. (Not a terminal, a file or a pipe: what is in it is typed, and then its end.)
pub fn on(shell: TcpStream) -> std::io::Result<()> {
    let _raw = crate::os::raw();
    let mut from = shell.try_clone().step()?;
    // (Two say things to it, each piece whole.)
    let to = std::sync::Arc::new(std::sync::Mutex::new(shell));
    let ends = to.clone();
    let tell = move |piece: Vec<u8>| to.lock().is_ok_and(|mut t| t.write_all(&piece).is_ok());
    let sizes = tell.clone();
    std::thread::spawn(move || {
        let mut b = [0; 4096];
        while std::io::stdin().read(&mut b).ok().filter(|n| *n > 0).is_some_and(|n| tell(typed(&b[..n]))) {}
        // (A terminal's own end is a key like the others; a file's is that no more comes.)
        let _ = ends.lock().map(|t| t.shutdown(std::net::Shutdown::Write));
    });
    std::thread::spawn(move || {
        let mut was = crate::os::screen();
        // (As long as this program runs, which ends with its shell.)
        loop {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let now = crate::os::screen();
            now.filter(|_| now != was).map(|s| sizes(sized(s)));
            was = now;
        }
    });
    let (mut b, mut out) = (vec![0; 64 << 10], std::io::stdout());
    std::iter::from_fn(|| from.read(&mut b).ok().filter(|n| *n > 0).map(|n| b[..n].to_vec())).try_for_each(|said| out.write_all(&said).and_then(|()| out.flush())).step()
}
