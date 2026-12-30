//! What SuperCI asks of each cloud and code host, one entry per permission: what it allows, why, and the version
//! that first asked for it. The AWS role's policy is made from this list, and the dashboard compares what an account
//! actually has with it, so a version that needs more says what, and why, before it is allowed.
//!
//! Permissions are only ever added. A feature that uses a new one works without it (it falls back, and the control
//! plane reports it as denied) until the permission is given.
use serde_json::{json, Value};

use crate::aws;

/// One permission: its id (an AWS statement's Sid, a GitHub permission's name, a GitLab scope), what it allows, why
/// SuperCI needs it, the version that first asked for it, and whether it changes anything (else it only reads).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Need { pub id: &'static str, pub what: &'static str, pub why: &'static str, pub since: &'static str, pub writes: bool }

/// The AWS role a control plane uses for its machines (`superci-plane-<id>`, policy `runner-machines`).
pub const AWS_RUNNER: &[Need] = &[
    Need { id: "LaunchOnlyTaggedMachines", what: "Start machines, each tagged as this control plane's", why: "Each job runs on a machine of its own.", since: "0.1.0", writes: true },
    Need { id: "WhatAMachineIsMadeOf", what: "Use images, disks, network interfaces, security groups and subnets for them", why: "A machine is started from these.", since: "0.1.0", writes: true },
    Need { id: "TagOnLaunch", what: "Tag machines as they start", why: "Only machines tagged as this control plane's can be stopped by it.", since: "0.1.0", writes: true },
    Need { id: "StopOnlyItsOwnMachines", what: "Stop machines tagged as this control plane's", why: "A job's machine ends when the job ends or gets stuck.", since: "0.1.0", writes: true },
    Need { id: "Read", what: "Read images, machines, machine types, spot prices and regions", why: "To choose a machine and see how it is doing.", since: "0.1.0", writes: false },
    Need { id: "Prices", what: "Read AWS's price list", why: "To price on-demand machines and disks at what AWS bills.", since: "0.9.12", writes: false },
    Need { id: "MachineTraffic", what: "Read machines' network counts (CloudWatch)", why: "To add what each machine sent to its cost.", since: "0.9.13", writes: false },
    Need { id: "ReadNetwork", what: "Read its own network (VPC, subnets, security group)", why: "Machines start in a network of their own that lets nothing in.", since: "0.9.21", writes: false },
    Need { id: "SpotServiceRole", what: "Create AWS's spot service role, once", why: "AWS needs it before an account's first spot machine.", since: "0.1.0", writes: true },
    Need { id: "AskSpotPoolsAtOnce", what: "Ask for one spot machine from any of several machine types and zones in one request", why: "When the first choice has no spot machine, the others are asked at once, not one by one (seconds sooner, and AWS picks where a machine is least likely to be taken back).", since: "0.17.0", writes: true },
    Need { id: "MakeLaunchTemplates", what: "Make launch templates, each tagged as this control plane's", why: "AWS takes such a request's machine from a launch template: one is made for the job and removed again.", since: "0.17.0", writes: true },
    Need { id: "UseItsOwnLaunchTemplates", what: "Start machines from, and remove, launch templates tagged as this control plane's", why: "The same: only its own templates, each used once.", since: "0.17.0", writes: true },
    Need { id: "TagLaunchTemplates", what: "Tag launch templates as they are made", why: "Only templates tagged as this control plane's can be used or removed by it.", since: "0.17.0", writes: true },
    Need { id: "CacheBucket", what: "Read, write and remove what is in its own cache buckets (superci-plane-<id>-<region>)", why: "Jobs' caches are kept in your account, in the region their machines run in: it signs a job's links to what it may read and write, and removes what is old.", since: "0.18.0", writes: true },
];

