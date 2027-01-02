//! A move between the control plane that a computer's folder looks after and one known by its address (`Plane::Given`),
//! either way: on that computer, with that folder's sign-ins. (Between two control planes of one's own: `/plane/move`.)
use super::*;

/// What came of it.
pub enum Came {
    /// It does not go on, and nothing was changed: why, in words.
    Not(String),
    /// Runners come along of a provider that is not signed in to here: its name in commands.
    Needs(&'static str),
    /// It can go on, and was only looked at: what the CI is called and where its own control plane is, how many jobs run
    /// now, whose runners come along, and what else is connected.
    Can { name: String, place: String, running: usize, comes: Vec<String>, aws: bool, github: bool, gitlab: bool, gitea: bool },
    /// Moved: what stayed behind, in words. (Moved before: nothing more to do, and nothing to say.)
    Moved(Vec<String>),
}

/// Moves a CI to the control plane given (`comes`), or from it back to the folder's own. `kept` is what the folder keeps,
/// given back as it is afterwards: a sign-in renewed meanwhile is to be kept again. `go` hears of each step as it begins;
/// without it, the move is looked at and nothing is changed.
pub fn between(kept: Kept, other: Given, comes: bool, go: Option<&dyn Fn(usize)>) -> (Result<Came>, Kept) {
    let mut d = Dashboard::new();
    d.with(kept);
    let came = moves(&mut d, other, comes, go);
    (came, d.kept())
}

fn moves(d: &mut Dashboard, other: Given, comes: bool, go: Option<&dyn Fn(usize)>) -> Result<Came> {
    let not = |why: String| Ok(Came::Not(why));
    let there = other.plane.ok_or("Which control plane? None was given.")?;
    let Some(own) = d.kept_plane.clone() else { return not("SuperCI looks after no control plane from this computer.".into()) };
    // (Each asked with the key it takes.)
    let leave = other.leave;
    d.asks_with(Some((other.key, there.url().to_string())));
    let key = d.status_key.clone();
    let (its, theirs) = (view::plane_view(&own, Some(&key)), view::plane_view(&there, Some(&key)));
    let (from, to) = if comes { (&its, &theirs) } else { (&theirs, &its) };

    if !its.online { return not(format!("Your control plane does not answer ({}).", own.url())) }
    // (One that answers without saying how it stands does not take the key given: that was good for a while only.)
    if theirs.status.is_none() { return not(format!("The workspace at {} does not {}.", there.place(), if theirs.online { "let this in any more. Get another command on its page" } else { "answer. Try again in a minute" })) }
    if its.status.is_none() { return not("Your control plane does not take this computer's key. Open `superci dashboard` once, then run this again.".into()) }
    if its.version.as_deref() != Some(DASHBOARD_VERSION) {
        return not(format!("Your control plane runs SuperCI {}, and this moves {DASHBOARD_VERSION}. {}", its.version_name(), if its.outdated() { "Update it first: `superci planes update --confirm`." } else { "Try again in a few days." }))
    }
    // (Begun before and broken off: the same move, gone on with. Done before: nothing more to do.)
    if from.moved_to.as_deref() == Some(to.plane.url()) && !to.standby { return Ok(Came::Moved(vec![])) }
    if !to.takes_a_move_from(from.plane.url()) {
        return not(if comes { format!("The workspace at {} has a code host already, and a move would replace it. Make another one there, and move to that one.", there.place()) } else { "Your control plane serves a code host already, and a move would replace it. Set up another one, in a workspace of its own.".into() })
    }
    if comes && !its.serves_its_own() && its.moved_to.as_deref() != Some(there.url()) { return not("Your control plane is in use by nobody: neither GitHub nor GitLab sends it jobs. There is nothing to move.".into()) }

    // Every sign-in the move needs, made sure of before anything is changed.
    let in_aws = match &own { Plane::Aws { account_id, .. } => d.aws_creds_of(account_id).map(|_| ()), _ => Ok(()) };
    let cf = in_aws.and_then(|()| if d.cf.is_some() { d.cloudflare().map(Some) } else { Ok(None) })?;
    if let Some(cf) = &cf { d.cf_accounts = cf.accounts()? }
    // (Back to one's own: each cloud's runners are made anew, see `Place::before_the_switch`. A provider's key is all it takes.)
    let plan = if comes { d.carry_plan(from, to) } else { from.sandboxes().into_iter().map(|s| Carry::Comes(s.word())).collect() };
    if let Some(Carry::NeedsSignIn(p)) = plan.iter().find(|c| matches!(c, Carry::NeedsSignIn(_))) { return Ok(Came::Needs(p)) }
    d.own().check(&own)?;
    let w = Writer { cf, aws: d.aws.as_mut().and_then(|s| s.credentials().ok()), modal: d.modal.clone(), modals: d.modal_accounts(), aws_all: d.aws_all(), own: d.own(), key: d.status_key.clone() };
    let old = from.status.clone().unwrap_or_default();
    let cf_account = cf_runners_account(&from.plane, &old, &d.cf_accounts, |a| w.cf.as_ref().and_then(|cf| cf.subdomain(a).ok()));
    if plan.contains(&Carry::Comes("cloudflare")) && cf_account.is_none() { return not("Its Cloudflare runners are in an account that this computer's Cloudflare sign-in does not reach. Run `superci login cloudflare`, then this again.".into()) }
    if comes && go.is_some() && leave.is_empty() && matches!(own, Plane::Server { .. }) { return not(format!("Its server lets it go: `{}` there prints a token, which goes with the move.", server_plane::LEAVE)) }
    let Some(step) = go else {
        return Ok(Came::Can {
            name: from.name(), place: own.place(), running: from.jobs().iter().filter(|j| ["launching", "launched", "running"].contains(&j["state"].as_str().unwrap_or_default())).count(),
            comes: plan.iter().map(|c| { let (Carry::Comes(p) | Carry::NeedsSignIn(p) | Carry::Cannot(p, _)) = c; cloud_name(p).to_string() }).collect(),
            aws: from.aws, github: from.github, gitlab: from.gitlab, gitea: from.gitea,
        })
    };
    move_plane(&w, &key, &leave, &from.plane, &to.plane, old, &plan, cf_account, None, step).map(Came::Moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::rest_tests::{aws_plane, NOWHERE};

    fn there() -> Given { Given { key: "k".into(), plane: Some(Plane::Given { url: NOWHERE.into(), plane_id: "acme1".into(), label: "SuperCI".into() }), ..Given::default() } }

    /// Before anything is changed: no control plane of one's own, and one that does not answer. What the folder keeps comes
    /// back as it was.
    #[test]
    fn a_move_that_cannot_begin_says_why_and_the_folder_stays_as_it_was() {
        let said = |r: Result<Came>| match r { Ok(Came::Not(why)) => why, Ok(_) => "went on".into(), Err(e) => e };
        assert_eq!(said(between(Kept::default(), there(), true, None).0), "SuperCI looks after no control plane from this computer.");
        assert_eq!(said(between(Kept::default(), Given::default(), true, None).0), "Which control plane? None was given.");
        let ends = now_ms() / 1000 + 20 * 86_400;
        let kept = || Kept { plane: Some(aws_plane("p0", NOWHERE)), key: Some(Key { name: format!("DEVICE_KEY_{ends}_ABCDEF"), value: "a-key".into(), planes: vec!["p0".into()] }), ..Kept::default() };
        let (came, after) = between(kept(), there(), true, Some(&|_| panic!("nothing begins")));
        assert_eq!(said(came), format!("Your control plane does not answer ({NOWHERE})."));
        assert_eq!(serde_json::to_value(&after).unwrap(), serde_json::to_value(kept()).unwrap());
    }

    /// A long history goes in pieces, in its order, none of them over what is taken at once unless one record alone is; a
    /// short one, and none at all, go as one.
    #[test]
    fn a_history_goes_in_pieces_of_what_is_taken_at_once() {
        let job = |n: usize| serde_json::json!([format!("job:{n}"), "x".repeat(90)]);
        let all: Vec<serde_json::Value> = (0..25).map(job).collect();
        let long = all[0].to_string().len();
        let some = pieces(&all, 10 * long + 5);
        assert!(some.len() == 3 && some.iter().all(|p| p.iter().map(|x| x.to_string().len()).sum::<usize>() <= 10 * long + 5), "{:?}", some.iter().map(Vec::len).collect::<Vec<_>>());
        assert_eq!(some.concat(), all);
        assert_eq!(pieces(&all, 1).len(), 25);
        assert_eq!((pieces(&all, usize::MAX), pieces(&[], 10)), (vec![all.clone()], vec![vec![]]));
    }
}
