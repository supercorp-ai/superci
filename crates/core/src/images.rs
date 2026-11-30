//! The account's own copies of the image jobs run on, in regions its maker does not publish it in: made when a job
//! asks for one, kept from removal while jobs start from them, and removed once none has for a fortnight.
//!
//! Whoever acts at once (two control planes in an account, a control plane and a dashboard) shares nothing but EC2,
//! so EC2 decides between them. Three things of EC2's are gone by, each tried against AWS itself (30 November 2026):
//!
//! - CopyImage with a `ClientToken` makes one image however many ask at once, and gives each its id. (Two requests
//!   with the same name and another token make two images: a name keeps nothing apart.)
//! - A token whose image was removed gives that image's id for good, and copies nothing. So a token is good for
//!   ten minutes: those who ask within them ask as one, and what a token cannot make any more, the next one does.
//!   Two who ask on either side of the turn of ten minutes make two images, as a person who asks with no token does
//!   beside a control plane: of two of a name everyone keeps the first made, and removes the other.
//! - An image with deregistration protection cannot be removed, whoever asks: DeregisterImage is refused. So "remove
//!   it unless someone took it up meanwhile" is one request, which EC2 decides.
//! - An image removed while AWS still copies it leaves the snapshot it is copied into, which no image holds any
//!   more and the account pays for. So a copy is removed only once it is there: one still being made is left for
//!   the next look.
//!
//! What is read from EC2 may be a moment behind what was written. Nothing here is right only when it is not: a
//! reading from before a change leads to a request EC2 refuses, or to one more look.
use crate::aws::{self, ec2, xml_tag, Credentials, IMAGE_TAG};
use crate::io::{Http, Result};

/// The tag a copy has while it is let go of (see `upkeep`): when that was, in milliseconds.
pub const RELEASED: &str = "superci-released";

/// How long a copy no job started from is kept before it is let go of.
pub const IDLE_MS: u64 = 14 * 86_400_000;

/// How long a copy let go of stays before it is removed. Longer than what a control plane goes on starting machines
/// from an image it looked up (six hours) and what EC2 takes to say an image was started from (a day) together: by
/// then every start from it since shows, or took it up again.
pub const RELEASED_MS: u64 = 48 * 3_600_000;

/// How long everyone who wants a copy of an image in a region asks for it with one token (see `want`).
pub const ASKED_AS_ONE_MS: u64 = 600_000;

/// A copy as EC2 lists it: its state (`pending` while AWS copies, then `available`), the snapshots that hold it,
/// whether it is kept from removal, when it was let go of, and when a machine was last started from it (EC2 says
/// that up to a day late).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Copy { pub id: String, pub name: String, pub state: String, pub snapshots: Vec<String>, pub created_ms: u64, pub protected: bool, pub released_ms: Option<u64>, pub launched_ms: Option<u64> }

