//! A team's CI that this computer works in as one of its people (`superci join`): with a key of theirs, asked for where
//! the team's dashboard is (or its control plane itself) and approved by them in their browser. It is a workspace of its
//! own, with no sign-in to any cloud: what needs one is done on the team's dashboard.
use super::*;
use crate::store::Joined;

/// Where a CI is joined, as it was typed (`ci.acme.dev`, `https://ci.acme.dev/join`).
pub(crate) fn address(typed: &str) -> Result<String> {
    let typed = typed.trim();
    let not = || format!("{typed} is not where a CI is joined: say where your team's dashboard is, as `superci join https://ci.acme.dev`.");
    let u = url::Url::parse(&if typed.contains("://") { typed.to_string() } else { format!("https://{typed}") }).map_err(|_| not())?;
    let host = u.host_str().filter(|_| ["https", "http"].contains(&u.scheme()) && u.username().is_empty() && u.password().is_none()).ok_or_else(not)?;
    let path = u.path().trim_end_matches('/');
    Ok(format!("{}://{host}{}{}", u.scheme(), u.port().map(|p| format!(":{p}")).unwrap_or_default(), path.strip_suffix("/join").unwrap_or(path)))
}

/// What that address is called in a list: its host, and what comes after it.
pub(crate) fn place(at: &str) -> String { at.split_once("://").map_or(at, |(_, rest)| rest).to_string() }

/// This computer, waiting for its code to be approved.
pub(crate) struct Waiting { pub code: String, secret: String, poll_s: u64, until_ms: u64,
    /// Where it is approved, by whoever it is of. None: that CI has no dashboard people sign in to.
    pub page: Option<String> }

/// What was given once it was: the key, with whose it is, and the CI it is for.
pub(crate) struct Approved { pub joined: Joined, pub plane: Plane, pub called: String, pub role: Option<superci_core::people::Role> }

/// A question to where it joins (none sent: it is only read): its status, and its answer (nothing, where that is not JSON); or why there is none.
pub(super) fn asks(at: &str, path: &str, body: Option<&serde_json::Value>) -> Result<(u16, serde_json::Value)> {
    let asked = |as_here: bool| {
        let c = net::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(20)));
        let agent: net::Agent = if as_here { crate::host::trusted_here(c) } else { c }.build().into();
        let url = crate::aws::stand_in(&format!("{at}{path}"));
        match body { Some(b) => agent.post(&url).header("content-type", "application/json").send(b.to_string()), None => agent.get(&url).call() }
    };
    // (Its certificate may be of a company's own authority: this computer's word is taken for it, as its browsers take it.)
    let mut r = asked(false).or_else(|e| if e.to_string().contains("certificate") { asked(true) } else { Err(e) }).map_err(|e| no_answer(at, &e.to_string()))?;
    Ok((r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().map_err(|e| no_answer(at, &e.to_string()))?).unwrap_or_default()))
}

/// Why nothing was heard from there, by what the network says of it (`io: Connection refused (os error 61)`,
/// `timeout: global`, `io: invalid peer certificate: UnknownIssuer`).
fn no_answer(at: &str, why: &str) -> String {
    let why = why.trim_start_matches("io: ").trim_start_matches("rustls: ");
    if why.contains("certificate") {
        let why = why.trim_start_matches("invalid peer certificate: ");
        format!("This computer does not trust the certificate of {at} ({}).", why.strip_prefix("Other(OtherError(\"").and_then(|w| w.strip_suffix("\"))")).unwrap_or(why))
    } else if why.starts_with("timeout") { format!("{at} did not answer in time.") } else { format!("{at} did not answer: {why}.") }
}

/// Asks to join: a code, for its person to approve.
pub(crate) fn ask(at: &str) -> Result<Waiting> {
    let name = [computer_name(), "A computer".into()].into_iter().find(|n| !n.is_empty());
    let (status, v) = asks(at, "/join", Some(&serde_json::json!({ "name": name })))?;
    match (status, v["code"].as_str(), v["secret"].as_str()) {
        (200, Some(code), Some(secret)) => Ok(Waiting { code: code.into(), secret: secret.into(), poll_s: v["poll_s"].as_u64().unwrap_or(5).clamp(1, 30), until_ms: v["until_ms"].as_u64().unwrap_or(0),
            page: v["at"].as_str().filter(|p| p.starts_with("https://") || p.starts_with("http://")).map(|p| format!("{p}?code={code}")) }),
        _ => Err(v["error"].as_str().map(|e| format!("{}.", e.trim_end_matches('.'))).unwrap_or_else(|| format!("There is no CI to join at {at}: say where your team's dashboard is."))),
    }
}

