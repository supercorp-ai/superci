//! Modal from the dashboard. Modal's API is gRPC (modal_proto/api.proto, Apache-2.0); this speaks only the few calls
//! the dashboard needs: the browser sign-in (what `modal token new` does), and deploying the launcher, which runs
//! Modal's own `modal deploy` in a short-lived sandbox. Runner sandboxes themselves are started by the deployed agent
//! with Modal's official Python SDK. Messages are declared by hand with the protocol's field numbers.
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tonic::metadata::MetadataValue;

use crate::dashboard::lock;
use crate::host::time::{self, Instant};
use crate::host::transport::{Channel, ClientTlsConfig, Endpoint};
use crate::host::{programs, thread};
use crate::Result;

const API: &str = "https://api.modal.com";
/// Modal's server knows its own clients only; this one behaves like its Go SDK and says who it is.
const CLIENT_TYPE: &str = "9";
/// The Go SDK's release whose calls these are, said as that SDK says it (`modal-go/` and its `sdkVersion`, in
/// modal-labs/modal-client's go/version.go). Modal reads a Go client's version from it, and creates no app for one
/// whose version it cannot read ("Could not determine the SDK version for client type CLIENT_TYPE_LIBMODAL_GO"); a
/// deploy creates one in a workspace that has none of SuperCI's yet. When Modal comes to stop taking a release, it says
/// so beside its answers first (see `heard`).
const LIBMODAL_VERSION: &str = "modal-go/0.12.0";
/// Modal's Python client the deploys run (`modal deploy` in a sandbox, and so the control plane's and launchers' own
/// client), and the image builder version every image is built with, the deploy's and theirs (`MODAL_IMAGE_BUILDER_VERSION`):
/// tested together. A client builds with the workspace's own version unless told, and refuses one newer than it knows,
/// which is any new workspace's once Modal has a newer one ("This version of the modal client supports the following
/// image builder versions": 1.6.0 in a workspace on 2026.10). Told, every workspace builds alike, however old or new.
/// scripts/modal-drift.py holds the pair to Modal's: the version among the client's, and none newer out.
const MODAL_CLIENT: &str = "1.7.0";
const IMAGE_BUILDER: &str = "2026.10";

/// The image `modal` runs in for a deploy: Python with Modal's client.
fn setup_image() -> pb::Image { pb::Image { dockerfile_commands: vec!["FROM python:3.12-slim".into(), format!("RUN pip install --no-cache-dir modal=={MODAL_CLIENT}")] } }

/// What this client says it is, on every call: Modal's Go SDK of a release (see `LIBMODAL_VERSION`), behaving like its
/// Python client 1.0.0, as the Go SDK says. None is a secret: a recording keeps them, as sent (see `record`).
const SAYS: [(&str, &str); 4] = [("x-modal-client-type", CLIENT_TYPE), ("x-modal-client-version", "1.0.0"), ("x-modal-libmodal-version", LIBMODAL_VERSION), ("x-modal-host", "api.modal.com")];

mod pb {
    #[derive(Clone, PartialEq, prost::Message)] pub struct Empty {}
    #[derive(Clone, PartialEq, prost::Message)] pub struct TokenFlowCreateRequest { #[prost(string, tag = "3")] pub utm_source: String, #[prost(int32, tag = "4")] pub localhost_port: i32, #[prost(string, tag = "5")] pub next_url: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct TokenFlowCreateResponse { #[prost(string, tag = "1")] pub token_flow_id: String, #[prost(string, tag = "2")] pub web_url: String, #[prost(string, tag = "3")] pub code: String, #[prost(string, tag = "4")] pub wait_secret: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct TokenFlowWaitRequest { #[prost(float, tag = "1")] pub timeout: f32, #[prost(string, tag = "2")] pub token_flow_id: String, #[prost(string, tag = "3")] pub wait_secret: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct TokenFlowWaitResponse { #[prost(string, tag = "1")] pub token_id: String, #[prost(string, tag = "2")] pub token_secret: String, #[prost(bool, tag = "3")] pub timeout: bool, #[prost(string, tag = "4")] pub workspace_username: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct AuthTokenGetResponse { #[prost(string, tag = "1")] pub token: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct EnvironmentGetOrCreateRequest { #[prost(string, tag = "1")] pub deployment_name: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct EnvironmentGetOrCreateResponse { #[prost(string, tag = "1")] pub environment_id: String, #[prost(message, optional, tag = "2")] pub metadata: Option<EnvironmentMetadata> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct EnvironmentMetadata { #[prost(string, tag = "1")] pub name: String, #[prost(message, optional, tag = "2")] pub settings: Option<EnvironmentSettings> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct EnvironmentSettings { #[prost(string, tag = "1")] pub image_builder_version: String, #[prost(string, tag = "2")] pub webhook_suffix: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct AppGetOrCreateRequest { #[prost(string, tag = "1")] pub app_name: String, #[prost(string, tag = "2")] pub environment_name: String, #[prost(int32, tag = "3")] pub object_creation_type: i32 }
    #[derive(Clone, PartialEq, prost::Message)] pub struct AppGetOrCreateResponse { #[prost(string, tag = "1")] pub app_id: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct Image { #[prost(string, repeated, tag = "6")] pub dockerfile_commands: Vec<String> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct ImageGetOrCreateRequest { #[prost(message, optional, tag = "2")] pub image: Option<Image>, #[prost(string, tag = "4")] pub app_id: String, #[prost(string, tag = "9")] pub builder_version: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct GenericResult { #[prost(int32, tag = "1")] pub status: i32, #[prost(string, tag = "2")] pub exception: String, #[prost(int32, tag = "3")] pub exitcode: i32 }
    #[derive(Clone, PartialEq, prost::Message)] pub struct ImageGetOrCreateResponse { #[prost(string, tag = "1")] pub image_id: String, #[prost(message, optional, tag = "2")] pub result: Option<GenericResult> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct ImageJoinStreamingRequest { #[prost(string, tag = "1")] pub image_id: String, #[prost(float, tag = "2")] pub timeout: f32, #[prost(string, tag = "3")] pub last_entry_id: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct ImageJoinStreamingResponse { #[prost(message, optional, tag = "1")] pub result: Option<GenericResult>, #[prost(string, tag = "3")] pub entry_id: String, #[prost(bool, tag = "4")] pub eof: bool }
    #[derive(Clone, PartialEq, prost::Message)] pub struct Resources { #[prost(uint32, tag = "2")] pub memory_mb: u32, #[prost(uint32, tag = "3")] pub milli_cpu: u32 }
    #[derive(Clone, PartialEq, prost::Message)] pub struct StringMap { #[prost(map = "string, string", tag = "1")] pub contents: std::collections::HashMap<String, String> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct Sandbox {
        #[prost(string, repeated, tag = "1")] pub entrypoint_args: Vec<String>,
        #[prost(string, tag = "3")] pub image_id: String,
        #[prost(message, optional, tag = "5")] pub resources: Option<Resources>,
        #[prost(uint32, tag = "7")] pub timeout_secs: u32,
        #[prost(message, optional, tag = "40")] pub environment_variables: Option<StringMap>,
    }
    #[derive(Clone, PartialEq, prost::Message)] pub struct SandboxCreateRequest { #[prost(string, tag = "1")] pub app_id: String, #[prost(message, optional, tag = "2")] pub definition: Option<Sandbox> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct SandboxCreateResponse { #[prost(string, tag = "1")] pub sandbox_id: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct SandboxWaitRequest { #[prost(string, tag = "1")] pub sandbox_id: String, #[prost(float, tag = "2")] pub timeout: f32 }
    #[derive(Clone, PartialEq, prost::Message)] pub struct SandboxWaitResponse { #[prost(message, optional, tag = "1")] pub result: Option<GenericResult> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct SandboxGetLogsRequest { #[prost(string, tag = "1")] pub sandbox_id: String, #[prost(int32, tag = "2")] pub file_descriptor: i32, #[prost(float, tag = "3")] pub timeout: f32, #[prost(string, tag = "4")] pub last_entry_id: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct TaskLogs { #[prost(string, tag = "1")] pub data: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct SandboxStdinWriteRequest { #[prost(string, tag = "1")] pub sandbox_id: String, #[prost(bytes = "vec", tag = "2")] pub input: Vec<u8>, #[prost(uint32, tag = "3")] pub index: u32, #[prost(bool, tag = "4")] pub eof: bool }
    #[derive(Clone, PartialEq, prost::Message)] pub struct AppListRequest { #[prost(string, tag = "1")] pub environment_name: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct AppListItem { #[prost(string, tag = "1")] pub app_id: String, #[prost(int32, tag = "4")] pub state: i32, #[prost(string, tag = "10")] pub name: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct AppListResponse { #[prost(message, repeated, tag = "1")] pub apps: Vec<AppListItem> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct DictGetOrCreateRequest { #[prost(string, tag = "1")] pub deployment_name: String, #[prost(string, tag = "3")] pub environment_name: String, #[prost(int32, tag = "4")] pub object_creation_type: i32 }
    #[derive(Clone, PartialEq, prost::Message)] pub struct DictGetOrCreateResponse { #[prost(string, tag = "1")] pub dict_id: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct DictEntry { #[prost(bytes = "vec", tag = "1")] pub key: Vec<u8>, #[prost(bytes = "vec", tag = "2")] pub value: Vec<u8> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct DictUpdateRequest { #[prost(string, tag = "1")] pub dict_id: String, #[prost(message, repeated, tag = "2")] pub updates: Vec<DictEntry>, #[prost(bool, tag = "3")] pub if_not_exists: bool }
    #[derive(Clone, PartialEq, prost::Message)] pub struct DictUpdateResponse { #[prost(bool, tag = "1")] pub created: bool }
    #[derive(Clone, PartialEq, prost::Message)] pub struct WorkspaceNameLookupResponse { #[prost(string, tag = "2")] pub username: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct Timestamp { #[prost(int64, tag = "1")] pub seconds: i64, #[prost(int32, tag = "2")] pub nanos: i32 }
    #[derive(Clone, PartialEq, prost::Message)] pub struct WorkspaceBillingSummaryRequest { #[prost(message, optional, tag = "1")] pub start_timestamp: Option<Timestamp> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct WorkspaceBillingSummaryResponse { #[prost(string, tag = "3")] pub metered_cost: String, #[prost(string, tag = "4")] pub billed_cost: String,
        #[prost(map = "string, string", tag = "6")] pub adjustments: std::collections::HashMap<String, String> }
    #[derive(Clone, PartialEq, prost::Message)] pub struct WorkspaceBillingReportRequest { #[prost(message, optional, tag = "1")] pub start_timestamp: Option<Timestamp>,
        #[prost(message, optional, tag = "2")] pub end_timestamp: Option<Timestamp>, #[prost(string, tag = "3")] pub resolution: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct WorkspaceBillingReportItem { #[prost(string, tag = "1")] pub object_id: String, #[prost(string, tag = "2")] pub description: String,
        #[prost(string, tag = "5")] pub cost: String }
    #[derive(Clone, PartialEq, prost::Message)] pub struct TaskLogsBatch { #[prost(message, repeated, tag = "2")] pub items: Vec<TaskLogs>, #[prost(string, tag = "5")] pub entry_id: String, #[prost(bool, tag = "14")] pub eof: bool }
}

