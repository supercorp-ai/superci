//! What of the dashboard goes by where it is served. On the computer of a person who signs in to their own accounts:
//! that is what every method of a `Place` does, unless one says otherwise. Served from elsewhere (a team's own server,
//! a program that draws many CIs' pages for whoever asks), that program says once what is different there, with `at`,
//! and nothing else in this crate asks where it is.
use crate::aws::{self, Blocking};
use crate::cloudflare::Cloudflare;
use crate::dashboard::now_ms;
use crate::people::Found;
use crate::plane::Plane;
use crate::view::{self, PlaneView};
use crate::Result;
use superci_core::aws::Credentials;
pub use crate::aws_budget::Budgets;

pub trait Place: Send + Sync {
    // ---- The page around what it shows

    /// What its pages' addresses begin with, where they are not alone there (`/ci/acme`).
    fn base(&self) -> String { String::new() }
    /// Whether it keeps workspaces: the switcher between them, making and joining one, their tab in Settings, and
    /// signing this device out. Elsewhere it serves one CI.
    fn workspaces(&self) -> bool { true }
    /// What stands under SuperCI's name at the top of the sidebar, in the workspaces' place. Whatever in it says what
    /// the CI is called carries `data-called-here`: it is written anew when the CI's name changes. (Here, in `foot` and in
    /// `access`: an address in double quotes is one of the CI's own pages, one in single quotes is left as it is written.)
    fn switcher(&self, _called: &str) -> Option<String> { None }
    /// What stands at the sidebar's bottom (whose sign-in this is).
    fn foot(&self) -> String { String::new() }
    /// In how many seconds a page someone looks at is asked for again when nothing on it asks for sooner. Jobs come and
    /// end by themselves, so the pages that list them follow, for one person too: Overview while the first job is waited
    /// for, and Runs. (Where several people change one CI, what the others did shows on more pages: `view::look_again`.)
    fn look_again(&self, page: &str, v: &PlaneView) -> Option<u32> { view::look_again(page, v).filter(|_| ["", "overview", "jobs", "runs"].contains(&page)) }
    /// Said at the top of every page, to whoever looks.
    fn notice(&self) -> String { String::new() }
    /// Whether that says already that another SuperCI takes this one's jobs, and what there is to do: no page says it again.
    fn says_beside(&self) -> bool { false }
    fn words(&self) -> Words { Words::default() }

    // ---- The control plane

    /// Whether this is still being set up for whoever will sign in here: its pages ask one thing at a time, with no menu.
    fn sets_up(&self) -> bool { false }
    /// Under where a new one is to run: what else there is to say of it before it is made.
    fn before_it_is_there(&self) -> String { String::new() }
    /// Whether control planes are deployed, moved, reapplied and deleted from here.
    fn looks_after_planes(&self) -> bool { true }
    /// What else there is to do with the CI, as rows on its control plane's page.
    fn operations(&self, _v: &PlaneView) -> Vec<Operation> { vec![] }
    /// Settings' Access, where who may come in is said somewhere else than in the control plane.
    fn access(&self) -> Option<String> { None }
    /// What people sign in with here (`github`, `gitlab`, `tailscale`). None said: whatever those who come in by themselves
    /// come from.
    fn signs_in(&self) -> Vec<&'static str> { vec![] }
    /// How they do, under the CI's people in Settings, where that is said here.
    fn ways(&self) -> String { String::new() }
    /// Where whoever looks is signed in, under the keys and computers in Settings' Access, where people sign in.
    fn signed_in(&self) -> String { String::new() }
    /// Somebody by what they are called there, before they have signed in here.
    fn person(&self, with: &str, login: &str) -> Result<Found> { crate::people::anyone(with, login) }
    /// Where a page has somebody's picture from: a `data:` address, or one of this place's own (`/picture/gh:7`). None:
    /// their name's first letter stands for it.
    fn picture(&self, _id: &str) -> Option<String> { None }
    /// A setting put, or (none) taken away, for a control plane known by its address and a key (`Plane::Given`): there
    /// is no sign-in here to the cloud it runs in.
    fn put_setting(&self, plane: &Plane, _name: &str, _value: Option<&str>) -> Result<()> { Err(format!("This is changed where {} is looked after, not from here.", plane.place())) }

    // ---- Where jobs come from

    /// What GitHub is connected by; and, ready-made, the button that connects it. None: a dialog that makes an App of
    /// the organization's own, which also connects a further organization beside the first.
    fn github_is(&self) -> &'static str { "A private App in your organization: it registers runners and reads job events, never your code" }
    fn github_button(&self) -> Option<String> { None }
    /// The GitHub App every CI here shares, by its name (organizations' is one, personal accounts' another): whoever serves
    /// this place looks after it, and its settings are nobody else's to open. None: each organization has an App of its own,
    /// which its owners change.
    fn shared_app(&self, _org: bool) -> Option<&'static str> { None }
    /// What that App asks for beside what a control plane does, and what for.
    fn app_also(&self, _org: bool) -> Vec<superci_core::permissions::Need> { vec![] }
    /// In Set up, under GitHub once it is connected.
    fn after_github(&self) -> String { String::new() }

    // ---- The clouds' sign-ins, and what is made with them

    /// Whether the browser that shows its pages is on this computer, so that a provider's sign-in comes back to it by
    /// itself. If not, what is needed is brought back from there by hand (see `dashboard::apart`).
    fn comes_back(&self) -> bool { true }