/// How each of `AWS_RUNNER`'s permissions is written as an IAM statement (its action, resource and condition), in the
/// same order: `arn` makes an EC2 resource's ARN in the account.
type Statement = fn(arn: &dyn Fn(&str) -> String, plane_id: &str) -> (Value, Value, Option<Value>);
const AWS_STATEMENTS: [(&str, Statement); AWS_RUNNER.len()] = [
    ("LaunchOnlyTaggedMachines", |arn, plane_id| ("ec2:RunInstances".into(), arn("instance/*").into(), Some(json!({ "StringEquals": { "aws:RequestTag/superci-plane": plane_id } })))),
    ("WhatAMachineIsMadeOf", |arn, _| ("ec2:RunInstances".into(), json!(["arn:aws:ec2:*::image/*", arn("volume/*"), arn("network-interface/*"), arn("security-group/*"), arn("subnet/*"), arn("spot-instances-request/*")]), None)),
    ("TagOnLaunch", |arn, _| ("ec2:CreateTags".into(), arn("*/*").into(), Some(json!({ "StringEquals": { "ec2:CreateAction": "RunInstances" } })))),
    ("StopOnlyItsOwnMachines", |arn, plane_id| ("ec2:TerminateInstances".into(), arn("instance/*").into(), Some(json!({ "StringEquals": { "aws:ResourceTag/superci-plane": plane_id } })))),
    ("Read", |_, _| (json!(["ec2:DescribeImages", "ec2:DescribeInstances", "ec2:DescribeInstanceTypeOfferings", "ec2:DescribeSpotPriceHistory", "ec2:DescribeRegions"]), "*".into(), None)),
    ("Prices", |_, _| ("pricing:GetProducts".into(), "*".into(), None)),
    ("MachineTraffic", |_, _| ("cloudwatch:GetMetricStatistics".into(), "*".into(), None)),
    ("ReadNetwork", |_, _| (json!(["ec2:DescribeVpcs", "ec2:DescribeSubnets", "ec2:DescribeSecurityGroups"]), "*".into(), None)),
    ("SpotServiceRole", |_, _| ("iam:CreateServiceLinkedRole".into(), "*".into(), Some(json!({ "StringEquals": { "iam:AWSServiceName": "spot.amazonaws.com" } })))),
    // (A fleet starts nothing by itself: its machine is started with the permissions above, tagged as they ask.)
    ("AskSpotPoolsAtOnce", |_, _| ("ec2:CreateFleet".into(), "*".into(), None)),
    ("MakeLaunchTemplates", |arn, plane_id| ("ec2:CreateLaunchTemplate".into(), arn("launch-template/*").into(), Some(json!({ "StringEquals": { "aws:RequestTag/superci-plane": plane_id } })))),
    ("UseItsOwnLaunchTemplates", |arn, plane_id| (json!(["ec2:RunInstances", "ec2:DeleteLaunchTemplate"]), arn("launch-template/*").into(), Some(json!({ "StringEquals": { "aws:ResourceTag/superci-plane": plane_id } })))),
    ("TagLaunchTemplates", |arn, _| ("ec2:CreateTags".into(), arn("*/*").into(), Some(json!({ "StringEquals": { "ec2:CreateAction": ["CreateLaunchTemplate", "CreateFleet"] } })))),
    // Objects only, in its own buckets (a bucket is made and removed by the dashboard, with your sign-in).
    ("CacheBucket", |_, plane_id| (json!(["s3:GetObject", "s3:PutObject", "s3:DeleteObject"]), format!("arn:aws:s3:::superci-plane-{plane_id}-*/*").into(), None)),
];

/// One of `AWS_RUNNER`'s statements, for this account and control plane.
fn aws_statement((id, made): &(&str, Statement), account_id: &str, plane_id: &str) -> Value {
    let arn = |r: &str| format!("arn:aws:ec2:*:{account_id}:{r}");
    let (action, resource, condition) = made(&arn, plane_id);
    let mut s = json!({ "Sid": id, "Effect": "Allow", "Action": action, "Resource": resource });
    if let Some(c) = condition { s["Condition"] = c }
    s
}

/// The runner role's policy: launch and stop machines tagged with this control plane, and read what that needs.
pub fn aws_runner_policy(account_id: &str, plane_id: &str) -> Value {
    json!({ "Version": "2012-10-17", "Statement": AWS_STATEMENTS.iter().map(|s| aws_statement(s, account_id, plane_id)).collect::<Vec<_>>() })
}