/// This month at Modal, as Modal bills it: what the workspace was metered and billed (after its plan's credits and
/// allowances), and how much of the metered cost was SuperCI's own apps (control planes and launchers).
#[derive(Clone, Debug, PartialEq)]
pub struct Month { pub metered: f64, pub billed: f64, pub superci: f64 }

pub fn month(session: &Session) -> Result<Month> {
    let mut c = Client::new(Some(session.clone()))?;
    let now = time::SystemTime::now().duration_since(time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let start = superci_core::plane::month_start_ms(now as u64 * 1000) as i64 / 1000;
    let ts = |seconds: i64| Some(pb::Timestamp { seconds, nanos: 0 });
    let summary: pb::WorkspaceBillingSummaryResponse = c.unary("WorkspaceBillingSummary", pb::WorkspaceBillingSummaryRequest { start_timestamp: ts(start) })?;
    let items: Vec<pb::WorkspaceBillingReportItem> = c.stream("WorkspaceBillingReport", pb::WorkspaceBillingReportRequest { start_timestamp: ts(start), end_timestamp: ts(now + 86_400), resolution: "d".into() }, 100_000)?;
    let n = |s: &str| s.parse::<f64>().unwrap_or(0.0);
    let superci = items.iter().filter(|i| i.description.starts_with("superci-")).map(|i| n(&i.cost)).sum();
    Ok(Month { metered: n(&summary.metered_cost), billed: n(&summary.billed_cost), superci })
}

/// A signed-in Modal workspace (SuperCI's own token there, kept with its sign-ins: store.rs).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Session { pub token_id: String, pub token_secret: String, pub workspace: String }

impl Session {
    /// For a machine with no browser: a token given to SuperCI by name (SUPERCI_MODAL_TOKEN_ID,
    /// SUPERCI_MODAL_TOKEN_SECRET) instead of signing in. Modal's own variables are not read.
    pub fn from_env() -> Option<Session> {
        let var = |n: &str| std::env::var(n).ok().filter(|v| !v.trim().is_empty());
        let (token_id, token_secret) = (var("SUPERCI_MODAL_TOKEN_ID")?, var("SUPERCI_MODAL_TOKEN_SECRET")?);
        // (Its workspace's name, as Modal says it. A token Modal refuses is given all the same: what Modal says of it
        // then reaches whoever gave it, rather than "sign in", which would not replace it.)
        let mut c = Client::new(Some(Session { token_id: token_id.clone(), token_secret: token_secret.clone(), workspace: String::new() })).ok()?;
        let workspace = c.unary::<_, pb::WorkspaceNameLookupResponse>("WorkspaceNameLookup", pb::Empty {}).map(|w| w.username).unwrap_or_default();
        Some(Session { token_id, token_secret, workspace })
    }
}

/// Where Modal's API is reached: in a debug build with `SUPERCI_STAND_IN`, there instead, over gRPC as to Modal (the
/// test kit's, which answers as a recording has it): the same calls, without TLS.
#[cfg(debug_assertions)]
fn api() -> String { std::env::var("SUPERCI_STAND_IN").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| API.to_string()) }
#[cfg(not(debug_assertions))]
fn api() -> String { API.to_string() }

struct Client { rt: tokio::runtime::Runtime, channel: Channel, session: Option<Session>, auth_token: Option<String> }

/// A call's address on Modal's API (a method's name, one of ours, always makes one).
fn path(method: &str) -> tonic::codegen::http::uri::PathAndQuery { format!("/modal.client.ModalClient/{method}").parse().expect("a method's name makes a path") }

/// A channel ready for a call. A connected one always is: it connects again by itself when its connection breaks, and
/// a connection that cannot be made is the call's own error.
async fn ready(channel: &Channel) -> tonic::client::Grpc<Channel> {
    let mut grpc = tonic::client::Grpc::new(channel.clone());
    grpc.ready().await.expect("a connected channel is ready");
    grpc
}

impl Client {
    fn new(session: Option<Session>) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        // (TLS for an https address, Modal's; the test kit's is http, and none is used for it.)
        let channel = rt.block_on(async {
            Endpoint::from_shared(api()).map_err(|e| e.to_string())?.tls_config(ClientTlsConfig::new().with_webpki_roots()).map_err(|e| e.to_string())?
                .timeout(Duration::from_secs(90)).connect().await.map_err(|e| format!("Modal: {e}"))
        })?;
        Ok(Client { rt, channel, session, auth_token: None })
    }

    /// In a debug build with `SUPERCI_RECORD`: the call, kept as the test kit answers it (what was asked by its size
    /// only: it can hold a token; what this client said it is, which the test kit holds a later call to); the answers
    /// as protobuf in base64.
    #[cfg(debug_assertions)]
    fn record(method: &str, asked: usize, answered: std::result::Result<Vec<Vec<u8>>, &str>) {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD;
        let (status, answer) = match answered { Ok(a) => (200, serde_json::json!({ "answers": a.iter().map(|m| b64.encode(m)).collect::<Vec<_>>() })), Err(e) => (500, serde_json::json!({ "error": e })) };
        let r = SAYS.iter().fold(superci_core::io::Request::new("POST", &format!("{API}/modal.client.ModalClient/{method}")), |r, (k, v)| r.with_header(k, v));
        crate::aws::record(&r.with_body(format!("({asked} bytes)").into_bytes()), status, &[], answer.to_string().as_bytes());
    }

    /// (With the sign-in's token once it has one: every call after `AuthTokenGet`, which is asked before any other.)
    fn request<T>(&self, message: T) -> tonic::Request<T> {
        let mut r = tonic::Request::new(message);
        let m = r.metadata_mut();
        let set = |m: &mut tonic::metadata::MetadataMap, k: &'static str, v: &str| { if let Ok(v) = MetadataValue::try_from(v) { m.insert(k, v); } };
        SAYS.iter().for_each(|(k, v)| set(m, k, v));
        if let Some(s) = &self.session {
            set(m, "x-modal-token-id", &s.token_id);
            set(m, "x-modal-token-secret", &s.token_secret);
        }
        if let Some(t) = &self.auth_token { set(m, "x-modal-auth-token", t); }
        r
    }

    fn unary<Q: prost::Message + Send + Sync + 'static, R: prost::Message + Default + Send + Sync + 'static>(&mut self, method: &'static str, message: Q) -> Result<R> {
        let authed = self.session.is_some() && method != "AuthTokenGet";
        if authed && self.auth_token.is_none() {
            let t: pb::AuthTokenGetResponse = self.unary("AuthTokenGet", pb::Empty {})?;
            self.auth_token = Some(t.token);
        }
        #[cfg(debug_assertions)]
        let asked = message.encoded_len();
        let req = self.request(message);
        let got: Result<R> = self.rt.block_on(async {
            ready(&self.channel).await.unary(req, path(method), tonic_prost::ProstCodec::default()).await
                .map(|r| { heard(r.metadata()); r.into_inner() }).map_err(|s| { heard(s.metadata()); refused(method, &s) })
        });
        #[cfg(debug_assertions)]
        Self::record(method, asked, got.as_ref().map(|r| vec![r.encode_to_vec()]).map_err(String::as_str));
        got
    }

    /// A server stream, read to its end (or `limit` messages).
    fn stream<Q: prost::Message + Send + Sync + 'static, R: prost::Message + Default + Send + Sync + 'static>(&mut self, method: &'static str, message: Q, limit: usize) -> Result<Vec<R>> {
        #[cfg(debug_assertions)]
        let asked = message.encoded_len();
        let req = self.request(message);
        let got: Result<Vec<R>> = self.rt.block_on(async {
            let mut s = ready(&self.channel).await.server_streaming(req, path(method), tonic_prost::ProstCodec::default()).await.map_err(|s| { heard(s.metadata()); refused(method, &s) })?.into_inner();
            let mut out = vec![];
            while let Some(m) = s.message().await.map_err(|s| { heard(s.metadata()); refused(method, &s) })? { out.push(m); if out.len() >= limit { return Ok(out) } }
            // (They come at a stream's end, as gRPC ends one.)
            heard(&s.trailers().await.ok().flatten().unwrap_or_default());
            Ok(out)
        });
        #[cfg(debug_assertions)]
        Self::record(method, asked, got.as_ref().map(|r| r.iter().map(|m| m.encode_to_vec()).collect()).map_err(String::as_str));
        got
    }
}

/// The browser sign-in: Modal's page, then the token for the workspace you choose there. Modal's page checks a tiny
/// server on this machine that answers with the flow's id (as `modal token new` does).
/// The token reaches SuperCI only as the answer to a call that is waiting when the sign-in is approved; asked for
/// afterwards, Modal answers that it is still waiting. So one call waits all the time (`authorize`), and what it gets
/// is kept here for `wait`.
#[derive(Clone)]
pub struct Pending { pub web_url: String,
    /// What to type in on Modal's page where it asks for it (see `Begun`).
    pub code: String, flow_id: String, wait_secret: String, approved: Arc<Mutex<Option<Session>>> }

/// How long a sign-in is waited for in the background: longer than anyone takes to approve it.
const SIGN_IN_WAITED: Duration = Duration::from_secs(15 * 60);
/// How long one of its calls waits.
const WAITED_AT_ONCE: Duration = Duration::from_secs(30);

#[cfg(test)]
impl Pending {
    /// A sign-in waiting for approval that never reaches Modal, for rendering pages in tests.
    pub fn for_test() -> Pending { Pending { web_url: "https://modal.com/token-flow/tf-test".into(), code: String::new(), flow_id: "tf-test".into(), wait_secret: String::new(), approved: Default::default() } }
}

/// `_back`: where the dashboard would have Modal return. Modal's page says it will and never does (it stays on
/// "API token created"), so it is not asked to: SuperCI asks Modal whether the sign-in was approved (`wait`).
pub fn authorize(_back: &str) -> Result<Pending> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().expect("a bound listener has an address").port();
    let pending = asked_for(port)?;
    let flow_id = pending.flow_id.clone();
    thread::spawn(move || {
        let _ = listener.set_nonblocking(false);
        listener.incoming().flatten().take(20).for_each(|mut stream| {
            let mut line = String::new();
            let _ = BufReader::new(&stream).read_line(&mut line);
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\naccess-control-allow-origin: *\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", flow_id.len(), flow_id);
        });
    });
    Ok(pending)
}

/// The same where whoever approves it is at another computer than this one: Modal's page finds nobody at its port there
/// and asks for the code (`Pending::code`).
pub fn authorize_apart() -> Result<Pending> { asked_for(system_port()) }

