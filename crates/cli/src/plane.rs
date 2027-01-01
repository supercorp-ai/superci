//! Where a control plane runs (the always-on part: GitHub's webhooks in, machines for jobs out). The dashboard finds
//! it in your clouds after you sign in; the one in use is kept with the sign-ins (store.rs), so commands reach it at once.

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Plane {
    Cloudflare { account_id: String, account_name: String, script: String, url: String, plane_id: String, label: String },
    /// A Lambda function with its URL, a DynamoDB table and a schedule (see aws_plane.rs).
    Aws { account_id: String, region: String, url: String, plane_id: String, label: String },
    /// A web endpoint with two Dicts and a schedule in a Modal workspace (see modal_plane.py).
    Modal { workspace: String, url: String, plane_id: String, label: String },
    /// On the server this runs on, in the process that serves the team's dashboard (see `plane_here`); `listens`: where it
    /// is reached there.
    Server { url: String, plane_id: String, label: String, listens: String },
    /// Known only from an AWS account that runs its jobs (sign in where it runs to change it).
    Seen { url: String, plane_id: String },
    /// Known by its address, with a key it takes: whoever looks after it is somewhere else (a team's own server, a
    /// program that serves many), which its label names. Its settings go by the key, or by `place::Place::put_setting`.
    Given { url: String, plane_id: String, label: String },
}

impl Plane {
    /// How the place of every one on this server begins.
    pub const ON_IT: &str = "This server · ";

    pub fn url(&self) -> &str { match self { Plane::Cloudflare { url, .. } | Plane::Aws { url, .. } | Plane::Modal { url, .. } | Plane::Server { url, .. } | Plane::Seen { url, .. } | Plane::Given { url, .. } => url } }
    pub fn plane_id(&self) -> &str { match self { Plane::Cloudflare { plane_id, .. } | Plane::Aws { plane_id, .. } | Plane::Modal { plane_id, .. } | Plane::Server { plane_id, .. } | Plane::Seen { plane_id, .. } | Plane::Given { plane_id, .. } => plane_id } }
    /// Its label, as just changed in the dashboard (a control plane known only by its address keeps none here).
    pub fn set_label(&mut self, to: &str) { match self { Plane::Cloudflare { label, .. } | Plane::Aws { label, .. } | Plane::Modal { label, .. } | Plane::Server { label, .. } => *label = to.to_string(), Plane::Seen { .. } | Plane::Given { .. } => {} } }
    pub fn label(&self) -> &str { match self { Plane::Cloudflare { label, .. } | Plane::Aws { label, .. } | Plane::Modal { label, .. } | Plane::Server { label, .. } => label, Plane::Seen { .. } | Plane::Given { .. } => "superci" } }
    pub fn place(&self) -> String {
        match self {
            Plane::Cloudflare { account_name, .. } => format!("Cloudflare · {account_name}"),
            Plane::Aws { account_id, region, .. } => format!("AWS · {account_id} · {region}"),
            Plane::Modal { workspace, .. } => format!("Modal · {workspace}"),
            Plane::Server { url, .. } => format!("{}{}", Plane::ON_IT, url.split("://").last().unwrap_or_default().split('/').next().unwrap_or_default()),
            Plane::Given { label, .. } => label.clone(),
            Plane::Seen { .. } => match self.cloud() { "cloudflare" => "Cloudflare", "modal" => "Modal", _ => "AWS" }.to_string(),
        }
    }

    /// The cloud it runs in (one known only by its address: from the address).
    /// The Modal workspace it runs in, if that is where.
    pub fn workspace(&self) -> Option<&str> { match self { Plane::Modal { workspace, .. } => Some(workspace), _ => None } }

    pub fn cloud(&self) -> &'static str {
        match self {
            Plane::Cloudflare { .. } => "cloudflare",
            Plane::Aws { .. } => "aws",
            Plane::Modal { .. } => "modal",
            Plane::Server { .. } => "server",
            Plane::Given { .. } => "superci",
            Plane::Seen { url, .. } => if url.contains(".workers.dev") { "cloudflare" } else if url.contains(".modal.run") { "modal" } else { "aws" },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind of control plane takes a new label and says it; one known only by its address keeps none.
    #[test]
    fn each_control_plane_takes_a_new_label_but_one_known_only_by_its_address() {
        let (url, plane_id, label) = (String::from("https://p.example"), String::from("p1"), String::from("superci"));
        let mut planes = [
            Plane::Cloudflare { account_id: "a".into(), account_name: "A".into(), script: "s".into(), url: url.clone(), plane_id: plane_id.clone(), label: label.clone() },
            Plane::Aws { account_id: "123456789012".into(), region: "us-east-1".into(), url: url.clone(), plane_id: plane_id.clone(), label: label.clone() },
            Plane::Modal { workspace: "w".into(), url: url.clone(), plane_id: plane_id.clone(), label },
            Plane::Server { url: "https://ci.acme.dev/control-plane".into(), plane_id: plane_id.clone(), label: "superci".into(), listens: "http://127.0.0.1:8977/plane".into() },
            Plane::Seen { url: url.clone(), plane_id: plane_id.clone() },
            Plane::Given { url, plane_id, label: "ci.acme.dev".into() },
        ];
        for p in planes.iter_mut() { p.set_label("fast") }
        assert_eq!(planes.iter().map(Plane::label).collect::<Vec<_>>(), ["fast", "fast", "fast", "fast", "superci", "superci"]);
        assert_eq!((planes[5].place().as_str(), planes[5].cloud()), ("ci.acme.dev", "superci"));
        assert_eq!((planes[3].place().as_str(), planes[3].cloud(), planes[3].plane_id()), ("This server · ci.acme.dev", "server", "p1"));
    }
}
