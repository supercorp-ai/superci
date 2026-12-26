//! What an image's lines installed, by name and version: read from where each kind of package writes itself down, and
//! nothing run for it. The packages of a system are as of one day everywhere (see `packages`), but `npm install -g x`
//! is what the day gives, so two places that made the same image a week apart may differ: the control plane is told
//! what each has, and says where.
//!
//! Only what was asked for counts, where that is written down: what a package brought with it follows from it.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Each package and its version, by its kind and name ("npm eslint").
pub type List = BTreeMap<String, String>;

fn read(p: &Path) -> String { std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default() }
fn name(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().into_owned() }

/// The paths under `root` a pattern names, `*` for any end of a name ("lib/python3.*/site-packages").
fn found(root: &Path, pattern: &str) -> Vec<PathBuf> {
    pattern.split('/').filter(|s| !s.is_empty()).fold(vec![root.to_path_buf()], |at, part| match part.split_once('*') {
        None => at.into_iter().map(|p| p.join(part)).filter(|p| p.exists()).collect(),
        Some((start, end)) => {
            let mut all: Vec<PathBuf> = at.iter().flat_map(|p| std::fs::read_dir(p).into_iter().flatten().flatten()).map(|e| e.path())
                .filter(|p| { let n = name(p); n.len() >= start.len() + end.len() && n.starts_with(start) && n.ends_with(end) }).collect();
            all.sort();
            all
        }
    })
}

/// The lines `key: value` of each paragraph of Debian's files.
fn paragraphs(text: &str) -> impl Iterator<Item = BTreeMap<&str, &str>> { text.split("\n\n").map(|p| p.lines().filter(|l| !l.starts_with(' ')).filter_map(|l| l.split_once(": ")).collect()) }

fn apt(root: &Path, to: &mut List) {
    let auto = read(&root.join("var/lib/apt/extended_states"));
    let auto: BTreeSet<&str> = paragraphs(&auto).filter(|p| p.get("Auto-Installed") == Some(&"1")).filter_map(|p| p.get("Package").copied()).collect();
    let status = read(&root.join("var/lib/dpkg/status"));
    let there = paragraphs(&status).filter(|p| p.get("Status").is_some_and(|s| s.ends_with(" installed"))).filter_map(|p| p.get("Package").copied().zip(p.get("Version").copied()));
    to.extend(there.filter(|(n, _)| !auto.contains(n)).map(|(n, v)| (format!("apt {n}"), v.to_string())));
}

fn brew(root: &Path, to: &mut List) {
    let asked = |v: &PathBuf| serde_json::from_str::<serde_json::Value>(&read(&v.join("INSTALL_RECEIPT.json"))).is_ok_and(|r| r["installed_on_request"] == true);
    for top in ["opt/homebrew", "home/linuxbrew/.linuxbrew"] {
        let casks = found(root, &format!("{top}/Caskroom/*/*")).into_iter().filter(|v| v.is_dir() && !name(v).starts_with('.'));
        to.extend(found(root, &format!("{top}/Cellar/*/*")).into_iter().filter(asked).chain(casks).map(|v| (format!("brew {}", name(v.parent().unwrap_or(&v))), name(&v))));
    }
}

fn npm(root: &Path, home: &Path, to: &mut List) {
    let of = |p: PathBuf| {
        let v: serde_json::Value = serde_json::from_str(&read(&p.join("package.json"))).unwrap_or_default();
        v["name"].as_str().zip(v["version"].as_str()).map(|(n, v)| (format!("npm {n}"), v.to_string()))
    };
    let each = |all: PathBuf, to: &mut List| to.extend(found(&all, "*").into_iter().flat_map(|p| if name(&p).starts_with('@') { found(&p, "*") } else { vec![p] }).filter_map(of));
    for p in ["usr/local/lib/node_modules", "usr/lib/node_modules", "opt/homebrew/lib/node_modules", "npm/prefix/node_modules"] { each(root.join(p), to) }
    each(home.join("AppData/Roaming/npm/node_modules"), to);
}

fn pip(root: &Path, home: &Path, to: &mut List) {
    let version = |d: &Path| name(d).strip_suffix(".dist-info").and_then(|n| n.rsplit_once('-').map(|(n, v)| (n.to_string(), v.to_string())));
    let mut all = vec![];
    for p in ["usr/local/lib/python3.*/dist-packages", "usr/local/lib/python3.*/site-packages", "opt/homebrew/lib/python3.*/site-packages"] { all.extend(found(root, &format!("{p}/*.dist-info"))) }
    all.extend(found(home, ".local/lib/python3.*/site-packages/*.dist-info"));
    to.extend(all.into_iter().filter(|d| d.join("REQUESTED").exists()).filter_map(|d| version(&d)).map(|(n, v)| (format!("pip {n}"), v)));
    // (pipx has each in a folder of its own, by its name.)
    for (at, p) in [(root, "opt/pipx/venvs/*"), (home, ".local/share/pipx/venvs/*"), (home, ".local/pipx/venvs/*")] {
        to.extend(found(at, p).into_iter().filter_map(|d| {
            let own = name(&d);
            found(&d, "lib/python3.*/site-packages/*.dist-info").iter().filter_map(|i| version(i)).find(|(n, _)| n.replace('_', "-").eq_ignore_ascii_case(&own)).map(|(_, v)| (format!("pip {own}"), v))
        }));
    }
}