/// A port of this computer that nobody listens at.
fn system_port() -> u16 { TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_or(1, |a| a.port()) }

/// A sign-in begun, and waited for from now on.
fn asked_for(port: u16) -> Result<Pending> {
    let mut client = Client::new(None)?;
    let r: pb::TokenFlowCreateResponse = client.unary("TokenFlowCreate", pb::TokenFlowCreateRequest { utm_source: "superci".into(), localhost_port: port as i32, next_url: String::new() })?;
    let approved = Arc::new(Mutex::new(None));
    let (kept, flow, secret) = (approved.clone(), r.token_flow_id.clone(), r.wait_secret.clone());
    thread::spawn(move || keep_waiting(&mut client, &flow, &secret, &kept, WAITED_AT_ONCE, SIGN_IN_WAITED));
    Ok(Pending { web_url: r.web_url, code: r.code, flow_id: r.token_flow_id, wait_secret: r.wait_secret, approved })
}

/// What a sign-in waited for has brought by now.
pub fn came(p: &Pending) -> Option<Session> { lock(&p.approved).clone() }

/// A sign-in to Modal begun: where it is approved, its id (which Modal's page asks for at `port` on the computer of
/// whoever approves it), its secret, and the code that page shows, to type in where that port is not theirs.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Begun { pub url: String, pub flow: String, pub secret: String, pub code: String }
pub fn begin(port: u16) -> Result<Begun> {
    let r: pb::TokenFlowCreateResponse = Client::new(None)?.unary("TokenFlowCreate", pb::TokenFlowCreateRequest { utm_source: "superci".into(), localhost_port: port as i32, next_url: String::new() })?;
    Ok(Begun { url: r.web_url, flow: r.token_flow_id, secret: r.wait_secret, code: r.code })
}
/// Whether that one is approved by now, waited for as long as one call may: its token.
pub fn approved(b: &Begun) -> Result<Option<Session>> { ask(&mut Client::new(None)?, &b.flow, &b.secret, WAITED_AT_ONCE.as_secs_f32()) }
/// A token given by its two parts, with the workspace it is of.
pub fn given(token_id: &str, token_secret: &str) -> Result<Session> {
    let mut s = Session { token_id: token_id.into(), token_secret: token_secret.into(), workspace: String::new() };
    s.workspace = Client::new(Some(s.clone()))?.unary::<_, pb::WorkspaceNameLookupResponse>("WorkspaceNameLookup", pb::Empty {})?.username;
    Ok(s)
}

/// A call waiting for the sign-in's approval all the time, `each` long, one after another (as `modal token new` waits),
/// for `until`: the token, when it comes, kept in `approved`. A call Modal refuses is made again after a second, and
/// one it ends early not before a second has passed since it was made (never many a second).
fn keep_waiting(client: &mut Client, flow_id: &str, wait_secret: &str, approved: &Mutex<Option<Session>>, each: Duration, until: Duration) {
    let started = Instant::now();
    while started.elapsed() < until {
        let asked = Instant::now();
        match ask(client, flow_id, wait_secret, each.as_secs_f32()) {
            Ok(Some(session)) => { *lock(approved) = Some(session); return }
            Ok(None) => thread::sleep(Duration::from_secs(1).saturating_sub(asked.elapsed())),
            Err(_) => thread::sleep(Duration::from_secs(1)),
        }
    }
}

/// Whether the sign-in was approved in the browser (waiting up to `seconds`).
pub fn wait(p: &Pending, seconds: f32) -> Result<Option<Session>> {
    if let Some(session) = lock(&p.approved).clone() { return Ok(Some(session)) }
    ask(&mut Client::new(None)?, &p.flow_id, &p.wait_secret, seconds)
}

/// Modal's answer to one call waiting up to `seconds` for the sign-in's approval: its token once approved.
fn ask(client: &mut Client, flow_id: &str, wait_secret: &str, seconds: f32) -> Result<Option<Session>> {
    let r: pb::TokenFlowWaitResponse = client.unary("TokenFlowWait", pb::TokenFlowWaitRequest { timeout: seconds, token_flow_id: flow_id.into(), wait_secret: wait_secret.into() })?;
    Ok((!r.timeout).then(|| Session { token_id: r.token_id, token_secret: r.token_secret, workspace: r.workspace_username }))
}

/// Each Modal deployment is a single Python file. Use the same runner command in all three.
fn runner_source(source: &str) -> String {
    let command = include_str!("modal_runner.py").replace("__SETUP_INFO__", superci_core::github::SETUP_INFO);
    source.replace("# __RUNNER_COMMAND__", &command).replace("# __OWN_IMAGES__", include_str!("modal_images.py"))
}

/// Deploys the launcher for one control plane (Modal's `modal deploy`, run in a sandbox in your workspace) and
/// returns its URL. The agent trusts only that control plane (its keys pinned here).
pub fn deploy_runners(session: &Session, plane_url: &str, plane_id: &str, keys: &serde_json::Value) -> Result<String> {
    let name = format!("superci-runners-{plane_id}");
    let trust = serde_json::json!({ "issuer": plane_url, "subject": format!("plane:{plane_id}"), "keys": keys });
    use base64::Engine;
    let launcher = runner_source(include_str!("modal_launcher.py")).replace("__TRUST__", &base64::engine::general_purpose::STANDARD.encode(trust.to_string())).replace("__NAME__", &name).replace("__IMAGE_BUILDER__", IMAGE_BUILDER);
    let suffix = modal_deploy(session, &launcher)?;
    Ok(format!("https://{}--{name}.{suffix}", session.workspace))
}

/// Deploys (or updates) a control plane's jobs as Modal Functions in this workspace (`superci runners update modal
/// --mode=function`): app `superci-jobs-<id>`, one Function for GitHub's runner image and one for each image of the
/// control plane's own (see modal_jobs.py). Done again whenever those images change, before the control plane is told.
pub fn deploy_jobs(session: &Session, plane_id: &str, images: &std::collections::BTreeMap<String, superci_core::plane::RunnerImage>) -> Result<()> {
    use base64::Engine;
    let images: Vec<(&str, Option<&str>)> = images.values().map(|i| (i.reference.as_str(), i.modal_secret.as_deref())).collect();
    let script = runner_source(include_str!("modal_jobs.py")).replace("__NAME__", &functions_app(plane_id)).replace("__IMAGE_BUILDER__", IMAGE_BUILDER).replace("__IMAGES__", &base64::engine::general_purpose::STANDARD.encode(serde_json::json!(images).to_string()));
    modal_deploy(session, &script).map(|_| ())
}

/// A control plane's jobs as Modal Functions: their app's name in each workspace that runs them (apart from its
/// sandboxes' app: a deploy of one leaves the other's alone).
pub fn functions_app(plane_id: &str) -> String { format!("superci-functions-{plane_id}") }

/// The control plane program a Modal control plane runs (Linux x86_64), handed to `modal deploy` with plane.py.
const PLANE_BINARY: &[u8] = programs::PLANE_MODAL;

/// What does a job with an image of its own, as its sandbox runs it: the control plane gives it to them.
fn job_program() -> &'static [u8] { programs::JOB.iter().find(|(arch, _)| *arch == "x86_64").map_or(&[], |(_, p)| p) }

/// What deploying a control plane to Modal does, in order, as the dashboard shows it.
pub const DEPLOY_STEPS: [&str; 3] = ["Building its images in your workspace", "Deploying it (a web endpoint)", "Waiting for it to answer"];

