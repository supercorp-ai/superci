//! An image's own file (`.github/images/ios/Dockerfile`), read as Docker reads one: `FROM`, `RUN`, `COPY`, `ENV` and
//! `WORKDIR`, with its long lines, comments, `<<EOF` texts and `$NAME`s. Any other instruction is refused with its line,
//! so a file never does less than it says. Its lines are run on the machine itself, not in a container (a Mac's image
//! can be made no other way), which is where the reader's few own rules come from: one `FROM`, of SuperCI's images or
//! made on them, and `COPY --from=mac` for the Xcodes installed on the Mac an image is made on.
use crate::job_image::{self, Named, Ready, Shared};
use crate::ways::{way, To};

/// A file, read: what it is made on, then its lines in order.
#[derive(Clone, Debug, PartialEq)]
pub struct File { pub from: Base, pub from_at: usize, pub lines: Vec<Line>, /** What carries a line on, and takes a mark for itself (`\`, or what `# escape=` says). */ pub escape: char }

/// What an image is made on.
#[derive(Clone, Debug, PartialEq)]
pub enum Base {
    /// One of SuperCI's: the version this release has, or the one of a day (`superci/xcode-26.3:20261215`).
    Ready(Ready, Option<String>),
    /// Another folder beside this one.
    Folder(String),
    Shared(Shared),
}

/// One instruction: the line of the file it begins on (from 1), as it is said in a log, and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Line { pub at: usize, pub said: String, pub does: Does }

#[derive(Clone, Debug, PartialEq)]
pub enum Does {
    /// A script for the machine's shell. One that begins with `#!` is run by the program it names.
    Run(String),
    /// `mode`: what `--chmod` gives each file (755), where it says so.
    Copy { what: Vec<What>, to: String, mode: Option<u32> },
    /// Names with their values as written: what they hold of other names is known as they are set (see `expand`).
    Env(Vec<(String, String)>),
    Workdir(String),
}

/// What a `COPY` copies.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A file or a folder of the image's folder (a folder: what is in it), or several by `*` and `?`.
    Path(String),
    /// A text in the file itself (`COPY <<EOF /etc/hosts`), and whether its `$NAME`s are filled in.
    Text { name: String, text: String, expand: bool },
    /// An Xcode installed on the Mac the image is made on, by its version (`Xcode_26.3.app`: "26.3").
    Xcode(String),
}

/// Why a file is not understood, and where: GitHub shows it on that line of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Wrong { pub at: usize, pub why: String }

/// The largest file read.
const MOST_BYTES: usize = 1024 * 1024;
const TAKEN: &str = "An image is made with FROM, RUN, COPY, ENV and WORKDIR";

/// An instruction as it stands in the file: its lines put together, and the texts after it (`<<EOF`).
struct Said { at: usize, word: String, rest: String, texts: Vec<Text> }
struct Text { name: String, expand: bool, tabs: bool, body: String, end: String }

/// Reads a file.
pub fn read(file: &str) -> Result<File, Wrong> {
    if file.len() > MOST_BYTES { return Err(Wrong { at: 1, why: "The file is larger than 1 MB".into() }) }
    let (said, escape) = instructions(file)?;
    let (mut from, mut lines) = (None, vec![]);
    for s in said {
        let wrong = |why: String| Wrong { at: s.at, why };
        if s.word == "FROM" {
            if from.is_some() { return Err(wrong("An image is made on one other: a second FROM is not taken".into())) }
            from = Some((base(&s.rest).map_err(wrong)?, s.at));
            continue;
        }
        // (Docker's own trap on Windows: `\` is the mark that carries a line on, so `COPY a C:\bin\` takes in the line after it.)
        if escape == '\\' && ["COPY", "ENV", "WORKDIR"].contains(&s.word.as_str()) && !matches!(&from, Some((Base::Ready(r, _), _)) if !r.name.contains("windows")) {
            if let Some(folder) = drive(&s.rest) { return Err(wrong(format!("{folder}: a \\ is Docker's own mark in this file. Write Windows' folders with / ({}), or put # escape=` on the file's first line", folder.replace('\\', "/")))) }
        }
        let does = match s.word.as_str() {
            "RUN" => run(&s),
            "COPY" => copy(&s, escape),
            "ENV" => env(&s.rest, escape),
            "WORKDIR" if s.rest.is_empty() => Err("WORKDIR needs a folder".into()),
            "WORKDIR" => expand(&s.rest, escape, &|_| None).map(|_| Does::Workdir(s.rest.clone())),
            other => Err(refused(other)),
        }.map_err(wrong)?;
        if from.is_none() { return Err(wrong(format!("{} comes before FROM: a file begins with what its image is made on (FROM superci/xcode-27)", s.word))) }
        // (`RUN <<EOF` says nothing of what is run: its first line does.)
        let rest = match &does { Does::Run(script) if s.rest.starts_with("<<") && !s.rest.contains(char::is_whitespace) => first_line(script), _ => s.rest.clone() };
        lines.push(Line { at: s.at, said: one_line(&format!("{} {rest}", s.word)), does });
    }
    let Some((from, from_at)) = from else { return Err(Wrong { at: 1, why: "There is no FROM: say what the image is made on (FROM superci/xcode-27)".into() }) };
    Ok(File { from, from_at, lines, escape })
}

