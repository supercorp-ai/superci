//! One folder of a repository at one commit, read as git reads it (its protocol, version 2, over HTTP), with no git
//! installed and nothing else fetched: the commit, each folder on the way, then the folder's files. So a repository of
//! any size costs the same few small requests, none of them counted among the 1,000 an hour GitHub gives a
//! repository's jobs for its API. Everything read is checked against its name, which is the hash of what it holds: a
//! commit's name vouches for all that is in it.
use std::collections::HashMap;

use crate::io::{Http, Request};

/// A repository to read from: its address (`https://github.com/acme/app`), and a sign-in for it, when it needs one
/// (`x-access-token` and a job's token on GitHub, `gitlab-ci-token` and a job's on GitLab).
#[derive(Clone, Debug, PartialEq)]
pub struct Repo { pub url: String, pub auth: Option<(String, String)> }

/// Why something was not read.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// The site knows no such repository, or does not say so to this sign-in (GitHub's 404, GitLab's 401 or 403).
    NotReadable(u16),
    /// The repository has no such commit, tag or branch.
    NoCommit,
    Other(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self { Trouble::NotReadable(s) => write!(f, "it cannot be read with this job's sign-in ({s})"), Trouble::NoCommit => write!(f, "it has no such commit, tag or branch"), Trouble::Other(e) => write!(f, "{e}") }
    }
}

type Read<T> = Result<T, Trouble>;

/// What a folder's entry is.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { File, Program, Link, Folder }

/// An entry of a folder: its name (`tools/setup.sh`, from the folder read), what it is, and its hash.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Entry { pub path: String, pub kind: Kind, pub id: String }

/// The most one answer may hold, and all of a folder's files together (a larger one goes in with Git LFS).
const MOST_BYTES: usize = if cfg!(test) { 1 << 20 } else { 1 << 30 };
/// The most files an image's folder may have.
const MOST_ENTRIES: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum What { Commit, Tree, Blob, Tag }
struct Object { what: What, data: Vec<u8> }

fn other(e: impl std::fmt::Display) -> Trouble { Trouble::Other(e.to_string()) }

/// Git's own hash of what a file or a folder holds.
fn hash(word: &str, data: &[u8]) -> [u8; 20] {
    use sha1::{Digest, Sha1};
    Sha1::new().chain_update(format!("{word} {}\0", data.len())).chain_update(data).finalize().into()
}

/// The hash of a file with this in it.
pub fn blob(data: &[u8]) -> String { crate::crypto::hex(&hash("blob", data)) }

/// The hash of the folder these entries make, each by its whole name in it (`tools/setup.sh`).
pub fn tree(entries: &[Entry]) -> String { crate::crypto::hex(&folder_hash(entries.iter().map(|e| (e.path.as_str(), e)).collect())) }

fn folder_hash(entries: Vec<(&str, &Entry)>) -> [u8; 20] {
    let mut inside: std::collections::BTreeMap<&str, Vec<(&str, &Entry)>> = Default::default();
    // (Git's order: by name, a folder's as if a slash ended it.)
    let mut all: std::collections::BTreeMap<String, (&str, &str, [u8; 20])> = Default::default();
    for (path, e) in entries {
        match path.split_once('/') {
            Some((folder, rest)) => inside.entry(folder).or_default().push((rest, e)),
            None => {
                let id: [u8; 20] = std::array::from_fn(|n| e.id.get(n * 2..n * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0));
                all.insert(path.to_string(), (match e.kind { Kind::File => "100644", Kind::Program => "100755", Kind::Link => "120000", Kind::Folder => "40000" }, path, id));
            }
        }
    }
    for (name, there) in inside { all.insert(format!("{name}/"), ("40000", name, folder_hash(there))); }
    hash("tree", &all.values().flat_map(|(mode, name, id)| [format!("{mode} {name}\0").as_bytes(), id].concat()).collect::<Vec<u8>>())
}

/// Whether this is a commit's (or any object's) whole name.
pub fn is_id(s: &str) -> bool { s.len() == 40 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }

/// One line of git's protocol: its length in four hex digits, then its text.
fn line(text: &str) -> String { format!("{:04x}{text}\n", text.len() + 5) }

/// An answer's lines: each one's bytes; none for the marks between its parts.
fn lines(mut body: &[u8]) -> Read<Vec<Option<&[u8]>>> {
    let mut out = vec![];
    while !body.is_empty() {
        let n = body.get(..4).and_then(|n| std::str::from_utf8(n).ok()).and_then(|n| usize::from_str_radix(n, 16).ok()).ok_or_else(|| other("git's answer is not in its protocol"))?;
        if n < 4 { out.push(None); body = &body[4..]; continue }
        out.push(Some(body.get(4..n).ok_or_else(|| other("git's answer ends too soon"))?));
        body = &body[n..];
    }
    Ok(out)
}