/// Deploys (or updates) a control plane in this workspace: app `superci-plane-<id>`, its state and settings Dicts,
/// its schedule; its jobs' sandboxes go in an app of their own (`jobs_app`). Returns its URL. `recreate` (an update):
/// its old container is stopped as the new one starts (Modal's `recreate` deploy strategy, requests meanwhile kept
/// until the new one answers), so two never answer side by side: a Dict has no write over what was read, and the
/// control plane's one container makes its swaps one at a time. Unless Modal says jobs still run in its own app (one
/// from before kept them there; they would be stopped with it), or cannot say: then side by side, as before.
pub fn deploy_plane(session: &Session, plane_id: &str, label: &str, recreate: bool, step: &dyn Fn(usize)) -> Result<String> {
    step(0);
    let name = plane_app(plane_id);
    let script = runner_source(include_str!("modal_plane.py")).replace("__NAME__", &name).replace("__PLANE_ID__", plane_id).replace("__LABEL__", label).replace("__JOBS__", &jobs_app(plane_id)).replace("__IMAGE_BUILDER__", IMAGE_BUILDER);
    let deploy = if recreate {
        // (4: Modal said no sandbox runs in its app. Anything else, a failure to ask among it: side by side.)
        format!(r#"{{ python3 -c "import modal, sys; app = modal.App.lookup('{name}'); sys.exit(3 if any(True for _ in modal.Sandbox.list(app_id=app.app_id)) else 4)"; if [ $? -eq 4 ]; then modal deploy --strategy=recreate app.py; else echo 'Jobs run in its own app still: deployed side by side.'; modal deploy app.py; fi; }}"#)
    } else { "modal deploy app.py".to_string() };
    let suffix = modal_run(session, &deploy, &script, &[("superci-plane", PLANE_BINARY), ("superci-job", job_program())])?;
    step(1);
    Ok(format!("https://{}--{name}.{suffix}", session.workspace))
}

/// A Modal control plane's app name.
pub fn plane_app(plane_id: &str) -> String { format!("superci-plane-{plane_id}") }

/// The app its jobs' sandboxes run in (not `superci-plane-…`: that names control planes, see `find_planes`).
pub fn jobs_app(plane_id: &str) -> String { format!("superci-jobs-{plane_id}") }

/// How it is said that Modal no longer takes a kept token (deleted in Modal, or expired): Modal's own words follow.
pub const ENDED: &str = "the Modal sign-in is no longer accepted: sign in again";

/// What Modal said beside its answers, each once (see `heard`).
static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What Modal says beside an answer, refused or not (`x-modal-warning`, each percent-encoded, as it warns of a client
/// release it will stop taking; Modal's own SDKs log it): said on standard error, once each.
/// What Modal said beside its answers to this program so far (see `heard`), once each.
pub fn said() -> Vec<String> { lock(&HEARD).clone() }

fn heard(m: &tonic::metadata::MetadataMap) {
    let digit = |x: &u8| (*x as char).to_digit(16).map(|d| d as u8);
    let decoded = |w: &str| -> String {
        let b = w.trim().as_bytes();
        let mut out = vec![];
        let mut i = 0;
        while i < b.len() {
            match (b[i], b.get(i + 1..i + 3).and_then(|h| Some(digit(&h[0])? * 16 + digit(&h[1])?))) {
                (b'%', Some(x)) => { out.push(x); i += 3 }
                (c, _) => { out.push(c); i += 1 }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    let mut said = lock(&HEARD);
    for w in m.get_all("x-modal-warning").iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).map(decoded).filter(|w| !w.is_empty()) {
        if !said.contains(&w) { eprintln!("Modal says: {w}"); said.push(w) }
    }
}

/// What Modal said no with, for a person: a token it does not take is said as that (see `ENDED`).
fn refused(method: &str, status: &tonic::Status) -> String {
    if status.code() == tonic::Code::Unauthenticated { format!("{ENDED} (Modal {method}: {})", status.message()) } else { format!("Modal {method}: {}", status.message()) }
}

/// The control planes in this workspace: deployed apps named `superci-plane-<id>`, as (plane id, URL).
pub fn find_planes(session: &Session) -> Result<Vec<(String, String)>> {
    let mut c = Client::new(Some(session.clone()))?;
    let env: pb::EnvironmentGetOrCreateResponse = c.unary("EnvironmentGetOrCreate", pb::EnvironmentGetOrCreateRequest { deployment_name: String::new() })?;
    let suffix = env.metadata.and_then(|m| m.settings).map(|s| s.webhook_suffix).filter(|s| !s.is_empty()).unwrap_or_else(|| "modal.run".into());
    let apps: pb::AppListResponse = c.unary("AppList", pb::AppListRequest { environment_name: String::new() })?;
    Ok(apps.apps.into_iter().filter(|a| a.state == 3).filter_map(|a| {
        let id = a.name.strip_prefix("superci-plane-")?.to_string();
        Some((id, format!("https://{}--{}.{suffix}", session.workspace, a.name)))
    }).collect())
}

/// Writes one of a Modal control plane's settings (its settings Dict; the control plane reads it within 10 seconds).
pub fn put_setting(session: &Session, plane_id: &str, name: &str, value: &str) -> Result<()> {
    // (One too long is refused before anything is asked of Modal.)
    let entry = pb::DictEntry { key: pickle_str(name)?, value: pickle_str(value)? };
    let mut c = Client::new(Some(session.clone()))?;
    let d: pb::DictGetOrCreateResponse = c.unary("DictGetOrCreate", pb::DictGetOrCreateRequest { deployment_name: format!("{}-settings", plane_app(plane_id)), environment_name: String::new(), object_creation_type: 1 })?;
    let _: pb::DictUpdateResponse = c.unary("DictUpdate", pb::DictUpdateRequest { dict_id: d.dict_id, updates: vec![entry], if_not_exists: false })?;
    Ok(())
}

/// A string as Modal's client serializes it (Python's pickle, protocol 4), so Python reads it back as that string.
fn pickle_str(s: &str) -> Result<Vec<u8>> {
    let data = s.as_bytes();
    if data.len() >= 60_000 { return Err("a setting longer than 60 kB".into()) }
    let mut payload = vec![];
    if data.len() < 256 { payload.push(0x8c); payload.push(data.len() as u8) } else { payload.push(b'X'); payload.extend_from_slice(&(data.len() as u32).to_le_bytes()) }
    payload.extend_from_slice(data);
    payload.extend_from_slice(&[0x94, b'.']);
    let mut out = vec![0x80, 0x04, 0x95];
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Runs Modal's own `modal deploy` on `script` in a short-lived sandbox in the workspace (with `file`, if any, at
/// /tmp/superci-plane); returns the workspace's web address suffix.
/// Deletes a Modal control plane (its app, its jobs' app and its two Dicts) and the launcher made for a control plane, with
/// Modal's own client in a sandbox. Safe to repeat.
pub fn delete_plane(session: &Session, plane_id: &str) -> Result<()> {
    let app = plane_app(plane_id);
    modal_run(session, &format!("modal app stop --yes {app} || true; modal dict delete --yes {app}-state || true; modal dict delete --yes {app}-settings || true; {}; modal app stop --yes superci-runners-{plane_id} || true; {}", kinds_deleted(&app), stop_jobs(plane_id)), "", &[]).map(|_| ())
}

/// What deletes a control plane's Dict of each kind of record (`APP-k-KIND`: see modal_plane.py's `kind_of`), found by
/// Modal's own listing, as many as there are (seen left behind by Taras Kornichuk, #27).
fn kinds_deleted(app: &str) -> String {
    format!("for d in $(python3 -c 'import modal; print(\"\\n\".join(d.name for d in modal.Dict.objects.list() if d.name.startswith(\"{app}-k-\")))'); do modal dict delete --yes \"$d\" || true; done")
}

/// Deletes the launcher made for a control plane elsewhere (and its jobs' Functions, if any).
pub fn delete_runners(session: &Session, plane_id: &str) -> Result<()> {
    modal_run(session, &format!("modal app stop --yes superci-runners-{plane_id} || true; {}", stop_jobs(plane_id)), "", &[]).map(|_| ())
}

/// What stops a control plane's jobs' Functions in a workspace, and deletes the Dict of their starts.
fn stop_jobs(plane_id: &str) -> String { let (jobs, functions) = (jobs_app(plane_id), functions_app(plane_id)); format!("modal app stop --yes {jobs} || true; modal app stop --yes {functions} || true; modal dict delete --yes {functions}-starts || true") }

fn modal_deploy(session: &Session, script: &str) -> Result<String> { modal_run(session, "modal deploy app.py", script, &[]) }

/// Runs a command of Modal's client (`modal …`) in a sandbox in the workspace, with `script` as /tmp/app.py and
/// `files` beside it, by name. All come on the sandbox's standard input (Modal takes 16 KB of variables in all): the
/// script's base64 on the first line, then the files', one after the other, cut apart there by their sizes.
fn modal_run(session: &Session, command: &str, script: &str, files: &[(&str, &[u8])]) -> Result<String> {
    let mut c = Client::new(Some(session.clone()))?;
    let env: pb::EnvironmentGetOrCreateResponse = c.unary("EnvironmentGetOrCreate", pb::EnvironmentGetOrCreateRequest { deployment_name: String::new() })?;
    let settings = env.metadata.and_then(|m| m.settings).unwrap_or_default();
    let app: pb::AppGetOrCreateResponse = c.unary("AppGetOrCreate", pb::AppGetOrCreateRequest { app_name: "superci-setup".into(), environment_name: String::new(), object_creation_type: 1 })?;
    // An image with Modal's own client, to run `modal deploy` from.
    let image: pb::ImageGetOrCreateResponse = c.unary("ImageGetOrCreate", pb::ImageGetOrCreateRequest {
        image: Some(setup_image()),
        app_id: app.app_id.clone(), builder_version: IMAGE_BUILDER.into(),
    })?;
    let mut result = image.result.filter(|r| r.status != 0);
    let mut last = String::new();
    // (Thirty waits of up to 55 seconds each, at most.)
    let mut waits = 0;
    while result.is_none() && waits < 30 {
        for m in c.stream::<_, pb::ImageJoinStreamingResponse>("ImageJoinStreaming", pb::ImageJoinStreamingRequest { image_id: image.image_id.clone(), timeout: 55.0, last_entry_id: last.clone() }, 10_000)? {
            if !m.entry_id.is_empty() { last = m.entry_id.clone() }
            if let Some(r) = m.result.filter(|r| r.status != 0) { result = Some(r); break }
        }
        waits += 1;
    }
    match result { Some(r) if r.status == 1 => {}, Some(r) => return Err(format!("Modal could not build the setup image: {}", r.exception)), None => return Err("Modal's setup image did not finish building".into()) }

    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut vars = std::collections::HashMap::new();
    vars.insert("MODAL_TOKEN_ID".to_string(), session.token_id.clone());
    vars.insert("MODAL_TOKEN_SECRET".to_string(), session.token_secret.clone());
    vars.insert("MODAL_IMAGE_BUILDER_VERSION".to_string(), IMAGE_BUILDER.to_string());
    let mut receive = String::new();
    if !files.is_empty() {
        receive.push_str("base64 -d > /tmp/files && ");
        let mut at = 1;
        files.iter().for_each(|(name, bytes)| { receive.push_str(&format!("tail -c +{at} /tmp/files | head -c {} > /tmp/{name} && ", bytes.len())); at += bytes.len() });
    }
    let sandbox: pb::SandboxCreateResponse = c.unary("SandboxCreate", pb::SandboxCreateRequest { app_id: app.app_id, definition: Some(pb::Sandbox {
        entrypoint_args: vec!["sh".into(), "-c".into(), format!("IFS= read -r script && printf %s \"$script\" | base64 -d > /tmp/app.py && {receive}cd /tmp && {command}")],
        image_id: image.image_id, resources: Some(pb::Resources { memory_mb: 1024, milli_cpu: 1000 }), timeout_secs: 900,
        environment_variables: Some(pb::StringMap { contents: vars }),
    }) })?;
    let mut input = format!("{}\n", b64.encode(script)).into_bytes();
    if !files.is_empty() { input.extend(b64.encode(files.iter().flat_map(|(_, b)| b.iter().copied()).collect::<Vec<u8>>()).into_bytes()) }
    let chunks: Vec<&[u8]> = input.chunks(512 * 1024).collect();
    chunks.iter().enumerate().try_for_each(|(i, chunk)| {
        c.unary::<_, pb::Empty>("SandboxStdinWrite", pb::SandboxStdinWriteRequest { sandbox_id: sandbox.sandbox_id.clone(), input: chunk.to_vec(), index: i as u32 + 1, eof: i + 1 == chunks.len() }).map(|_| ())
    })?;
    // (Eighteen waits of up to 50 seconds each, at most.)
    let mut waits = 0;
    let done = loop {
        let w: pb::SandboxWaitResponse = c.unary("SandboxWait", pb::SandboxWaitRequest { sandbox_id: sandbox.sandbox_id.clone(), timeout: 50.0 })?;
        waits += 1;
        if let Some(r) = w.result.filter(|r| r.status != 0) { break Some(r) }
        if waits == 18 { break None }
    };
    let ok = done.as_ref().is_some_and(|r| r.status == 1 && r.exitcode == 0);
    if !ok {
        let logs = c.stream::<_, pb::TaskLogsBatch>("SandboxGetLogs", pb::SandboxGetLogsRequest { sandbox_id: sandbox.sandbox_id.clone(), file_descriptor: 2, timeout: 5.0, last_entry_id: String::new() }, 50)
            .unwrap_or_default().into_iter().flat_map(|b| b.items).map(|i| i.data).collect::<String>();
        let tail: String = logs.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" / ");
        return Err(format!("`{command}` did not succeed ({}): {tail}", done.map(|r| format!("status {}, exit {}", r.status, r.exitcode)).unwrap_or_else(|| "still running".into())));
    }
    Ok(if settings.webhook_suffix.is_empty() { "modal.run".to_string() } else { settings.webhook_suffix })
}

#[cfg(test)]
mod answers {
    use super::*;
    use crate::aws::clouds::{self, with};
    use base64::Engine;
    use prost::Message;
    use serde_json::{json, Value};

    /// A message as a recording keeps it.
    fn kept(m: &impl Message) -> String { base64::engine::general_purpose::STANDARD.encode(m.encode_to_vec()) }
    fn says(messages: Vec<String>) -> Value { json!({ "answers": messages }) }
    fn refuses(method: &str) -> Value { json!({ "error": format!("Modal {method}: not now") }) }

    /// Modal as a test has it, at the test kit's stand-in: a sign-in it takes, and each method answering as given
    /// (each answer in its turn, the last one again after).
    fn modal(given: Vec<(&str, Value)>) -> superci_testkit::Aws {
        let aws = superci_testkit::Aws::serve();
        let lines: Vec<String> = std::iter::once(("AuthTokenGet", says(vec![kept(&pb::AuthTokenGetResponse { token: "t".into() })]))).chain(given)
            .map(|(m, a)| json!({ "method": "POST", "url": format!("https://api.modal.com/modal.client.ModalClient/{m}"), "target": "", "asked": "", "status": 200, "answer": a.to_string() }).to_string()).collect();
        aws.replaying(&lines.join("\n"), &[]);
        aws
    }

    fn session() -> Session { Session { token_id: "ak-test".into(), token_secret: "as-test".into(), workspace: "acmeorg".into() } }

    /// A sign-in waited for in the background: a call Modal refuses is made again, a wait it ends is waited again, and
    /// the token is kept once the sign-in is approved while one waits; nothing is kept once the time is up.
    #[test]
    fn a_sign_in_is_waited_for_until_it_is_approved_or_the_time_is_up() {
        let approved = says(vec![kept(&pb::TokenFlowWaitResponse { token_id: "ak-1".into(), token_secret: "as-1".into(), timeout: false, workspace_username: "acmeorg".into() })]);
        let waited = |aws: &superci_testkit::Aws, approve: bool| {
            let kept = Mutex::new(None);
            with(&aws.url, || std::thread::scope(|s| {
                if approve { s.spawn(|| aws.modal_approve()); }
                keep_waiting(&mut Client::new(None).unwrap(), "tf-1", "w", &kept, Duration::from_millis(300), Duration::from_secs(2));
            }));
            kept.into_inner().unwrap().map(|s: Session| (s.token_id, s.token_secret, s.workspace))
        };
        // (No time to wait: Modal is not asked.)
        let kept = Mutex::new(None);
        with(&modal(vec![]).url, || keep_waiting(&mut Client::new(None).unwrap(), "tf-1", "w", &kept, Duration::from_millis(300), Duration::ZERO));
        assert!(kept.into_inner().unwrap().is_none());
        assert_eq!(waited(&modal(vec![("TokenFlowWait", refuses("TokenFlowWait"))]), false), None);
        assert_eq!(waited(&modal(vec![("TokenFlowWait", approved.clone())]), false), None, "never approved");
        // Waits Modal ends at once (none waited, here): asked again once a second, not at once.
        let aws = modal(vec![("TokenFlowWait", approved.clone())]);
        with(&aws.url, || keep_waiting(&mut Client::new(None).unwrap(), "tf-1", "w", &Mutex::new(None), Duration::ZERO, Duration::from_millis(2500)));
        let asked = aws.asked.lock().unwrap().iter().filter(|a| a["url"].as_str().is_some_and(|u| u.ends_with("/TokenFlowWait"))).count();
        assert!((2..=4).contains(&asked), "{asked} waits in 2.5 s");
        assert_eq!(waited(&modal(vec![("TokenFlowWait", approved)]), true), Some(("ak-1".into(), "as-1".into(), "acmeorg".into())));
    }

    /// A recording keeps what this client said it is, and no secret; a call that says it is another client than the one
    /// recorded is not answered as recorded (another SDK, another type), while another release of it is.
    #[test]
    fn a_recording_keeps_what_the_client_said_it_is_and_a_call_is_held_to_it() {
        let file = std::env::temp_dir().join(format!("superci-modal-record-{}.jsonl", std::process::id()));
        let aws = modal(vec![("EnvironmentGetOrCreate", says(vec![kept(&pb::EnvironmentGetOrCreateResponse::default())]))]);
        let env = || -> Result<pb::EnvironmentGetOrCreateResponse> { Client::new(Some(session()))?.unary("EnvironmentGetOrCreate", pb::EnvironmentGetOrCreateRequest { deployment_name: String::new() }) };
        with(&aws.url, || { std::env::set_var("SUPERCI_RECORD", &file); let got = env(); std::env::remove_var("SUPERCI_RECORD"); got }).unwrap();
        let recorded = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        let line: Value = serde_json::from_str(recorded.lines().last().unwrap()).unwrap();
        assert_eq!(line["sent"], json!({ "x-modal-client-type": "9", "x-modal-client-version": "1.0.0", "x-modal-libmodal-version": LIBMODAL_VERSION }), "{recorded}");
        assert!(!recorded.contains("as-test") && !recorded.contains("ak-test"), "no token: {recorded}");
        // Held to it: another release is answered, another SDK or client type is not.
        let held = |sent: Value| {
            let aws = superci_testkit::Aws::serve();
            let answer = says(vec![kept(&pb::EnvironmentGetOrCreateResponse::default())]).to_string();
            let lines = [("AuthTokenGet", says(vec![kept(&pb::AuthTokenGetResponse { token: "t".into() })]).to_string()), ("EnvironmentGetOrCreate", answer)].map(|(m, a)| json!({ "method": "POST", "url": format!("https://api.modal.com/modal.client.ModalClient/{m}"), "target": "", "asked": "", "status": 200, "answer": a, "sent": sent }).to_string());
            aws.replaying(&lines.join("\n"), &[]);
            with(&aws.url, env).map(|_| ())
        };
        assert!(held(json!({ "x-modal-client-type": "9", "x-modal-libmodal-version": "modal-go/0.7.3" })).is_ok());
        assert!(held(json!({ "x-modal-client-type": "8" })).unwrap_err().contains("x-modal-client-type was \"8\" when this was recorded, and is 9 now"));
        assert!(held(json!({ "x-modal-libmodal-version": "modal-js/0.11.1" })).unwrap_err().contains("x-modal-libmodal-version"));
    }

    /// What Modal says beside its answers (a release it will stop taking), answered or refused, alone or at a stream's
    /// end: kept as it meant it, once each.
    #[test]
    fn what_modal_says_beside_its_answers_is_heard_once_each() {
        let joined = kept(&pb::ImageJoinStreamingResponse { result: None, entry_id: "e1".into(), eof: false });
        // (ImageJoinStreaming answered whole, then refused before any answer, then broken off after one.)
        let aws = modal(vec![("ImageJoinStreaming", says(vec![joined.clone()])), ("ImageJoinStreaming", refuses("ImageJoinStreaming")),
            ("ImageJoinStreaming", json!({ "answers": [joined], "error": "Modal ImageJoinStreaming: broken off" })), ("AppList", refuses("AppList")),
            ("EnvironmentGetOrCreate", says(vec![kept(&pb::EnvironmentGetOrCreateResponse::default())]))]);
        let heard_now = |warning: &str, call: &mut dyn FnMut()| { *aws.modal_warning.lock().unwrap() = Some(warning.into()); call(); said() };
        with(&aws.url, || {
            let mut c = Client::new(Some(session())).unwrap();
            let join = |c: &mut Client| c.stream::<_, pb::ImageJoinStreamingResponse>("ImageJoinStreaming", pb::ImageJoinStreamingRequest::default(), 10);
            // Answered: as Modal meant it, once each however often it is said.
            let heard = heard_now("modal-go%200.11.1%20is%20deprecated%2C%20upgrade%20by%202027-01-01, 100%ZZ, , 5%2Z", &mut || { let _: pb::EnvironmentGetOrCreateResponse = c.unary("EnvironmentGetOrCreate", pb::EnvironmentGetOrCreateRequest { deployment_name: String::new() }).unwrap(); });
            assert!(heard.contains(&"modal-go 0.11.1 is deprecated, upgrade by 2027-01-01".to_string()) && heard.contains(&"100%ZZ".to_string()) && heard.contains(&"5%2Z".to_string()) && !heard.contains(&String::new()), "{heard:?}");
            let heard = heard_now("modal-go%200.11.1%20is%20deprecated%2C%20upgrade%20by%202027-01-01", &mut || { let _: pb::EnvironmentGetOrCreateResponse = c.unary("EnvironmentGetOrCreate", pb::EnvironmentGetOrCreateRequest { deployment_name: String::new() }).unwrap(); });
            assert_eq!(heard.iter().filter(|w| w.starts_with("modal-go 0.11.1 is deprecated")).count(), 1, "once: {heard:?}");
            // Refused, a stream to its end, a stream refused at once, one broken off: each heard.
            assert!(heard_now("refused", &mut || assert!(c.unary::<_, pb::AppListResponse>("AppList", pb::AppListRequest { environment_name: String::new() }).is_err())).contains(&"refused".to_string()));
            assert!(heard_now("at a stream's end", &mut || assert_eq!(join(&mut c).unwrap().len(), 1)).contains(&"at a stream's end".to_string()));
            assert!(heard_now("refused a stream", &mut || assert!(join(&mut c).is_err())).contains(&"refused a stream".to_string()));
            assert!(heard_now("broke a stream off", &mut || assert!(join(&mut c).unwrap_err().contains("broken off"))).contains(&"broke a stream off".to_string()));
            // A stream read only up to its limit: what comes after is not waited for (its break is not reached).
            assert_eq!(c.stream::<_, pb::ImageJoinStreamingResponse>("ImageJoinStreaming", pb::ImageJoinStreamingRequest::default(), 1).unwrap().len(), 1);
        });
    }


    #[test]
    fn modals_own_api_is_reached_without_a_stand_in() {
        with("", || { std::env::remove_var("SUPERCI_STAND_IN"); assert_eq!(api(), API) });
    }

    /// Modal at an address that is none, one without a host, or one nobody answers at: everything asked of it is an
    /// error, and a token given by name is not taken.
    #[test]
    fn modal_not_reached_is_an_error_wherever_it_is_asked() {
        for at in ["no address".to_string(), "/no-host".to_string(), clouds::closed()] {
            with(&at, || {
                assert!(month(&session()).is_err(), "{at}");
                assert!(find_planes(&session()).is_err());
                assert!(put_setting(&session(), "p1", "K", "v").is_err());
                assert!(delete_runners(&session(), "p1").is_err());
                assert!(authorize("").is_err() && authorize_apart().is_err());
                assert!(wait(&Pending::for_test(), 1.0).is_err());
                let begun = Begun { url: String::new(), flow: "tf-1".into(), secret: "w".into(), code: String::new() };
                assert!(begin(1).is_err() && approved(&begun).is_err() && given("ak-1", "as-1").is_err());
                std::env::set_var("SUPERCI_MODAL_TOKEN_ID", "ak-test");
                assert!(Session::from_env().is_none());
                std::env::set_var("SUPERCI_MODAL_TOKEN_SECRET", "as-test");
                assert!(Session::from_env().is_none());
                std::env::remove_var("SUPERCI_MODAL_TOKEN_ID");
                std::env::remove_var("SUPERCI_MODAL_TOKEN_SECRET");
            });
        }
    }

    /// This month at Modal: its report refused, or broken off midway, is an error; a report of nothing is nothing.
    #[test]
    fn a_month_whose_report_is_refused_or_breaks_off_is_an_error() {
        let summary = ("WorkspaceBillingSummary", says(vec![kept(&pb::WorkspaceBillingSummaryResponse { metered_cost: "1.5".into(), billed_cost: "0".into(), adjustments: Default::default() })]));
        let item = kept(&pb::WorkspaceBillingReportItem { object_id: "ap-1".into(), description: "superci-plane-p1".into(), cost: "0.5".into() });
        let month_of = |report: Value| { let aws = modal(vec![summary.clone(), ("WorkspaceBillingReport", report)]); with(&aws.url, || month(&session())) };
        assert!(month_of(refuses("WorkspaceBillingReport")).is_err());
        assert!(month_of(json!({ "answers": [item], "error": "Modal WorkspaceBillingReport: broken off" })).unwrap_err().contains("broken off"));
        assert_eq!(month_of(says(vec![])).unwrap(), Month { metered: 1.5, billed: 0.0, superci: 0.0 });
    }

    /// The browser sign-in: the page's check of this computer is answered with the flow's id; Modal refusing to
    /// start one, or to say whether it was approved, is an error.
    #[test]
    fn a_sign_in_is_answered_on_this_computer_and_modals_refusals_are_errors() {
        let created = ("TokenFlowCreate", says(vec![kept(&pb::TokenFlowCreateResponse { token_flow_id: "tf-1".into(), web_url: "https://modal.com/token-flow/tf-1".into(), code: String::new(), wait_secret: "w".into() })]));
        let aws = modal(vec![created, ("TokenFlowWait", refuses("TokenFlowWait"))]);
        let p = with(&aws.url, || authorize("")).unwrap();
        let asked = aws.asked.lock().unwrap().iter().find(|a| a["url"].as_str().is_some_and(|u| u.ends_with("/TokenFlowCreate"))).cloned().unwrap();
        let request = pb::TokenFlowCreateRequest::decode(&base64::engine::general_purpose::STANDARD.decode(asked["asked"].as_str().unwrap()).unwrap()[..]).unwrap();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", request.localhost_port as u16)).unwrap();
        use std::io::Read;
        write!(s, "GET / HTTP/1.1\r\n\r\n").unwrap();
        let mut said = String::new();
        let _ = s.read_to_string(&mut said);
        assert!(said.ends_with("tf-1"), "{said}");
        assert!(with(&aws.url, || wait(&p, 1.0)).err().unwrap().contains("not now"));
        let refused = modal(vec![("TokenFlowCreate", refuses("TokenFlowCreate"))]);
        assert!(with(&refused.url, || authorize("")).is_err());
    }

    /// A sign-in whose approver is at another computer, by a program that keeps what it began and asks again later: Modal's
    /// page has a code for them, nothing is there before they approve it, and then its token is, with the workspace it is
    /// of. A token given by its two parts says that too.
    #[test]
    fn a_sign_in_is_begun_now_and_asked_for_later_by_whoever_keeps_what_it_began() {
        let created = ("TokenFlowCreate", says(vec![kept(&pb::TokenFlowCreateResponse { token_flow_id: "tf-1".into(), web_url: "https://modal.com/token-flow/tf-1".into(), code: "BCDF".into(), wait_secret: "w".into() })]));
        let approved_as = says(vec![kept(&pb::TokenFlowWaitResponse { token_id: "ak-1".into(), token_secret: "as-1".into(), timeout: false, workspace_username: "acmeorg".into() })]);
        let named = ("WorkspaceNameLookup", says(vec![kept(&pb::WorkspaceNameLookupResponse { username: "acmeorg".into() })]));
        let aws = modal(vec![created.clone(), ("TokenFlowWait", approved_as.clone()), named.clone()]);
        let begun = with(&aws.url, || begin(4321)).unwrap();
        assert_eq!((begun.url.as_str(), begun.flow.as_str(), begun.secret.as_str(), begun.code.as_str()), ("https://modal.com/token-flow/tf-1", "tf-1", "w", "BCDF"));
        let asked = aws.asked.lock().unwrap().iter().find(|a| a["url"].as_str().is_some_and(|u| u.ends_with("/TokenFlowCreate"))).cloned().unwrap();
        assert_eq!(pb::TokenFlowCreateRequest::decode(&base64::engine::general_purpose::STANDARD.decode(asked["asked"].as_str().unwrap()).unwrap()[..]).unwrap().localhost_port, 4321);
        // (Kept as text between the two, and approved while it is asked for.)
        let begun: Begun = serde_json::from_str(&serde_json::to_string(&begun).unwrap()).unwrap();
        let session = with(&aws.url, || std::thread::scope(|s| { s.spawn(|| aws.modal_approve()); approved(&begun) })).unwrap().unwrap();
        assert_eq!((session.token_id.as_str(), session.token_secret.as_str(), session.workspace.as_str()), ("ak-1", "as-1", "acmeorg"));
        assert_eq!(with(&aws.url, || given("ak-2", "as-2")).map(|s| (s.token_id, s.token_secret, s.workspace)).unwrap(), ("ak-2".into(), "as-2".into(), "acmeorg".into()));
        // The same begun here, waited for from now on: what it has brought, and the code to type in.
        let aws = modal(vec![created, ("TokenFlowWait", approved_as), named]);
        let waits = with(&aws.url, || { let p = authorize_apart().unwrap(); assert!(came(&p).is_none()); aws.modal_approve(); (0..200).find_map(|_| came(&p).or_else(|| { std::thread::sleep(Duration::from_millis(25)); None })).map(|s| (p.code.clone(), s.workspace)) });
        assert_eq!(waits, Some(("BCDF".into(), "acmeorg".into())));
        // Modal refuses each: an error, and no token taken for one.
        let refused = modal(vec![("TokenFlowCreate", refuses("TokenFlowCreate")), ("TokenFlowWait", refuses("TokenFlowWait")), ("WorkspaceNameLookup", refuses("WorkspaceNameLookup"))]);
        with(&refused.url, || assert!(begin(1).is_err() && approved(&begun).is_err() && given("ak-2", "as-2").is_err() && authorize_apart().is_err()));
    }

    /// A process out of open files: neither the sign-in's listener nor a connection to Modal can be made, and each is
    /// an error. (Run in a process of its own, its limit lowered for those calls alone: the other tests open files.)
    #[test]
    fn modal_cannot_be_reached_from_a_process_out_of_open_files() {
        if std::env::var_os("SUPERCI_TEST_OUT_OF_FILES").is_none() {
            let o = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "modal::answers::modal_cannot_be_reached_from_a_process_out_of_open_files", "--test-threads=1"]).env("SUPERCI_TEST_OUT_OF_FILES", "1").output().unwrap();
            let said = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
            assert!(o.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        let mut was = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut was) };
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &libc::rlimit { rlim_cur: 0, rlim_max: was.rlim_max }) };
        let (signed_in, billed) = (authorize("").map(|_| ()), month(&session()));
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &was) };
        assert!(signed_in.is_err() && billed.is_err(), "{signed_in:?} {billed:?}");
    }

    #[test]
    fn a_setting_named_past_60_kb_is_not_written() {
        let aws = modal(vec![("DictGetOrCreate", says(vec![kept(&pb::DictGetOrCreateResponse { dict_id: "di-1".into() })]))]);
        assert_eq!(with(&aws.url, || put_setting(&session(), "p1", &"K".repeat(60_000), "v")).unwrap_err(), "a setting longer than 60 kB");
    }

    /// Modal's setup image that never finishes building (or whose build cannot be followed), and a sandbox that never
    /// ends: each said, the sandbox with the last of what it wrote.
    #[test]
    fn a_setup_image_never_built_or_a_sandbox_never_ended_is_said() {
        let start = |image: pb::ImageGetOrCreateResponse, join: Value| vec![("EnvironmentGetOrCreate", says(vec![String::new()])), ("AppGetOrCreate", says(vec![kept(&pb::AppGetOrCreateResponse { app_id: "ap-1".into() })])),
            ("ImageGetOrCreate", says(vec![kept(&image)])), ("ImageJoinStreaming", join)];
        let building = pb::ImageGetOrCreateResponse { image_id: "im-1".into(), result: None };
        let aws = modal(start(building.clone(), says(vec![])));
        assert_eq!(with(&aws.url, || delete_runners(&session(), "p1")).unwrap_err(), "Modal's setup image did not finish building");
        let aws = modal(start(building, refuses("ImageJoinStreaming")));
        assert!(with(&aws.url, || delete_runners(&session(), "p1")).unwrap_err().contains("ImageJoinStreaming"));
        let built = pb::ImageGetOrCreateResponse { image_id: "im-1".into(), result: Some(pb::GenericResult { status: 1, exception: String::new(), exitcode: 0 }) };
        let mut given = start(built, says(vec![]));
        given.extend([("SandboxCreate", says(vec![kept(&pb::SandboxCreateResponse { sandbox_id: "sb-1".into() })])), ("SandboxWait", says(vec![kept(&pb::SandboxWaitResponse { result: None })])),
            ("SandboxGetLogs", says(vec![kept(&pb::TaskLogsBatch { items: vec![pb::TaskLogs { data: "deploying\n".into() }], entry_id: "1".into(), eof: true })])),
            ("SandboxStdinWrite", says(vec![kept(&pb::Empty {})]))]);
        let aws = modal(given);
        // (The script on the sandbox's input, an empty file after it.)
        let said = with(&aws.url, || modal_run(&session(), "modal deploy app.py", "", &[("superci-plane", b"")])).unwrap_err();
        assert!(said.contains("still running") && said.contains("deploying"), "{said}");
        // What goes beside the script comes after it.
        use base64::{engine::general_purpose::STANDARD, Engine};
        let _ = with(&aws.url, || modal_run(&session(), "modal deploy app.py", "app", &[("superci-plane", b"the control plane"), ("superci-job", b"another")]));
        // (Each by where it begins in them.)
        let asked = aws.asked.lock().unwrap().iter().rfind(|a| a["url"].as_str().unwrap().ends_with("SandboxCreate")).unwrap()["asked"].as_str().unwrap().to_string();
        let started = String::from_utf8_lossy(&STANDARD.decode(&asked).unwrap()).to_string();
        assert!(started.contains("tail -c +1 /tmp/files | head -c 17 > /tmp/superci-plane && tail -c +18 /tmp/files | head -c 7 > /tmp/superci-job"), "{started}");
        let asked = aws.asked.lock().unwrap().iter().rfind(|a| a["url"].as_str().unwrap().ends_with("SandboxStdinWrite")).unwrap()["asked"].as_str().unwrap().to_string();
        let input = String::from_utf8_lossy(&STANDARD.decode(&asked).unwrap()).to_string();
        assert!(input.contains(&format!("{}\n{}", STANDARD.encode("app"), STANDARD.encode("the control planeanother"))), "{input}");
    }
}