/// A folder of Windows' in a line with one `\` where Docker reads two (`C:\bin\x`).
fn drive(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || "=;\"'[],".contains(c)).find(|w| {
        let b = w.as_bytes();
        b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' && b[3] != b'\\'
    }).map(str::to_string)
}

/// What an instruction Docker has, or none has, is told.
fn refused(word: &str) -> String {
    let instead = match word {
        "ADD" => "COPY takes the folder's files; a download is a RUN with curl",
        "ARG" => "ENV sets a value",
        "USER" => "its lines run as the user jobs run as, who may use sudo",
        "SHELL" => "a RUN's text may begin with #! and the program that is to run it",
        "CMD" | "ENTRYPOINT" | "EXPOSE" | "HEALTHCHECK" | "STOPSIGNAL" | "VOLUME" | "ONBUILD" | "LABEL" | "MAINTAINER" => "a job's steps say what runs in it",
        _ => return format!("“{word}” is no instruction. {TAKEN}"),
    };
    format!("{word} is not taken here: {instead}. {TAKEN}")
}

/// A script by its first line that says what it does, a comment too; "…" where there is more of it.
fn first_line(script: &str) -> String {
    let mut lines = script.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("#!") && !l.starts_with("set -"));
    let first = lines.next().unwrap_or_default();
    format!("{first}{}", if lines.next().is_some() { " …" } else { "" })
}

fn one_line(text: &str) -> String { text.split_whitespace().collect::<Vec<_>>().join(" ") }

/// The file's instructions, as Docker puts its lines together, and the mark that carries a line on (`\`, or what
/// `# escape=` at its top says).
fn instructions(file: &str) -> Result<(Vec<Said>, char), Wrong> {
    let mut escape = '\\';
    let mut lines = file.strip_prefix('\u{feff}').unwrap_or(file).split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).enumerate().peekable();
    // (Its directives: comments of one form at its very top.)
    let mark = |l: &'_ str| l.trim().strip_prefix('#').and_then(|c| c.split_once('=')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).filter(|(k, _)| ["syntax", "escape", "check"].contains(&k.as_str()));
    while let Some((n, (key, value))) = lines.peek().and_then(|(n, l)| Some((*n, mark(l)?))) {
        if key == "escape" { escape = match value.as_str() { "\\" => '\\', "`" => '`', _ => return Err(Wrong { at: n + 1, why: "escape is \\ or `".into() }) } }
        lines.next();
    }
    let comment = |l: &str| l.trim_start().starts_with('#');
    // (A line's text, and whether the next is part of it: it ends in the mark, with at most blanks after it.)
    let carries = |l: &str| {
        let end = l.trim_end_matches([' ', '\t']);
        match end.strip_suffix(escape) { Some(text) if !text.ends_with(escape) => (text.to_string(), true), _ => (l.to_string(), false) }
    };
    let mut out = vec![];
    while let Some((n, l)) = lines.next() {
        if l.trim().is_empty() || comment(l) { continue }
        let (mut text, mut more) = carries(l.trim_start());
        while more {
            let Some((_, l)) = lines.next() else { break };
            if l.trim().is_empty() || comment(l) { continue }
            let (part, again) = carries(l);
            text.push_str(&part);
            more = again;
        }
        let text = text.trim();
        let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let (word, rest) = (word.to_ascii_uppercase(), rest.trim().to_string());
        let mut texts = if word == "RUN" || word == "COPY" { rest_texts(&rest, escape) } else { vec![] };
        for t in &mut texts {
            loop {
                let Some((_, l)) = lines.next() else { return Err(Wrong { at: n + 1, why: format!("The text after <<{} has no end: a line with {} alone", t.name, t.name) }) };
                if (if t.tabs { l.trim_start_matches('\t') } else { l }) == t.name { t.end = l.to_string(); break }
                t.body.push_str(l);
                t.body.push('\n');
            }
        }
        out.push(Said { at: n + 1, word, rest, texts });
    }
    Ok((out, escape))
}

/// A line's words, split at blanks outside quotes, quotes and all.
fn words(text: &str, escape: char) -> Vec<String> {
    let (mut out, mut word, mut quote) = (vec![], String::new(), None);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if quote.is_none() && c.is_whitespace() { if !word.is_empty() { out.push(std::mem::take(&mut word)) } continue }
        word.push(c);
        if c == escape && quote != Some('\'') { word.extend(chars.next()) }
        else if quote == Some(c) { quote = None }
        else if quote.is_none() && (c == '"' || c == '\'') { quote = Some(c) }
    }
    if !word.is_empty() { out.push(word) }
    out
}

/// A word that begins a text after the line (`<<EOF`, `<<-EOF`, `3<<"EOF"`), as Docker knows one.
fn text_begun(word: &str) -> Option<Text> {
    let rest = word.trim_start_matches(|c: char| c.is_ascii_digit()).strip_prefix("<<")?;
    let (tabs, rest) = rest.strip_prefix('-').map_or((false, rest), |r| (true, r));
    let name: String = rest.chars().filter(|c| !['"', '\''].contains(c)).collect();
    (!name.is_empty() && !rest.contains('<')).then(|| Text { expand: name == rest, name, tabs, body: String::new(), end: String::new() })
}

fn rest_texts(rest: &str, escape: char) -> Vec<Text> { words(rest, escape).iter().filter_map(|w| text_begun(w)).collect() }