impl Copy {
    /// There, or on its way (not one AWS failed to make).
    pub fn live(&self) -> bool { ["pending", "available"].contains(&self.state.as_str()) }
    /// The kind of image it is, as its maker lists it (`ubuntu26-full-arm64`).
    pub fn kind(&self) -> &str { aws::image_flavor(self.name.strip_suffix(aws::build_of(&self.name)).unwrap_or(&self.name)) }
    /// No machine was started from it for `IDLE_MS`, nor is it newer than that.
    pub fn idle(&self, now_ms: u64) -> bool { self.created_ms + IDLE_MS <= now_ms && self.launched_ms.is_none_or(|at| at + IDLE_MS <= now_ms) }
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
        protected: xml_tag(chunk, "deregistrationProtection").is_some_and(|p| p.starts_with("enabled")),
        released_ms: chunk.split_once(&format!("<key>{RELEASED}</key>")).and_then(|(_, after)| xml_tag(after, "value")).and_then(|at| at.parse().ok()),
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
/// the copy keeps so that jobs find it as they find its maker's), kept from removal from the moment it is asked for.
/// With a `token`, EC2 makes one image of every request that carries it, and gives each that image; the image, or
/// none when another asked with this token from another region: EC2 refuses to say which image that made, and it
/// shows when it is listed. A token whose image was removed gives that image, which is not there.
pub async fn copy(http: &dyn Http, region: &str, creds: &Credentials, from: (&str, &str), name: &str, token: Option<&str>, now_ms: u64) -> Result<Option<String>> {
    let tags = |kind: &str| serde_json::json!({ "ResourceType": kind, "Tag": [{ "Key": IMAGE_TAG.0, "Value": IMAGE_TAG.1 }] });
    let mut asked = serde_json::json!({ "SourceRegion": from.0, "SourceImageId": from.1, "Name": name,
        "Description": format!("The image SuperCI's jobs run on, copied from {} ({})", from.0, from.1), "TagSpecification": [tags("image"), tags("snapshot")] });
    if let Some(token) = token { asked["ClientToken"] = token.into() }
    let id = match ec2(http, region, creds, "CopyImage", asked, now_ms).await {
        Ok(xml) => xml_tag(&xml, "imageId").map(str::to_string).ok_or("CopyImage without an imageId")?,
        Err(e) if e.starts_with("IdempotentParameterMismatch") => return Ok(None),
        Err(e) => return Err(e),
    };
    match ec2(http, region, creds, "EnableImageDeregistrationProtection", serde_json::json!({ "ImageId": id }), now_ms).await { Err(e) if !gone(&e) => Err(e), _ => Ok(Some(id)) }
}

/// Sees to it that a region has a copy of an image (see `copy`). Whoever calls this within the same ten minutes, for
/// the same image and region, gets the same image: they ask with one token (`token`).
pub async fn want(http: &dyn Http, region: &str, creds: &Credentials, from: (&str, &str), name: &str, now_ms: u64) -> Result<Wanted> {
    if let Some(copy) = settled(http, region, creds, name, now_ms).await? { return Ok(if copy.state == "available" { Wanted::There(copy) } else { Wanted::Coming(copy) }) }
    Ok(Wanted::Asked(copy(http, region, creds, from, name, Some(&token(name, region, now_ms)), now_ms).await?))
}

/// Takes a copy up: it is kept from removal, and no longer let go of. Before machines are started from it, each time
/// it is looked up (asked whatever EC2 last said of it: that may be from before it was let go of). An error that
/// says it is not there (see `removed`): it was removed first, and nothing may be started from it. `released`: it was
/// listed with the mark of one let go of, which is taken off (one missed here, `upkeep` takes off an image that is kept).
pub async fn take_up(http: &dyn Http, region: &str, creds: &Credentials, id: &str, released: bool, now_ms: u64) -> Result<()> {
    ec2(http, region, creds, "EnableImageDeregistrationProtection", serde_json::json!({ "ImageId": id }), now_ms).await?;
    if released { let _ = ec2(http, region, creds, "DeleteTags", serde_json::json!({ "ResourceId": [id], "Tag": [{ "Key": RELEASED }] }), now_ms).await; }
    Ok(())
}

/// Whether an error of `take_up`'s says the image is no longer there.
pub fn removed(e: &str) -> bool { gone(e) }

/// Removes a copy with the snapshots that hold it, kept from removal or not: asked for by a person, or of a second
/// copy of a name. Whether it is removed: one still being made is left (its snapshot would be left behind, see the
/// module's own words), to be removed at a look once it is there. One that is not there any more is removed. One
/// kept again between the two requests this takes (by whoever had just asked for it, or took it up) is let go of
/// once more, and twice: then EC2's refusal is said.
pub async fn remove(http: &dyn Http, region: &str, creds: &Credentials, copy: &Copy, now_ms: u64) -> Result<bool> {
    if copy.state == "pending" { return Ok(false) }
    let mut kept_again = 0;
    loop {
        match ec2(http, region, creds, "DisableImageDeregistrationProtection", serde_json::json!({ "ImageId": copy.id }), now_ms).await { Err(e) if !gone(&e) => return Err(e), _ => {} }
        match deregister(http, region, creds, &copy.id, now_ms).await {
            Err(e) if e.starts_with("OperationNotPermitted") && kept_again < 2 => kept_again += 1,
            Err(e) if !gone(&e) => return Err(e),
            _ => return Ok(true),
        }
    }
}

/// One request: the image and its snapshots. (Two requests left a snapshot behind, paid for and found by nothing,
/// when the second failed.)
async fn deregister(http: &dyn Http, region: &str, creds: &Credentials, id: &str, now_ms: u64) -> Result<()> {
    let xml = ec2(http, region, creds, "DeregisterImage", serde_json::json!({ "ImageId": id, "DeleteAssociatedSnapshots": true }), now_ms).await?;
    // (Each snapshot's own answer: one EC2 could not remove is said, with its id.)
    match xml.split("<snapshotId>").skip(1).find(|s| xml_tag(s, "returnCode").is_some_and(|code| code != "success")) {
        Some(left) => Err(format!("the image {id} is removed, its snapshot {} is not: {}", left.split('<').next().unwrap_or_default(), xml_tag(left, "returnCode").unwrap_or_default())),
        None => Ok(()),
    }
}

/// What `upkeep` did to a copy.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kept {
    /// Let go of: no machine was started from it for `IDLE_MS`. Removed `RELEASED_MS` on, unless one is.
    Released,
    /// Kept after all: a machine was started from it since, or a control plane looked it up.
    TakenUp,
    /// Removed: let go of `RELEASED_MS` ago, and still none started from it.
    Removed,
    /// Removed: a second copy of its name, or one AWS failed to make.
    Surplus,
}