impl Repo {
    async fn ask(&self, http: &dyn Http, command: &str, says: &[String]) -> Read<Vec<u8>> {
        use base64::Engine;
        let body = [line(&format!("command={command}")), line("agent=superci"), line("object-format=sha1"), "0001".into(), says.iter().map(|s| line(s)).collect(), "0000".into()].concat();
        let mut req = Request::new("POST", &format!("{}.git/git-upload-pack", self.url.trim_end_matches('/').trim_end_matches(".git"))).with_header("content-type", "application/x-git-upload-pack-request")
            .with_header("accept", "application/x-git-upload-pack-result").with_header("git-protocol", "version=2").with_header("user-agent", "git/superci").with_body(body);
        if let Some((user, token)) = &self.auth { req = req.with_header("authorization", &format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{token}")))) }
        let r = http.send(req).await.map_err(other)?;
        match r.status { 200 => {} 401 | 403 | 404 => return Err(Trouble::NotReadable(r.status)), s => return Err(other(format!("its site answered {s}"))) }
        if r.body.len() > MOST_BYTES { return Err(other("it is larger than 1 GB")) }
        Ok(r.body)
    }

    /// The commit a tag, a branch or a commit's whole name means now (a tag before a branch of the same name, as in
    /// `uses:`).
    pub async fn commit(&self, http: &dyn Http, at: &str) -> Read<String> {
        if is_id(at) { return Ok(at.into()) }
        let names = [format!("refs/tags/{at}"), format!("refs/heads/{at}")];
        let body = self.ask(http, "ls-refs", &[vec!["peel".to_string()], names.iter().map(|n| format!("ref-prefix {n}")).collect()].concat()).await?;
        let mut found: [Option<String>; 2] = [None, None];
        for l in lines(&body)?.into_iter().flatten() {
            let text = String::from_utf8_lossy(l);
            let mut words = text.trim_end().split(' ');
            let (Some(id), Some(name)) = (words.next(), words.next()) else { continue };
            // (A tag with a text of its own is an object of its own: the commit it names is said after it.)
            let id = words.find_map(|w| w.strip_prefix("peeled:")).unwrap_or(id);
            if let Some(i) = names.iter().position(|n| n == name).filter(|_| is_id(id)) { found[i] = Some(id.into()) }
        }
        let [tag, branch] = found;
        tag.or(branch).ok_or(Trouble::NoCommit)
    }

    /// Objects by their names: those alone, not what they name in turn.
    async fn objects(&self, http: &dyn Http, ids: &[String]) -> Read<HashMap<String, Object>> {
        if ids.is_empty() { return Ok(HashMap::new()) }
        let body = self.ask(http, "fetch", &[vec!["no-progress".to_string(), "ofs-delta".into(), "deepen 1".into(), "filter tree:0".into()], ids.iter().map(|i| format!("want {i}")).collect(), vec!["done".into()]].concat()).await?;
        let (mut pack, mut packing) = (vec![], false);
        for l in lines(&body)?.into_iter().flatten() {
            if let Some(e) = l.strip_prefix(b"ERR ") {
                let e = String::from_utf8_lossy(e).trim().to_string();
                return Err(if e.contains("not our ref") { Trouble::NoCommit } else { other(format!("git said: {e}")) })
            }
            if !packing { packing = l == b"packfile\n"; continue }
            match l.split_first() { Some((1, data)) => pack.extend_from_slice(data), Some((3, e)) => return Err(other(format!("git said: {}", String::from_utf8_lossy(e).trim()))), _ => {} }
        }
        let got = unpack(&pack)?;
        if let Some(id) = ids.iter().find(|i| !got.contains_key(*i)) { return Err(other(format!("git's answer lacks {id}"))) }
        Ok(got)
    }

    async fn trees(&self, http: &dyn Http, ids: &[String]) -> Read<HashMap<String, Vec<Entry>>> {
        self.objects(http, ids).await?.into_iter().filter(|(id, _)| ids.contains(id)).map(|(id, o)| if o.what == What::Tree { entries(&o.data).map(|e| (id, e)) } else { Err(other(format!("{id} is no folder"))) }).collect()
    }

    /// The hash of a folder at a commit, and what is directly in it; none when there is no such folder. (`""`: the
    /// repository's top.)
    pub async fn folder(&self, http: &dyn Http, commit: &str, path: &str) -> Read<Option<(String, Vec<Entry>)>> {
        let got = self.objects(http, &[commit.to_string()]).await?;
        let c = &got[commit];
        if c.what != What::Commit { return Err(Trouble::NoCommit) }
        let mut id = String::from_utf8_lossy(&c.data).lines().next().and_then(|l| l.strip_prefix("tree ").map(str::to_string)).filter(|i| is_id(i)).ok_or_else(|| other("a commit with no folder"))?;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let there = self.trees(http, std::slice::from_ref(&id)).await?.remove(&id).unwrap_or_default();
            let Some(e) = there.into_iter().find(|e| e.path == part && e.kind == Kind::Folder) else { return Ok(None) };
            id = e.id;
        }
        let there = self.trees(http, std::slice::from_ref(&id)).await?.remove(&id).unwrap_or_default();
        Ok(Some((id, there)))
    }

    /// All that is in a folder, its folders' entries too: files, programs and links, by their names from it.
    pub async fn all_in(&self, http: &dyn Http, top: Vec<Entry>) -> Read<Vec<Entry>> {
        let (mut out, mut next) = (vec![], top);
        while !next.is_empty() {
            let (folders, files): (Vec<Entry>, Vec<Entry>) = next.into_iter().partition(|e| e.kind == Kind::Folder);
            out.extend(files);
            let mut ids: Vec<String> = folders.iter().map(|f| f.id.clone()).collect();
            ids.sort();
            ids.dedup();
            let there = self.trees(http, &ids).await?;
            // (Two folders alike have one hash.)
            next = folders.iter().flat_map(|f| there[&f.id].iter().map(|e| Entry { path: format!("{}/{}", f.path, e.path), ..e.clone() })).collect();
            if out.len() + next.len() > MOST_ENTRIES { return Err(other(format!("the folder has more than {MOST_ENTRIES} files"))) }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// What files hold, by their hashes.
    pub async fn files(&self, http: &dyn Http, ids: &[String]) -> Read<HashMap<String, Vec<u8>>> {
        let mut ids = ids.to_vec();
        ids.sort();
        ids.dedup();
        self.objects(http, &ids).await?.into_iter().filter(|(id, _)| ids.contains(id)).map(|(id, o)| if o.what == What::Blob { Ok((id, o.data)) } else { Err(other(format!("{id} is no file"))) }).collect()
    }
}

/// A folder's entries, as its object lists them.
fn entries(mut data: &[u8]) -> Read<Vec<Entry>> {
    let mut out = vec![];
    while !data.is_empty() {
        let broken = || other("a folder's list is broken");
        let nul = data.iter().position(|b| *b == 0).ok_or_else(broken)?;
        let (mode, name) = std::str::from_utf8(&data[..nul]).map_err(|_| other("a file's name is not UTF-8"))?.split_once(' ').ok_or_else(broken)?;
        let id = crate::crypto::hex(data.get(nul + 1..nul + 21).ok_or_else(broken)?);
        // (Git keeps such names out; a repository made by hand need not.)
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) || name.eq_ignore_ascii_case(".git") { return Err(other(format!("“{name}” is no name for a file"))) }
        let kind = match mode { "40000" => Kind::Folder, "100755" => Kind::Program, "120000" => Kind::Link, "160000" => return Err(other(format!("{name} is another repository (a submodule), which an image's folder cannot hold"))), _ => Kind::File };
        out.push(Entry { path: name.into(), kind, id });
        data = &data[nul + 21..];
    }
    Ok(out)
}

/// The objects of a pack, each by the hash of what it holds. Those written as what changed from another are put
/// together again; the other is in the same pack.
fn unpack(pack: &[u8]) -> Read<HashMap<String, Object>> {
    use sha1::{Digest, Sha1};
    let broken = || other("git's pack is broken");
    let word = |at: usize| u32::from_be_bytes([pack[at], pack[at + 1], pack[at + 2], pack[at + 3]]);
    if pack.len() < 32 || !pack.starts_with(b"PACK") || word(4) != 2 { return Err(broken()) }
    let count = word(8);
    let (body, sum) = pack.split_at(pack.len() - 20);
    if Sha1::digest(body)[..] != *sum { return Err(broken()) }
    let (mut at, mut total) = (12, 0usize);
    let mut by_place: HashMap<usize, (What, Vec<u8>)> = HashMap::new();
    let mut place_of: HashMap<String, usize> = HashMap::new();
    for _ in 0..count {
        let begins = at;
        let mut next = || { let b = body.get(at).copied(); at += 1; b.ok_or_else(broken) };
        // (Its kind and its size, seven bits a byte, the first with four.)
        let first = next()?;
        let (kind, mut size, mut shift, mut more) = (first >> 4 & 7, (first & 15) as usize, 4, first & 128 != 0);
        while more { let b = next()?; if shift > 40 { return Err(broken()) } size |= ((b & 127) as usize) << shift; shift += 7; more = b & 128 != 0 }
        total = total.saturating_add(size);
        if total > MOST_BYTES { return Err(other("it is larger than 1 GB")) }
        let from = match kind {
            6 => {
                let mut b = next()?;
                let mut back = (b & 127) as u64;
                // (No further back than the pack begins.)
                while b & 128 != 0 && back <= begins as u64 { b = next()?; back = (back + 1) << 7 | (b & 127) as u64 }
                Some((begins as u64).checked_sub(back).ok_or_else(broken)? as usize)
            }
            7 => { let id = crate::crypto::hex(body.get(at..at + 20).ok_or_else(broken)?); at += 20; Some(*place_of.get(&id).ok_or_else(broken)?) }
            _ => None,
        };
        let (data, used) = inflate(&body[at..], size).ok_or_else(broken)?;
        at += used;
        let (what, data) = match (kind, from) {
            (1, _) => (What::Commit, data), (2, _) => (What::Tree, data), (3, _) => (What::Blob, data), (4, _) => (What::Tag, data),
            (_, Some(from)) => {
                let (what, base) = by_place.get(&from).ok_or_else(broken)?;
                let whole = changed(base, &data).ok_or_else(broken)?;
                total = total.saturating_add(whole.len());
                if total > MOST_BYTES { return Err(other("it is larger than 1 GB")) }
                (*what, whole)
            }
            _ => return Err(broken()),
        };
        let word = match what { What::Commit => "commit", What::Tree => "tree", What::Blob => "blob", What::Tag => "tag" };
        let id = crate::crypto::hex(&Sha1::new().chain_update(format!("{word} {}\0", data.len())).chain_update(&data).finalize());
        place_of.insert(id, begins);
        by_place.insert(begins, (what, data));
    }
    Ok(place_of.into_iter().filter_map(|(id, place)| by_place.remove(&place).map(|(what, data)| (id, Object { what, data }))).collect())
}

/// `size` bytes out of a zlib stream, and how many it took.
fn inflate(data: &[u8], size: usize) -> Option<(Vec<u8>, usize)> {
    use miniz_oxide::inflate::{core::{decompress, inflate_flags::{TINFL_FLAG_PARSE_ZLIB_HEADER, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF}, DecompressorOxide}, TINFLStatus};
    // (What it says is its size may be a lie: room is made for no more than its bytes can hold.)
    if size > data.len().saturating_mul(1040).saturating_add(64) { return None }
    let mut out = vec![0; size];
    let (status, used, written) = decompress(&mut DecompressorOxide::new(), data, &mut out, 0, TINFL_FLAG_PARSE_ZLIB_HEADER | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF);
    (status == TINFLStatus::Done && written == size).then_some((out, used))
}

/// An object from another and what changed: parts of the other, and bytes of its own.
fn changed(base: &[u8], how: &[u8]) -> Option<Vec<u8>> {
    let mut how = how.iter().copied();
    let number = |how: &mut dyn Iterator<Item = u8>| { let (mut n, mut shift) = (0usize, 0); loop { let b = how.next()?; if shift > 40 { return None } n |= ((b & 127) as usize) << shift; shift += 7; if b & 128 == 0 { return Some(n) } } };
    let (from, to) = (number(&mut how)?, number(&mut how)?);
    if from != base.len() || to > MOST_BYTES { return None }
    let mut out = Vec::new();
    while let Some(op) = how.next() {
        if op & 128 != 0 {
            let (mut start, mut len) = (0usize, 0usize);
            for i in 0..4 { if op & 1 << i != 0 { start |= (how.next()? as usize) << (8 * i) } }
            for i in 0..3 { if op & 16 << i != 0 { len |= (how.next()? as usize) << (8 * i) } }
            out.extend_from_slice(base.get(start..start + if len == 0 { 0x10000 } else { len })?);
        } else if op != 0 {
            let whole = out.len() + op as usize;
            out.extend(how.by_ref().take(op as usize));
            if out.len() < whole { return None }
        } else { return None }
        if out.len() > to { return None }
    }
    (out.len() == to).then_some(out)
}

/// A file kept with Git LFS: what the repository holds in its place says its hash and size.
#[derive(Clone, Debug, PartialEq)]
pub struct Large { pub sha256: String, pub size: u64 }

/// The large file these bytes stand for, if they do (`git lfs pointer`).
pub fn large(data: &[u8]) -> Option<Large> {
    if data.len() > 1024 { return None }
    let text = std::str::from_utf8(data).ok()?;
    if !text.starts_with("version https://git-lfs.github.com/spec/v1\n") { return None }
    let of = |k: &str| text.lines().find_map(|l| l.strip_prefix(k));
    let sha256 = of("oid sha256:").filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some(Large { sha256: sha256.into(), size: of("size ")?.parse().ok()? })
}

/// Where a large file is fetched from: its address and the headers it wants.
#[derive(Clone, Debug, PartialEq)]
pub struct Link { pub url: String, pub headers: Vec<(String, String)> }

impl Repo {
    /// Where large files are, in the order asked. (They are fetched to where they are used, never held whole here.)
    pub async fn links(&self, http: &dyn Http, files: &[Large]) -> Read<Vec<Link>> {
        use base64::Engine;
        use serde_json::{json, Value};
        if files.is_empty() { return Ok(vec![]) }
        let body = json!({ "operation": "download", "transfers": ["basic"], "hash_algo": "sha256", "objects": files.iter().map(|f| json!({ "oid": f.sha256, "size": f.size })).collect::<Vec<_>>() });
        let mut req = Request::new("POST", &format!("{}.git/info/lfs/objects/batch", self.url.trim_end_matches('/').trim_end_matches(".git"))).with_header("content-type", "application/vnd.git-lfs+json")
            .with_header("accept", "application/vnd.git-lfs+json").with_header("user-agent", "git/superci").with_body(body.to_string());
        if let Some((user, token)) = &self.auth { req = req.with_header("authorization", &format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{token}")))) }
        let r = http.send(req).await.map_err(other)?;
        match r.status { 200 => {} 401 | 403 | 404 => return Err(Trouble::NotReadable(r.status)), s => return Err(other(format!("its large files' site answered {s}"))) }
        let v: Value = serde_json::from_slice(&r.body).map_err(other)?;
        let given = v["objects"].as_array().cloned().unwrap_or_default();
        files.iter().map(|f| {
            let o = given.iter().find(|o| o["oid"] == f.sha256.as_str()).unwrap_or(&Value::Null);
            let d = &o["actions"]["download"];
            let url = d["href"].as_str().filter(|u| u.starts_with("https://") || crate::io::local_test_address(u)).ok_or_else(|| other(format!("a large file is not there: {}", o["error"]["message"].as_str().unwrap_or("its site gave no address"))))?;
            Ok(Link { url: url.into(), headers: d["header"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect() })
        }).collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::io::Response;
    use base64::Engine;
    use serde_json::{json, Value};
    use std::cell::RefCell;

    /// A site that gives answers in turn, and keeps what it was asked.
    struct Site { answers: RefCell<Vec<Response>>, asked: RefCell<Vec<Request>> }
    #[async_trait::async_trait(?Send)]
    impl Http for Site {
        async fn send(&self, request: Request) -> crate::io::Result<Response> {
            self.asked.borrow_mut().push(request);
            let mut left = self.answers.borrow_mut();
            if left.is_empty() { Err("no more answers".into()) } else { Ok(left.remove(0)) }
        }
    }
    fn site(answers: Vec<Response>) -> Site { Site { answers: RefCell::new(answers), asked: RefCell::new(vec![]) } }
    fn is(status: u16, body: impl Into<Vec<u8>>) -> Response { Response::new(status, "x", body) }
    fn run<T>(f: impl std::future::Future<Output = T>) -> T { futures::executor::block_on(f) }
    fn repo() -> Repo { Repo { url: "https://github.com/actions/checkout".into(), auth: None } }

    /// What GitHub answered on 2026-12-23 for a folder of actions/checkout at `v4`.
    fn recorded() -> Vec<Value> { serde_json::from_str(include_str!("../tests/fixtures/git/checkout-v4-workflows.json")).unwrap() }

    #[test]
    fn a_folder_is_read_as_git_reads_it() {
        let r = recorded();
        let http = site(r.iter().map(|a| is(200, base64::engine::general_purpose::STANDARD.decode(a["answer"].as_str().unwrap()).unwrap())).collect());
        run(async {
            let commit = repo().commit(&http, "v4").await.unwrap();
            assert_eq!(commit, "11d5960a326750d5838078e36cf38b85af677262");
            let (id, top) = repo().folder(&http, &commit, ".github/workflows").await.unwrap().unwrap();
            assert_eq!(id, "14d0bc05528cee48fff4148bbec20c4e63cfc4ff");
            let all = repo().all_in(&http, top).await.unwrap();
            assert_eq!(all.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), ["check-dist.yml", "codeql-analysis.yml", "licensed.yml", "publish-immutable-actions.yml", "test.yml", "update-main-version.yml", "update-test-ubuntu-git.yml"]);
            let files = repo().files(&http, &all.iter().map(|e| e.id.clone()).collect::<Vec<_>>()).await.unwrap();
            assert_eq!(files.values().map(Vec::len).sum::<usize>(), 16_185);
            assert!(files[&all[0].id].starts_with(b"# `dist/index.js`"));
        });
        // Asked for as it was then, each a request of git's: no other kind of request, so none of the API's.
        for (asked, was) in http.asked.borrow().iter().zip(&r) { assert_eq!((asked.url.as_str(), String::from_utf8_lossy(&asked.body).as_ref()), (was["url"].as_str().unwrap(), was["asks"].as_str().unwrap())) }
        assert_eq!(http.asked.borrow().len(), r.len());
        // A sign-in goes along, and an address that says `.git` is the same one.
        let http = site(vec![is(401, "")]);
        let private = Repo { url: "https://github.com/a/b.git/".into(), auth: Some(("x-access-token".into(), "t".into())) };
        assert_eq!(run(private.commit(&http, "main")), Err(Trouble::NotReadable(401)));
        assert_eq!((http.asked.borrow()[0].url.as_str(), http.asked.borrow()[0].header("authorization")), ("https://github.com/a/b.git/git-upload-pack", Some("Basic eC1hY2Nlc3MtdG9rZW46dA==")));
        // A commit's whole name is asked of nobody.
        assert_eq!(run(repo().commit(&site(vec![]), &commit_id())), Ok(commit_id()));
    }
    fn commit_id() -> String { "11d5960a326750d5838078e36cf38b85af677262".into() }

    #[test]
    fn a_name_is_a_tag_before_it_is_a_branch() {
        let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
        let refs = |l: &[String]| is(200, l.iter().map(|l| line(l)).collect::<String>() + "0000");
        assert_eq!(run(repo().commit(&site(vec![refs(&[format!("{a} refs/heads/v2"), format!("{b} refs/tags/v2")])]), "v2")), Ok(b.clone()));
        assert_eq!(run(repo().commit(&site(vec![refs(&[format!("{b} refs/tags/v2 peeled:{c}")])]), "v2")), Ok(c));
        assert_eq!(run(repo().commit(&site(vec![refs(&[format!("{a} refs/heads/v2")])]), "v2")), Ok(a.clone()));
        // Git gives every name that begins so.
        assert_eq!(run(repo().commit(&site(vec![refs(&[format!("{a} refs/heads/v2-beta")])]), "v2")), Err(Trouble::NoCommit));
        assert_eq!(run(repo().commit(&site(vec![refs(&["odd".into(), "odd refs/heads/v2".into()])]), "v2")), Err(Trouble::NoCommit));
    }

    /// An object as a pack holds it.
    pub(crate) fn packed(kind: u8, place: &[u8], data: &[u8]) -> Vec<u8> {
        let mut n = data.len() >> 4;
        let mut out = vec![kind << 4 | (data.len() & 15) as u8 | if n > 0 { 128 } else { 0 }];
        while n > 0 { let b = (n & 127) as u8; n >>= 7; out.push(b | if n > 0 { 128 } else { 0 }) }
        out.extend_from_slice(place);
        out.extend(miniz_oxide::deflate::compress_to_vec_zlib(data, 6));
        out
    }
    fn pack(objects: &[Vec<u8>]) -> Vec<u8> {
        use sha1::{Digest, Sha1};
        let mut p = b"PACK\0\0\0\x02".to_vec();
        p.extend((objects.len() as u32).to_be_bytes());
        p.extend(objects.concat());
        let sum = Sha1::digest(&p);
        p.extend(sum);
        p
    }
    pub(crate) fn id_of(word: &str, data: &[u8]) -> String {
        use sha1::{Digest, Sha1};
        crate::crypto::hex(&Sha1::new().chain_update(format!("{word} {}\0", data.len())).chain_update(data).finalize())
    }

    #[test]
    fn what_is_written_as_a_change_is_put_together_again() {
        use sha1::{Digest, Sha1};
        let base = [b"hello ".repeat(60), b"end".to_vec()].concat();
        // 363 bytes to 21: "said: ", then 12 of the base from 6, then "end" from its 360th.
        let how = [vec![0xeb, 0x02, 21, 6], b"said: ".to_vec(), vec![0x91, 6, 12, 0xb3, 0x68, 0x01, 3, 0]].concat();
        let want = b"said: hello hello end".to_vec();
        let (first, id) = (packed(3, &[], &base), id_of("blob", &base));
        let by_place = unpack(&pack(&[first.clone(), packed(6, &[first.len() as u8], &how)])).unwrap();
        assert_eq!((by_place.len(), &by_place[&id_of("blob", &want)].data), (2, &want));
        let raw: Vec<u8> = (0..40).step_by(2).map(|i| u8::from_str_radix(&id[i..i + 2], 16).unwrap()).collect();
        let by_name = unpack(&pack(&[first.clone(), packed(7, &raw, &how)])).unwrap();
        assert_eq!(by_name[&id_of("blob", &want)].what, What::Blob);
        // From one further back than a byte says; and one whose place ends in the middle.
        let far = packed(3, &[], &(0..20u8).flat_map(|n| Sha1::digest([n])).collect::<Vec<u8>>());
        let back = far.len() + first.len();
        let place = [128 | ((back >> 7) - 1) as u8, (back & 127) as u8];
        let all = unpack(&pack(&[first.clone(), far.clone(), packed(6, &place, &how)])).unwrap();
        assert_eq!((back > 127, all.len(), &all[&id_of("blob", &want)].data), (true, 3, &want));
        assert_eq!(unpack(&pack(&[first.clone(), far, vec![6 << 4 | 5, place[0]]])).err().unwrap().to_string(), "git's pack is broken");
        // From what is not there, of another size, past its end, or with an order that means nothing: refused.
        let no = |objects: &[Vec<u8>]| unpack(&pack(objects)).err().unwrap().to_string();
        assert_eq!(no(&[packed(7, &raw, &how)]), "git's pack is broken");
        assert_eq!(no(&[first.clone(), packed(6, &[127], &how)]), "git's pack is broken");
        assert_eq!(no(&[first.clone(), packed(6, &[1], &how)]), "git's pack is broken", "in the middle of another");
        for bad in [vec![1, 1, 1, b'x'], vec![0xeb, 0x02, 3, 0x93, 0x68, 0x01, 9], vec![0xeb, 0x02, 3, 0], vec![0xeb, 0x02, 3, 2, b'a', b'b'], vec![0xeb, 0x02, 1, 2, b'a', b'b'], vec![0xeb, 0x02, 3, 5, b'a'], vec![128; 9]] {
            assert_eq!(no(&[first.clone(), packed(7, &raw, &bad)]), "git's pack is broken", "{bad:?}");
        }
    }

    #[test]
    fn a_broken_pack_is_refused_and_never_read_past() {
        let good = pack(&[packed(3, &[], &b"x".repeat(5000)), packed(4, &[], b"a tag")]);
        assert_eq!(unpack(&good).unwrap().len(), 2);
        let broken = |p: Vec<u8>| unpack(&p).err().unwrap().to_string();
        for cut in [0, 3, 11, 20, 31, good.len() - 1] { assert_eq!(broken(good[..cut].to_vec()), "git's pack is broken", "{cut}") }
        let mut other_sum = good.clone();
        other_sum[14] ^= 1;
        assert_eq!(broken(other_sum), "git's pack is broken");
        assert_eq!(broken(pack(&[packed(5, &[], b"x")])), "git's pack is broken");
        // A size that is a lie: smaller or larger than what is there, or more than its bytes can hold.
        let lie = |first: Vec<u8>| broken(pack(&[[first, miniz_oxide::deflate::compress_to_vec_zlib(b"four", 6)].concat()]));
        assert_eq!((lie(vec![3 << 4 | 3]), lie(vec![3 << 4 | 5]), lie(vec![0xbf, 0xff, 0x7f])), ("git's pack is broken".into(), "git's pack is broken".into(), "git's pack is broken".into()));
        assert_eq!(lie(vec![0xbf, 0xff, 0xff, 0xff, 0xff, 0x7f]), "it is larger than 1 GB");
        assert_eq!(lie([vec![0xbf], vec![0xff; 8], vec![1]].concat()), "git's pack is broken");
        // All of it together more than is taken: as it came, and once what changed is put together again.
        let many = [&[0xc0, 0xcf, 0x24][..], &[0xc0, 0xcf, 0x24], &[0xf0, 0xc0, 0x27, 0x09]].concat();
        let base = vec![b'x'; 600_000];
        let raw: Vec<u8> = (0..40).step_by(2).map(|i| u8::from_str_radix(&id_of("blob", &base)[i..i + 2], 16).unwrap()).collect();
        assert_eq!(broken(pack(&[packed(3, &[], &base), packed(7, &raw, &many)])), "it is larger than 1 GB");
        // One object more than there are.
        let mut more = good[..good.len() - 20].to_vec();
        more[11] = 3;
        use sha1::{Digest, Sha1};
        let sum = Sha1::digest(&more);
        more.extend(sum);
        assert_eq!(broken(more), "git's pack is broken");
    }

    pub(crate) fn fetched(objects: &[Vec<u8>]) -> Response {
        let p = pack(objects);
        let mut body = format!("{}0001{}", line("shallow-info"), line("packfile")).into_bytes();
        for part in p.chunks(1000) { body.extend(format!("{:04x}\x01", part.len() + 5).bytes()); body.extend(part) }
        body.extend(b"0000");
        is(200, body)
    }
    pub(crate) fn tree(entries: &[(&str, &str, &str)]) -> Vec<u8> {
        entries.iter().flat_map(|(mode, name, id)| [format!("{mode} {name}\0").into_bytes(), (0..40).step_by(2).map(|i| u8::from_str_radix(&id[i..i + 2], 16).unwrap()).collect()].concat()).collect()
    }

    #[test]
    fn a_folder_with_folders_programs_and_links() {
        let (file, tools) = (id_of("blob", b"x"), tree(&[("100755", "setup.sh", &id_of("blob", b"x")), ("120000", "link", &id_of("blob", b"x"))]));
        let top = tree(&[("100644", "Dockerfile", &file), ("40000", "a", &id_of("tree", &tools)), ("40000", "b", &id_of("tree", &tools))]);
        let commit = format!("tree {}\nauthor a", id_of("tree", &top)).into_bytes();
        let c = id_of("commit", &commit);
        let http = site(vec![fetched(&[packed(1, &[], &commit)]), fetched(&[packed(2, &[], &top)]), fetched(&[packed(2, &[], &tools)])]);
        let all = run(async { let (_, top) = repo().folder(&http, &c, "").await.unwrap().unwrap(); repo().all_in(&http, top).await.unwrap() });
        assert_eq!(all.iter().map(|e| (e.path.as_str(), e.kind)).collect::<Vec<_>>(), [("Dockerfile", Kind::File), ("a/link", Kind::Link), ("a/setup.sh", Kind::Program), ("b/link", Kind::Link), ("b/setup.sh", Kind::Program)]);
        // No such folder, or a file by its name.
        for path in ["nowhere", "Dockerfile"] {
            let http = site(vec![fetched(&[packed(1, &[], &commit)]), fetched(&[packed(2, &[], &top)])]);
            assert_eq!(run(repo().folder(&http, &c, path)), Ok(None));
        }
        // A name given for a commit that is none, a folder that is a file, a file that is a folder, a commit without one.
        let http = |o: Vec<u8>| site(vec![fetched(&[o])]);
        assert_eq!(run(repo().folder(&http(packed(3, &[], b"x")), &file, "a")), Err(Trouble::NoCommit));
        assert!(run(repo().trees(&http(packed(3, &[], b"x")), std::slice::from_ref(&file))).unwrap_err().to_string().contains("is no folder"));
        assert!(run(repo().files(&http(packed(2, &[], &tools)), &[id_of("tree", &tools)])).unwrap_err().to_string().contains("is no file"));
        assert_eq!(run(repo().folder(&http(packed(1, &[], b"odd")), &id_of("commit", b"odd"), "a")).unwrap_err().to_string(), "a commit with no folder");
        assert!(run(repo().files(&http(packed(3, &[], b"y")), &[file])).unwrap_err().to_string().starts_with("git's answer lacks"));
        assert_eq!(run(repo().files(&site(vec![]), &[])), Ok(HashMap::new()));
        // Too many files: said, not read on and on.
        let many: Vec<Entry> = (0..=MOST_ENTRIES).map(|i| Entry { path: i.to_string(), kind: Kind::File, id: String::new() }).collect();
        assert!(run(repo().all_in(&site(vec![]), many)).unwrap_err().to_string().contains("more than 20000 files"));
    }

    #[test]
    fn a_folder_s_hash_is_git_s_own() {
        let e = |path: &str, kind, id: &str| Entry { path: path.into(), kind, id: id.into() };
        let x = id_of("blob", b"x");
        // Git's order: `a.txt` before the folder `a`, as `/` comes after `.`; then `a0`.
        let inside = tree(&[("100755", "run", &x), ("120000", "to", &x)]);
        let whole = tree(&[("100644", "a.txt", &x), ("40000", "a", &id_of("tree", &inside)), ("40000", "a0", &x)]);
        assert_eq!(super::tree(&[e("a0", Kind::Folder, &x), e("a/to", Kind::Link, &x), e("a.txt", Kind::File, &x), e("a/run", Kind::Program, &x)]), id_of("tree", &whole));
        assert_eq!(super::tree(&[]), id_of("tree", b""));
        assert_eq!((is_id(&x), is_id(&x[1..]), is_id(&x.to_uppercase()), is_id(&"g".repeat(40)), is_id(&"0a".repeat(20))), (true, false, false, false, true));
    }

    #[test]
    fn an_answer_that_ends_anywhere_is_refused_and_never_read_past() {
        // Each object's beginning cut at each of its bytes, with a sum that is right for it.
        let id = [7u8; 20];
        for whole in [vec![6 << 4 | 1 | 128, 1, 200, 200, 1], [vec![7 << 4 | 1], id.to_vec()].concat(), vec![3 << 4 | 15 | 128, 128, 128, 1]] {
            for cut in 0..=whole.len() { assert_eq!(unpack(&pack(&[whole[..cut].to_vec()])).err().unwrap().to_string(), "git's pack is broken", "{whole:?} at {cut}") }
        }
        // A place further back than a number holds, and one before the pack.
        for far in [vec![vec![6 << 4 | 1], vec![255; 12], vec![1]].concat(), vec![6 << 4 | 1, 13]] { assert_eq!(unpack(&pack(&[far])).err().unwrap().to_string(), "git's pack is broken") }
        // Of another version, or no pack at all of a pack's length.
        let good = pack(&[packed(3, &[], &b"x".repeat(5000))]);
        for (at, to) in [(0, b'Q'), (7, 3)] { let mut p = good.clone(); p[at] = to; assert_eq!(unpack(&p).err().unwrap().to_string(), "git's pack is broken") }
        assert_eq!(unpack(&pack(&[])).unwrap().len(), 0);
        // (Its count is all four bytes: one that says more than there is.)
        for at in 8..12 {
            use sha1::{Digest, Sha1};
            let mut p = pack(&[]);
            p[at] = 1;
            let body = p.len() - 20;
            let sum = Sha1::digest(&p[..body]);
            p[body..].copy_from_slice(&sum);
            assert!(unpack(&p).is_err(), "{at}");
        }
    }

    #[test]
    fn a_change_is_cut_off_anywhere_or_says_too_much() {
        let base = vec![b'b'; 0x10000];
        let size = [0x80u8, 0x80, 0x04];
        // (No length said is 64 KB of it.)
        assert_eq!(changed(&base, &[size.to_vec(), size.to_vec(), vec![0x80]].concat()).as_deref(), Some(&base[..]));
        let how = [size.to_vec(), vec![5, 0x91, 1, 2, 3, b'a', b'b', b'c']].concat();
        assert_eq!(changed(&base, &how).as_deref(), Some(&b"bbabc"[..]));
        for cut in 0..how.len() { assert_eq!(changed(&base, &how[..cut]), None, "{cut}") }
        assert_eq!(changed(&base, &[0x80; 12]), None, "a size of more digits than any has");
        assert_eq!(changed(&base, &[size.to_vec(), vec![3, 5, b'a', b'b', b'c']].concat()), None, "less than it says it adds, though as long as it says it is");
        assert_eq!(changed(&base, &[size.to_vec(), vec![0xff, 0xff, 0xff, 0xff, 0x7f]].concat()), None, "more than an answer may hold");
        // Many small changes that would grow past it all the same: stopped.
        assert_eq!(changed(b"", &[0, 0]).as_deref(), Some(&b""[..]));
    }

    #[test]
    fn a_site_that_goes_away_between_two_questions_is_said() {
        let top = tree(&[("40000", "a", &id_of("tree", b""))]);
        let commit = format!("tree {}\n", id_of("tree", &top)).into_bytes();
        let c = id_of("commit", &commit);
        let gone = |answers: Vec<Response>, path: &str| run(repo().folder(&site(answers), &c, path)).unwrap_err().to_string();
        let (first, second) = (|| fetched(&[packed(1, &[], &commit)]), || fetched(&[packed(2, &[], &top)]));
        assert_eq!((gone(vec![], ""), gone(vec![first()], ""), gone(vec![first()], "a"), gone(vec![first(), second()], "a")), ("no more answers".into(), "no more answers".into(), "no more answers".into(), "no more answers".into()));
        let all = |answers: Vec<Response>| run(repo().all_in(&site(answers), vec![Entry { path: "a".into(), kind: Kind::Folder, id: id_of("tree", b"") }]));
        assert_eq!(all(vec![]).unwrap_err().to_string(), "no more answers");
        assert_eq!(all(vec![fetched(&[packed(2, &[], b"")])]), Ok(vec![]), "a folder with nothing in it");
        assert_eq!(run(repo().all_in(&site(vec![]), vec![])), Ok(vec![]));
        // A tag that cannot be asked for, an answer with nothing in it, and one that is no git's.
        assert_eq!(run(repo().commit(&site(vec![]), "v1")).unwrap_err().to_string(), "no more answers");
        assert_eq!(run(repo().commit(&site(vec![is(200, "")]), "v1")), Err(Trouble::NoCommit));
        assert_eq!(run(repo().commit(&site(vec![is(200, "<html>")]), "v1")).unwrap_err().to_string(), "git's answer is not in its protocol");
        assert_eq!(run(repo().files(&site(vec![is(200, "")]), &["a".repeat(40)])).unwrap_err().to_string(), "git's pack is broken");
        assert_eq!(run(repo().links(&site(vec![]), &[Large { sha256: "a".repeat(64), size: 1 }])).unwrap_err().to_string(), "no more answers");
    }

    #[test]
    fn names_that_would_lead_out_of_a_folder_are_refused() {
        let x = id_of("blob", b"x");
        for name in ["", ".", "..", "a/b", "a\\b", ".git", ".GIT"] { assert!(entries(&tree(&[("100644", name, &x)])).unwrap_err().to_string().contains("no name for a file"), "{name}") }
        assert!(entries(&tree(&[("160000", "sub", &x)])).unwrap_err().to_string().contains("a submodule"));
        for odd in [b"100644 a".to_vec(), b"100644 a\0short".to_vec(), b"noname\0".to_vec()] { assert_eq!(entries(&odd).unwrap_err().to_string(), "a folder's list is broken") }
        assert_eq!(entries(b"100644 \xff\0").unwrap_err().to_string(), "a file's name is not UTF-8");
    }

    #[test]
    fn what_git_says_is_passed_on() {
        let ask = |r: Response| run(repo().files(&site(vec![r]), &["a".repeat(40)])).unwrap_err();
        assert_eq!(ask(is(200, line("ERR upload-pack: not our ref aaaa"))), Trouble::NoCommit);
        assert_eq!(ask(is(200, line("ERR too many"))).to_string(), "git said: too many");
        assert_eq!(ask(is(200, format!("{}000f\x03out of it\n", line("packfile")))).to_string(), "git said: out of it");
        assert_eq!(ask(is(200, format!("{}0007\x02hi", line("packfile")))).to_string(), "git's pack is broken");
        assert_eq!(ask(is(200, "nonsense")).to_string(), "git's answer is not in its protocol");
        assert_eq!(ask(is(200, "00ffshort")).to_string(), "git's answer ends too soon");
        // (A line with nothing in it is one; a mark between two parts is none.)
        assert_eq!(lines(b"0004000100000005a").unwrap(), [Some(&b""[..]), None, None, Some(b"a")]);
        assert_eq!(ask(is(500, "")).to_string(), "its site answered 500");
        assert_eq!(ask(is(200, vec![b'0'; MOST_BYTES + 1])).to_string(), "it is larger than 1 GB");
        assert_eq!(ask(is(404, "")).to_string(), "it cannot be read with this job's sign-in (404)");
        assert_eq!(Trouble::NoCommit.to_string(), "it has no such commit, tag or branch");
        assert_eq!(run(repo().files(&site(vec![]), &["a".repeat(40)])).unwrap_err().to_string(), "no more answers");
    }

    #[test]
    fn large_files_are_known_and_their_place_asked() {
        let sum = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";
        let text = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{sum}\nsize 12345\n");
        let file = large(text.as_bytes()).unwrap();
        assert_eq!(file, Large { sha256: sum.into(), size: 12345 });
        for not in ["", "hello", &text.replace("sha256:4d", "sha256:zz"), &text.replace("sha256:4d", "sha256:4"), &text.replace("size 12345", "size x"), &text.replace("size 12345\n", ""), &format!("{text}{}", "x".repeat(1024))] { assert_eq!(large(not.as_bytes()), None, "{not}") }
        assert_eq!(large(b"\xff"), None);
        let http = site(vec![is(200, json!({ "objects": [{ "oid": sum, "size": 12345, "actions": { "download": { "href": "https://files.example/x", "header": { "X-Key": "k", "odd": 1 } } } }] }).to_string())]);
        let private = Repo { auth: Some(("u".into(), "t".into())), ..repo() };
        assert_eq!(run(private.links(&http, std::slice::from_ref(&file))), Ok(vec![Link { url: "https://files.example/x".into(), headers: vec![("X-Key".into(), "k".into())] }]));
        assert_eq!((http.asked.borrow()[0].url.as_str(), http.asked.borrow()[0].header("authorization")), ("https://github.com/actions/checkout.git/info/lfs/objects/batch", Some("Basic dTp0")));
        assert_eq!(run(repo().links(&site(vec![]), &[])), Ok(vec![]));
        let ask = |r: Response| run(repo().links(&site(vec![r]), std::slice::from_ref(&file))).unwrap_err().to_string();
        assert_eq!(ask(is(200, json!({ "objects": [{ "oid": sum, "error": { "code": 404, "message": "Object does not exist" } }] }).to_string())), "a large file is not there: Object does not exist");
        assert_eq!(ask(is(200, json!({ "objects": [{ "oid": sum, "actions": { "download": { "href": "http://plain.example/x" } } }] }).to_string())), "a large file is not there: its site gave no address");
        assert_eq!((ask(is(403, "")), ask(is(500, ""))), ("it cannot be read with this job's sign-in (403)".into(), "its large files' site answered 500".into()));
        assert!(!ask(is(200, "<html>")).is_empty());
    }
}