/// What a runner role's policy (as IAM gives it back; None: the role has none) lacks or has otherwise than this version
/// asks: those entries, oldest first.
pub fn aws_runner_missing(have: Option<&Value>, account_id: &str, plane_id: &str) -> Vec<&'static Need> {
    let statements: Vec<&Value> = have.and_then(|p| p["Statement"].as_array()).map(|s| s.iter().collect()).unwrap_or_default();
    AWS_RUNNER.iter().zip(&AWS_STATEMENTS).filter(|(n, made)| {
        let want = aws_statement(made, account_id, plane_id);
        !statements.iter().any(|s| s["Sid"] == n.id && same_statement(s, &want))
    }).map(|(n, _)| n).collect()
}

fn policy(statements: Value) -> Value { json!({ "Version": "2012-10-17", "Statement": statements }) }
fn trusts(service: &str) -> Value { policy(json!([{ "Effect": "Allow", "Principal": { "Service": service }, "Action": "sts:AssumeRole" }])) }

/// The rule AWS puts on the runner role at the limit of a budget: no new machine, by any way of asking for one. But
/// for the one small kind that takes a refused job at GitHub and fails it with the reason (`aws::SAYS_WHY_TYPES`):
/// without it a refused job would wait at GitHub for a runner that never comes, saying nothing.
pub fn aws_stop_policy() -> Value {
    policy(json!([
        { "Sid": "NoNewMachinesButTheOneThatSaysWhy", "Effect": "Deny", "Action": "ec2:RunInstances", "Resource": "arn:aws:ec2:*:*:instance/*", "Condition": { "StringNotEquals": { "ec2:InstanceType": aws::SAYS_WHY_TYPES } } },
        { "Sid": "NoOtherWayToStartOne", "Effect": "Deny", "Action": ["ec2:CreateFleet", "ec2:RequestSpotInstances", "ec2:RequestSpotFleet"], "Resource": "*" },
    ]))
}

/// Who may use the role that rule is put on with: only AWS Budgets, for this account's budget.
pub fn aws_budget_trust(account_id: &str, plane_id: &str) -> Value {
    let mut trust = trusts("budgets.amazonaws.com");
    trust["Statement"][0]["Condition"] = json!({ "StringEquals": { "aws:SourceAccount": account_id }, "ArnLike": { "aws:SourceArn": format!("arn:aws:budgets::{account_id}:budget/{}", aws::budget_name(plane_id)) } });
    trust
}

/// What that role may do: put that one rule on that one role, and take it off.
pub fn aws_budget_policy(account_id: &str, plane_id: &str) -> Value {
    policy(json!([{ "Effect": "Allow", "Action": ["iam:AttachRolePolicy", "iam:DetachRolePolicy"], "Resource": format!("arn:aws:iam::{account_id}:role/superci-plane-{plane_id}"),
        "Condition": { "ArnEquals": { "iam:PolicyARN": format!("arn:aws:iam::{account_id}:policy/{}", aws::stop_policy_name(plane_id)) } } }]))
}

/// Who may use the role of the layer store's converter: only its function.
pub fn aws_converter_trust() -> Value { trusts("lambda.amazonaws.com") }

/// What the converter may do: the layer store's part of this control plane's buckets, and its own logs.
pub fn aws_converter_policy(account_id: &str, region: &str, plane_id: &str) -> Value {
    policy(json!([
        { "Sid": "LayerStore", "Effect": "Allow", "Action": ["s3:GetObject", "s3:PutObject", "s3:DeleteObject", "s3:AbortMultipartUpload"], "Resource": format!("arn:aws:s3:::superci-plane-{plane_id}-*/layers/*") },
        { "Sid": "Logs", "Effect": "Allow", "Action": ["logs:CreateLogGroup", "logs:CreateLogStream", "logs:PutLogEvents"], "Resource": format!("arn:aws:logs:{region}:{account_id}:log-group:/aws/lambda/{}:*", aws::converter_name(plane_id)) },
    ]))
}

/// Not a permission but made with them, by the dashboard with the account's sign-in (the role cannot make networks):
/// the control plane's own network in each region its machines use (`aws::make_network`).
pub const AWS_NETWORK: Need = Need { id: "OwnNetwork", what: "A network of its own in each region its machines use", why: "Nothing can reach a job's machine, and a job cannot reach your other machines in AWS's default network.", since: "0.9.21", writes: true };