fn run(s: &Said) -> Result<Does, String> {
    if s.rest.is_empty() { return Err("RUN needs a command".into()) }
    if let Some(flag) = s.rest.strip_prefix("--") { return Err(format!("RUN --{} is Docker's own way to build, and is not taken here", flag.split(['=', ' ']).next().unwrap_or_default())) }
    if list(&s.rest).is_some() { return Err("RUN takes a command as it is typed, not a list".into()) }
    // (A text alone is the script; else the shell reads the texts after its command, as it does anywhere.)
    if let ([text], true) = (&s.texts[..], !s.rest.contains(char::is_whitespace)) {
        return Ok(Does::Run(if text.tabs { text.body.split_inclusive('\n').map(|l| l.trim_start_matches('\t')).collect() } else { text.body.clone() }))
    }
    let mut script = s.rest.clone();
    for t in &s.texts { script += &format!("\n{}{}", t.body, t.end) }
    Ok(Does::Run(script))
}

/// A list of words as JSON has one (`["a b", "c"]`), which Docker takes for names with blanks in them.
fn list(text: &str) -> Option<Vec<String>> { text.starts_with('[').then(|| serde_json::from_str(text).ok()).flatten() }

fn copy(s: &Said, escape: char) -> Result<Does, String> {
    let (mut rest, mut mac, mut mode) = (s.rest.as_str(), false, None);
    while let Some(after) = rest.strip_prefix("--") {
        let (flag, more) = after.split_once(char::is_whitespace).unwrap_or((after, ""));
        match flag.split_once('=') {
            Some(("from", "mac")) => mac = true,
            Some(("chmod", m)) => mode = Some(u32::from_str_radix(m, 8).ok().filter(|m| *m <= 0o7777).ok_or_else(|| format!("COPY --chmod={m}: a mode is said in numbers (--chmod=755)"))?),
            Some(("from", from)) => return Err(format!("COPY --from={from}: only --from=mac is taken, the Xcodes of the Mac an image is made on")),
            _ => return Err(format!("COPY --{flag} is not taken here: what it copies belongs to the user jobs run as; a RUN with sudo changes that")),
        }
        rest = more.trim_start();
    }
    let mut named = list(rest).unwrap_or_else(|| words(rest, escape));
    let to = named.pop().filter(|_| !named.is_empty()).ok_or("COPY needs what to copy and where to (COPY tools/ /opt/tools/)")?;
    expand(&to, escape, &|_| None)?;
    let mut texts = s.texts.iter();
    let what = named.iter().map(|w| {
        if text_begun(w).is_some() {
            let t = texts.next().ok_or("COPY: a text it names is not there")?;
            let text = if t.tabs { t.body.split_inclusive('\n').map(|l| l.trim_start_matches('\t')).collect() } else { t.body.clone() };
            if t.expand { expand_text(&text, escape, &|_| None)?; }
            return Ok(What::Text { name: t.name.clone(), text, expand: t.expand })
        }
        if mac { return xcode(w).map(What::Xcode).ok_or_else(|| format!("COPY --from=mac gives an Xcode by GitHub's name for it (Xcode_26.3.app), not {w}")) }
        expand(w, escape, &|_| None)?;
        if w.split(['/', '\\']).any(|p| p == "..") { return Err(format!("COPY takes files of the image's own folder, and {w} is outside it")) }
        Ok(What::Path(w.clone()))
    }).collect::<Result<Vec<_>, String>>()?;
    if what.len() > 1 && !to.ends_with(['/', '\\']) { return Err(format!("COPY of several needs a folder to put them in, with a slash at its end ({to}/)")) }
    // (Docker copies what is in a folder, not the folder: an app's insides would lie loose in Applications.)
    if let Some(What::Xcode(version)) = what.first().filter(|_| !to.trim_end_matches('/').ends_with(".app")) {
        return Err(format!("COPY copies what is in a folder, so name the app where it goes: COPY --from=mac Xcode_{version}.app /Applications/Xcode_{version}.app"))
    }
    if mode.is_some() && mac { return Err("COPY --from=mac takes no --chmod: an Xcode is copied as it is".into()) }
    Ok(Does::Copy { what, to, mode })
}

/// The version in an Xcode's name as GitHub writes it (`Xcode_26.3.app`, `Xcode_27.4_beta_2.app`).
fn xcode(name: &str) -> Option<String> {
    let version = name.strip_prefix("Xcode_")?.strip_suffix(".app")?;
    (version.starts_with(|c: char| c.is_ascii_digit()) && version.len() <= 32 && version.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')).then(|| version.to_string())
}

fn env(rest: &str, escape: char) -> Result<Does, String> {
    let given = words(rest, escape);
    let first = given.first().ok_or("ENV needs a name and its value (ENV LANG=en_US.UTF-8)")?;
    // (`ENV NAME a value`, Docker's older way: one name, the rest of the line its value.)
    let pairs: Vec<(String, String)> = if first.contains('=') {
        given.iter().map(|w| w.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())).ok_or_else(|| format!("ENV: “{w}” has no value (NAME=value; one with blanks in quotes)"))).collect::<Result<_, String>>()?
    } else {
        let (name, value) = rest.split_once(char::is_whitespace).ok_or_else(|| format!("ENV: {rest} has no value"))?;
        vec![(name.to_string(), value.trim().to_string())]
    };
    pairs.iter().try_for_each(|(name, value)| {
        if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') || !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') { return Err(format!("ENV: “{name}” is no name: letters, digits and _, no digit first")) }
        let upper = name.to_ascii_uppercase();
        if let Some(of) = ["GITHUB_", "ACTIONS_", "SUPERCI_"].iter().find(|p| upper.starts_with(**p)) { return Err(format!("ENV: names that begin with {of} are the job's own")) }
        expand(value, escape, &|_| None).map(|_| ())
    })?;
    Ok(Does::Env(pairs))
}