#[cfg(test)]
mod tests {
    use super::runner_source;
    use super::{setup_image, IMAGE_BUILDER, MODAL_CLIENT};

    #[test]
    fn the_program_a_sandbox_does_its_job_with_is_for_the_machines_modal_has() {
        let program = super::job_program();
        assert!(program.starts_with(b"\x7fELF") && program[18] == 62 && program.len() > 1 << 20);
    }

    /// The bytes Python's pickle (protocol 4, as Modal's client uses) gives a string, checked against Python if present.
    #[test]
    fn strings_pickle_as_modal_writes_them() {
        assert_eq!(super::pickle_str("config:GITHUB_APP").unwrap(), b"\x80\x04\x95\x15\x00\x00\x00\x00\x00\x00\x00\x8c\x11config:GITHUB_APP\x94.".to_vec());
        for s in ["", "é ünïcode", &"x".repeat(300), &"{\"pem\":\"-----BEGIN\"}".repeat(200)] {
            let Some(out) = python_or_skip(std::process::Command::new("python3").args(["-c", "import pickle,sys; sys.stdout.buffer.write(pickle.dumps(sys.argv[1], protocol=4))", s]).stdout(std::process::Stdio::piped()).spawn()) else { return };
            let out = out.wait_with_output().unwrap();
            assert_eq!(super::pickle_str(s).unwrap(), out.stdout, "{}", s.len());
        }
    }

