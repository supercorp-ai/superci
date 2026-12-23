//! A look inside an image: a shell in a VM started from it, on the terminal of the person at its computer (`serve`).
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::image::{self, Image};
use crate::machine::User;

/// Opens it, as `user`, where the image's job begins, with what it finds in its environment; until it ends.
pub fn open(at: &str, user: &User, term: &str, size: (u16, u16)) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let image = Image::read(Path::new(image::FILE));
    if let Some(down) = crate::services::up(&image.starts) { println!("{down}") }
    let (address, word) = at.trim_start_matches("http://").split_once('/').ok_or("no word in the address")?;
    let mut to = TcpStream::connect(address).map_err(e)?;
    write!(to, "POST /{word}/shell HTTP/1.1\r\n\r\n").map_err(e)?;
    let mut from = to.try_clone().map_err(e)?;

    let (mut ours, mut its) = (0, 0);
    // SAFETY: two numbers of this function's own; what is null is not asked for.
    if unsafe { libc::openpty(&mut ours, &mut its, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) } != 0 { return Err(e(std::io::Error::last_os_error())) }
    // SAFETY: just opened, and nobody else's.
    let (mut screen, its) = unsafe { (std::fs::File::from_raw_fd(ours), std::fs::File::from_raw_fd(its)) };
    let resize = |fd: i32, (columns, rows): (u16, u16)| {
        let s = libc::winsize { ws_row: rows, ws_col: columns, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: an open terminal and a size of its own.
        unsafe { libc::ioctl(fd, libc::TIOCSWINSZ as _, &s) };
    };
    resize(ours, size);

    let mut env = crate::machine::with(crate::machine::environment(user), &image.env);
    env.insert("TERM".into(), term.into());
    // (macOS says at each start of bash that zsh is its own now.)
    if cfg!(target_os = "macos") { env.insert("BASH_SILENCE_DEPRECATION_WARNING".into(), "1".into()); }
    let mut c = shell();
    c.envs(&env).current_dir(image.dir.clone().filter(|d| d.is_dir()).unwrap_or_else(|| user.home.clone()));
    let end = || its.try_clone().map(Stdio::from);
    c.stdin(end().map_err(e)?).stdout(end().map_err(e)?).stderr(end().map_err(e)?);
    user.runs(&mut c);
    // (Its session's own terminal: Ctrl-C and the like are its shell's.)
    unsafe { std::os::unix::process::CommandExt::pre_exec(&mut c, || { libc::ioctl(0, libc::TIOCSCTTY as _, 0); Ok(()) }); }
    let mut child = c.spawn().map_err(e)?;
    drop((c, its));

    let mut keys = screen.try_clone().map_err(e)?;
    std::thread::spawn(move || {
        while let Ok(piece) = piece(&mut from) {
            match piece { Piece::Typed(what) => if keys.write_all(&what).is_err() { break }, Piece::Sized(s) => resize(keys.as_raw_fd(), s) }
        }
        // (The person's terminal is gone: so is this one.)
        let _ = keys.write_all(&[4]);
    });
    let mut b = vec![0; 64 << 10];
    while let Ok(n) = screen.read(&mut b) { if n == 0 || to.write_all(&b[..n]).is_err() { break } }
    let _ = child.kill();
    let _ = child.wait();
    let _ = to.shutdown(std::net::Shutdown::Both);
    Ok(())
}

/// The shell itself.
fn shell() -> Command {
    let mut c = Command::new("/bin/bash");
    c.arg("-i").env_clear();
    c
}

enum Piece { Typed(Vec<u8>), Sized((u16, u16)) }

/// What the shell is told next (`serve::typed`, `serve::sized`).
fn piece(from: &mut impl Read) -> std::io::Result<Piece> {
    let two = |from: &mut dyn Read| { let mut b = [0; 2]; from.read_exact(&mut b).map(|()| u16::from_be_bytes(b)) };
    let mut kind = [0];
    from.read_exact(&mut kind)?;
    let first = two(from)?;
    if kind[0] == 1 { return Ok(Piece::Sized((first, two(from)?))) }
    let mut what = vec![0; first as usize];
    from.read_exact(&mut what)?;
    Ok(Piece::Typed(what))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::{serve, sized, typed, Work};

    /// A person's terminal and a VM's shell, with nothing between them but the computer's own server.
    #[test]
    fn a_shell_hears_what_is_typed_and_knows_its_screens_size() {
        let served = serve(Work::Shell { term: "xterm".into(), size: (90, 30) }, Default::default(), Box::new(|_| Err("none".into())), b"").unwrap();
        let at = format!("http://{}/{}", served.at, served.word);
        let there = std::thread::spawn(move || crate::vm::run(&at, "nobody", Path::new("/nowhere"), || false));
        std::thread::spawn(move || for (_, answer) in served.hears.iter() { let _ = answer.send(Ok(())); });
        let mut mine = served.shell.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        mine.write_all(&typed(b"stty size; echo $TERM-$((40+2))\n")).unwrap();
        mine.write_all(&sized((120, 44))).unwrap();
        mine.write_all(&typed(b"sleep 0.3; stty size; exit\n")).unwrap();
        let mut said = String::new();
        let _ = mine.read_to_string(&mut said);
        assert!(said.contains("xterm-42") && said.contains("44 120"), "{said}");
        there.join().unwrap().unwrap();
    }
}
