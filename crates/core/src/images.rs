//! The account's own copies of the image jobs run on, in regions its maker does not publish it in. They are made and
//! removed by a person, with their own sign-in, as a region's network and cache bucket are (see the dashboard and
//! `superci images`): a control plane's role only reads them and starts machines from them.
//!
//! Two people (two computers, a dashboard and a command) may ask at once, and they share nothing but EC2, so EC2
//! decides between them. What is gone by was tried against AWS itself (30 November 2026):
//!
//! - CopyImage with a `ClientToken` makes one image however many ask at once, and gives each its id. (Two requests
//!   with the same name and another token make two images: a name keeps nothing apart.)
//! - A token whose image was removed gives that image's id for good, and copies nothing. So a token is good for
//!   ten minutes: those who ask within them ask as one, and what a token cannot make any more, the next one does.
//!   Two who ask on either side of the turn of ten minutes make two images: of two of a name everyone keeps the
//!   first made, and removes the other.
//! - An image removed while AWS still copies it leaves the snapshot it is copied into, which no image holds any
//!   more and the account pays for. So a copy is removed only once it is there: one still being made is left, and
//!   said as that.
//!
//! What is read from EC2 may be a moment behind what was written. Nothing here is right only when it is not: a
//! reading from before a change leads to a request EC2 refuses, or to one more look.
use crate::aws::{self, ec2, xml_tag, Credentials, IMAGE_TAG};
use crate::io::{Http, Result};

/// How long everyone who wants a copy of an image in a region asks for it with one token (see `want`).
pub const ASKED_AS_ONE_MS: u64 = 600_000;

/// A copy as EC2 lists it: its state (`pending` while AWS copies, then `available`), the snapshots that hold it, when
/// it was made, and when a machine was last started from it (EC2 says that up to a day late).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Copy { pub id: String, pub name: String, pub state: String, pub snapshots: Vec<String>, pub created_ms: u64, pub launched_ms: Option<u64> }

impl Copy {
    /// There, or on its way (not one AWS failed to make).
    pub fn live(&self) -> bool { ["pending", "available"].contains(&self.state.as_str()) }

    /// The kind of image it is, as its maker lists it (`ubuntu26-full-arm64`).
    pub fn kind(&self) -> &str { aws::image_flavor(self.name.strip_suffix(aws::build_of(&self.name)).unwrap_or(&self.name)) }
}

/// What EC2 says of an image that is not there (removed, or never made).
fn gone(e: &str) -> bool { e.starts_with("InvalidAMIID") }

/// The account's copies in a region, each as EC2 has it.
pub async fn copies(http: &dyn Http, region: &str, creds: &Credentials, now_ms: u64) -> Result<Vec<Copy>> {
    let xml = ec2(http, region, creds, "DescribeImages", serde_json::json!({ "Owner": ["self"], "Filter": [{ "Name": format!("tag:{}", IMAGE_TAG.0), "Value": [IMAGE_TAG.1] }] }), now_ms).await?;
    Ok(xml.split("<imageId>").skip(1).map(|chunk| Copy {
        id: chunk.split('<').next().unwrap_or_default().to_string(),
        name: xml_tag(chunk, "name").unwrap_or_default().to_string(),
        state: xml_tag(chunk, "imageState").unwrap_or_default().to_string(),
        snapshots: chunk.split("<snapshotId>").skip(1).filter_map(|s| s.split('<').next()).filter(|s| aws::aws_id(s, "snap-")).map(str::to_string).collect(),
        created_ms: xml_tag(chunk, "creationDate").and_then(aws::parse_iso_ms).unwrap_or(0),
        launched_ms: xml_tag(chunk, "lastLaunchedTime").and_then(aws::parse_iso_ms),
    }).filter(|c| aws::aws_id(&c.id, "ami-")).collect())
}

/// The token of a request for a copy: the same for whoever asks for that image there within the same ten minutes.
pub fn token(name: &str, region: &str, now_ms: u64) -> String { crate::crypto::sha256_hex(format!("superci runner image {name} in {region}, {}", now_ms / ASKED_AS_ONE_MS).as_bytes()) }