/// What `FROM` names.
fn base(rest: &str) -> Result<Base, String> {
    let words: Vec<&str> = rest.split_whitespace().collect();
    let [name] = words[..] else { return Err(if words.is_empty() { "FROM needs an image (FROM superci/xcode-27)".into() } else { "FROM takes one image and nothing beside it (FROM superci/xcode-27)".into() }) };
    if name.contains('$') { return Err("FROM takes a name as it is: no $NAME is filled in there".into()) }
    if let Some(ours) = name.strip_prefix("superci/").filter(|_| !name.contains('@')) {
        let (image, day) = ours.split_once(':').map_or((ours, None), |(i, d)| (i, Some(d)));
        let Some(ready) = job_image::ready(image) else { return Err(match job_image::meant(image) { Some(say) => format!("SuperCI has no image {image}: {say}"), None => format!("SuperCI has no image {image}: {} says which it has", way(To::Images)) }) };
        if let Some(d) = day.filter(|d| d.len() != 8 || !d.bytes().all(|b| b.is_ascii_digit())) { return Err(format!("{name}: after the colon comes a day, as in superci/{image}:20261215, not “{d}”")) }
        return Ok(Base::Ready(ready, day.map(String::from)))
    }
    // (Docker's own images: known by a tag, a registry's address, or a digest.)
    if name.contains(':') || (!name.contains('@') && name.contains('/')) { return Err(format!("{name} is a Docker image, and this one is a whole machine's. Make it on one of SuperCI's (FROM superci/ubuntu-26.04), or run the job in {name} with container:")) }
    match job_image::named(name)? { Named::Shared(s) => Ok(Base::Shared(s)), Named::Own(n) => Ok(Base::Folder(n)), Named::Ready(r) => Err(format!("SuperCI's images are named with superci/ before them here: FROM superci/{}", r.name)) }
}

/// A word as it is meant: its quotes taken off and its `$NAME`s filled in, as Docker does (`$NAME`, `${NAME}`,
/// `${NAME:-else}`, `${NAME:+instead}`; a name not set is empty).
pub fn expand(word: &str, escape: char, value: &dyn Fn(&str) -> Option<String>) -> Result<String, String> { fill(word, escape, true, value) }

/// A text's `$NAME`s filled in, its quotes kept.
pub fn expand_text(text: &str, escape: char, value: &dyn Fn(&str) -> Option<String>) -> Result<String, String> { fill(text, escape, false, value) }

fn fill(word: &str, escape: char, quotes: bool, value: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    let (mut out, mut quote) = (String::new(), None);
    let mut chars = word.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' if quotes && quote != Some('"') => quote = if quote.is_none() { Some('\'') } else { None },
            '"' if quotes && quote != Some('\'') => quote = if quote.is_none() { Some('"') } else { None },
            _ if quote == Some('\'') => out.push(c),
            c if c == escape => match chars.next() {
                // (Within double quotes, and in a text, it stands for itself but before what it can take the meaning of.)
                Some(n) if (quote.is_some() || !quotes) && !['"', '$', escape].contains(&n) => out.extend([c, n]),
                Some(n) => out.push(n),
                None => out.push(c),
            },
            '$' if chars.peek() == Some(&'{') => {
                chars.next();
                let (mut inside, mut deep) = (String::new(), 1);
                for c in chars.by_ref() {
                    deep += match c { '{' => 1, '}' => -1, _ => 0 };
                    if deep == 0 { break }
                    inside.push(c);
                }
                if deep != 0 { return Err(format!("“{word}”: a ${{ with no }}")) }
                let end = inside.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(inside.len());
                let (name, how) = inside.split_at(end);
                if name.is_empty() { return Err(format!("“{word}”: ${{{inside}}} names nothing")) }
                // (With a colon, one that is empty counts as not set.)
                let (how, empty) = how.strip_prefix(':').map_or((how, false), |h| (h, true));
                let set = value(name).filter(|v| !empty || !v.is_empty());
                match (how.chars().next(), set) {
                    (None, set) if !empty => out += &set.unwrap_or_default(),
                    (Some('-'), Some(v)) => out += &v,
                    (Some('-'), None) | (Some('+'), Some(_)) => out += &fill(&how[1..], escape, quotes, value)?,
                    (Some('+'), None) => {}
                    _ => return Err(format!("“{word}”: ${{{inside}}} is not understood (${{NAME}}, ${{NAME:-else}}, ${{NAME:+instead}})")),
                }
            }
            '$' => {
                let mut name = String::new();
                while let Some(n) = chars.next_if(|n| n.is_ascii_alphanumeric() || *n == '_') { name.push(n) }
                if name.is_empty() { out.push('$') } else { out += &value(&name).unwrap_or_default() }
            }
            _ => out.push(c),
        }
    }
    if let Some(q) = quote { return Err(format!("“{word}”: a {q} with no other")) }
    Ok(out)
}