/// Looks after a region's copies, as often as one likes and from as many places at once:
///
/// - a copy no machine was started from for `IDLE_MS` is let go of: marked with the time, then no longer kept from
///   removal. A control plane that looks it up from then on takes it up again (`take_up`) before it starts a machine;
/// - one let go of `RELEASED_MS` ago is removed if EC2 still knows of no start since, and is still not kept: that
///   last is EC2's to say, in the request that removes it. Else it is taken up again;
/// - of two copies of a name the first made is kept (the other goes once it is there), and one AWS failed to make goes.
///
/// So a copy is removed only when no machine was started from it for `IDLE_MS`, none in the `RELEASED_MS` since it
/// was let go of, and no control plane has looked it up since: whatever else happens meanwhile.
pub async fn upkeep(http: &dyn Http, region: &str, creds: &Credentials, now_ms: u64) -> Result<Vec<(String, Kept)>> {
    let all = copies(http, region, creds, now_ms).await?;
    let second = surplus(&all);
    let mut did = vec![];
    for c in &all {
        if !c.live() || second.iter().any(|s| s.id == c.id) { if remove(http, region, creds, c, now_ms).await? { did.push((c.id.clone(), Kept::Surplus)) } continue }
        if c.state != "available" { continue }
        match c.released_ms {
            Some(_) if c.protected => { ec2(http, region, creds, "DeleteTags", serde_json::json!({ "ResourceId": [c.id], "Tag": [{ "Key": RELEASED }] }), now_ms).await?; did.push((c.id.clone(), Kept::TakenUp)) }
            Some(at) if now_ms >= at + RELEASED_MS => {
                if !c.idle(now_ms) { take_up(http, region, creds, &c.id, true, now_ms).await?; did.push((c.id.clone(), Kept::TakenUp)); continue }
                match deregister(http, region, creds, &c.id, now_ms).await {
                    // (Taken up between this look and now: EC2 keeps it.)
                    Err(e) if e.starts_with("OperationNotPermitted") => did.push((c.id.clone(), Kept::TakenUp)),
                    Err(e) if !gone(&e) => return Err(e),
                    _ => did.push((c.id.clone(), Kept::Removed)),
                }
            }
            Some(_) => {}
            None if c.idle(now_ms) => {
                // (Marked first: an image no longer kept and not marked would be one never let go of.)
                ec2(http, region, creds, "CreateTags", serde_json::json!({ "ResourceId": [c.id], "Tag": [{ "Key": RELEASED, "Value": now_ms.to_string() }] }), now_ms).await?;
                ec2(http, region, creds, "DisableImageDeregistrationProtection", serde_json::json!({ "ImageId": c.id }), now_ms).await?;
                did.push((c.id.clone(), Kept::Released));
            }
            None => {}
        }
    }
    Ok(did)
}

/// The regions an image is looked for in to copy it from, in an order that is the same for whoever asks: the ones
/// nearest to where it goes, then the others SuperCI offers, those in its part of the world first (by the region's
/// first letters, as `aws::copy_source` takes them).
pub fn sources(to: &str) -> Vec<&'static str> {
    let part = to.split('-').next().unwrap_or_default();
    let (near, far): (Vec<&'static str>, Vec<&'static str>) = crate::page::REGIONS.iter().partition(|r| r.split('-').next() == Some(part));
    crate::page::nearby_regions(to).iter().copied().chain(near).chain(far).fold(vec![], |mut from, r| { if r != to && !from.contains(&r) { from.push(r) } from })
}

/// Where a region's copy of an image comes from: the first of `sources` its maker has it in, and the image there
/// (the one jobs boot there: the pinned build, see `aws::pick_image`). The copy takes that image's name.
pub async fn source(http: &dyn Http, creds: &Credentials, maker: &str, pattern: &str, pinned: Option<&str>, to: &str, now_ms: u64) -> Result<(&'static str, aws::Picked)> {
    let (mut regions, mut last) = (sources(to).into_iter(), format!("no image {maker}/{pattern} to copy into {to}"));
    loop {
        let Some(from) = regions.next() else { return Err(last) };
        match aws::image_picked(http, from, creds, &[maker], maker, pattern, pinned, now_ms).await {
            Ok(image) => return Ok((from, image)),
            Err(e) => last = e,
        }
    }
}

#[cfg(test)]
mod tests {
    //! Against EC2 as it answered when tried (see the module's own words): in memory, with every order in which the
    //! requests of two or three callers can reach it gone through, one after another.
    use super::*;
    use crate::io::{Request, Response};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::future::Future;
    use std::pin::Pin;

    const REGION: &str = "eu-south-2";
    const MAKER: &str = "135269210855";
    const NAME: &str = "runs-on-v2.2-ubuntu26-full-arm64-20261125104811";
    const PATTERN: &str = "runs-on-v2.2-ubuntu26-full-arm64-*";
    const FROM: (&str, &str) = ("eu-west-1", "ami-0219173947b5d1731");
    /// 30 November 2026, noon.
    const NOW: u64 = 1_796_040_000_000;