/// What came of wanting a copy: it is there, it is being made, or it was asked for and EC2 does not list it yet (the
/// image EC2 named; see `copy` for when it names none).
#[derive(Debug, Clone, PartialEq)]
pub enum Wanted { There(Copy), Coming(Copy), Asked(Option<String>) }

/// Of a region's copies, each that is one too many: a second of a name. The first made stays (by its time, then its
/// id), so that everyone who looks keeps the same one, in whatever state each is.
pub fn surplus(copies: &[Copy]) -> Vec<&Copy> {
    let mut live: Vec<&Copy> = copies.iter().filter(|c| c.live()).collect();
    live.sort_by(|a, b| (&a.name, a.created_ms, &a.id).cmp(&(&b.name, b.created_ms, &b.id)));
    live.windows(2).filter(|two| two[0].name == two[1].name).map(|two| two[1]).collect()
}

/// The one copy of a name in a region, once any other is removed (see `surplus`).
async fn settled(http: &dyn Http, region: &str, creds: &Credentials, name: &str, now_ms: u64) -> Result<Option<Copy>> {
    let all = copies(http, region, creds, now_ms).await?;
    let second: Vec<&Copy> = surplus(&all).into_iter().filter(|c| c.name == name).collect();
    for copy in &second { remove(http, region, creds, copy, now_ms).await?; }
    Ok(all.iter().find(|c| c.name == name && c.live() && !second.iter().any(|s| s.id == c.id)).cloned())
}

/// Asks EC2 for a copy of an image in a region (`from`: a region it is in, and its id there; `name`: its name, which
/// the copy keeps so that jobs find it as they find its maker's), tagged as SuperCI's runner image, its snapshots
/// too (so that they are found and removed with it). With a `token`, EC2 makes one image of every request that
/// carries it, and gives each that image; the image, or none when another asked with this token from another
/// region: EC2 refuses to say which image that made, and it shows when it is listed.
pub async fn copy(http: &dyn Http, region: &str, creds: &Credentials, from: (&str, &str), name: &str, token: Option<&str>, now_ms: u64) -> Result<Option<String>> {
    let tags = |kind: &str| serde_json::json!({ "ResourceType": kind, "Tag": [{ "Key": IMAGE_TAG.0, "Value": IMAGE_TAG.1 }] });
    let mut asked = serde_json::json!({ "SourceRegion": from.0, "SourceImageId": from.1, "Name": name,
        "Description": format!("The image SuperCI's jobs run on, copied from {} ({})", from.0, from.1), "TagSpecification": [tags("image"), tags("snapshot")] });
    if let Some(token) = token { asked["ClientToken"] = token.into() }
    match ec2(http, region, creds, "CopyImage", asked, now_ms).await {
        Ok(xml) => Ok(xml_tag(&xml, "imageId").map(str::to_string)),
        Err(e) if e.starts_with("IdempotentParameterMismatch") => Ok(None),
        Err(e) => Err(e),
    }
}

/// Sees to it that a region has a copy of an image (see `copy`). Whoever calls this within the same ten minutes, for
/// the same image and region, gets the same image: they ask with one token (`token`).
pub async fn want(http: &dyn Http, region: &str, creds: &Credentials, from: (&str, &str), name: &str, now_ms: u64) -> Result<Wanted> {
    if let Some(copy) = settled(http, region, creds, name, now_ms).await? { return Ok(if copy.state == "available" { Wanted::There(copy) } else { Wanted::Coming(copy) }) }
    Ok(Wanted::Asked(copy(http, region, creds, from, name, Some(&token(name, region, now_ms)), now_ms).await?))
}

