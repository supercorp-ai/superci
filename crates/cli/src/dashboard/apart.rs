//! A provider's sign-in begun by someone whose browser is on another computer than this dashboard (`Place::comes_back`):
//! nothing comes back from the provider by itself, so its page says what to bring from there. AWS shows a code; the page
//! Cloudflare ends on does not open, and its address is what is needed; Modal is asked from here until it is approved.
use super::*;

/// One begun: the provider's page, and what its answer is checked with. (Modal's is `modal_pending`: it is waited for.)
pub(super) enum Apart { Aws(String, aws::Pending), Cloudflare(String, cloudflare::Pending) }

/// Base64 as it may be pasted: of either alphabet, its padding there or not.
fn unb64(s: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD_NO_PAD.decode(s.trim_end_matches('=').replace('-', "+").replace('_', "/")).ok()
}

/// What a browser is sent to bring: the code AWS shows (a query of its own, in base64), or the address of a page.
fn brought(pasted: &str) -> HashMap<String, String> {
    let pasted: String = pasted.split_whitespace().collect();
    let query = match pasted.split_once('?') {
        Some((_, q)) => q.split('#').next().unwrap_or_default().to_string(),
        None => unb64(&pasted).and_then(|b| String::from_utf8(b).ok()).unwrap_or(pasted),
    };
    url::form_urlencoded::parse(query.as_bytes()).into_owned().collect()
}

impl Dashboard {
    /// One begun with that provider: its page, `next` to come back to.
    pub(super) fn sign_in_apart(&mut self, with: &str, next: &str) -> Result<Response> {
        self.return_to = safe_return(next);
        self.apart = None;
        match with {
            "aws" => { let (link, pending) = aws::authorize_apart("us-east-1"); (self.apart, self.aws_asked_ms) = (Some(Apart::Aws(link, pending)), now_ms()) }
            "cloudflare" => { let (link, pending) = cloudflare::authorize(); self.apart = Some(Apart::Cloudflare(link, pending)) }
            _ => self.modal_pending = Some(modal::authorize_apart()?),
        }
        Ok(Response::redirect(&format!("/connect/steps?with={with}")).with_header("set-cookie", &last_used_cookie(with)))
    }

