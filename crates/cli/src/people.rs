//! Somebody found by what they are called where they sign in, before they have signed in here: so that an Admin can say
//! first what they may do.
use crate::host::net;
use std::time::Duration;
use crate::Result;
pub use superci_core::signin::{gitea_id, github_id, place_of};

/// Who that is, as `superci_core::people` keeps them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Found { pub id: String, pub name: String, pub login: String, pub picture: String }

/// Where people sign in, by the word a form or a command says it with.
pub const WITH: [(&str, &str); 4] = [("github", "GitHub"), ("gitlab", "GitLab"), ("gitea", "Gitea"), ("tailscale", "Tailscale")];

/// What one of those is called.
pub fn with_name(with: &str) -> &'static str { WITH.iter().find(|(w, _)| *w == with).map_or("There", |(_, name)| name) }

/// Whether somebody could be called that there (it goes into an address, or is all there is of them).
fn could_be(with: &str, login: &str) -> bool {
    let of = |also: &[u8]| login.bytes().all(|b| b.is_ascii_alphanumeric() || also.contains(&b));
    match with {
        "github" => (1..=100).contains(&login.len()) && of(b"-_"),
        "gitlab" | "gitea" => (1..=255).contains(&login.len()) && of(b"-_."),
        // (An address, or a name with what they sign in to Tailscale with: `ann@github`. It begins with no `@`, see `find`.)
        _ => login.len() <= 190 && of(b"-_.+@") && login.split_once('@').is_some_and(|(_, at)| !at.is_empty() && !at.contains('@')),
    }
}

/// Somebody by their name there. `api`: that place's address for programs (`https://api.github.com`,
/// `https://gitlab.com/api/v4`, `https://git.acme.dev/api/v1`); `token`: one it takes, where whoever asks has one (without: what anyone may look up).
pub fn find(with: &str, api: &str, host: &str, login: &str, token: Option<&str>) -> Result<Found> {
    let login = login.trim().trim_start_matches('@');
    if !WITH.iter().any(|(w, _)| *w == with) { return Err("Say where they sign in: github, gitlab, gitea or tailscale".into()) }
    if !could_be(with, login) { return Err(if with == "tailscale" { "Say their address there: ann@acme.dev".into() } else { format!("Say their name on {}: ann", with_name(with)) }) }
    if with == "tailscale" { let login = login.to_lowercase(); return Ok(Found { id: format!("ts:{login}"), name: login.split('@').next().unwrap_or_default().to_string(), login, picture: String::new() }) }
    let nobody = || format!("{} has nobody called {login}.", with_name(with));
    let read = |url: String| -> Result<Option<serde_json::Value>> {
        let agent: net::Agent = net::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(15))).build().into();
        let mut r = agent.get(&crate::aws::stand_in(&url)).header("user-agent", "superci").header("accept", "application/json");
        if let Some(t) = token { r = r.header("authorization", &format!("Bearer {t}")) }
        let mut r = r.call().map_err(|e| format!("{} did not answer: {e}", with_name(with)))?;
        match r.status().as_u16() {
            200 => serde_json::from_str(&r.body_mut().read_to_string().map_err(|e| e.to_string())?).map(Some).map_err(|e| e.to_string()),
            404 => Ok(None),
            // (A Gitea may show its people only to those signed in there.)
            401 | 403 if with == "gitea" => Err("This Gitea shows its people to nobody who is not signed in there. They sign in here once first, and then their role can be changed.".into()),
            403 | 429 => Err(format!("{} answers no more questions for now: try again in a while.", with_name(with))),
            s => Err(format!("{} answered {s}.", with_name(with))),
        }
    };
    let text = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    let named = |v: &serde_json::Value, login: &str| Some(text(v, "name")).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| login.to_string());
    if with == "github" {
        let v = read(format!("{api}/users/{login}"))?.ok_or_else(nobody)?;
        // (An organization has a page there too, and is nobody.)
        let (Some(id), "User") = (v["id"].as_u64(), v["type"].as_str().unwrap_or_default()) else { return Err(nobody()) };
        let login = text(&v, "login");
        return Ok(Found { id: github_id(host, id), name: named(&v, &login), login, picture: text(&v, "avatar_url") })
    }
    if with == "gitea" {
        let (v, id) = read(format!("{api}/users/{login}"))?.and_then(|v| v["id"].as_u64().map(|id| (v, id))).ok_or_else(nobody)?;
        let login = text(&v, "login");
        let name = Some(text(&v, "full_name")).filter(|n| !n.trim().is_empty()).unwrap_or(login.clone());
        return Ok(Found { id: gitea_id(host, id), name, login, picture: text(&v, "avatar_url") })
    }
    let v = read(format!("{api}/users?username={login}"))?.unwrap_or_default();
    let v = v.as_array().and_then(|a| a.iter().find(|u| u["username"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(login)))).cloned().ok_or_else(nobody)?;
    let login = text(&v, "username");
    Ok(Found { id: format!("gl:{host}:{}", v["id"].as_u64().ok_or_else(nobody)?), name: named(&v, &login), login, picture: text(&v, "avatar_url") })
}