/// What an image is, in 64 letters and digits: the same for the same folder on the same base for the same processors,
/// wherever and whenever it is made, and another when any of them is. `base`: SuperCI's image with its version (and its
/// Xcode's), or the fingerprint of the image it is made on. `tree`: git's own hash of the folder.
pub fn fingerprint(base: &str, tree: &str, arch: &str) -> String { crate::crypto::sha256_hex(format!("superci image 1\n{base}\n{tree}\n{arch}\n").as_bytes()) }

#[cfg(test)]
mod tests {
    use super::*;

    fn does(file: &str) -> Vec<Does> { read(&format!("FROM superci/xcode-27\n{file}")).unwrap_or_else(|e| panic!("{file}: {e:?}")).lines.into_iter().map(|l| l.does).collect() }
    fn why(file: &str) -> (usize, String) { let w = read(file).unwrap_err(); (w.at, w.why) }
    fn run(s: &str) -> Does { Does::Run(s.into()) }

    #[test]
    fn a_file_says_what_it_is_made_on_then_its_lines_each_with_where_it_is() {
        let f = read("# The iOS app's.\n\nFROM superci/xcode-26.3\nENV LANG=en_US.UTF-8\nrun brew install swiftlint\nWORKDIR /opt/app\nCOPY tools/ /opt/tools/\n").unwrap();
        assert_eq!((f.from_at, f.from), (3, Base::Ready(job_image::ready("xcode-26.3").unwrap(), None)));
        assert_eq!(f.lines, [
            Line { at: 4, said: "ENV LANG=en_US.UTF-8".into(), does: Does::Env(vec![("LANG".into(), "en_US.UTF-8".into())]) },
            Line { at: 5, said: "RUN brew install swiftlint".into(), does: run("brew install swiftlint") },
            Line { at: 6, said: "WORKDIR /opt/app".into(), does: Does::Workdir("/opt/app".into()) },
            Line { at: 7, said: "COPY tools/ /opt/tools/".into(), does: Does::Copy { what: vec![What::Path("tools/".into())], to: "/opt/tools/".into(), mode: None } },
        ]);
    }

    #[test]
    fn what_a_file_is_made_on_is_one_of_superci_s_a_folder_beside_it_or_a_shared_one() {
        let from = |n: &str| read(&format!("FROM {n}")).map(|f| f.from).map_err(|w| w.why);
        assert_eq!(from("superci/ubuntu-24.04:20261215"), Ok(Base::Ready(job_image::ready("ubuntu-24.04").unwrap(), Some("20261215".into()))));
        assert_eq!(from("ios-tools"), Ok(Base::Folder("ios-tools".into())));
        assert!(matches!(from("acme/images/ios@v2"), Ok(Base::Shared(s)) if s.at == "v2"));
        assert!(matches!(from("superci/images/ios@v2"), Ok(Base::Shared(_))), "an organization may be called so");
        for docker in ["ubuntu:24.04", "ghcr.io/acme/ci:1", "library/node"] { assert!(from(docker).unwrap_err().contains("is a Docker image, and this one is a whole machine's"), "{docker}") }
        assert_eq!(from("xcode-27").unwrap_err(), "SuperCI's images are named with superci/ before them here: FROM superci/xcode-27");
        assert_eq!(from("superci/macos-27").unwrap_err(), "SuperCI has no image macos-27: GitHub's name for macOS 27 is xcode-27");
        assert!(from("superci/xcode-27:latest").unwrap_err().contains("after the colon comes a day"));
        for bad in ["superci/xcode-27 AS build", "--platform=linux/arm64 superci/xcode-27", "", "$BASE"] { assert!(from(bad).is_err(), "{bad}") }
        assert_eq!(why("RUN true\nFROM superci/xcode-27"), (1, "RUN comes before FROM: a file begins with what its image is made on (FROM superci/xcode-27)".into()));
        assert_eq!(why("FROM superci/xcode-27\n\nFROM superci/xcode-27").0, 3);
        assert_eq!(why("# nothing\n").0, 1);
    }