    fn creds() -> Credentials { Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: None, expires_at_ms: u64::MAX } }

    #[derive(Clone, Debug, PartialEq)]
    struct Image { id: String, name: String, state: String, created_ms: u64, protected: bool, tags: BTreeMap<String, String>, launched_ms: Option<u64> }

    /// EC2's images in the region copies go to, its maker's in the regions it publishes in, and the tokens it has
    /// taken (each with the image it made and what was asked with it), which it keeps when the image goes. `refuse`:
    /// an action it answers with an error of this code.
    #[derive(Clone, Default)]
    struct Ec2 { images: Vec<Image>, tokens: BTreeMap<String, (String, String)>, made: u32, started: Vec<String>, clock_ms: u64, refuse: Option<(&'static str, &'static str)> }

    impl Ec2 {
        fn copy(&mut self, id: &str, state: &str, created_ms: u64) -> &mut Image {
            self.images.push(Image { id: id.into(), name: NAME.into(), state: state.into(), created_ms, protected: false, tags: [(IMAGE_TAG.0.to_string(), IMAGE_TAG.1.to_string())].into(), launched_ms: None });
            self.images.last_mut().unwrap()
        }
        fn live(&self) -> Vec<&Image> { self.images.iter().filter(|i| i.name == NAME && ["pending", "available"].contains(&i.state.as_str())).collect() }
        fn image(&mut self, id: &str) -> Option<&mut Image> { self.images.iter_mut().find(|i| i.id == id) }

        fn answer(&mut self, r: &Request) -> Response {
            let asked: Vec<(String, String)> = url::form_urlencoded::parse(&r.body).into_owned().collect();
            let get = |k: &str| asked.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
            let ok = |xml: String| Response::new(200, "text/xml", format!("<Response>{xml}</Response>"));
            let refused = |code: &str| Response::new(400, "text/xml", format!("<Response><Errors><Error><Code>{code}</Code><Message>as EC2 says it</Message></Error></Errors></Response>"));
            let here = r.url.contains(&format!("ec2.{REGION}."));
            let id = get("ImageId");
            if let Some((_, code)) = self.refuse.filter(|(action, _)| get("Action") == *action) { return refused(code) }
            match get("Action").as_str() {
                // Its maker's, where it publishes: the one image, there.
                "DescribeImages" if !here => ok(if r.url.contains(&format!("ec2.{}.", FROM.0)) { format!("<item><imageId>{}</imageId><imageState>available</imageState><imageOwnerId>{MAKER}</imageOwnerId><creationDate>2026-11-25T10:55:00.000Z</creationDate><name>{NAME}</name><volumeSize>30</volumeSize></item>", FROM.1) } else { String::new() }),
                "DescribeImages" => {
                    let available_only = asked.iter().any(|(k, v)| k.ends_with(".Name") && v == "state");
                    let by_name = asked.iter().any(|(k, v)| k.ends_with(".Name") && v == "name");
                    ok(self.images.iter().filter(|i| !available_only || i.state == "available").filter(|i| !by_name || i.name == NAME).map(|i| format!(
                        "<item><imageId>{}</imageId><imageState>{}</imageState><imageOwnerId>111111111111</imageOwnerId><creationDate>{}</creationDate><name>{}</name><blockDeviceMapping><item><ebs><snapshotId>snap-0{}</snapshotId><volumeSize>30</volumeSize></ebs></item></blockDeviceMapping><tagSet>{}</tagSet>{}<deregistrationProtection>{}</deregistrationProtection></item>",
                        i.id, i.state, aws::amz_iso(i.created_ms), i.name, &i.id[5..], i.tags.iter().map(|(k, v)| format!("<item><key>{k}</key><value>{v}</value></item>")).collect::<String>(),
                        i.launched_ms.map(|at| format!("<lastLaunchedTime>{}</lastLaunchedTime>", aws::amz_iso(at))).unwrap_or_default(), if i.protected { "enabled-without-cooldown" } else { "disabled" })).collect())
                }
                "CopyImage" => {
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
                            self.tokens.insert(token, (id.clone(), with));
                            id
                        }
                    };
                    ok(format!("<imageId>{made}</imageId>"))
                }
                "EnableImageDeregistrationProtection" | "DisableImageDeregistrationProtection" => match self.image(&id) {
                    Some(i) => { i.protected = get("Action").starts_with("Enable"); ok(format!("<return>{}</return>", if i.protected { "enabled-without-cooldown" } else { "disabled" })) }
                    None => refused("InvalidAMIID.NotFound"),
                },
                "DeregisterImage" => match self.image(&id).map(|i| (i.protected, i.state == "pending")) {
                    None => refused("InvalidAMIID.Unavailable"),
                    Some((true, _)) => refused("OperationNotPermitted"),
                    // (EC2 removes it, and leaves the snapshot it was being copied into.)
                    Some((false, true)) => panic!("an image still being made is removed: its snapshot is left behind"),
                    Some((false, false)) => { assert_eq!(get("DeleteAssociatedSnapshots"), "true"); self.images.retain(|i| i.id != id); ok(format!("<return>true</return><deleteSnapshotResultSet><item><snapshotId>snap-0{}</snapshotId><returnCode>success</returnCode></item></deleteSnapshotResultSet>", &id[5..])) }
                },
                tags @ ("CreateTags" | "DeleteTags") => match self.image(&get("ResourceId.1")) {
                    Some(i) => { if tags == "CreateTags" { i.tags.insert(get("Tag.1.Key"), get("Tag.1.Value")); } else { i.tags.remove(&get("Tag.1.Key")); } ok("<return>true</return>".into()) }
                    None => refused("InvalidAMIID.NotFound"),
                },
                // A machine started from an image: only from one that is there.
                "RunInstances" => match self.image(&id).filter(|i| i.state == "available") {
                    Some(_) => { self.started.push(id); ok("<instanceId>i-1</instanceId>".into()) }
                    None => refused("InvalidAMIID.NotFound"),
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
            // (One that asks nothing more is over without a turn.)
            for i in 0..askers { if got[i].is_none() { if let std::task::Poll::Ready(t) = doing[i].as_mut().poll(&mut ask) { got[i] = Some(t) } } }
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
            assert!(live[0].protected && live[0].tags.get(IMAGE_TAG.0).map(String::as_str) == Some(IMAGE_TAG.1));
            assert!(got.iter().all(|w| of(w) == live[0].id), "{got:?}");
        });
        assert!(orders > 500, "{orders}");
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
        assert!(orders > 10, "{orders}");
    }

    /// Two who ask on either side of the turn of ten minutes, and one who asks with no token beside one who asks with
    /// one (a person, beside a control plane): two images may be made. Whoever looks again keeps the first made, and
    /// removes the other once AWS has made it, not before.
    #[test]
    fn copies_asked_for_with_two_tokens_or_with_none_end_as_the_first_made() {
        let begun = Ec2 { clock_ms: NOW, ..Default::default() };
        let turn = NOW + ASKED_AS_ONE_MS;
        let two = Cell::new(0);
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

    /// Two who ask with one token and another source each (one of them could not read the nearest region): the
    /// second's request is refused as not the first's, and it finds the first's image listed.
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
    /// once do not each remove the other's.
    #[test]
    fn of_two_copies_of_a_name_everyone_keeps_the_first_made() {
        let mut begun = Ec2 { clock_ms: NOW, ..Default::default() };
        begun.copy("ami-00000000000000002", "available", NOW - 1_000);
        begun.copy("ami-00000000000000001", "pending", NOW - 1_000).protected = true;
        begun.copy("ami-00000000000000003", "available", NOW - 500).protected = true;
        every_order(&begun, 2, &|_, ec2| Box::pin(async move { want(ec2, REGION, &creds(), FROM, NAME, NOW).await }), &|ec2, got| {
            assert_eq!(ec2.live().iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["ami-00000000000000001"], "{got:?}");
            assert!(got.iter().all(|w| matches!(w, Ok(Wanted::Coming(c)) if c.id == "ami-00000000000000001")), "{got:?}");
        });
        // The same by `upkeep`, which also removes one AWS failed to make.
        begun.copy("ami-00000000000000004", "failed", NOW - 400);
        every_order(&begun, 2, &|_, ec2| Box::pin(async move { upkeep(ec2, REGION, &creds(), NOW).await }), &|ec2, got| {
            assert_eq!(ec2.images.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["ami-00000000000000001"], "{got:?}");
        });
    }

    /// What a control plane does with an image it looks up for a job: takes it up, then starts a machine from it.
    /// What came of it: nothing found, the image gone before it was taken up, or a machine started (or not).
    async fn started(ec2: &dyn Http) -> &'static str {
        let Ok(image) = aws::image_picked(ec2, REGION, &creds(), &[MAKER, "self"], MAKER, PATTERN, None, NOW).await else { return "none there" };
        match take_up(ec2, REGION, &creds(), &image.id, image.released, NOW).await { Err(e) if removed(&e) => return "gone", taken => taken.unwrap() }
        match aws::ec2(ec2, REGION, &creds(), "RunInstances", serde_json::json!({ "ImageId": image.id }), NOW).await { Ok(_) => "started", Err(_) => "not there to start from" }
    }

    /// A copy let go of two days ago, removed by one while another looks it up for a job: either it is taken up
    /// first and stays (the removal is refused by EC2), or it is removed first and nothing is started from it. A
    /// machine is never asked for from an image that is gone.
    #[test]
    fn a_copy_being_removed_while_a_job_looks_it_up_is_kept_or_gone_before_anything_starts_from_it() {
        let mut begun = Ec2 { clock_ms: NOW, ..Default::default() };
        begun.copy("ami-00000000000000001", "available", NOW - IDLE_MS - RELEASED_MS).tags.insert(RELEASED.into(), (NOW - RELEASED_MS).to_string());
        let ends = RefCell::new(std::collections::BTreeSet::new());
        every_order(&begun, 2, &|i, ec2| Box::pin(async move { if i == 0 { started(ec2).await.to_string() } else { format!("{:?}", upkeep(ec2, REGION, &creds(), NOW).await.unwrap()) } }), &|ec2, got| {
            let there = ec2.images.first();
            match got[0].as_str() {
                // (Kept: taken up before the removal, which EC2 then refused, or let go of anew by a look after it was
                // taken up, which starts its two days again.)
                "started" => assert!(there.is_some() && !got[1].contains("Removed"), "{got:?}"),
                "gone" | "none there" => assert!(there.is_none() && got[1].contains("Removed"), "{got:?}"),
                other => panic!("{other}: {got:?}"),
            }
            ends.borrow_mut().insert(got[0].clone());
        });
        assert_eq!(ends.into_inner().into_iter().collect::<Vec<_>>(), ["gone", "none there", "started"]);
    }

    /// A copy no machine was started from for a fortnight, let go of while a job looks it up, or while a control
    /// plane starts a machine from it that looked it up hours ago: two days on, EC2 knows of the start (it says them
    /// up to a day late), or the copy was taken up, and it is kept.
    #[test]
    fn a_copy_let_go_of_while_machines_start_from_it_is_kept_two_days_on() {
        let mut begun = Ec2 { clock_ms: NOW, ..Default::default() };
        begun.copy("ami-00000000000000001", "available", NOW - IDLE_MS).protected = true;
        for looked_up_before in [false, true] {
            every_order(&begun, 2, &|i, ec2| Box::pin(async move {
                if i == 1 { return format!("{:?}", upkeep(ec2, REGION, &creds(), NOW).await.unwrap()) }
                if !looked_up_before { return started(ec2).await.to_string() }
                aws::ec2(ec2, REGION, &creds(), "RunInstances", serde_json::json!({ "ImageId": "ami-00000000000000001" }), NOW).await.map(|_| "started").unwrap().to_string()
            }), &|ec2, got| {
                assert_eq!(got[0], "started", "{got:?}");
                // Two days on, as EC2 then says it: the start shows.
                let mut later = ec2.clone();
                later.images[0].launched_ms = Some(NOW);
                let (later, did) = alone(&later, |ec2| Box::pin(async move { upkeep(ec2, REGION, &creds(), NOW + RELEASED_MS).await.unwrap() }));
                assert!(later.images.len() == 1 && !did.iter().any(|(_, d)| matches!(d, Kept::Removed | Kept::Surplus)), "{got:?} then {did:?}");
                // And another two days on it is still there, kept from removal.
                let (later, _) = alone(&later, |ec2| Box::pin(async move { upkeep(ec2, REGION, &creds(), NOW + 2 * RELEASED_MS).await.unwrap() }));
                assert!(later.images.len() == 1 && !later.images[0].tags.contains_key(RELEASED), "{got:?}");
            });
        }
    }

    /// Two control planes looking after the same copy at once, at each step of its end: let go of once (and again
    /// by the next look, when one took the other's mark for a copy taken up), removed once, and neither is told of
    /// an error.
    #[test]
    fn a_copy_looked_after_by_two_at_once_is_let_go_of_and_removed_once() {
        let mut begun = Ec2 { clock_ms: NOW, ..Default::default() };
        begun.copy("ami-00000000000000001", "available", NOW - IDLE_MS).protected = true;
        every_order(&begun, 2, &|_, ec2| Box::pin(async move { upkeep(ec2, REGION, &creds(), NOW).await }), &|ec2, got| {
            assert!(got.iter().all(Result::is_ok) && ec2.images.len() == 1, "{got:?}");
            let (next, _) = alone(ec2, |ec2| Box::pin(async move { upkeep(ec2, REGION, &creds(), NOW + 60_000).await.unwrap() }));
            assert!(!next.images[0].protected && next.images[0].tags.contains_key(RELEASED), "{got:?}");
            // Two days after it was let go of, by both at once: gone, with its snapshots.
            let at = next.images[0].tags[RELEASED].parse::<u64>().unwrap() + RELEASED_MS;
            every_order(&next, 2, &|_, ec2| Box::pin(async move { upkeep(ec2, REGION, &creds(), at).await }), &|ec2, got| {
                assert!(ec2.images.is_empty() && got.iter().all(|did| matches!(did.as_deref(), Ok([(_, Kept::Removed)]) | Ok([]))), "{got:?}");
            });
        });
    }

    /// A job that wants a copy at the moment it is removed for not having been used: it finds the copy and takes it
    /// up, or finds it gone and asks for it again (with the next ten minutes' token, where its own gives the one gone).
    /// One copy is there in the end, the one the job was told of.
    #[test]
    fn a_copy_wanted_while_it_is_removed_is_kept_or_made_again() {
        let made = alone(&Ec2 { clock_ms: NOW - IDLE_MS - RELEASED_MS, ..Default::default() }, |ec2| Box::pin(async move { want(ec2, REGION, &creds(), FROM, NAME, NOW - IDLE_MS - RELEASED_MS).await })).0;
        let mut begun = made;
        begun.clock_ms = NOW;
        let was = begun.images[0].id.clone();
        (begun.images[0].state, begun.images[0].protected) = ("available".into(), false);
        begun.images[0].tags.insert(RELEASED.into(), (NOW - RELEASED_MS).to_string());
        every_order(&begun, 2, &|i, ec2| Box::pin(async move {
            if i == 1 { upkeep(ec2, REGION, &creds(), NOW).await.unwrap(); return String::new() }
            for look in 0..4u64 {
                match want(ec2, REGION, &creds(), FROM, NAME, NOW + look * ASKED_AS_ONE_MS).await.unwrap() {
                    Wanted::There(c) => match take_up(ec2, REGION, &creds(), &c.id, c.released_ms.is_some(), NOW).await { Err(e) if removed(&e) => continue, taken => { taken.unwrap(); return c.id } },
                    Wanted::Coming(c) => return c.id,
                    Wanted::Asked(_) => {}
                }
            }
            panic!("not there after four looks")
        }), &|ec2, got| {
            let live = ec2.live();
            assert!(live.len() == 1 && live[0].id == got[0], "{got:?} {:?}", ec2.images);
            assert!(live[0].id == was || live[0].state == "pending", "{:?}", ec2.images);
        });
    }

    /// A copy's days, with no one else about: left alone while machines start from it, let go of a fortnight after
    /// the last, and removed two days later.
    #[test]
    fn a_copy_no_machine_starts_from_is_let_go_of_after_a_fortnight_and_removed_two_days_later() {
        let mut ec2 = Ec2 { clock_ms: NOW, ..Default::default() };
        ec2.copy("ami-00000000000000001", "available", NOW - 3 * IDLE_MS).protected = true;
        ec2.images[0].launched_ms = Some(NOW - IDLE_MS + 1_000);
        ec2.copy("ami-00000000000000002", "pending", NOW - 3 * IDLE_MS).name = "runs-on-v2.2-ubuntu24-full-x64-20261125104805".into();
        let at = |ec2: &Ec2, now: u64| alone(ec2, |http| Box::pin(async move { upkeep(http, REGION, &creds(), now).await.unwrap() }));
        // Started from within the fortnight, and one still being made: nothing done.
        let (ec2, did) = at(&ec2, NOW);
        assert!(did.is_empty() && ec2.images[0].protected);
        let (ec2, did) = at(&ec2, NOW + 1_000);
        assert_eq!(did, [("ami-00000000000000001".to_string(), Kept::Released)]);
        assert!(!ec2.images[0].protected && ec2.images[0].tags[RELEASED] == (NOW + 1_000).to_string());
        // Until two days have passed it stays; then it goes.
        let (ec2, did) = at(&ec2, NOW + RELEASED_MS);
        assert!(did.is_empty() && ec2.images.len() == 2);
        let (ec2, did) = at(&ec2, NOW + 1_000 + RELEASED_MS);
        assert_eq!((did, ec2.images.len()), (vec![("ami-00000000000000001".to_string(), Kept::Removed)], 1));
        // As `copies` reads them: the one left, its kind by its name.
        let (_, left) = alone(&ec2, |http| Box::pin(async move { copies(http, REGION, &creds(), NOW).await.unwrap() }));
        assert_eq!((left.len(), left[0].kind(), left[0].live(), left[0].snapshots.as_slice(), left[0].created_ms), (1, "ubuntu24-full-x64", true, &["snap-00000000000000002".to_string()][..], NOW - 3 * IDLE_MS));
    }

    /// A copy made yesterday stays, never started from as it is. One AWS failed to make is not one that is there: it
    /// is made again, and the failed one goes at the next look. What EC2 refuses of a removal for a reason of its own
    /// is said, and nothing taken for done.
    #[test]
    fn a_new_copy_stays_a_failed_one_goes_and_a_removal_ec2_refuses_is_said() {
        let looked = |ec2: &Ec2| alone(ec2, |http| Box::pin(async move { upkeep(http, REGION, &creds(), NOW).await }));
        let mut ec2 = Ec2 { clock_ms: NOW, ..Default::default() };
        ec2.copy("ami-00000000000000001", "available", NOW - 86_400_000).protected = true;
        let (ec2, did) = looked(&ec2);
        assert!(did.unwrap().is_empty() && ec2.images[0].protected);

        let mut ec2 = Ec2 { clock_ms: NOW, ..Default::default() };
        ec2.copy("ami-00000000000000009", "failed", NOW - 60_000);
        let (ec2, got) = alone(&ec2, |http| Box::pin(async move { want(http, REGION, &creds(), FROM, NAME, NOW).await.unwrap() }));
        assert!(matches!(got, Wanted::Asked(Some(_))) && ec2.live().len() == 1 && ec2.images.len() == 2, "{got:?}");
        let (ec2, did) = looked(&ec2);
        assert_eq!((did.unwrap(), ec2.images.len(), ec2.live().len()), (vec![("ami-00000000000000009".to_string(), Kept::Surplus)], 1, 1));

        let mut ec2 = Ec2 { clock_ms: NOW, refuse: Some(("DeregisterImage", "RequestLimitExceeded")), ..Default::default() };
        ec2.copy("ami-00000000000000001", "available", NOW - 3 * IDLE_MS).tags.insert(RELEASED.into(), (NOW - RELEASED_MS).to_string());
        let (ec2, did) = looked(&ec2);
        assert!(did.unwrap_err().starts_with("RequestLimitExceeded") && ec2.images.len() == 1);
        // So is each other step of looking after one: a copy AWS failed to make that it will not remove, a mark it
        // will not take off one that is kept, and one started from since it was let go of that it will not keep.
        let refused = |action: &'static str, state: &str, protected: bool, launched: Option<u64>| {
            let mut ec2 = Ec2 { clock_ms: NOW, refuse: Some((action, "RequestLimitExceeded")), ..Default::default() };
            let copy = ec2.copy("ami-00000000000000001", state, NOW - 3 * IDLE_MS);
            (copy.protected, copy.launched_ms) = (protected, launched);
            copy.tags.insert(RELEASED.into(), (NOW - RELEASED_MS).to_string());
            looked(&ec2).1.unwrap_err()
        };
        for (action, state, protected, launched) in [("DisableImageDeregistrationProtection", "failed", false, None), ("DeleteTags", "available", true, None), ("EnableImageDeregistrationProtection", "available", false, Some(NOW - 1_000))] {
            assert!(refused(action, state, protected, launched).starts_with("RequestLimitExceeded"), "{action}");
        }
        // And of two copies of a name, the second it will not remove: said to whoever wants the image.
        let mut ec2 = Ec2 { clock_ms: NOW, refuse: Some(("DisableImageDeregistrationProtection", "RequestLimitExceeded")), ..Default::default() };
        ec2.copy("ami-00000000000000001", "pending", NOW - 2_000);
        ec2.copy("ami-00000000000000002", "available", NOW - 1_000);
        let (ec2, got) = alone(&ec2, |http| Box::pin(async move { want(http, REGION, &creds(), FROM, NAME, NOW).await }));
        assert!(got.unwrap_err().starts_with("RequestLimitExceeded") && ec2.images.len() == 2);
        // One EC2 goes on keeping, however often it is let go of: its refusal, after three tries.
        let mut ec2 = Ec2 { clock_ms: NOW, refuse: Some(("DeregisterImage", "OperationNotPermitted")), ..Default::default() };
        ec2.copy("ami-00000000000000001", "available", NOW - 2_000);
        let (ec2, (listed, got)) = alone(&ec2, |http| Box::pin(async move { let all = copies(http, REGION, &creds(), NOW).await.unwrap(); let got = remove(http, REGION, &creds(), &all[0], NOW).await; (all, got) }));
        assert!(got.unwrap_err().starts_with("OperationNotPermitted") && ec2.images.len() == 1);
        // One still being made is left, by whoever looks: a second of its name, and one a person wants removed.
        let mut ec2 = Ec2 { clock_ms: NOW, ..Default::default() };
        ec2.copy("ami-00000000000000001", "available", NOW - 2_000);
        ec2.copy("ami-00000000000000002", "pending", NOW - 1_000);
        let (ec2, (wanted, kept, removed)) = alone(&ec2, |http| Box::pin(async move {
            let wanted = want(http, REGION, &creds(), FROM, NAME, NOW).await.unwrap();
            let kept = upkeep(http, REGION, &creds(), NOW).await.unwrap();
            let all = copies(http, REGION, &creds(), NOW).await.unwrap();
            (wanted, kept, (remove(http, REGION, &creds(), &all[1], NOW).await.unwrap(), remove(http, REGION, &creds(), &listed[0], NOW).await.unwrap()))
        }));
        assert!(matches!(wanted, Wanted::There(c) if c.id == "ami-00000000000000001") && kept.is_empty() && removed == (false, true), "{kept:?} {removed:?}");
        assert_eq!(ec2.images.iter().map(|i| (i.id.as_str(), i.state.as_str())).collect::<Vec<_>>(), [("ami-00000000000000002", "pending")]);
    }

    /// Where a copy comes from: the nearest region its maker has the image in, asked in an order of the regions that
    /// is the same for everyone, with the name it has there.
    #[test]
    fn a_copy_comes_from_the_nearest_region_its_maker_publishes_in() {
        assert_eq!((&sources("eu-north-1")[..3], &sources("eu-south-2")[..3]), (&["eu-central-1", "eu-west-1", "eu-west-2"][..], &["eu-west-1", "eu-west-2", "eu-central-1"][..]));
        assert!(!sources("us-east-1").contains(&"us-east-1") && sources("mars-1").len() == crate::page::REGIONS.len());
        let (_, from) = alone(&Ec2::default(), |ec2| Box::pin(async move { source(ec2, &creds(), MAKER, PATTERN, None, REGION, NOW).await.unwrap() }));
        assert_eq!((from.0, from.1.id.as_str(), from.1.name.as_str(), from.1.own, from.1.released), (FROM.0, FROM.1, NAME, false, false));
        assert_eq!(token(NAME, REGION, 0).len(), 64);
        assert!(token(NAME, REGION, NOW) == token(NAME, REGION, NOW + ASKED_AS_ONE_MS - 1) && token(NAME, REGION, NOW) != token(NAME, REGION, NOW + ASKED_AS_ONE_MS) && token(NAME, REGION, NOW) != token(NAME, "eu-west-3", NOW));
    }
}
