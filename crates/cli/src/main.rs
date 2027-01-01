//! `superci`: your dashboard, on this machine (`superci dashboard`), and the same things as commands. You sign in with your clouds in the
//! browser; it finds or sets up the control plane there, creates its GitHub App, connects the clouds that run jobs,
//! and shows whether it all works. SuperCI's own sign-ins are kept in its folder on this machine (`~/.superci`), so
//! the dashboard opens signed in and commands run without a browser; nothing of it stays running: the control plane in
//! your cloud does the always-on part.
//!
//! The control planes (Rust compiled to WebAssembly for Cloudflare, a Lambda package, Modal's program) are inside
//! this binary.
use superci::commands;

/// In a debug build with `SUPERCI_EXIT_WITH=PID`: ends once that process has (the tests', so that a dashboard or a
/// sign-in a test started never outlives a test that failed or was stopped before it could end it).
#[cfg(all(debug_assertions, unix))]
fn exit_with_its_test() {
    let Some(pid) = std::env::var("SUPERCI_EXIT_WITH").ok().and_then(|p| p.parse::<libc::pid_t>().ok()) else { return };
    std::thread::spawn(move || loop {
        // (A signal of 0 checks that it is there, and fails once it is gone. Asked of the system itself: a `kill`
        // started each second ended as a child, and the signal of its end broke the program's network reads off
        // (EINTR) on x64.)
        // SAFETY: kill with signal 0 sends nothing; it only checks the process.
        if unsafe { libc::kill(pid, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) { std::process::exit(1) }
        std::thread::sleep(std::time::Duration::from_secs(1));
    });
}

/// Windows gives a program's first thread 1 MB of stack, where macOS and Linux give 8: what runs there needs more, so
/// it runs on a thread given as much as elsewhere.
#[cfg(windows)]
fn main() { if std::thread::Builder::new().stack_size(8 << 20).spawn(start).expect("a thread").join().is_err() { std::process::exit(101) } }
#[cfg(not(windows))]
fn main() { start() }

fn start() {
    #[cfg(all(debug_assertions, unix))]
    exit_with_its_test();
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let json = raw.iter().any(|a| a == "--json");
    // A failure: said (as JSON too, with the command a person runs first when that is what it needs), and its status:
    // 1 failed, 2 not a command or not a whole one (its help follows), 3 a person is needed first.
    let fail = |e: commands::Fail, topic: &str| -> ! {
        let (said, half, unconfirmed) = (e.said().to_string(), matches!(e, commands::Fail::Usage(_)), matches!(e, commands::Fail::Unconfirmed(_)));
        let needs = commands::needs(&said);
        if json {
            // (A command that ended badly answered an object, with "ok": false.)
            match e { commands::Fail::Ended(_, mut data) => { data["needs"] = needs.clone().into(); println!("{}", serde_json::to_string_pretty(&data).unwrap_or_default()) }
                _ => println!("{}", serde_json::json!({ "ok": false, "error": said, "needs": needs })) }
        }
        else if half { eprintln!("superci: {said}\n\n{}", commands::help(topic)) }
        else { eprintln!("superci: {said}") }
        std::process::exit(if needs.is_some() { 3 } else if half || unconfirmed { 2 } else { 1 })
    };
    let args = match commands::Args::parse(&raw) { Ok(a) => a, Err(e) => fail(e, "") };
    if args.has("version") { println!("superci {}", env!("CARGO_PKG_VERSION")); return }
    // Help: for everything (also what `superci` alone says), or for one command.
    if args.words.is_empty() { println!("{}", commands::help("")); return }
    if args.word(0) == "help" { println!("{}", commands::help(args.word(1))); return }
    if args.has("help") { println!("{}", commands::help(args.word(0))); return }
    // The dashboard, or the dashboard opened for the one thing a person does in the browser.
    if let Some(done) = commands::in_browser(&args) {
        if let Err(e) = done { fail(e, args.word(0)) }
        return
    }
    // A long command says each step as it begins (to a person; a program gets them with the result).
    let mut steps = vec![];
    // (A line a job wrote, marked so by the command, is printed as it is.)
    let result = commands::run(&args, &mut |step: &str| {
        let (line, of_a_job) = match step.strip_prefix(commands::JOB_LINE) { Some(l) => (l, true), None => (step, false) };
        if !json { if of_a_job { println!("{line}") } else { println!("{line}…") } }
        steps.push(line.to_string())
    });
    match result {
        Ok(done) if json => {
            let mut data = done.data;
            // (Every command that says steps answers an object.)
            if !steps.is_empty() { data["steps"] = steps.into() }
            println!("{}", serde_json::to_string_pretty(&data).unwrap_or_default())
        }
        Ok(done) => for line in done.said { println!("{line}") },
        Err(e) => fail(e, args.word(0)),
    }
}