    #[test]
    fn long_lines_comments_and_texts_are_put_together_as_docker_does() {
        assert_eq!(does("RUN brew update && \\\n  # the linters\n\n  brew install \\  \n    swiftlint\n"), [run("brew update &&   brew install     swiftlint")]);
        assert_eq!(does("RUN echo a\\\\\nRUN echo b"), [run("echo a\\\\"), run("echo b")], "nor do two at the very end");
        assert_eq!(does("RUN echo 'a\\\\'\nRUN echo b"), [run("echo 'a\\\\'"), run("echo b")], "two of the mark carry nothing on");
        assert_eq!(does("RUN <<EOF\nset -e\n# kept: it is the script's\nmake\nEOF\nRUN true"), [run("set -e\n# kept: it is the script's\nmake\n"), run("true")]);
        assert_eq!(does("RUN <<-EOF\n\tmake\n\tEOF"), [run("make\n")]);
        // (What is said of such a line while it runs: what it does.)
        let said = |line: &str| read(&format!("FROM superci/xcode-27\n{line}\n")).unwrap().lines[0].said.clone();
        assert_eq!(said("RUN <<EOF cat -n\none\nEOF"), "RUN <<EOF cat -n", "what reads the text is said");
        assert_eq!([said("RUN <<EOF\n#!/bin/bash\nset -e\n\n# GitHub's tools\nbrew  install jq\nEOF"), said("RUN <<EOF\nbrew  install jq\nEOF"), said("RUN bash <<EOF\nmake\nEOF"), said("RUN <<EOF\nset -e\nEOF")], ["RUN # GitHub's tools …", "RUN brew install jq", "RUN bash <<EOF", "RUN"]);
        assert_eq!(does("RUN python3 - <<'PY' > /tmp/out\nprint($x)\nPY"), [run("python3 - <<'PY' > /tmp/out\nprint($x)\nPY")]);
        assert_eq!(does("RUN echo $((1<<2)) \"a <<EOF\" && [ -d /x ]"), [run("echo $((1<<2)) \"a <<EOF\" && [ -d /x ]")], "none of these begins a text");
        assert_eq!(why("FROM superci/xcode-27\nRUN <<EOF\nmake\n"), (2, "The text after <<EOF has no end: a line with EOF alone".into()));
        // Another mark, for Windows' folders; a file from Windows.
        assert_eq!(read("# escape=`\r\nFROM superci/windows-2025\r\nRUN dir C:\\ `\r\n  /b\r\nWORKDIR C:\\app\r\n").unwrap().lines.into_iter().map(|l| l.does).collect::<Vec<_>>(), [run("dir C:\\   /b"), Does::Workdir("C:\\app".into())]);
        for (line, folder) in [("COPY a.ps1 C:\\mine\\bin\\", "C:/mine/bin/RUN"), ("ENV PATH=C:\\mine\\bin;$PATH", "C:/mine/bin"), ("WORKDIR C:\\app", "C:/app")] {
            let (at, said) = why(&format!("FROM superci/windows-2025\n{line}\nRUN dir"));
            assert!(at == 2 && said.contains(&format!("Write Windows' folders with / ({}", &folder[..6])) && said.contains("# escape=`"), "{line}: {said}");
        }
        for line in ["COPY a.ps1 C:/mine/bin/", "ENV PATH=C:\\\\mine;$PATH"] { read(&format!("FROM superci/windows-2025\n{line}")).unwrap(); }
    }

    #[test]
    fn a_copy_takes_the_folders_own_files_texts_and_the_macs_xcodes() {
        assert_eq!(does("COPY --from=mac Xcode_26.3.app /Applications/Xcode_26.3.app"), [Does::Copy { what: vec![What::Xcode("26.3".into())], to: "/Applications/Xcode_26.3.app".into(), mode: None }]);
        assert_eq!(does("COPY [\"my tools\", \"b\", \"/opt/\"]"), [Does::Copy { what: vec![What::Path("my tools".into()), What::Path("b".into())], to: "/opt/".into(), mode: None }]);
        assert_eq!(does("COPY <<EOF /etc/x\nhome $HOME\nEOF"), [Does::Copy { what: vec![What::Text { name: "EOF".into(), text: "home $HOME\n".into(), expand: true }], to: "/etc/x".into(), mode: None }]);
        assert_eq!(does("COPY --chmod=0755 a.sh /opt/"), [Does::Copy { what: vec![What::Path("a.sh".into())], to: "/opt/".into(), mode: Some(0o755) }]);
        // A name is filled in where the image is made: in what is copied, where to, and in a folder to work in.
        assert_eq!(does("COPY $KIND/a.txt $HOME/\nWORKDIR ${HOME}/app"), [Does::Copy { what: vec![What::Path("$KIND/a.txt".into())], to: "$HOME/".into(), mode: None }, Does::Workdir("${HOME}/app".into())]);
        let no = |line: &str| why(&format!("FROM superci/xcode-27\n{line}")).1;
        assert_eq!(no("COPY [\"<<EOF\", \"/etc/x\"]\nhome\nEOF"), "COPY: a text it names is not there", "a list names files alone, as Docker's does");
        assert_eq!(no("COPY --from=mac Xcode_26.3.app /Applications/"), "COPY copies what is in a folder, so name the app where it goes: COPY --from=mac Xcode_26.3.app /Applications/Xcode_26.3.app");
        for (line, said) in [("COPY --from=mac Safari.app /Applications/Safari.app", "gives an Xcode by GitHub's name"), ("COPY --from=build /x /y", "only --from=mac is taken"), ("COPY --chown=root x /y", "a RUN with sudo changes that"), ("COPY --chmod=u+x x /y", "a mode is said in numbers"), ("COPY --chmod=70000 x /y", "a mode is said in numbers"), ("COPY --chmod=755 --from=mac Xcode_26.3.app /Applications/Xcode_26.3.app", "copied as it is"),
            ("COPY ../secrets /opt/", "is outside it"), ("COPY x", "needs what to copy and where to"), ("COPY a b /opt", "with a slash at its end")] { assert!(no(line).contains(said), "{line}: {}", no(line)) }
    }