/// Two IAM statements alike, with a list of one and the one itself counted the same (IAM may give either back).
fn same_statement(a: &Value, b: &Value) -> bool {
    let norm = |v: &Value| -> Value {
        ["Action", "Resource"].iter().fold(v.clone(), |mut v, k| {
            if let Some(one) = v[*k].as_array().filter(|l| l.len() == 1).map(|l| l[0].clone()) { v[*k] = one }
            v
        })
    };
    norm(a) == norm(b)
}

/// The GitHub App's permissions (name, level), by owner kind: an organization's runners register in its runner groups;
/// a personal account's in each repository, which needs administration.
pub fn github(org: bool) -> Vec<(&'static str, &'static str, Need)> {
    let runners = if org {
        ("organization_self_hosted_runners", "write", Need { id: "organization_self_hosted_runners", what: "Self-hosted runners (write)", why: "Each job's runner is registered for it, then removed.", since: "0.1.0", writes: true })
    } else {
        ("administration", "write", Need { id: "administration", what: "Administration (write)", why: "GitHub registers a personal account's runners per repository, which needs it.", since: "0.1.0", writes: true })
    };
    vec![
        runners,
        ("actions", "write", Need { id: "actions", what: "Actions (write)", why: "To read runs and their logs, and to start or cancel them or run them again: when you press it in SuperCI, and when a provider took a job's machine away. It also says where a run came from, so that a fork's pull request does not get onto your clouds.", since: "0.9.29", writes: true }),
        ("metadata", "read", Need { id: "metadata", what: "Metadata (read)", why: "GitHub gives it to every App.", since: "0.1.0", writes: false }),
    ]
}

/// The permissions GitHub asks of each person who signs in with an App, never of an account it is on ("Account
/// permissions" in an App's settings, as they were on 2026-12-30; two under GitHub's name for them in its reference too).
const OF_A_PERSON: [&str; 22] = ["blocking", "codespaces_user_secrets", "copilot_editor_context", "copilot_messages", "email_addresses", "emails", "followers", "gists", "git_signing_ssh_public_keys", "git_ssh_keys", "gpg_keys",
    "interaction_limits", "keys", "plan", "plugin_gateway_connections", "profile", "starring", "user_events", "user_issue_fields", "user_issue_types", "user_models", "watching"];

/// What an App asks of an account it is on, of all it asks for (`permissions`, as GitHub says it): no installation ever
/// has the others, so they would be said of each as waiting for its owner, for good.
pub fn of_an_account(mut permissions: Value) -> Value {
    if let Some(asked) = permissions.as_object_mut() { asked.retain(|id, _| !OF_A_PERSON.contains(&id.as_str())) }
    permissions
}

/// What label rows (runner services' machines, GitHub's own among them) may add to an organization's App: its
/// administration (read), to read the organization's plan, which runner services' Apps it has, and GitHub's own minutes
/// used. Optional: without it, the plan is taken as Free's and only the jobs SuperCI sent are counted.
pub fn github_label_rows(org: bool) -> Vec<(&'static str, &'static str, Need)> {
    if !org { return vec![] }
    vec![("organization_administration", "read", Need { id: "organization_administration", what: "Organization administration (read)", why: "To know its GitHub plan, the minutes used this month, and which providers' Apps are installed. Without it, SuperCI counts on the 2,000 free minutes a month of GitHub's Free plan.", since: "0.22.0", writes: false })]
}

/// What GitHub permissions (as an App or an installation has them: name to "read"/"write") lack of what is needed;
/// with `optional`, of what label rows may add instead (see `github_label_rows`).
pub fn github_missing(have: &Value, org: bool, optional: bool) -> Vec<Need> {
    let rank = |l: &str| match l { "write" | "admin" => 2, "read" => 1, _ => 0 };
    let asked = if optional { github_label_rows(org) } else { github(org) };
    asked.into_iter().filter(|(name, level, _)| rank(have[*name].as_str().unwrap_or("")) < rank(level)).map(|(_, _, n)| n).collect()
}