    /// Python started for a check of the Python SuperCI deploys; none here: skipped on a computer, never in CI, where a
    /// check that quietly did not run would pass.
    fn python_or_skip(started: std::io::Result<std::process::Child>) -> Option<std::process::Child> {
        match started {
            Ok(python) => Some(python),
            Err(e) => { assert!(std::env::var_os("CI").is_none(), "python3 is needed in CI to check the Python SuperCI deploys: {e}"); eprintln!("no python3 here: skipped ({e})"); None }
        }
    }

    /// A Modal control plane's records are read from each kind's Dict, else from the old one, and several at once side
    /// by side (see fixtures/modal/plane-store.py). Checked with Python, if present.
    #[test]
    fn a_modal_control_plane_reads_several_records_side_by_side() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let python = Command::new("python3").args(["-I", "-c", include_str!("../fixtures/modal/plane-store.py")]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        let Some(mut python) = python_or_skip(python) else { return };
        python.stdin.take().unwrap().write_all(runner_source(include_str!("modal_plane.py")).as_bytes()).unwrap();
        let out = python.wait_with_output().unwrap();
        assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("ok plane store"), "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// A fixture run against modal_plane.py with the shared stand-ins for Modal (fixtures/modal/harness.py: Dicts that
    /// keep Modal's rules, on a clock the fixture moves): it ends saying `said`. Checked with Python, which CI has: there
    /// a missing Python fails, where elsewhere it skips.
    fn fixture(lines: &str, said: &str) {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let source = format!("{}{lines}", include_str!("../fixtures/modal/harness.py"));
        let python = Command::new("python3").args(["-I", "-c", &source]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        let Ok(mut python) = python else { assert!(std::env::var_os("CI").is_none(), "CI has no python3 for the Modal fixtures"); return };
        python.stdin.take().unwrap().write_all(runner_source(include_str!("modal_plane.py")).as_bytes()).unwrap();
        let out = python.wait_with_output().unwrap();
        assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains(said), "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// Settings stay alive through point reads, including an idle scheduled sweep (by Taras Kornichuk, #22).
    #[test]
    fn modal_settings_stay_alive_without_pending_jobs() {
        fixture(include_str!("../fixtures/modal/settings-retention.py"), "ok settings retention");
    }

    /// A Modal control plane left alone for eight days keeps everything: Modal drops a Dict entry after seven days with
    /// no read or write of it, so each entry of its Dicts is read once a day (see fixtures/modal/idle-week.py).
    #[test]
    fn a_modal_control_plane_left_alone_for_eight_days_keeps_everything() {
        fixture(include_str!("../fixtures/modal/idle-week.py"), "ok idle week");
    }

    /// A Modal control plane asks Modal for a record, or lists a kind, once: its one container remembers them, and says
    /// what the Dict holds whatever is written meanwhile or fails; not while another could still write (see
    /// fixtures/modal/plane-memory.py).
    #[test]
    fn a_modal_control_plane_remembers_what_it_read_and_wrote() {
        fixture(include_str!("../fixtures/modal/plane-memory.py"), "ok plane memory");
    }

    /// The jobs a run from a computer leaves to start after its answer are started some at once, each whatever becomes
    /// of another, with programs left for the requests beside them (see fixtures/modal/left-after.py).
    #[test]
    fn a_modal_control_plane_starts_a_runs_jobs_some_at_once() {
        fixture(include_str!("../fixtures/modal/left-after.py"), "ok left after");
    }

    /// What a Modal control plane does side by side it asks side by side: a slow answer, or one that fails, holds no other
    /// up (see fixtures/modal/side-by-side.py).
    #[test]
    fn a_modal_control_plane_is_answered_each_question_as_soon_as_it_can_be() {
        fixture(include_str!("../fixtures/modal/side-by-side.py"), "ok side by side");
    }

    /// The sweep a Modal control plane asks for within the minute (a job waits for room) runs when asked for, not at the
    /// schedule's next minute, and never beside another (see fixtures/modal/plane-wake.py).
    #[test]
    fn a_modal_control_plane_sweeps_when_it_asked_to_not_at_the_next_minute() {
        fixture(include_str!("../fixtures/modal/plane-wake.py"), "ok plane wake");
    }

    /// A Modal control plane's records with their ends, kept by plane.py as the control plane's `io::Ending` keeps them,
    /// each write with its end one question (see fixtures/modal/plane-ends.py). Checked with Python, if present.
    #[test]
    fn a_modal_control_plane_keeps_ends_beside_its_records_each_write_one_question() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let python = Command::new("python3").args(["-I", "-c", include_str!("../fixtures/modal/plane-ends.py")]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        let Some(mut python) = python_or_skip(python) else { return };
        python.stdin.take().unwrap().write_all(runner_source(include_str!("modal_plane.py")).as_bytes()).unwrap();
        let out = python.wait_with_output().unwrap();
        assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("ok plane ends"), "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// A job's sandbox, from the launcher or a Modal control plane, starts from GitHub's runner image, or from an image
    /// of the control plane's own: from its registry with its Secret, checked for GitHub's runner; one Modal could not
    /// make fails its job, saying why (see fixtures/modal/job-images.py). Checked with Python, if present.
    #[test]
    fn a_jobs_sandbox_starts_from_the_image_its_label_names() {
        use base64::Engine;
        use std::io::Write;
        use std::process::{Command, Stdio};
        let launcher = runner_source(include_str!("modal_launcher.py")).replace("__TRUST__", &base64::engine::general_purpose::STANDARD.encode("{}"));
        for (kind, source) in [("launcher", launcher.as_str()), ("plane", runner_source(include_str!("modal_plane.py")).as_str())] {
            let python = Command::new("python3").args(["-I", "-c", include_str!("../fixtures/modal/job-images.py"), kind]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
            let Some(mut python) = python_or_skip(python) else { return };
            python.stdin.take().unwrap().write_all(source.as_bytes()).unwrap();
            let out = python.wait_with_output().unwrap();
            assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains(&format!("ok {kind}")), "{kind}: {}", String::from_utf8_lossy(&out.stderr));
        }
    }

    /// Jobs as Modal Functions: the launcher and a Modal control plane start one by the name of its image and stop it by
    /// its call's id; the Function runs GitHub's runner once, and started again on the same input (a preemption) runs
    /// none and tells the control plane (see fixtures/modal/job-functions.py). Checked with Python, if present.
    #[test]
    fn a_jobs_function_is_started_by_its_images_name_and_runs_its_runner_once() {
        use base64::Engine;
        use std::io::Write;
        use std::process::{Command, Stdio};
        let b64 = base64::engine::general_purpose::STANDARD;
        let launcher = runner_source(include_str!("modal_launcher.py")).replace("__TRUST__", &b64.encode("{}")).replace("__NAME__", "superci-runners-abc");
        let plane = runner_source(include_str!("modal_plane.py")).replace("__PLANE_ID__", "abc");
        let jobs = runner_source(include_str!("modal_jobs.py")).replace("__NAME__", &super::functions_app("abc")).replace("__IMAGE_BUILDER__", IMAGE_BUILDER).replace("__IMAGES__", &b64.encode(r#"[["ghcr.io/acme/ci:1", "ghcr-read"]]"#));
        for (kind, source) in [("launcher", launcher.as_str()), ("plane", plane.as_str()), ("jobs", jobs.as_str())] {
            let python = Command::new("python3").args(["-I", "-c", include_str!("../fixtures/modal/job-functions.py"), kind]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
            let Some(mut python) = python_or_skip(python) else { return };
            python.stdin.take().unwrap().write_all(source.as_bytes()).unwrap();
            let out = python.wait_with_output().unwrap();
            assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains(&format!("ok {kind}")), "{kind}: {}", String::from_utf8_lossy(&out.stderr));
        }
    }

    /// A runner sandbox with a 3-minute bound, as the control plane starts one, ends by itself; and a job's sandbox,
    /// holding no token, cannot read this workspace's stored settings (SUPERCI_MODAL_TOKEN_ID/SECRET, plus live.rs's settings).
    #[test]
    #[ignore]
    fn live_modal_sandbox_ends_at_its_time_bound_and_cannot_read_settings() {
        use super::{pb, Client, Session};
        let session = Session::from_env().expect("SUPERCI_MODAL_TOKEN_ID and SUPERCI_MODAL_TOKEN_SECRET");
        let idle = crate::live::Idle::new(&format!("superci-leaktest-modal-{}", superci_core::crypto::random_id(6)));
        let script = r#"
import modal, os, sys, time
def say(*a): print(*a, file=sys.stderr, flush=True)
app = modal.App.lookup("superci-leaktest", create_if_missing=True)
d = modal.Dict.from_name("superci-leaktest-probe", create_if_missing=True)
d["secret"] = "visible"
probe = modal.Sandbox.create("python", "-c", "import modal\ntry:\n    print('PROBE read:', modal.Dict.from_name('superci-leaktest-probe').get('secret'))\nexcept Exception as e:\n    print('PROBE blocked:', type(e).__name__, str(e)[:160])", app=app, image=modal.Image.debian_slim().pip_install("modal==__MODAL_CLIENT__"), timeout=300)
probe.wait(raise_on_termination=False)
say(probe.stdout.read().strip())
try:
    modal.Dict.objects.delete("superci-leaktest-probe")
except Exception as e:
    say("probe dict left:", e)
image = modal.Image.from_registry("ghcr.io/actions/actions-runner:latest").env({"RUNNER_ALLOW_RUNASROOT": "1"})
t0 = time.time()
# As the control plane starts one for a 1-CPU job: one core (a job sees one CPU a core), held to what it asks for.
sb = modal.Sandbox.create("/home/runner/run.sh", "--jitconfig", os.environ["JIT"], app=app, image=image, workdir="/home/runner", cpu=(1.0, 1.0), memory=(2048, 2048), timeout=180)
say("BOUND started", sb.object_id)
try:
    sb.wait(raise_on_termination=False)
except modal.exception.SandboxTimeoutError:
    say("BOUND timed out (Modal ended it)")
say("BOUND ended after", round(time.time() - t0), "s, return code", sb.returncode)
# Modal's own billing report (Team and Enterprise plans), for the sandbox just ended.
try:
    import datetime
    end = datetime.datetime.now(datetime.timezone.utc).replace(minute=0, second=0, microsecond=0) + datetime.timedelta(hours=1)
    for item in modal.Workspace.billing.report(start=end - datetime.timedelta(hours=2), end=end, resolution="h"):
        say("BILL", item)
except Exception as e:
    say("BILL unavailable:", type(e).__name__, str(e)[:160])
"#;
        // The runner's state at GitHub, every 30 seconds, while Modal runs the script.
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (flag, start) = (done.clone(), std::time::Instant::now());
        let watcher = std::thread::scope(|scope| {
            let w = scope.spawn(|| {
                let mut seen = vec![];
                while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                    let s = idle.status().unwrap_or_else(|| "removed".into());
                    if seen.last().map(|(x, _): &(String, u64)| x != &s).unwrap_or(true) { eprintln!("[{:>3}s] runner: {s}", start.elapsed().as_secs()); seen.push((s, start.elapsed().as_secs())) }
                    std::thread::sleep(std::time::Duration::from_secs(15));
                }
                seen
            });
            let mut c = Client::new(Some(session.clone())).unwrap();
            let _: pb::EnvironmentGetOrCreateResponse = c.unary("EnvironmentGetOrCreate", pb::EnvironmentGetOrCreateRequest { deployment_name: String::new() }).unwrap();
            let app: pb::AppGetOrCreateResponse = c.unary("AppGetOrCreate", pb::AppGetOrCreateRequest { app_name: "superci-setup".into(), environment_name: String::new(), object_creation_type: 1 }).unwrap();
            let image: pb::ImageGetOrCreateResponse = c.unary("ImageGetOrCreate", pb::ImageGetOrCreateRequest {
                image: Some(setup_image()),
                app_id: app.app_id.clone(), builder_version: IMAGE_BUILDER.into(),
            }).unwrap();
            use base64::Engine;
            let mut vars = std::collections::HashMap::new();
            vars.insert("MODAL_TOKEN_ID".to_string(), session.token_id.clone());
            vars.insert("MODAL_TOKEN_SECRET".to_string(), session.token_secret.clone());
            vars.insert("SCRIPT".to_string(), base64::engine::general_purpose::STANDARD.encode(script.replace("__MODAL_CLIENT__", MODAL_CLIENT)));
            vars.insert("MODAL_IMAGE_BUILDER_VERSION".to_string(), IMAGE_BUILDER.to_string());
            vars.insert("JIT".to_string(), idle.jit.clone());
            let sandbox: pb::SandboxCreateResponse = c.unary("SandboxCreate", pb::SandboxCreateRequest { app_id: app.app_id, definition: Some(pb::Sandbox {
                entrypoint_args: vec!["sh".into(), "-c".into(), "echo \"$SCRIPT\" | base64 -d > /tmp/t.py && python /tmp/t.py".into()],
                image_id: image.image_id, resources: Some(pb::Resources { memory_mb: 1024, milli_cpu: 1000 }), timeout_secs: 900,
                environment_variables: Some(pb::StringMap { contents: vars }),
            }) }).unwrap();
            for _ in 0..18 {
                let w: pb::SandboxWaitResponse = c.unary("SandboxWait", pb::SandboxWaitRequest { sandbox_id: sandbox.sandbox_id.clone(), timeout: 50.0 }).unwrap();
                if w.result.is_some_and(|r| r.status != 0) { break }
            }
            let mut logs = |fd: i32| c.stream::<_, pb::TaskLogsBatch>("SandboxGetLogs", pb::SandboxGetLogsRequest { sandbox_id: sandbox.sandbox_id.clone(), file_descriptor: fd, timeout: 5.0, last_entry_id: String::new() }, 200)
                .unwrap_or_default().into_iter().flat_map(|b| b.items).map(|i| i.data).collect::<String>();
            let out = logs(1);
            let err = logs(2);
            // GitHub notices a runner gone within a minute or two.
            for _ in 0..12 { if idle.status().as_deref() != Some("online") { break } std::thread::sleep(std::time::Duration::from_secs(10)) }
            std::thread::sleep(std::time::Duration::from_secs(16));
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            (w.join().unwrap(), out, err)
        });
        let (seen, out, err) = watcher;
        let out = format!("{out}{err}");
        eprintln!("{}", out.lines().filter(|l| l.contains("PROBE") || l.contains("BOUND") || l.contains("BILL") || l.contains("Error") || l.contains("left")).collect::<Vec<_>>().join("\n"));
        if !out.contains("BOUND ended") { eprintln!("{}", out.lines().rev().take(15).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")) }
        assert!(out.contains("PROBE blocked"), "a sandbox without a token read the workspace's settings: {out}");
        let secs: u64 = out.split("BOUND ended after ").nth(1).and_then(|s| s.split(' ').next()).and_then(|n| n.parse().ok()).expect("the bound sandbox's end");
        assert!(seen.iter().any(|(s, _)| s == "online"), "its runner never came online");
        assert!(seen.last().is_some_and(|(s, _)| s != "online"), "its runner is still online");
        assert!((170..=240).contains(&secs), "ended after {secs} s");
    }

    /// Runs a Python script in Modal (with Modal's client and this session's token), returning what it printed.
    fn run_script(session: &super::Session, script: &str, vars: &[(&str, &str)]) -> String {
        use super::{pb, Client};
        use base64::Engine;
        let mut c = Client::new(Some(session.clone())).unwrap();
        let _: pb::EnvironmentGetOrCreateResponse = c.unary("EnvironmentGetOrCreate", pb::EnvironmentGetOrCreateRequest { deployment_name: String::new() }).unwrap();
        let app: pb::AppGetOrCreateResponse = c.unary("AppGetOrCreate", pb::AppGetOrCreateRequest { app_name: "superci-setup".into(), environment_name: String::new(), object_creation_type: 1 }).unwrap();
        let image: pb::ImageGetOrCreateResponse = c.unary("ImageGetOrCreate", pb::ImageGetOrCreateRequest {
            image: Some(setup_image()),
            app_id: app.app_id.clone(), builder_version: IMAGE_BUILDER.into(),
        }).unwrap();
        let mut env_vars: std::collections::HashMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        env_vars.insert("MODAL_TOKEN_ID".into(), session.token_id.clone());
        env_vars.insert("MODAL_TOKEN_SECRET".into(), session.token_secret.clone());
        env_vars.insert("SCRIPT".into(), base64::engine::general_purpose::STANDARD.encode(script));
        env_vars.insert("MODAL_IMAGE_BUILDER_VERSION".into(), IMAGE_BUILDER.into());
        let sandbox: pb::SandboxCreateResponse = c.unary("SandboxCreate", pb::SandboxCreateRequest { app_id: app.app_id, definition: Some(pb::Sandbox {
            entrypoint_args: vec!["sh".into(), "-c".into(), "echo \"$SCRIPT\" | base64 -d > /tmp/t.py && python /tmp/t.py".into()],
            image_id: image.image_id, resources: Some(pb::Resources { memory_mb: 1024, milli_cpu: 1000 }), timeout_secs: 600,
            environment_variables: Some(pb::StringMap { contents: env_vars }),
        }) }).unwrap();
        for _ in 0..12 {
            let w: pb::SandboxWaitResponse = c.unary("SandboxWait", pb::SandboxWaitRequest { sandbox_id: sandbox.sandbox_id.clone(), timeout: 50.0 }).unwrap();
            if w.result.is_some_and(|r| r.status != 0) { break }
        }
        [1, 2].iter().map(|fd| c.stream::<_, pb::TaskLogsBatch>("SandboxGetLogs", pb::SandboxGetLogsRequest { sandbox_id: sandbox.sandbox_id.clone(), file_descriptor: *fd, timeout: 5.0, last_entry_id: String::new() }, 200)
            .unwrap_or_default().into_iter().flat_map(|b| b.items).map(|i| i.data).collect::<String>()).collect()
    }

    /// What Modal says about this workspace's costs: its rates, this month's summary (metered, billed, credits), and
    /// the last hours by object (SUPERCI_MODAL_TOKEN_ID/SECRET).
    #[test]
    #[ignore]
    fn live_modal_billing() {
        let session = super::Session::from_env().expect("SUPERCI_MODAL_TOKEN_ID and SUPERCI_MODAL_TOKEN_SECRET");
        let out = run_script(&session, r#"
import modal, datetime
w = modal.Workspace.from_context()
for name, call in [("rates", lambda: w.billing.rates()), ("summary", lambda: w.billing.summary()),
                   ("report", lambda: w.billing.report(start=datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(hours=12), resolution="h", tag_names=["*"]))]:
    try:
        r = call(); print("BILLING", name, repr(r) if name != "rates" else "\n".join("BILLING   " + l for l in str(r).splitlines()), flush=True)
    except Exception as e:
        print("BILLING", name, "unavailable:", type(e).__name__, str(e)[:200], flush=True)
"#, &[]);
        eprintln!("{}", out.lines().filter(|l| l.contains("BILLING") || l.contains("Error")).collect::<Vec<_>>().join("\n"));
        assert!(out.contains("BILLING rates"));
    }

    /// This month as Modal bills it, read directly (SUPERCI_MODAL_TOKEN_ID/SECRET).
    #[test]
    #[ignore]
    fn live_modal_month() {
        let m = super::month(&super::Session::from_env().expect("SUPERCI_MODAL_TOKEN_ID and SUPERCI_MODAL_TOKEN_SECRET")).unwrap();
        eprintln!("{m:?}");
        assert!(m.metered >= m.superci && m.metered >= m.billed);
    }

    /// Reaches Modal: starting a sign-in needs no account (run with --ignored).
    #[test]
    #[ignore]
    fn starts_a_sign_in() {
        let p = super::authorize("").expect("Modal answers");
        assert!(p.web_url.starts_with("https://"), "{}", p.web_url);
        println!("sign-in page: {}", p.web_url.split('?').next().unwrap_or_default());
    }
}
