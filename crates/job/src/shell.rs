//! A look inside an image: a shell in a VM started from it, on the terminal of the person at its computer (`serve`).
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::faults::Step;
use crate::image::{self, Image};
use crate::machine::User;
use crate::report::said;

/// Opens it, as `user`, where the image's job begins, with what it finds in its environment; until it ends.
pub fn open(at: &str, user: &User, term: &str, size: (u16, u16)) -> Result<(), String> {
    let image = Image::read(Path::new(image::FILE));
    if let Some(down) = crate::services::up(&image.starts) { println!("{down}") }
    let (address, word) = at.trim_start_matches("http://").split_once('/').ok_or("no word in the address")?;
    let mut to = TcpStream::connect(address).step().map_err(said)?;
    let mut from = write!(to, "POST /{word}/shell HTTP/1.1\r\n\r\n").and_then(|()| to.try_clone()).step().map_err(said)?;

    let (mut ours, mut its) = (0, 0);
    // SAFETY: two numbers of this function's own; what is null is not asked for.
    let opened = unsafe { libc::openpty(&mut ours, &mut its, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
    (opened == 0).then_some(()).ok_or(std::io::Error::last_os_error()).step().map_err(said)?;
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
    #[cfg(target_os = "macos")]
    env.insert("BASH_SILENCE_DEPRECATION_WARNING".into(), "1".into());
    let mut c = shell();
    c.envs(&env).current_dir(image.dir.iter().chain([&user.home]).find(|d| d.is_dir()).unwrap_or(&user.home));
    let mut ends = (0..3).map(|_| its.try_clone()).collect::<std::io::Result<Vec<_>>>().step().map_err(said)?;
    let mut end = || ends.pop().map_or(Stdio::null(), Stdio::from);
    c.stdin(end()).stdout(end()).stderr(end());
    user.runs(&mut c);
    // (Its session's own terminal: Ctrl-C and the like are its shell's.)
    unsafe { std::os::unix::process::CommandExt::pre_exec(&mut c, || { libc::ioctl(0, libc::TIOCSCTTY as _, 0); Ok(()) }); }
    let mut child = c.spawn().step().map_err(said)?;
    drop((c, its));

    let mut keys = screen.try_clone().step().map_err(said)?;
    std::thread::spawn(move || {
        let _ = std::iter::repeat_with(|| piece(&mut from)).try_for_each(|p| match p? { Piece::Typed(what) => keys.write_all(&what), Piece::Sized(s) => { resize(keys.as_raw_fd(), s); Ok(()) } });
        // (No more is typed, or the person's terminal is gone: so is this one. Said until the shell heard it, as a
        // command that still runs in it takes it for its own end.)
        std::iter::repeat_with(|| keys.write_all(&[4])).take_while(Result::is_ok).for_each(|_| std::thread::sleep(AGAIN));
    });
    let _ = std::io::copy(&mut screen, &mut to);
    let _ = child.kill();
    let _ = child.wait();
    let _ = to.shutdown(std::net::Shutdown::Both);
    Ok(())
}

/// How often a shell is told that no more is typed.
const AGAIN: std::time::Duration = std::time::Duration::from_millis(500);

/// The shell itself.
fn shell() -> Command {
    let mut c = Command::new("/bin/bash");
    c.arg("-i").env_clear();
    c
}

enum Piece { Typed(Vec<u8>), Sized((u16, u16)) }

/// What the shell is told next (`serve::typed`, `serve::sized`).
fn piece(from: &mut impl Read) -> std::io::Result<Piece> {
    let (mut head, mut rows) = ([0; 3], [0; 2]);
    from.read_exact(&mut head)?;
    let first = u16::from_be_bytes([head[1], head[2]]);
    if head[0] == 1 { return from.read_exact(&mut rows).map(|()| Piece::Sized((first, u16::from_be_bytes(rows)))) }
    let mut what = vec![0; first as usize];
    from.read_exact(&mut what).map(|()| Piece::Typed(what))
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
        mine.write_all(&typed(b"sleep 0.3; stty size\n")).unwrap();
        // (The person's terminal goes away, and what was said till then is still shown.)
        mine.shutdown(std::net::Shutdown::Write).unwrap();
        let mut said = String::new();
        let _ = mine.read_to_string(&mut said);
        assert!(said.contains("xterm-42") && said.contains("44 120"), "{said}");
        there.join().unwrap().unwrap();
        assert_eq!(open("http://nowhere", &User::find("nobody").unwrap(), "xterm", (90, 30)).unwrap_err(), "no word in the address");
    }
}