/// What the dashboard asks Cloudflare for at a sign-in (OAuth scopes). Nothing is kept in the account: a newer
/// dashboard asks for its own at the next sign-in, and the control plane and launcher hold no Cloudflare credentials.
/// `offline_access` is what lets the sign-in be renewed (without it, it ends after an hour).
pub const CLOUDFLARE: &[Need] = &[
    Need { id: "account:read", what: "Read your accounts and their usage", why: "To find control planes, and read what containers cost (usage analytics).", since: "0.1.0", writes: false },
    Need { id: "workers_scripts:write", what: "Deploy Workers and set their secrets", why: "The control plane and the launcher are Workers, updated from here.", since: "0.1.0", writes: true },
    Need { id: "containers:write", what: "Manage container applications and images", why: "Jobs run in containers started from GitHub's runner image.", since: "0.1.0", writes: true },
    Need { id: "offline_access", what: "Stay signed in", why: "So SuperCI on this computer can go on without asking you to sign in every hour. It is kept in SuperCI's own folder; `superci logout` ends it.", since: "0.11.0", writes: false },
];

/// The scopes the dashboard asks Cloudflare for, as OAuth writes them.
pub fn cloudflare_scopes() -> String { CLOUDFLARE.iter().map(|n| n.id).collect::<Vec<_>>().join(" ") }

/// The GitLab token's scopes.
pub const GITLAB: &[Need] = &[
    Need { id: "api", what: "api", why: "To turn projects' job webhooks on and off, and read each job's tags.", since: "0.1.0", writes: true },
    Need { id: "create_runner", what: "create_runner", why: "Each job gets a project runner for its tags.", since: "0.1.0", writes: true },
    Need { id: "manage_runner", what: "manage_runner", why: "Runners are removed when they are no longer needed.", since: "0.1.0", writes: true },
];