    #[test]
    fn names_are_set_and_filled_in_as_docker_does() {
        assert_eq!(does("ENV A=1 B=\"two words\" PATH=/opt/bin:$PATH"), [Does::Env([("A", "1"), ("B", "\"two words\""), ("PATH", "/opt/bin:$PATH")].map(|(k, v)| (k.into(), v.into())).to_vec())]);
        assert_eq!(does("ENV GREETING hello there"), [Does::Env(vec![("GREETING".into(), "hello there".into())])]);
        let set = |n: &str| match n { "HOME" => Some("/Users/runner".to_string()), "EMPTY" => Some(String::new()), _ => None };
        for (word, is) in [("$HOME/bin", "/Users/runner/bin"), ("${HOME}x", "/Users/runnerx"), ("'$HOME'", "$HOME"), ("\"$HOME a\"", "/Users/runner a"), ("\\$HOME", "$HOME"), ("$NONE", ""), ("a$", "a$"),
            ("${NONE:-$HOME}", "/Users/runner"), ("${EMPTY:-x}", "x"), ("${EMPTY-x}", ""), ("${HOME:+y}", "y"), ("${NONE:+y}", ""), ("\"a\\b\"", "a\\b"), ("a\\ b", "a b")] { assert_eq!(expand(word, '\\', &set).as_deref(), Ok(is), "{word}") }
        for bad in ["${HOME", "\"a", "${HOME:?x}", "${}", "${HOME:}"] { assert!(expand(bad, '\\', &set).is_err(), "{bad}") }
        assert_eq!(expand_text("it's \"$HOME\"\n", '\\', &set).as_deref(), Ok("it's \"/Users/runner\"\n"));
        let no = |line: &str| why(&format!("FROM superci/xcode-27\n{line}")).1;
        for (line, said) in [("ENV GITHUB_TOKEN=x", "are the job's own"), ("ENV superci_x=1", "are the job's own"), ("ENV 1A=x", "is no name"), ("ENV A=1 B", "has no value"), ("ENV A", "has no value"), ("ENV", "needs a name")] { assert!(no(line).contains(said), "{line}: {}", no(line)) }
    }