/// Waits until it is approved, or its code is over.
pub(crate) fn wait(at: &str, w: &Waiting) -> Result<Approved> {
    let v = loop {
        aws::pause(w.poll_s * 1000);
        match asks(at, "/join/poll", Some(&serde_json::json!({ "code": w.code, "secret": w.secret }))) {
            Ok((200, v)) if v["key"].is_string() => break v,
            // (Not yet, or not to be reached for a moment.)
            Ok((202 | 429 | 500..=599, _)) | Err(_) if now_ms() < w.until_ms => continue,
            _ => return Err(format!("{} was not approved in time: `superci join {at}` asks again.", w.code)),
        }
    };
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    // (A control plane joined at its own address says who it is where it says it is well.)
    let (url, id) = match (v["plane"].as_str(), v["plane_id"].as_str()) { (Some(url), Some(id)) => (url.to_string(), id.to_string()), _ => (at.to_string(), cloudflare::health(at).map(|h| text(&h["plane"])).unwrap_or_default()) };
    let key = text(&v["key"]);
    let plane = Plane::Given { url, plane_id: id, label: place(at) };
    let seen = view::plane_view(&plane, Some(&key));
    if seen.status.is_none() { return Err(format!("Approved, but the control plane at {} does not answer from this computer.", plane.url())) }
    // (With a page to approve it on, the dashboard is where that page is.)
    let dashboard = w.page.as_ref().and_then(|p| p.split_once("/join?")).map(|(d, _)| d.to_string());
    Ok(Approved { role: v["person"]["role"].as_str().and_then(superci_core::people::Role::of), called: Some(text(&v["called"])).filter(|c| !c.is_empty()).unwrap_or_else(|| seen.name()), plane,
        joined: Joined { at: at.to_string(), dashboard, id: text(&v["person"]["id"]), name: text(&v["person"]["name"]), key, until_ms: v["until_ms"].as_u64().unwrap_or(0) } })
}

/// A key of whoever works here: `(key, until)`, the end in seconds.
pub(super) fn makes_key(plane: &Plane, key: &str, name: &str, days: u64, runs: bool) -> Result<(String, u64)> {
    let (status, v) = cloudflare::plane_send("POST", plane.url(), key, "/keys", &serde_json::json!({ "kind": if runs { "run" } else { "read" }, "name": name, "days": days }));
    match v["key"].as_str() {
        Some(made) if status == 200 => Ok((made.to_string(), v["until_ms"].as_u64().unwrap_or(0) / 1000)),
        _ => Err(v["error"].as_str().map(|e| format!("{}.", e.trim_end_matches('.'))).unwrap_or_else(|| format!("{} did not answer.", plane.place()))),
    }
}

/// Ends a key of a person's at its control plane. Whether that no longer takes it.
pub(crate) fn end_key(plane: &Plane, key: &str) -> bool {
    [200, 401, 404].contains(&cloudflare::plane_send("DELETE", plane.url(), key, &format!("/keys/{}", key_id(key)), &serde_json::Value::Null).0)
}

/// What a control plane lists a key as (`superci_core::people`).
pub(crate) fn key_id(key: &str) -> String { superci_core::crypto::sha256_hex(key.as_bytes()).chars().take(16).collect() }

impl Joined {
    /// Whose it is and where, in a list of sign-ins.
    pub(crate) fn said(&self) -> String { format!("{}, at {}", self.name, place(&self.at)) }

    /// Its key is no longer taken: how to go on.
    pub(crate) fn over(&self) -> String { format!("This computer's access has ended (its time was over, or someone ended it). Ask again: `superci join {}`.", self.at) }

    /// Something that needs a cloud's sign-in, which this computer has none of.
    pub(crate) fn elsewhere(&self) -> String {
        match &self.dashboard {
            Some(at) => format!("This is done where the CI's clouds are signed in to, by an Admin: {at} (`superci dashboard` opens it)."),
            None => "This is done where the CI's clouds are signed in to: on the computer of whoever looks after it.".into(),
        }
    }
}