/// The scopes a GitLab token (as GitLab lists them) lacks.
pub fn gitlab_missing(scopes: &[String]) -> Vec<&'static Need> {
    GITLAB.iter().filter(|n| !scopes.iter().any(|s| s == n.id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_policy_from_before_lacks_only_what_came_since() {
        let full = aws_runner_policy("123456789012", "abc");
        assert!(aws_runner_missing(Some(&full), "123456789012", "abc").is_empty());
        // 0.9.11's policy: no price list, no CloudWatch, no networks.
        let mut old = full.clone();
        old["Statement"].as_array_mut().unwrap().retain(|s| !["Prices", "MachineTraffic", "ReadNetwork"].contains(&s["Sid"].as_str().unwrap()));
        let missing: Vec<&str> = aws_runner_missing(Some(&old), "123456789012", "abc").iter().map(|n| n.id).collect();
        assert_eq!(missing, ["Prices", "MachineTraffic", "ReadNetwork"]);
        // A statement changed by hand counts as missing; IAM giving one action back as a list of one does not.
        let mut changed = full.clone();
        changed["Statement"][4]["Action"] = json!(["ec2:DescribeImages"]);
        changed["Statement"][5]["Action"] = json!(["pricing:GetProducts"]);
        assert_eq!(aws_runner_missing(Some(&changed), "123456789012", "abc").iter().map(|n| n.id).collect::<Vec<_>>(), ["Read"]);
        // Another control plane's policy is not this one's.
        assert_eq!(aws_runner_missing(Some(&full), "123456789012", "other").len(), 5, "its five statements naming the control plane");
        assert_eq!(aws_runner_missing(None, "123456789012", "abc").len(), AWS_RUNNER.len());
    }

    /// What else is made in an account, by the dashboard or by a stack its owner runs: each names this control plane's
    /// things alone, and only the service it is for may use its role.
    #[test]
    fn a_budgets_rule_and_the_converter_are_held_to_their_own_control_plane() {
        let (trust, may) = (aws_budget_trust("123456789012", "abc"), aws_budget_policy("123456789012", "abc"));
        assert_eq!(trust["Statement"], json!([{ "Effect": "Allow", "Principal": { "Service": "budgets.amazonaws.com" }, "Action": "sts:AssumeRole",
            "Condition": { "StringEquals": { "aws:SourceAccount": "123456789012" }, "ArnLike": { "aws:SourceArn": "arn:aws:budgets::123456789012:budget/superci-abc" } } }]));
        assert_eq!(may["Statement"], json!([{ "Effect": "Allow", "Action": ["iam:AttachRolePolicy", "iam:DetachRolePolicy"], "Resource": "arn:aws:iam::123456789012:role/superci-plane-abc",
            "Condition": { "ArnEquals": { "iam:PolicyARN": "arn:aws:iam::123456789012:policy/superci-stop-abc" } } }]));
        assert_eq!(aws_converter_trust()["Statement"], json!([{ "Effect": "Allow", "Principal": { "Service": "lambda.amazonaws.com" }, "Action": "sts:AssumeRole" }]));
        assert_eq!(aws_converter_policy("123456789012", "eu-west-1", "abc")["Statement"], json!([
            { "Sid": "LayerStore", "Effect": "Allow", "Action": ["s3:GetObject", "s3:PutObject", "s3:DeleteObject", "s3:AbortMultipartUpload"], "Resource": "arn:aws:s3:::superci-plane-abc-*/layers/*" },
            { "Sid": "Logs", "Effect": "Allow", "Action": ["logs:CreateLogGroup", "logs:CreateLogStream", "logs:PutLogEvents"], "Resource": "arn:aws:logs:eu-west-1:123456789012:log-group:/aws/lambda/superci-plane-abc-convert:*" },
        ]));
        for p in [aws_stop_policy(), trust, may, aws_converter_trust()] { assert_eq!(p["Version"], "2012-10-17"); }
    }

    #[test]
    fn every_aws_permission_has_its_own_statement_in_its_place() {
        let policy = aws_runner_policy("123456789012", "abc");
        let statements = policy["Statement"].as_array().unwrap();
        for ((need, (id, _)), s) in AWS_RUNNER.iter().zip(&AWS_STATEMENTS).zip(statements) {
            assert_eq!((need.id, s["Sid"].as_str()), (*id, Some(*id)));
            assert_eq!(s["Effect"], "Allow");
        }
        // Those that name the control plane name this one; every EC2 resource is in this account.
        let text = policy.to_string();
        assert_eq!(text.matches("\"abc\"").count() + text.matches("superci-plane-abc-").count(), 5);
        assert!(!text.contains("arn:aws:ec2:*:*:") && text.contains("arn:aws:ec2:*:123456789012:instance/*"));
    }

    #[test]
    fn github_and_gitlab_say_what_is_missing() {
        assert!(github_missing(&json!({ "organization_self_hosted_runners": "write", "actions": "write", "metadata": "read" }), true, false).is_empty());
        // An App from before jobs were run again after a spot interruption: Actions (read) only.
        assert_eq!(github_missing(&json!({ "organization_self_hosted_runners": "write", "actions": "read", "metadata": "read" }), true, false).iter().map(|n| n.id).collect::<Vec<_>>(), ["actions"]);
        assert_eq!(github_missing(&json!({ "organization_self_hosted_runners": "read", "metadata": "read" }), true, false).iter().map(|n| n.id).collect::<Vec<_>>(), ["organization_self_hosted_runners", "actions"]);
        assert_eq!(github_missing(&json!({ "administration": "write", "actions": "write", "metadata": "read" }), false, false).len(), 0);
        // What label rows may add, by itself: an organization's administration (read); a personal account has none.
        let app = json!({ "organization_self_hosted_runners": "write", "actions": "write", "metadata": "read" });
        assert_eq!(github_missing(&app, true, true).iter().map(|n| n.id).collect::<Vec<_>>(), ["organization_administration"]);
        assert!(github_missing(&app, false, true).is_empty());
        let mut all = app.clone();
        for (name, level, need) in github_label_rows(true) { all[name] = level.into(); assert_eq!((need.since, need.writes), ("0.22.0", false)) }
        assert!(github_missing(&all, true, true).is_empty());
        assert_eq!(gitlab_missing(&["api".into(), "create_runner".into()]).iter().map(|n| n.id).collect::<Vec<_>>(), ["manage_runner"]);
    }

    /// (None that jobs need, or that is used where it is there, is among those of a person.)
    #[test]
    fn what_an_app_asks_of_a_person_is_no_accounts() {
        let asks = json!({ "actions": "write", "emails": "read", "email_addresses": "read", "metadata": "read", "starring": "write" });
        assert_eq!(of_an_account(asks), json!({ "actions": "write", "metadata": "read" }));
        assert_eq!(of_an_account(Value::Null), Value::Null);
        for (id, ..) in [true, false].into_iter().flat_map(|org| github(org).into_iter().chain(github_label_rows(org))) { assert!(!OF_A_PERSON.contains(&id), "{id}") }
        assert!(OF_A_PERSON.is_sorted());
    }
}