/// Somebody on github.com, gitlab.com or in a tailnet, as anyone may look them up.
pub fn anyone(with: &str, login: &str) -> Result<Found> {
    match with { "gitea" => Err("Say on which Gitea: nobody knows them by that name alone.".into()), "gitlab" => find(with, "https://gitlab.com/api/v4", "gitlab.com", login, None), _ => find(with, "https://api.github.com", "github.com", login, None) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_somebody_could_have_there_is_asked_about() {
        for (with, login) in [("github", "a/b"), ("github", ""), ("github", "ann@acme.dev"), ("gitlab", "a?b=c"), ("tailscale", "ann"), ("tailscale", "ann@"), ("tailscale", "@acme.dev"), ("tailscale", "a@b@c"), ("tailscale", "ann@acme.dev/x"), ("google", "ann")].into_iter().map(|(w, l)| (w, l.to_string())).chain([("github", "a".repeat(101)), ("gitlab", "a".repeat(256)), ("tailscale", format!("{}@acme.dev", "a".repeat(190)))]) {
            assert!(find(with, "http://127.0.0.1:1", "x", &login, None).is_err_and(|e| e.starts_with("Say ")), "{with} {login}");
        }
        // (In a tailnet nobody is asked: their address is who they are.)
        assert_eq!(anyone("tailscale", " Ann@Acme.dev "), Ok(Found { id: "ts:ann@acme.dev".into(), name: "ann".into(), login: "ann@acme.dev".into(), picture: String::new() }));
        assert_eq!((github_id("github.com", 7), github_id("ghe.acme.dev", 7)), ("gh:7".to_string(), "gh:ghe.acme.dev:7".to_string()));
        assert!(superci_core::people::valid_id("gh:ghe.acme.dev:7") && superci_core::people::valid_id("ts:ann@acme.dev"));
    }

    /// GitHub or GitLab answers with somebody, with nobody, or not as it should: each is said.
    #[test]
    fn whoever_is_looked_up_is_found_or_why_not_is_said() {
        let at = |with: &str, login: &str, status: u16, body: &'static str| find(with, &superci_testkit::front("http://127.0.0.1:1", move |_, _, _, _| (status, body.as_bytes().to_vec())), "gitlab.acme.dev", login, Some("t"));
        let ann = at("gitlab", "@Ann.Smith", 200, r#"[{ "id": 2, "username": "ann.smithson" }, { "id": 3, "username": "ann.smith", "name": " ", "avatar_url": null }]"#);
        assert_eq!(ann, Ok(Found { id: "gl:gitlab.acme.dev:3".into(), name: "ann.smith".into(), login: "ann.smith".into(), picture: String::new() }));
        // (A Gitea has no name for somebody who gave none; and one that shows its people to nobody says so.)
        for (body, name) in [(r#"{ "id": 4, "login": "ann", "full_name": "Ann Smith", "avatar_url": "https://git.acme.dev/avatars/1" }"#, "Ann Smith"), (r#"{ "id": 4, "login": "ann", "full_name": " ", "avatar_url": "https://git.acme.dev/avatars/1" }"#, "ann")] {
            assert_eq!(at("gitea", "ann", 200, body), Ok(Found { id: "gt:gitlab.acme.dev:4".into(), name: name.into(), login: "ann".into(), picture: "https://git.acme.dev/avatars/1".into() }));
        }
        for status in [401, 403] { assert!(at("gitea", "ann", status, "{}").is_err_and(|e| e.starts_with("This Gitea shows its people to nobody who is not signed in there.")), "{status}") }
        assert!(anyone("gitea", "ann").is_err_and(|e| e.starts_with("Say on which Gitea")));
        for (with, status, body, says) in [
            ("gitea", 404, "{}", "Gitea has nobody called ann."), ("gitea", 200, r#"{ "login": "ann" }"#, "Gitea has nobody called ann."), ("gitea", 502, "", "Gitea answered 502."),
            ("gitlab", 200, "[]", "GitLab has nobody called ann."), ("gitlab", 200, r#"[{ "username": "ann" }]"#, "GitLab has nobody called ann."), ("gitlab", 404, "{}", "GitLab has nobody called ann."),
            ("github", 404, "{}", "GitHub has nobody called ann."), ("github", 200, r#"{ "id": 9, "login": "ann", "type": "Organization" }"#, "GitHub has nobody called ann."), ("github", 200, r#"{ "login": "ann", "type": "User" }"#, "GitHub has nobody called ann."),
            ("github", 403, "{}", "GitHub answers no more questions for now: try again in a while."), ("gitlab", 429, "{}", "GitLab answers no more questions for now: try again in a while."), ("gitlab", 502, "", "GitLab answered 502."), ("github", 502, "", "GitHub answered 502.")] {
            assert_eq!(at(with, "ann", status, body), Err(says.to_string()), "{with} {status} {body}");
        }
        assert!(at("github", "ann", 200, "<html>").is_err());
        assert!(find("github", &superci_testkit::breaks_off(), "github.com", "ann", None).is_err());
        assert!(find("github", "http://127.0.0.1:1", "github.com", "ann", None).is_err_and(|e| e.starts_with("GitHub did not answer: ")));
    }
}