impl Dashboard {
    /// The team's CI this workspace works in, where it is one.
    pub(crate) fn joined(&self) -> Option<&Joined> { self.joined.as_ref() }

    /// What the CI just joined is called and whose jobs it runs, noted for the list of workspaces.
    pub(crate) fn notes(&mut self, called: &str) {
        let about = crate::store::About { name: called.to_string(), ..self.about.clone() };
        self.set_about(about);
        if let Ok(Some(v)) = self.current() { self.note_seen(&[v]) }
    }

    /// Works in it from what the folder keeps: it asks with that key alone, and no cloud is looked through.
    pub(super) fn works_in(&mut self, joined: Joined) {
        self.status_key.becomes(joined.key.clone());
        self.status_secret = String::new();
        let its: Vec<String> = self.planes.iter().map(|p| p.plane_id().to_string()).collect();
        self.keyed = its.iter().cloned().collect();
        // (Its control plane knows which computer the key is of.)
        self.hello_sent.extend(its);
        // (What is given by name for a run, `SUPERCI_CLOUDFLARE_TOKEN`, is for a CI looked after from here.)
        (self.cf, self.modal, self.cf_given, self.modal_given) = (None, None, false, false);
        (self.looked_cf, self.looked_aws, self.looked_modal) = (true, true, true);
        self.joined = Some(joined);
    }

    /// The control plane as it is now, asked with that key.
    pub(super) fn current_joined(&self, joined: &Joined) -> Result<Option<PlaneView>> {
        let Some(p) = self.planes.first() else { return Err(joined.over()) };
        let v = view::plane_view(p, Some(&self.status_key));
        if v.online && v.status.is_none() && cloudflare::refused(p.url(), &self.status_key).is_some() { return Err(joined.over()) }
        Ok(Some(v))
    }