/// Removes a copy with the snapshots that hold it, in one request. Whether it is removed: one still being made is left
/// (its snapshot would be left behind, see the module's own words), to be removed once it is there. One that is not
/// there any more is removed.
pub async fn remove(http: &dyn Http, region: &str, creds: &Credentials, copy: &Copy, now_ms: u64) -> Result<bool> {
    if copy.state == "pending" { return Ok(false) }
    let xml = match ec2(http, region, creds, "DeregisterImage", serde_json::json!({ "ImageId": copy.id, "DeleteAssociatedSnapshots": true }), now_ms).await {
        Err(e) if gone(&e) => return Ok(true),
        r => r?,
    };
    // (Each snapshot's own answer: one EC2 could not remove is said, with its id. Two requests left a snapshot behind,
    // paid for and found by nothing, when the second failed.)
    match xml.split("<snapshotId>").skip(1).find(|s| xml_tag(s, "returnCode").is_some_and(|code| code != "success")) {
        Some(left) => Err(format!("the image {} is removed, its snapshot {} is not: {}", copy.id, left.split('<').next().unwrap_or_default(), xml_tag(left, "returnCode").unwrap_or_default())),
        None => Ok(true),
    }
}

#[cfg(test)]
mod tests {
    //! Against EC2 as it answered when tried (see the module's own words): in memory, with every order in which the
    //! requests of two or three people can reach it gone through, one after another.
    use super::*;
    use crate::io::{Request, Response};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::future::Future;
    use std::pin::Pin;

    const REGION: &str = "eu-south-2";
    const NAME: &str = "runs-on-v2.2-ubuntu26-full-arm64-20261125104811";
    const FROM: (&str, &str) = ("eu-west-1", "ami-0219173947b5d1731");
    /// 30 November 2026, noon.
    const NOW: u64 = 1_796_040_000_000;