    /// Its page: open the provider, then what to bring back from there.
    pub(super) fn apart_page(&mut self, with: &str) -> Response {
        let step = |n: u8, title: &str, body: &str| format!(r#"<section class="prompt-modal-step{}"><div class="prompt-modal-step-head"><span>{n}</span><h2>{title}</h2></div>{body}</section>"#, if n == 1 { " prompt-modal-step-first" } else { "" });
        let says = |text: &str| format!(r#"<p class="prompt-modal-instruction">{text}</p>"#);
        let opens = |link: &str, name: &str| format!(r#"<div class="prompt-modal-do"><a class="button primary" href="{}" target="_blank" rel="noopener noreferrer">Open {name}{}</a></div>"#, esc(link), superci_core::icons::icon("ArrowUpRight", false));
        let pastes = |label: &str, hint: &str| format!(r#"<form method="post" action="/connect/pasted" class="perm-field apart-field"><input type="hidden" name="with" value="{with}"><input type="text" name="pasted" aria-label="{label}" placeholder="{hint}" required autocomplete="off" spellcheck="false" autocapitalize="none"><button class="button primary">Continue</button></form>"#);
        let (name, steps, waits) = match (with, &self.apart, &self.modal_pending) {
            ("aws", Some(Apart::Aws(link, _)), _) => ("AWS", format!("{}{}{}",
                step(1, "Open AWS and approve", &format!("{}{}", says("Where AWS lists sessions, choose the account your CI runs in, not an organization's management account."), opens(link, "AWS"))),
                step(2, "Paste the code it shows", &pastes("The code AWS shows", "The code from AWS")),
                says(&format!(r#"AWS ends a sign-in after 12 hours at most; your runners keep working without it. If it says “400 Bad Request”, an old sign-in in your browser is in the way: <a href="{}" target="_blank" rel="noopener noreferrer">sign out of AWS first</a>."#, esc(&aws::signed_out_first(link))))), false),
            ("cloudflare", Some(Apart::Cloudflare(link, _)), _) => ("Cloudflare", format!("{}{}",
                step(1, "Open Cloudflare and approve", &opens(link, "Cloudflare")),
                step(2, "Paste the address it ends on", &format!("{}{}", says("The last page does not open: it is meant for a program on your own computer. Copy its whole address from the browser's address bar."), pastes("The address of the page that does not open", &esc(&format!("{}?code=…", cloudflare::oauth_redirect())))))), false),
            ("modal", _, Some(p)) => ("Modal", format!("{}{}",
                step(1, "Open Modal and approve", &format!("{}{}", says(&if p.code.is_empty() { "Pick the workspace your CI uses.".to_string() } else { format!("Pick the workspace your CI uses. If Modal asks for a code, enter <strong><code>{}</code></strong>.", esc(&p.code)) }), opens(&p.web_url, "Modal"))),
                step(2, "Come back here", r#"<p class="prompt-modal-instruction apart-waits"><span class="mini-spin"></span>Waiting for Modal. This page goes on by itself.</p>"#)), true),
            _ => return message(400, "This sign-in has expired", "Start again from the dashboard."),
        };
        let back = format!(r#"<div class="bar crumbs"><a class="crumb" href="/{}">{}Back</a></div>"#, esc(&self.return_to), superci_core::icons::icon("ArrowLeft", false));
        // (Asked again every few seconds where it is waited for: it is over when the sign-in is.)
        let again = if waits { r#"<meta http-equiv="refresh" content="3">"# } else { "" };
        Dashboard::framed(&format!("Sign in with {name}"), "providers", &format!(r#"{again}{back}<div class="bar"><h1 class="page-title">Sign in with {name}</h1></div><section class="card apart">{steps}</section>"#))
    }

    /// Modal's, once it was approved there: on to where it began.
    pub(super) fn apart_done(&mut self) -> Option<Response> {
        let session = self.modal_pending.as_ref().and_then(modal::came)?;
        self.came_modal(session);
        println!("Signed in to Modal.");
        Some(Response::redirect(&format!("/{}", self.return_to)))
    }

    /// What was brought back, checked to be of the sign-in begun here, becomes the sign-in.
    pub(super) fn brought_back(&mut self, with: &str, pasted: &str) -> Result<Response> {
        let got = brought(pasted);
        let of = |k: &str| got.get(k).map(String::as_str).unwrap_or_default();
        let again = |title: &str, text: &str| Ok(message(400, title, text));
        let is = |state: &str| !of("state").is_empty() && safe_eq(of("state").as_bytes(), state.as_bytes());
        // (Pasted wrong, it is pasted again: the sign-in is still there.)
        let Some(begun) = self.apart.take_if(|a| match a { Apart::Aws(..) => with == "aws", Apart::Cloudflare(..) => with == "cloudflare" }) else { return again("This sign-in has expired", "Start again from the dashboard.") };
        let theirs = is(match &begun { Apart::Aws(_, p) => &p.state, Apart::Cloudflare(_, p) => &p.state });
        if !theirs { self.apart = Some(begun); return if of("error").is_empty() { again("That is not it", if with == "aws" { "Copy the whole code AWS shows, and paste it again. Nothing has changed." } else { "Copy the whole address of the page that does not open, and paste it again. Nothing has changed." }) }
            else { again(&format!("{} sign-in was not completed", if with == "aws" { "AWS" } else { "Cloudflare" }), &esc(of("error"))) } }
        match begun {
            Apart::Aws(_, pending) => {
                let session = match aws::exchange(pending, of("code")) { Ok(s) => s, Err(e) => return again("AWS did not finish the sign-in", &format!("{}. Signing in again works.", esc(&aws::why_not(&e)))) };
                println!("Signed in to AWS account {}.", session.account_id);
                self.add_account(session);
            }
            Apart::Cloudflare(_, pending) => {
                let session = match cloudflare::exchange(pending, of("code")) { Ok(s) => s, Err(e) => return again("Cloudflare did not finish the sign-in", &format!("{}. Sign in again.", esc(e.trim_end_matches('.')))) };
                println!("Signed in to Cloudflare.");
                self.came_cloudflare(session);
            }
        }
        Ok(Response::redirect(&format!("/{}", self.return_to)))
    }

    /// AWS's, begun and not brought back within ten minutes: the way back to its page.
    pub(super) fn apart_left(&self) -> String {
        if !matches!(self.apart, Some(Apart::Aws(..))) || now_ms() > self.aws_asked_ms + 10 * 60_000 { return String::new() }
        r#"<div class="notice warn thin"><span>Your AWS sign-in is not finished.</span><a class="button secondary sm" href="/connect/steps?with=aws">Go on</a></div>"#.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_pasted_is_read_as_aws_and_cloudflare_give_it() {
        let of = |s: &str| { let m = brought(s); (m.get("state").cloned().unwrap_or_default(), m.get("code").cloned().unwrap_or_default()) };
        let aws = superci_core::crypto::b64(b"state=6f1c-9&code=abc%2Fd");
        assert_eq!(of(&aws), ("6f1c-9".to_string(), "abc/d".to_string()));
        // (Copied with a line's end, or broken over two lines.)
        assert_eq!(of(&format!(" {}\n{} ", &aws[..10], &aws[10..])), ("6f1c-9".to_string(), "abc/d".to_string()));
        assert_eq!(of("http://localhost:8976/oauth/callback?code=xyz&scope=a%20b&state=s1#top"), ("s1".to_string(), "xyz".to_string()));
        for wrong in ["", "hello", "https://dash.cloudflare.com/", "%%%"] { assert_eq!(of(wrong).0, "", "{wrong}") }
    }
    /// Begun and not brought back: the way on is said for ten minutes, of AWS's alone.
    #[test]
    fn a_sign_in_with_aws_left_on_the_way_is_said_for_ten_minutes() {
        let mut d = Dashboard::new();
        assert_eq!(d.apart_left(), "");
        let (link, pending) = aws::authorize_apart("us-east-1");
        (d.apart, d.aws_asked_ms) = (Some(Apart::Aws(link, pending)), now_ms());
        assert!(d.apart_left().contains(r#"href="/connect/steps?with=aws""#));
        d.aws_asked_ms = now_ms() - 11 * 60_000;
        assert_eq!(d.apart_left(), "");
    }

    /// Modal's page asks some for a code: it is said where there is one, and not where there is none.
    #[test]
    fn a_code_modal_asks_for_is_said() {
        let mut d = Dashboard::new();
        for (code, says) in [("BCDF", "enter <strong><code>BCDF</code></strong>"), ("", "Pick the workspace your CI uses.")] {
            let mut begun = modal::Pending::for_test();
            begun.code = code.into();
            d.modal_pending = Some(begun);
            let page = d.apart_page("modal").body_text();
            assert!(page.contains(says) && page.contains("asks for a code") != code.is_empty(), "{page}");
        }
    }
}