    #[test]
    fn what_is_not_taken_is_refused_with_its_line_and_what_to_do() {
        for (line, said) in [("USER root", "who may use sudo"), ("ADD https://x /y", "a RUN with curl"), ("ARG V=1", "ENV sets a value"), ("CMD [\"x\"]", "a job's steps say what runs"), ("RUNN x", "“RUNN” is no instruction"),
            ("RUN --mount=type=secret,id=x cat", "RUN --mount is Docker's own way to build"), ("RUN [\"make\", \"all\"]", "not a list"), ("RUN", "needs a command"), ("WORKDIR", "needs a folder")] {
            let (at, w) = why(&format!("FROM superci/xcode-27\n\n{line}"));
            assert!(at == 3 && w.contains(said), "{line}: {at} {w}");
        }
        assert_eq!(why(&"x".repeat(MOST_BYTES + 1)).1, "The file is larger than 1 MB");
        assert_ne!(why(&"x".repeat(MOST_BYTES)).1, "The file is larger than 1 MB");
        // (A \\ is itself in single quotes, and takes the next with it anywhere else.)
        assert_eq!(words(r#"a\ b 'c\' "d\" e" f"#, '\\'), [r"a\ b", r"'c\'", r#""d\" e""#, "f"]);
    }

    #[test]
    fn the_marks_at_a_files_top_and_its_very_end_are_read_as_docker_reads_them() {
        let lines = |file: &str| read(file).map(|f| (f.escape, f.lines.into_iter().map(|l| l.does).collect::<Vec<_>>())).map_err(|w| (w.at, w.why));
        // Docker's other marks are passed by; a comment that is none of them ends them, so what follows it is a comment.
        assert_eq!(lines("# syntax=docker/dockerfile:1\n# check=skip=all\n# escape=\\\nFROM superci/xcode-27\nRUN a \\\n b"), Ok(('\\', vec![run("a  b")])));
        assert_eq!(lines("# mine=yes\n# escape=`\nFROM superci/xcode-27\nRUN a"), Ok(('\\', vec![run("a")])));
        assert_eq!(lines("# syntax=a\n# escape=x\nFROM superci/xcode-27"), Err((2, "escape is \\ or `".into())));
        // Nothing but such marks, or nothing at all.
        for file in ["", "# escape=`", "\n\n"] { assert_eq!(lines(file).unwrap_err().1, "There is no FROM: say what the image is made on (FROM superci/xcode-27)", "{file:?}") }
        // The last line may be carried on to nothing.
        assert_eq!(lines("FROM superci/xcode-27\nRUN make \\"), Ok(('\\', vec![run("make")])));
        assert_eq!(lines("FROM superci/xcode-27\nRUN make \\\n# nothing more\n"), Ok(('\\', vec![run("make")])));
        // A text begins at `<<NAME` alone: neither `<<<` nor `<<` by itself.
        assert_eq!(does("RUN cat <<<\"a\""), [run("cat <<<\"a\"")]);
        assert_eq!(does("RUN echo << x"), [run("echo << x")]);
        // Two texts of one line, the shell's to read; one set in by tabs is so where it stands alone or is copied.
        assert_eq!(does("RUN cat <<A <<-B\none\nA\n\ttwo\n\tB"), [run("cat <<A <<-B\none\nA\n\ttwo\n\tB")]);
        assert_eq!(does("COPY <<-A <<'B' /etc/\n\tone $HOME\n\tA\n\ttwo $HOME\nB"), [Does::Copy { what: vec![What::Text { name: "A".into(), text: "one $HOME\n".into(), expand: true }, What::Text { name: "B".into(), text: "\ttwo $HOME\n".into(), expand: false }], to: "/etc/".into(), mode: None }]);
        // Windows' folders are looked for in Windows' images, and where the mark is still Docker's own.
        assert_eq!(does("WORKDIR C:\\\\app").len() + does("RUN dir C:\\app").len(), 2);
        assert_eq!(does("ENV A=b:c D=C: E=C:/x").len(), 1);
        assert_eq!((drive("dir C:\\ b"), drive("dir C:\\b").as_deref()), (None, Some("C:\\b")));
    }

    #[test]
    fn each_part_of_a_line_that_is_wrong_is_said_whichever_it_is() {
        let no = |line: &str| why(&format!("FROM superci/xcode-27\n{line}")).1;
        for (line, said) in [
            ("SHELL [\"pwsh\"]", "a RUN's text may begin with #!"), ("WORKDIR ${A", "a ${ with no }"), ("COPY a ${B", "a ${ with no }"), ("COPY a ${", "a ${ with no }"), ("COPY ${A /b", "a ${ with no }"), ("ENV A=\"b", "a \" with no other"),
            ("COPY <<A /etc/x\n${B\nA", "a ${ with no }"), ("ENV A-B=1", "is no name"), ("ENV _a=1 é=2", "is no name"), ("ENV A=${B?c}", "is not understood"), ("ENV A=${B:-${C}", "a ${ with no }"), ("ENV A=${B:-${-}}", "names nothing"),
            ("COPY --chmod=70000 x /y", "a mode is said in numbers"), ("COPY --from=mac --chmod=755 Xcode_26.3.app /Applications/Xcode_26.3.app", "takes no --chmod"), ("COPY --link x /y", "COPY --link is not taken here"), ("COPY --from=mac", "needs what to copy"),
            ("COPY", "needs what to copy"), ("COPY a\\..\\b /c", "is outside it"), ("COPY [\"/only\"]", "needs what to copy"),
        ] { assert!(no(line).contains(said), "{line}: {}", no(line)) }
        assert_eq!(does("ENV _a_1=x"), [Does::Env(vec![("_a_1".into(), "x".into())])]);
        // An Xcode's name is GitHub's for it, and nothing else that looks like one.
        for name in ["Xcode_27.4_beta_2.app"] { assert_eq!(xcode(name).as_deref(), Some("27.4_beta_2")) }
        for name in ["Xcode.app", "Xcode_26.3", "Xcode_.app", "Xcode_beta.app", "Xcode_26.3;rm.app", "Xcode_26-3.app", "Xcode_26.3.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.app"] { assert_eq!(xcode(name), None, "{name}") }
        let from = |n: &str| read(&format!("FROM {n}")).map(|f| f.from).map_err(|w| w.why);
        for (name, said) in [("superci/xcode-27:2026121x", "not “2026121x”"), ("superci/xcode-27:2026", "not “2026”"), ("superci/nothing-1", "SuperCI has no image nothing-1: `superci images list` says which it has"), ("node@sha256:0", "is a Docker image"), ("windows/server:x", "is a Docker image")] {
            let w = from(name).unwrap_err();
            assert!(w.contains(said), "{name}: {w}")
        }
        // (Names no image can have say so.)
        assert!(from("-x").is_err() && from("acme/images/ios@").is_err());
    }

    #[test]
    fn a_name_in_a_word_is_filled_in_whatever_its_quotes() {
        let set = |n: &str| match n { "A_1" => Some("one".to_string()), _ => None };
        for (word, is) in [("", ""), ("$A_1.x", "one.x"), ("${A_1-x}", "one"), ("${A_1:-x}", "one"), ("${A_1+${A_1}2}", "one2"), ("${NONE-}", ""), ("\"it's\"", "it's"), ("'a\"b'", "a\"b"), ("\"a\\\"b\"", "a\"b"), ("a\\", "a\\"), ("$-", "$-")] { assert_eq!(expand(word, '\\', &set).as_deref(), Ok(is), "{word}") }
        assert_eq!(expand_text("a\\b \\$A_1 \\\\ '$A_1'", '\\', &set).as_deref(), Ok("a\\b $A_1 \\ 'one'"));
        // What stands for a name that is not set has to be right only where it is used.
        assert!(expand("${NONE:-${A_1?}}", '\\', &set).is_err() && expand("${A_1:-${A_1?}}", '\\', &set).is_ok());
    }

    #[test]
    fn an_image_is_another_when_its_base_its_folder_or_its_processors_are() {
        let one = fingerprint("superci/xcode-26.3:20261215 17C529", "4b825dc642cb6eb9a060e54bf8d69288fbee4904", "arm64");
        assert!(one.len() == 64 && one == fingerprint("superci/xcode-26.3:20261215 17C529", "4b825dc642cb6eb9a060e54bf8d69288fbee4904", "arm64"));
        for other in [fingerprint("superci/xcode-26.3:20261216 17C529", "4b825dc642cb6eb9a060e54bf8d69288fbee4904", "arm64"), fingerprint("superci/xcode-26.3:20261215 17C529", "5b825dc642cb6eb9a060e54bf8d69288fbee4904", "arm64"), fingerprint("superci/xcode-26.3:20261215 17C529", "4b825dc642cb6eb9a060e54bf8d69288fbee4904", "x64")] { assert_ne!(one, other) }
    }
}