    fn creds() -> Credentials { Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: None, expires_at_ms: u64::MAX } }

    #[derive(Clone, Debug, PartialEq)]
    struct Image { id: String, name: String, state: String, created_ms: u64, launched_ms: Option<u64> }

    /// EC2's images in the region copies go to, and the tokens it has taken (each with the image it made and what was
    /// asked with it), which it keeps when the image goes. `refuse`: an action it answers with an error of this code.
    /// `left`: a snapshot DeregisterImage says it could not remove, with why.
    #[derive(Clone, Default)]
    struct Ec2 { images: Vec<Image>, tokens: BTreeMap<String, (String, String)>, made: u32, clock_ms: u64, refuse: Option<(&'static str, &'static str)>, left: Option<&'static str> }

    impl Ec2 {
        fn copy(&mut self, id: &str, state: &str, created_ms: u64) -> &mut Image {
            self.images.push(Image { id: id.into(), name: NAME.into(), state: state.into(), created_ms, launched_ms: None });
            self.images.last_mut().unwrap()
        }
        fn live(&self) -> Vec<&Image> { self.images.iter().filter(|i| i.name == NAME && ["pending", "available"].contains(&i.state.as_str())).collect() }

        fn answer(&mut self, r: &Request) -> Response {
            let asked: Vec<(String, String)> = url::form_urlencoded::parse(&r.body).into_owned().collect();
            let get = |k: &str| asked.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
            let ok = |xml: String| Response::new(200, "text/xml", format!("<Response>{xml}</Response>"));
            let refused = |code: &str| Response::new(400, "text/xml", format!("<Response><Errors><Error><Code>{code}</Code><Message>as EC2 says it</Message></Error></Errors></Response>"));
            assert!(r.url.contains(&format!("ec2.{REGION}.")), "{}", r.url);
            let id = get("ImageId");
            if let Some((_, code)) = self.refuse.filter(|(action, _)| get("Action") == *action) { return refused(code) }
            match get("Action").as_str() {
                "DescribeImages" => ok(self.images.iter().map(|i| format!(
                    "<item><imageId>{}</imageId><imageState>{}</imageState><imageOwnerId>111111111111</imageOwnerId><creationDate>{}</creationDate><name>{}</name><blockDeviceMapping><item><ebs><snapshotId>snap-0{}</snapshotId><volumeSize>30</volumeSize></ebs></item></blockDeviceMapping>{}</item>",
                    i.id, i.state, aws::amz_iso(i.created_ms), i.name, &i.id[5..], i.launched_ms.map(|at| format!("<lastLaunchedTime>{}</lastLaunchedTime>", aws::amz_iso(at))).unwrap_or_default())).collect()),
                "CopyImage" => {
                    // (Tagged as SuperCI's, the image and its snapshots: that is how they are found, and removed together.)
                    assert_eq!((get("TagSpecification.1.ResourceType"), get("TagSpecification.2.ResourceType"), get("TagSpecification.2.Tag.1.Key")), ("image".into(), "snapshot".into(), IMAGE_TAG.0.into()));
                    let (token, with): (String, String) = (get("ClientToken"), asked.iter().filter(|(k, _)| k != "ClientToken").map(|(k, v)| format!("{k}={v}&")).collect());
                    let made = match self.tokens.get(&token) {
                        Some((_, other)) if *other != with => return refused("IdempotentParameterMismatch"),
                        // (The image it made, there or not: nothing is copied again.)
                        Some((id, _)) => id.clone(),
                        None => {
                            self.made += 1;
                            let id = format!("ami-0{:016x}", self.made);
                            let at = self.clock_ms;
                            self.copy(&id, "pending", at).name = get("Name");
                            if !token.is_empty() { self.tokens.insert(token, (id.clone(), with)); }
                            id
                        }
                    };
                    ok(format!("<imageId>{made}</imageId>"))
                }
                "DeregisterImage" => match self.images.iter().find(|i| i.id == id).map(|i| i.state == "pending") {
                    None => refused("InvalidAMIID.Unavailable"),
                    // (EC2 removes it, and leaves the snapshot it was being copied into.)
                    Some(true) => panic!("an image still being made is removed: its snapshot is left behind"),
                    Some(false) => {
                        assert_eq!(get("DeleteAssociatedSnapshots"), "true");
                        self.images.retain(|i| i.id != id);
                        ok(format!("<return>true</return><deleteSnapshotResultSet><item><snapshotId>snap-0{}</snapshotId><returnCode>{}</returnCode></item></deleteSnapshotResultSet>", &id[5..], self.left.unwrap_or("success")))
                    }
                },
                other => panic!("the test's EC2 has no answer for {other}"),
            }
        }
    }

    /// EC2 shared by those who ask it at once, and whose request it takes next.
    struct World { ec2: RefCell<Ec2>, next: Cell<Option<usize>> }

    /// One who asks: each of its requests waits its turn.
    struct Asker<'a> { world: &'a World, me: Option<usize> }

    impl Asker<'_> {
        /// AWS is done with every copy it was making.
        fn made(&self) { self.world.ec2.borrow_mut().images.iter_mut().filter(|i| i.state == "pending").for_each(|i| i.state = "available".into()) }
    }

    #[async_trait::async_trait(?Send)]
    impl Http for Asker<'_> {
        async fn send(&self, r: Request) -> Result<Response> {
            if let Some(me) = self.me { std::future::poll_fn(|_| if self.world.next.get() == Some(me) { self.world.next.set(None); std::task::Poll::Ready(()) } else { std::task::Poll::Pending }).await }
            Ok(self.world.ec2.borrow_mut().answer(&r))
        }
    }

    type Doing<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

    /// Runs what each of `askers` does against one EC2 (as `begun` has it) in every order their requests can reach
    /// it, and `check`s how each order ended: EC2 as it is then, and what each got. How many orders there were.
    fn every_order<T>(begun: &Ec2, askers: usize, does: &dyn for<'a> Fn(usize, &'a Asker<'a>) -> Doing<'a, T>, check: &dyn Fn(&Ec2, &[T])) -> usize {
        fn go<T>(begun: &Ec2, askers: usize, does: &dyn for<'a> Fn(usize, &'a Asker<'a>) -> Doing<'a, T>, check: &dyn Fn(&Ec2, &[T]), order: &mut Vec<usize>) -> usize {
            let world = World { ec2: RefCell::new(begun.clone()), next: Cell::new(None) };
            let each: Vec<Asker> = (0..askers).map(|me| Asker { world: &world, me: Some(me) }).collect();
            let mut doing: Vec<Doing<T>> = each.iter().enumerate().map(|(i, a)| does(i, a)).collect();
            let mut got: Vec<Option<T>> = (0..askers).map(|_| None).collect();
            let mut ask = std::task::Context::from_waker(std::task::Waker::noop());
            for i in order.iter().copied() {
                world.next.set(Some(i));
                if let std::task::Poll::Ready(t) = doing[i].as_mut().poll(&mut ask) { got[i] = Some(t) }
                assert!(world.next.get().is_none(), "each step is one request");
            }
            let left: Vec<usize> = (0..askers).filter(|i| got[*i].is_none()).collect();
            if left.is_empty() { check(&world.ec2.borrow(), &got.into_iter().flatten().collect::<Vec<T>>()); return 1 }
            drop(doing);
            left.into_iter().map(|i| { order.push(i); let n = go(begun, askers, does, check, order); order.pop(); n }).sum()
        }
        go(begun, askers, does, check, &mut vec![])
    }

    /// One who asks with no one beside it.
    fn alone<T>(ec2: &Ec2, does: impl for<'a> FnOnce(&'a Asker<'a>) -> Doing<'a, T>) -> (Ec2, T) {
        let world = World { ec2: RefCell::new(ec2.clone()), next: Cell::new(None) };
        let asker = Asker { world: &world, me: None };
        let got = futures::executor::block_on(does(&asker));
        (world.ec2.into_inner(), got)
    }

    /// The image a `want` answered with.
    fn of(w: &Result<Wanted>) -> String { match w.as_ref().unwrap() { Wanted::There(c) | Wanted::Coming(c) => c.id.clone(), Wanted::Asked(id) => id.clone().unwrap_or_default() } }

    #[test]
    fn a_copy_wanted_by_three_at_once_is_one_image_whatever_the_order_of_their_requests() {
        let begun = Ec2 { clock_ms: NOW, ..Default::default() };
        let orders = every_order(&begun, 3, &|_, ec2| Box::pin(async move { want(ec2, REGION, &creds(), FROM, NAME, NOW).await }), &|ec2, got| {
            let live = ec2.live();
            assert_eq!(live.len(), 1, "{got:?}");
            assert!(got.iter().all(|w| of(w) == live[0].id), "{got:?}");
        });
        assert!(orders >= 60, "{orders}");
    }

    /// A copy made and removed since: its token gives the image that is gone, and copies nothing. Ten minutes on, each
    /// of two who want it again asks with the next token: one image.
    #[test]
    fn a_copy_wanted_again_after_it_was_removed_is_made_once_its_tokens_ten_minutes_are_over() {
        let (mut begun, was) = alone(&Ec2 { clock_ms: NOW, ..Default::default() }, |ec2| Box::pin(async move { want(ec2, REGION, &creds(), FROM, NAME, NOW).await }));
        let gone = of(&was);
        begun.images.clear();
        let (still, again) = alone(&begun, |ec2| Box::pin(async move { want(ec2, REGION, &creds(), FROM, NAME, NOW + ASKED_AS_ONE_MS - 1).await }));
        assert!(of(&again) == gone && still.images.is_empty(), "{again:?}");
        let orders = every_order(&begun, 2, &|_, ec2| Box::pin(async move { want(ec2, REGION, &creds(), FROM, NAME, NOW + ASKED_AS_ONE_MS).await }), &|ec2, got| {
            let live = ec2.live();
            assert_eq!(live.len(), 1, "{got:?}");
            assert!(live[0].id != gone && got.iter().all(|w| of(w) == live[0].id), "{got:?}");
        });
        assert_eq!(orders, 6, "a listing and a copy each, in every order");
    }

    /// Two who ask on either side of the turn of ten minutes, and one who asks with no token (`superci images create
    /// --from`) beside one who asks with one: two images may be made. Whoever looks again keeps the first made, and
    /// removes the other once AWS has made it, not before.
    #[test]
    fn copies_asked_for_with_two_tokens_or_with_none_end_as_the_first_made() {
        let begun = Ec2 { clock_ms: NOW, ..Default::default() };
        let turn = NOW + ASKED_AS_ONE_MS;
        every_order(&begun, 2, &|i, ec2| Box::pin(async move {
            let at = turn - 1 + i as u64;
            want(ec2, REGION, &creds(), FROM, NAME, at).await.unwrap();
            want(ec2, REGION, &creds(), FROM, NAME, at + 60_000).await.unwrap();
            ec2.made();
            want(ec2, REGION, &creds(), FROM, NAME, at + 600_000).await
        }), &|ec2, got| {
            let live = ec2.live();
            assert!(live.len() == 1 && ec2.made <= 2 && got.iter().all(|w| of(w) == live[0].id), "{got:?} {:?}", ec2.images);
        });
        let two = Cell::new(0);
        every_order(&begun, 2, &|i, ec2| Box::pin(async move {
            if i == 0 { copy(ec2, REGION, &creds(), FROM, NAME, None, NOW).await.unwrap(); } else { want(ec2, REGION, &creds(), FROM, NAME, NOW).await.unwrap(); }
            want(ec2, REGION, &creds(), FROM, NAME, NOW + 60_000).await.unwrap();
            ec2.made();
            want(ec2, REGION, &creds(), FROM, NAME, NOW + 600_000).await
        }), &|ec2, got| {
            let live = ec2.live();
            two.set(two.get() + (ec2.made == 2) as usize);
            assert!(live.len() == 1 && got.iter().all(|w| of(w) == live[0].id), "{got:?} {:?}", ec2.images);
        });
        assert!(two.get() > 0, "some order makes two");
    }

    /// Two who ask with one token and another source each: the second's request is refused as not the first's, and it
    /// finds the first's image listed.
    #[test]
    fn a_copy_wanted_from_two_regions_at_once_is_the_firsts_image() {
        let begun = Ec2 { clock_ms: NOW, ..Default::default() };
        let unsaid = Cell::new(0);
        every_order(&begun, 2, &|i, ec2| Box::pin(async move {
            let from = [FROM, ("eu-central-1", "ami-0cccccccccccccccc")][i];
            let first = want(ec2, REGION, &creds(), from, NAME, NOW).await.unwrap();
            (first == Wanted::Asked(None), want(ec2, REGION, &creds(), from, NAME, NOW + 60_000).await)
        }), &|ec2, got| {
            let live = ec2.live();
            unsaid.set(unsaid.get() + got.iter().filter(|(unsaid, _)| *unsaid).count());
            assert_eq!(live.len(), 1, "{got:?}");
            assert!(got.iter().all(|(_, w)| of(w) == live[0].id), "{got:?}");
        });
        assert!(unsaid.get() > 0, "some order has the second refused");
    }

    /// Two copies of a name: whoever looks keeps the first made, in whatever state each is, so that two who look at
    /// once do not each remove the other's. One AWS failed to make is none: another is made.
    #[test]
    fn of_two_copies_of_a_name_everyone_keeps_the_first_made() {
        let mut begun = Ec2 { clock_ms: NOW, ..Default::default() };
        begun.copy("ami-00000000000000002", "available", NOW - 1_000);
        begun.copy("ami-00000000000000001", "pending", NOW - 1_000);
        begun.copy("ami-00000000000000003", "available", NOW - 500);
        every_order(&begun, 2, &|_, ec2| Box::pin(async move { want(ec2, REGION, &creds(), FROM, NAME, NOW).await }), &|ec2, got| {
            assert_eq!(ec2.live().iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["ami-00000000000000001"], "{got:?}");
            assert!(got.iter().all(|w| matches!(w, Ok(Wanted::Coming(c)) if c.id == "ami-00000000000000001")), "{got:?}");
        });
        let mut failed = Ec2 { clock_ms: NOW, ..Default::default() };
        failed.copy("ami-00000000000000009", "failed", NOW - 60_000);
        let (ec2, got) = alone(&failed, |http| Box::pin(async move { want(http, REGION, &creds(), FROM, NAME, NOW).await.unwrap() }));
        assert!(matches!(got, Wanted::Asked(Some(_))) && ec2.live().len() == 1 && ec2.images.len() == 2, "{got:?}");
    }

    /// Removing a copy: one request, the image with its snapshots; one still being made is left (and said as left);
    /// one gone already is removed. A snapshot EC2 could not remove, and any other refusal, is said.
    #[test]
    fn a_copy_is_removed_with_its_snapshots_in_one_request_and_one_still_being_made_is_left() {
        let mut ec2 = Ec2 { clock_ms: NOW, ..Default::default() };
        ec2.copy("ami-00000000000000001", "available", NOW - 2_000).launched_ms = Some(NOW - 86_400_000);
        ec2.copy("ami-00000000000000002", "pending", NOW - 1_000);
        let (ec2, (listed, removed)) = alone(&ec2, |http| Box::pin(async move {
            let all = copies(http, REGION, &creds(), NOW).await.unwrap();
            let removed = (remove(http, REGION, &creds(), &all[1], NOW).await.unwrap(), remove(http, REGION, &creds(), &all[0], NOW).await.unwrap(), remove(http, REGION, &creds(), &all[0], NOW).await.unwrap());
            (all, removed)
        }));
        assert_eq!((listed[0].kind(), listed[0].snapshots.as_slice(), listed[0].created_ms, listed[0].launched_ms), ("ubuntu26-full-arm64", &["snap-00000000000000001".to_string()][..], NOW - 2_000, Some(NOW - 86_400_000)));
        assert_eq!((removed, ec2.images.iter().map(|i| (i.id.as_str(), i.state.as_str())).collect::<Vec<_>>()), ((false, true, true), vec![("ami-00000000000000002", "pending")]));
        let one = |ec2: Ec2| alone(&ec2, |http| Box::pin(async move { let all = copies(http, REGION, &creds(), NOW).await.unwrap(); remove(http, REGION, &creds(), &all[0], NOW).await })).1;
        let mut left = Ec2 { clock_ms: NOW, left: Some("missing-permissions"), ..Default::default() };
        left.copy("ami-00000000000000001", "available", NOW);
        assert_eq!(one(left).unwrap_err(), "the image ami-00000000000000001 is removed, its snapshot snap-00000000000000001 is not: missing-permissions");
        let mut refused = Ec2 { clock_ms: NOW, refuse: Some(("DeregisterImage", "RequestLimitExceeded")), ..Default::default() };
        refused.copy("ami-00000000000000001", "available", NOW);
        assert!(one(refused).unwrap_err().starts_with("RequestLimitExceeded"));
        // A second copy of its name that EC2 will not remove, while it is wanted: said.
        let mut two = Ec2 { clock_ms: NOW, refuse: Some(("DeregisterImage", "RequestLimitExceeded")), ..Default::default() };
        two.copy("ami-00000000000000001", "available", NOW - 2_000);
        two.copy("ami-00000000000000002", "available", NOW - 1_000);
        assert!(alone(&two, |http| Box::pin(async move { want(http, REGION, &creds(), FROM, NAME, NOW).await })).1.unwrap_err().starts_with("RequestLimitExceeded"));
        // A refusal while it is wanted is said too.
        let mut ec2 = Ec2 { clock_ms: NOW, refuse: Some(("CopyImage", "UnauthorizedOperation")), ..Default::default() };
        ec2.copy("ami-00000000000000001", "failed", NOW);
        assert!(alone(&ec2, |http| Box::pin(async move { want(http, REGION, &creds(), FROM, NAME, NOW).await })).1.unwrap_err().starts_with("UnauthorizedOperation"));
        assert_eq!(token(NAME, REGION, 0).len(), 64);
        assert!(token(NAME, REGION, NOW) == token(NAME, REGION, NOW + ASKED_AS_ONE_MS - 1) && token(NAME, REGION, NOW) != token(NAME, REGION, NOW + ASKED_AS_ONE_MS) && token(NAME, REGION, NOW) != token(NAME, "eu-west-3", NOW));
    }
}
