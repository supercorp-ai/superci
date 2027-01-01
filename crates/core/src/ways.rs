//! How what a message tells its reader to do is done. SuperCI's own way is a command of its CLI, for whoever reads the
//! message to run. Whoever runs control planes for people who have pages and no commands says once, at its start, where each
//! is done there (`are`), and every message says that in the command's place.
use std::sync::OnceLock;

/// What a message tells its reader to do, each with the sentence it stands in (`…`). A command there is between backticks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum To<'a> {
    /// Raise what may be spent: "until the limit is raised (…)", "or a higher limit (…)", "(… raises it)", "(… lets it spend)".
    Spend(Of<'a>, Within),
    /// Change how long a queue's jobs may take: "a shorter longest job (…)".
    Minutes(&'a str),
    /// Give a queue its first runner: "add one to it (…)".
    FirstRunner(&'a str),
    /// Say an account is on a larger plan of its provider's: "on its plan as set here (change it: …)".
    Plan(&'a str),
    /// Copy GitHub's runner image of a kind into a region: "… copies it in".
    CopyImage { region: &'a str, kind: &'a str },
    /// Give a container image a name jobs ask for it by, where its name and its address are known: "or give it a name (…)",
    /// "give it to this control plane: …".
    NameImage { name: Option<&'a str>, reference: Option<&'a str> },
    /// See which images SuperCI has: "… says which it has".
    Images,
    /// See which runners there are: "by its word, as … has it".
    Runners,
    /// Put SuperCI's workflow in a repository: "needs acme/app's carrier (…)".
    Carrier,
    /// Bring the control plane up to date: "update the control plane (…) for its jobs to run".
    Update,
    /// Put this version's programs in a region's bucket: "… puts it there".
    Programs,
    /// Have the jobs of a queue whose label does not say it ask for this architecture, for this size (CPUs, GB of memory), or
    /// for both: "or let runs-on: superci ask for arm64 instead (…)".
    Machine { queue: &'a str, arch: Option<&'a str>, size: Option<(u32, u32)> },
    /// Say which jobs a computer takes: the page that says why some go past it.
    Computers,
    /// Connect the repositories jobs come from.
    CodeHost,
    /// Change the order of a queue's runners.
    Order(&'a str),
    /// Bring a runner's launcher up to date, by what `superci runners create` calls it; or whichever is behind: "update it (…)".
    Launcher(Option<&'a str>),
}

/// Whose spending it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Of<'a> { Ci, Queue(&'a str), Account(&'a str), Runner(&'a str) }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Within { Month, Day }

pub trait Ways: Sync {
    fn way(&self, to: To) -> String;
    /// The page where it is done, for a computer's own app to open: none where nobody can say its address (a dashboard on
    /// somebody's computer). `plane`: the control plane's address, as its computers have it.
    fn page(&self, _to: To, _plane: &str) -> Option<String> { None }
}

/// SuperCI's own: its CLI's commands.
pub struct Commands;

impl Ways for Commands {
    fn way(&self, to: To) -> String {
        let per = |w: Within| match w { Within::Month => "--monthly-usd=N", Within::Day => "--daily-usd=N" };
        let said = match to {
            To::Spend(Of::Ci, w) => return format!("Routing in the dashboard, or `superci limits update {}`", per(w)),
            To::FirstRunner(queue) => return format!("`superci runners order aws --queue={queue}`, or its page in the dashboard"),
            To::Plan(account) => return format!("superci accounts update {account} --plan=ID"),
            To::Carrier => return "`superci repositories update` in its checkout, then commit the workflow".into(),
            To::Spend(Of::Queue(q), w) => format!("queues update {q} {}", per(w)),
            To::Spend(Of::Account(a), w) => format!("accounts update {a} {}", per(w)),
            To::Spend(Of::Runner(r), w) => format!("runners update {r} {}", per(w)),
            To::Minutes(queue) => format!("queues update {queue} --max-minutes=N"),
            To::CopyImage { region, kind } => format!("images create {region} --kind={kind}"),
            To::NameImage { name, reference } => format!("runner_images create {} --reference={}", name.unwrap_or("NAME"), reference.unwrap_or("REGISTRY/IMAGE:TAG")),
            To::Images => "images list".into(),
            To::Runners => "runners list".into(),
            To::Update | To::Programs | To::Launcher(None) => "planes update".into(),
            To::Launcher(Some(runner)) => format!("runners create {runner}"),
            To::Machine { queue, arch, size } => {
                let flags = [arch.map(|a| format!(" --arch={a}")), size.map(|(cpu, gb)| format!(" --cpu={cpu} --ram={gb}")), Some(format!(" --queue={queue}")).filter(|_| queue != crate::plane::STANDARD)];
                format!("machine update{}", flags.into_iter().flatten().collect::<String>())
            }
            To::Computers => "hosts list".into(),
            To::CodeHost => "connections create github OWNER".into(),
            To::Order(queue) => format!("runners order CLOUD... --queue={queue}"),
        };
        format!("`superci {said}`")
    }
}

static WAYS: OnceLock<&'static dyn Ways> = OnceLock::new();

/// Says where each is done, before anything is asked of a control plane. (The first said holds.)
pub fn are(ways: &'static dyn Ways) { let _ = WAYS.set(ways); }

pub(crate) fn way(to: To) -> String { WAYS.get().copied().unwrap_or(&Commands).way(to) }
pub(crate) fn page(to: To, plane: &str) -> Option<String> { WAYS.get().copied().unwrap_or(&Commands).page(to, plane) }