fn others(root: &Path, home: &Path, to: &mut List) {
    // ("ripgrep 15.1.0 (registry+https://...)" = ["rg"])
    to.extend(read(&home.join(".cargo/.crates.toml")).lines().filter_map(|l| l.strip_prefix('"')).filter_map(|l| { let mut w = l.split(' '); w.next().zip(w.next()) }).map(|(n, v)| (format!("cargo {n}"), v.to_string())));
    for p in ["var/lib/gems/*/specifications/*.gemspec", "opt/homebrew/lib/ruby/gems/*/specifications/*.gemspec"] {
        to.extend(found(root, p).iter().filter_map(|g| name(g).strip_suffix(".gemspec").and_then(|n| n.rsplit_once('-')).map(|(n, v)| (format!("gem {n}"), v.to_string()))));
    }
    to.extend(found(root, "ProgramData/chocolatey/lib/*/*.nuspec").iter().filter_map(|p| {
        read(p).split_once("<version>").and_then(|(_, r)| r.split_once("</version>")).map(|v| (format!("choco {}", name(p.parent().unwrap_or(p))), v.0.trim().to_string()))
    }));
}

/// All there is on a machine whose files are under `root`, and whose jobs' user has `home`.
pub fn all(root: &Path, home: &Path) -> List {
    let mut to = List::new();
    apt(root, &mut to);
    brew(root, &mut to);
    npm(root, home, &mut to);
    pip(root, home, &mut to);
    others(root, home, &mut to);
    to
}

/// What came or changed since `before`.
pub fn since(before: &List, now: List) -> List { now.into_iter().filter(|(k, v)| before.get(k) != Some(v)).collect() }

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind of package is found where it writes itself down: what was asked for, not what came with it; and what
    /// the lines brought is what was not there before.
    #[test]
    fn a_pattern_names_those_with_its_start_and_its_end_alone() {
        let root = std::env::temp_dir().join(format!("superci-found-{}", std::process::id()));
        for d in ["python3.13", "python3.14", "python2", "perl-and-others", "python3.14-x"] { std::fs::create_dir_all(root.join("lib").join(d)).unwrap() }
        let of = |p: &str| found(&root, p).iter().map(|p| name(p)).collect::<Vec<_>>();
        assert_eq!((of("lib/python3.1*-x"), of("lib/python3.1*14")), (vec!["python3.14-x".to_string()], vec![]), "its start and its end, one after the other");
        assert_eq!((of("lib/python3.*"), of("lib/python3.1*4"), of("lib/none*")), (["python3.13", "python3.14", "python3.14-x"].map(String::from).to_vec(), vec!["python3.14".to_string()], vec![]));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_was_installed_is_read_from_where_each_kind_writes_it_down() {
        let root = std::env::temp_dir().join(format!("superci-installed-{}", std::process::id()));
        let put = |p: &str, text: &str| { let p = root.join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, text).unwrap() };
        let home = root.join("home/runner");
        let status = |jq: &str| format!("Package: bash\nStatus: install ok installed\nVersion: 5.3-1\nDescription: a shell\n of its own: kind\n\nPackage: gone\nStatus: deinstall ok config-files\nVersion: 1\n\nPackage: jq\nStatus: install ok installed\nVersion: {jq}\n\nPackage: libjq1\nStatus: install ok installed\nVersion: {jq}\n");
        put("var/lib/dpkg/status", &status("1.7.1-3"));
        put("usr/local/lib/node_modules/npm/package.json", r#"{"name":"npm","version":"11.7.0"}"#);
        let before = all(&root, &home);
        assert_eq!(before.keys().map(String::as_str).collect::<Vec<_>>(), ["apt bash", "apt jq", "apt libjq1", "npm npm"]);
        assert!(since(&before, all(&root, &home)).is_empty());

        put("var/lib/dpkg/status", &status("1.8-1"));
        put("var/lib/apt/extended_states", "Package: libjq1\nArchitecture: amd64\nAuto-Installed: 1\n\n");
        for (p, asked) in [("swiftlint/0.62.2", true), ("sourcekitten/0.37.2", false)] { put(&format!("opt/homebrew/Cellar/{p}/INSTALL_RECEIPT.json"), &format!("{{\"installed_on_request\":{asked}}}")) }
        put("opt/homebrew/Caskroom/temurin/25.0.1,8/x", "");
        put("opt/homebrew/Caskroom/temurin/.metadata/x", "");
        put("opt/homebrew/Caskroom/temurin/a-file", "");
        put("usr/local/lib/node_modules/eslint/package.json", r#"{"name":"eslint","version":"10.1.0"}"#);
        put("usr/local/lib/node_modules/@angular/cli/package.json", r#"{"name":"@angular/cli","version":"21.0.3"}"#);
        put("usr/local/lib/node_modules/broken/package.json", "{");
        put("usr/local/lib/python3.14/dist-packages/ruff-0.14.9.dist-info/REQUESTED", "");
        put("usr/local/lib/python3.14/dist-packages/idna-3.11.dist-info/METADATA", "");
        put("opt/pipx/venvs/pre-commit/lib/python3.14/site-packages/pre_commit-4.5.0.dist-info/METADATA", "");
        put("home/runner/.cargo/.crates.toml", "[v1]\n\"ripgrep 15.1.0 (registry+https://github.com/rust-lang/crates.io-index)\" = [\"rg\"]\n");
        put("var/lib/gems/3.4.0/specifications/cocoapods-1.16.2.gemspec", "");
        put("ProgramData/chocolatey/lib/jq/jq.nuspec", "<package><metadata><id>jq</id>\n<version>1.8.1</version></metadata></package>");
        let now = since(&before, all(&root, &home));
        assert_eq!(now.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>(), ["apt jq 1.8-1", "brew swiftlint 0.62.2", "brew temurin 25.0.1,8", "cargo ripgrep 15.1.0", "choco jq 1.8.1", "gem cocoapods 1.16.2",
            "npm @angular/cli 21.0.3", "npm eslint 10.1.0", "pip pre-commit 4.5.0", "pip ruff 0.14.9"]);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(all(&root, &home).is_empty());
    }
}