    /// Whether what a CI needs in an AWS account is made there by a stack its owner runs, not by the dashboard's hand.
    fn by_stack(&self) -> bool { false }
    /// What the control plane's role and its trust in an AWS account are made with, and taken away with. The role's ARN.
    fn connect_runners(&self, creds: &Credentials, account_id: &str, plane_url: &str, plane_id: &str, audience: &str) -> Result<String> { aws::connect_runners(creds, account_id, plane_url, plane_id, audience) }
    fn disconnect_runners(&self, creds: &Credentials, account_id: &str, plane_url: &str, plane_id: &str) -> Result<()> { aws::disconnect_runners(creds, account_id, plane_url, plane_id) }
    /// The programs its machines need, put in a region's cache bucket; and that bucket deleted, with all it keeps.
    fn put_programs(&self, http: &Blocking, region: &str, creds: &Credentials, plane_id: &str) -> Result<()> { aws::put_programs(http, region, creds, plane_id) }
    fn delete_bucket(&self, http: &Blocking, region: &str, creds: &Credentials, plane_id: &str) -> Result<()> { futures::executor::block_on(superci_core::aws::delete_bucket(http, region, creds, plane_id, &now_ms)) }
    /// The rule a budget puts on the control plane's role at its limit, and the role AWS Budgets does it with: made, and
    /// taken away.
    fn make_rule(&self, b: &Budgets) -> Result<()> { b.make_rule() }
    fn delete_rule(&self, b: &Budgets) -> Result<()> { b.delete_rule() }
    /// GitHub's runner image, copied into a Cloudflare account's registry: its reference there.
    fn runner_image(&self, cf: &Cloudflare, account_id: &str) -> Result<String> { crate::image::copy_runner_image(cf, account_id) }
    /// What to do first when something needs a sign-in to a Modal workspace that is not here. None: sign in to it.
    fn modal_needed(&self, _workspace: &str) -> Option<String> { None }

    // ---- A move to or from a control plane known by its address

    /// Everything is copied and no job has moved yet: whatever this place can do that the move could not. What stays
    /// behind, in words.
    fn before_the_switch(&self, _old: &serde_json::Value, _from: &Plane, _key: &str) -> Result<Vec<String>> { Ok(vec![]) }
}

/// A row on the control plane's page: its name, what it says, and the link's attributes, written out.
pub struct Operation { pub name: &'static str, pub says: String, pub link: String }

/// What a page says that goes by where it is served.
#[derive(Clone)]
pub struct Words {
    /// A page looked again and nothing answered: what it says over what it still shows (`{at}`: from when that is), and
    /// what it says with nothing to show.
    pub stopped: &'static str,
    pub stopped_at_once: &'static str,
    /// A page looked again and is not let in: the dashboard was started anew, or whoever looks was signed out.
    pub refused: &'static str,
    /// How a sign-in to a provider is given (`{with}`: aws, and `aws --add` for another account of its), and given again.
    pub sign_in: &'static str,
    pub sign_in_again: &'static str,
    /// What this dashboard runs on, in a list of others; the key it asks a control plane with; and where a sign-in to a
    /// provider is.
    pub here: &'static str,
    pub its_key: &'static str,
    pub signed_in: &'static str,
    /// How that key is had anew, once the control plane does not take it (`{login}`: how to sign in where it runs).
    pub key_again: &'static str,
    /// A workflow file pasted to be checked: where it goes.
    pub pasted: &'static str,
    /// A provider's key: where the one typed in is kept, the same of one that is there, and what becomes of it (`{at}`:
    /// the provider) when the provider is disconnected.
    pub key_typed: &'static str,
    pub key_kept: &'static str,
    pub key_leaves: &'static str,
    /// What a provider that is disconnected leaves.
    pub leaves: &'static str,
}

impl Default for Words {
    fn default() -> Self {
        Words {
            stopped: "<strong>The dashboard stopped.</strong> This is what it showed at {at}. Run <code>superci dashboard</code> again.",
            stopped_at_once: "The dashboard stopped. Run <code>superci dashboard</code> again.",
            refused: "<strong>A new dashboard is running.</strong> Open the link it printed in your terminal. This is what the last one showed at {at}.",
            sign_in: "`superci login {with}`",
            sign_in_again: "Run `superci login {with}` to sign in again.",
            here: "This device",
            its_key: "this computer's key",
            signed_in: "Signed in on this computer.",
            key_again: "Sign in again where it runs ({login}) to hand it a new one.",
            pasted: "It stays on this computer. <code>superci workflows list</code> and <code>superci workflows update</code> do the same in a checkout.",
            key_typed: "Kept in your control plane's secrets. Never shown again",
            key_kept: "Kept in your control plane's secrets",
            key_leaves: "Its key leaves your control plane: delete it at {at} too.",
            leaves: "Your control plane and your sign-ins stay; adding it back is a click.",
        }
    }
}

/// The computer of the person who runs it.
struct Computer;
impl Place for Computer {}

static PLACE: std::sync::OnceLock<&'static dyn Place> = std::sync::OnceLock::new();

/// Says where this program serves the dashboard: once, before it answers anything. (Said again, the first stands.)
pub fn at(place: &'static dyn Place) { let _ = PLACE.set(place); }

/// Where it is served.
#[cfg(not(test))]
pub fn here() -> &'static dyn Place { PLACE.get().copied().unwrap_or(&Computer) }
/// (Tests run side by side: each its own.)
#[cfg(test)]
pub fn here() -> &'static dyn Place { OF_THIS_TEST.with(|p| p.get()).or(PLACE.get().copied()).unwrap_or(&Computer) }
#[cfg(test)]
thread_local!(pub static OF_THIS_TEST: std::cell::Cell<Option<&'static dyn Place>> = const { std::cell::Cell::new(None) });