    /// Signed out of it: its key ends there, and is gone here.
    pub(super) fn leaves_joined(&mut self) -> Option<String> {
        let (j, plane) = (self.joined.take()?, self.planes.first().cloned()?);
        Some(if end_key(&plane, &j.key) { format!("{} no longer takes this computer's key.", place(&j.at)) } else { format!("{} still takes this computer's key; it ends by itself by {}.", place(&j.at), day(j.until_ms / 1000)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_a_ci_is_joined_is_read_as_people_type_it() {
        for (typed, at) in [("ci.acme.dev", "https://ci.acme.dev"), (" https://ci.acme.dev/ ", "https://ci.acme.dev"), ("https://ci.acme.dev/join?code=BCDF-GHJK", "https://ci.acme.dev"),
            ("http://localhost:8977", "http://localhost:8977"), ("https://acme.dev/tools/ci/abc/", "https://acme.dev/tools/ci/abc"), ("https://acme.dev/tools/ci/abc/join", "https://acme.dev/tools/ci/abc")] {
            assert_eq!(address(typed).as_deref(), Ok(at), "{typed}");
        }
        for typed in ["", "ftp://ci.acme.dev", "https://ann:x@ci.acme.dev", "https://:x@ci.acme.dev", "https://", "ci acme"] {
            assert!(address(typed).is_err_and(|e| e.contains("`superci join https://ci.acme.dev`")), "{typed}");
        }
        assert_eq!((place("https://acme.dev/tools/ci/abc"), place("ci.acme.dev")), ("acme.dev/tools/ci/abc".to_string(), "ci.acme.dev".to_string()));
    }

    #[test]
    fn why_nothing_was_heard_is_said_as_people_say_it() {
        for (why, says) in [("timeout: global", "https://ci.acme.dev did not answer in time."), ("io: Connection refused (os error 61)", "https://ci.acme.dev did not answer: Connection refused (os error 61)."),
            ("io: invalid peer certificate: UnknownIssuer", "This computer does not trust the certificate of https://ci.acme.dev (UnknownIssuer)."), (r#"rustls: invalid peer certificate: Other(OtherError("not trusted"))"#, "This computer does not trust the certificate of https://ci.acme.dev (not trusted).")] {
            assert_eq!(no_answer("https://ci.acme.dev", why), says);
        }
    }

    #[test]
    fn what_needs_a_clouds_sign_in_is_said_to_be_done_elsewhere() {
        let mut j = Joined { at: "https://ci.acme.dev".into(), dashboard: Some("https://ci.acme.dev".into()), id: "gh:1".into(), name: "Ann".into(), key: "superci_device_x".into(), until_ms: 0 };
        assert_eq!(j.said(), "Ann, at ci.acme.dev");
        assert_eq!((crate::commands::needs(&j.over()), crate::commands::needs(&j.elsewhere())), (Some("superci join https://ci.acme.dev".to_string()), Some("superci dashboard".to_string())));
        j.dashboard = None;
        assert_eq!(crate::commands::needs(&j.elsewhere()), None);
        // (As a control plane names it: the beginning of its hash.)
        assert_eq!(key_id("superci_device_x").len(), 16);
    }

    /// What seldom comes back from where it joins: broken off, a page on https, an answer with no key in it, a refusal with
    /// no words.
    #[test]
    fn what_is_answered_half_is_no_ci_joined() {
        let at = superci_testkit::breaks_off();
        assert!(asks(&at, "/join", Some(&serde_json::Value::Null)).is_err_and(|e| e.starts_with(&format!("{at} did not answer: "))));
        let front = |status: u16, body: &'static str| superci_testkit::front("http://127.0.0.1:1", move |_, _, _, _| (status, body.as_bytes().to_vec()));
        for (page, is) in [("https://ci.acme.dev/join", Some("https://ci.acme.dev/join?code=BCDF-GHJK")), ("javascript:x", None)] {
            let w = ask(&front(200, format!(r#"{{ "code": "BCDF-GHJK", "secret": "s", "at": "{page}" }}"#).leak())).unwrap();
            assert_eq!((w.page.as_deref(), w.until_ms), (is, 0));
        }
        let w = Waiting { code: "BCDF-GHJK".into(), secret: "s".into(), page: None, poll_s: 0, until_ms: now_ms() + 60_000 };
        assert!(wait(&front(200, "{}"), &w).is_err_and(|e| e.starts_with("BCDF-GHJK was not approved in time")));
        let plane = |url: String| Plane::Given { url, plane_id: "acme1".into(), label: "ci.acme.dev".into() };
        for (status, body, says) in [(500, r#"{ "key": "k", "error": "The store did not answer" }"#, "The store did not answer."), (500, "", "ci.acme.dev did not answer.")] {
            assert_eq!(makes_key(&plane(front(status, body)), "k", "bot", 1, false), Err(says.to_string()));
        }
    }

    /// Joined, with its control plane gone from the folder: its access is over, and what it is called is noted all the same.
    #[test]
    fn a_joined_ci_with_no_control_plane_kept_is_over() {
        let j = Joined { at: "https://ci.acme.dev".into(), dashboard: None, id: "gh:1".into(), name: "Ann".into(), key: "superci_device_x".into(), until_ms: 0 };
        let mut d = Dashboard::new();
        d.works_in(j.clone());
        assert!(d.current().is_err_and(|e| e == j.over()));
        d.notes("Acme CI");
        assert_eq!(d.is_called(), "Acme CI");
        assert_eq!(d.leaves_joined(), None);
    }

    /// A control plane that is up and does not take the key: joined no longer. One that only fails to say how it is, is
    /// shown as up, and the computer stays joined.
    #[test]
    fn only_a_key_refused_ends_a_ci_joined() {
        let j = Joined { at: "https://ci.acme.dev".into(), dashboard: None, id: "gh:1".into(), name: "Ann".into(), key: "superci_device_x".into(), until_ms: 0 };
        let seen = |status: u16| {
            let url = superci_testkit::front("http://127.0.0.1:1", move |_, target, _, _| (if target.starts_with("/status") { status } else { 200 }, b"{}".to_vec()));
            let mut d = Dashboard::new();
            d.planes = vec![Plane::Given { url, plane_id: "acme1".into(), label: "ci.acme.dev".into() }];
            d.works_in(j.clone());
            d.current().map(|v| v.is_some_and(|v| v.online && v.status.is_none()))
        };
        assert_eq!((seen(500), seen(401)), (Ok(true), Err(j.over())));
    }
}
