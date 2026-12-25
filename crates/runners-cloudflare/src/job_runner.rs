//! One job's runner, in a container of its own: GitHub's runner image (or GitLab's runner) with a configuration that
//! runs exactly one job; it ends when the job ends, when asked, or at its time bound. The same in the launcher's Worker
//! and in the control plane's (which starts its jobs' containers itself), compiled into each.
use js_sys::{Array, Function, Object, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use worker::*;

/// A Durable Object's id (64 hex digits), not a name.
pub fn is_object_id(s: &str) -> bool { s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) }

/// (`starts`: how many times its container was started, so that what an earlier one's disk became is not taken for
/// this one's.)
#[durable_object]
pub struct JobRunner { state: State, starts: std::rc::Rc<std::cell::Cell<u64>> }

impl DurableObject for JobRunner {
    fn new(state: State, _env: Env) -> Self { JobRunner { state, starts: Default::default() } }

    async fn fetch(&self, mut req: Request) -> Result<Response> {
        let container = self.state.container().ok_or("no container for this runner")?;
        let body: serde_json::Value = req.json().await?;
        if req.path() == "/stop" {
            // (A stop Cloudflare fails: said, for the one who asked to try again.)
            if container.running() { if let Err(e) = container.destroy(None).await { return Response::error(format!("the container did not stop: {e}"), 502) } }
            self.state.storage().delete_alarm().await?;
            return Response::from_json(&serde_json::json!({ "stopped": true }))
        }
        if req.path() == "/snapshot" { return self.snapshot(&container).await }
        let jit = body["jit"].as_str().unwrap_or_default();
        if jit.is_empty() && !body["gitlab"].is_object() && !body["order"].is_string() { return Response::error("no runner configuration", 400) }
        let name = body["name"].as_str().unwrap_or_default();
        // A start is always a fresh runner: one left from a start that failed half-way goes first.
        if container.running() { let _ = container.destroy(Some("starting again")).await; }
        self.starts.set(self.starts.get() + 1);
        self.state.storage().delete(DISK).await?;
        if let Err(e) = start_runner(&container, jit, &body).await { console_error!("{e}"); return Response::error(e.to_string(), 502) }
        let minutes = body["max_minutes"].as_u64().unwrap_or(70);
        self.state.storage().set_alarm(std::time::Duration::from_secs(minutes * 60)).await?;
        Response::from_json(&serde_json::json!({ "id": name, "kind": "container" }))
    }

    /// The time bound: whatever still runs ends.
    async fn alarm(&self) -> Result<Response> {
        if let Some(c) = self.state.container() { if c.running() { c.destroy(Some("time bound")).await? } }
        Response::ok("ended")
    }
}

/// Where what became of a container's disk is written down.
const DISK: &str = "disk";

impl JobRunner {
    /// Has this container's whole disk kept for others to start from, and says its id; said without one while that goes
    /// on (asked again then: a control plane waits for an answer less long than a large disk takes).
    async fn snapshot(&self, container: &Container) -> Result<Response> {
        let storage = self.state.storage();
        if storage.get::<serde_json::Value>(DISK).await?.is_none() {
            storage.put(DISK, serde_json::json!({})).await?;
            let options = Object::new();
            set(&options, "name", &"superci".into());
            let kept = js_sys::Promise::resolve(&operation(container, "snapshotContainer").call1(container.as_ref(), &options).map_err(|e| Error::RustError(js_message(&e)))?);
            let (to, starts, of) = (self.state.storage(), self.starts.clone(), self.starts.get());
            self.state.wait_until(async move {
                let said = match wasm_bindgen_futures::JsFuture::from(kept).await {
                    Ok(s) => {
                        let of = |k: &str| Reflect::get(&s, &k.into()).unwrap_or(JsValue::UNDEFINED);
                        serde_json::json!({ "snapshot": of("id").as_string(), "bytes": of("size").as_f64().map(|n| n as u64) })
                    }
                    Err(e) => serde_json::json!({ "error": js_message(&e) }),
                };
                // (Started again meanwhile: a word on the earlier container's disk.)
                if starts.get() == of { let _ = to.put(DISK, said).await; }
            });
        }
        for _ in 0..60 {
            let said = storage.get::<serde_json::Value>(DISK).await?.unwrap_or_default();
            if let Some(e) = said["error"].as_str() { return Response::error(format!("the disk was not kept: {e}"), 502) }
            if said["snapshot"].is_string() { return Response::from_json(&said) }
            Delay::from(std::time::Duration::from_millis(250)).await
        }
        Response::from_json(&serde_json::json!({}))
    }
}

/// One field of an object made here (a plain object's field is always set).
fn set(o: &Object, k: &str, v: &JsValue) { Reflect::set(o, &k.into(), v).expect("a field of a plain object"); }

/// One of the container's own operations, as Cloudflare's runtime has them.
fn operation(container: &Container, name: &str) -> Function {
    Reflect::get(container.as_ref(), &name.into()).ok().and_then(|f| f.dyn_into().ok()).expect("an operation of Cloudflare's containers")
}

/// Starts GitHub's runner: `/home/runner/run.sh` with a just-in-time configuration runs exactly one job. The container
/// is sized for the job, from the runner image the Worker names (Cloudflare's per-container scheduling).
async fn start_runner(container: &Container, jit: &str, body: &serde_json::Value) -> Result<()> {
    let options = Object::new();
    let n = |k: &str, d: u64| body[k].as_u64().unwrap_or(d) as f64;
    let (cpu, ram) = (n("cpu", 4), n("ram_gb", 12));
    let image = Reflect::get(container.as_ref(), &"images".into()).ok().filter(|i| i.is_object()).and_then(|i| Reflect::get(&i, &"runner".into()).ok()).filter(|i| !i.is_undefined());
    let image = image.ok_or("this Worker names no runner image: update the control plane from the dashboard")?;
    if body["gitlab"].is_object() { gitlab_options(&options, body) }
    else if let Some(order) = body["order"].as_str() {
        // A job with an image of its own: its start script, which the control plane writes, has the rest.
        set(&options, "entrypoint", &Array::of3(&"bash".into(), &"-c".into(), &body["start"].as_str().unwrap_or_default().into()));
        let env = Object::new();
        set(&env, "SUPERCI_ORDER", &order.into());
        set(&env, "SUPERCI_DOCKER", &superci_core::docker::WRAPPER.into());
        if let Some(i) = body["image_url"].as_str().and_then(superci_core::plane::image_address) { set(&env, "SUPERCI_IMAGE", &i.into()); }
        set(&options, "env", &env);
    }
    else {
        // GitHub's runner, with Docker that works here (see superci_core::docker).
        set(&options, "entrypoint", &Array::of3(&"bash".into(), &"-c".into(), &superci_core::docker::start().into()));
        let env = Object::new();
        set(&env, "SUPERCI_SIZE", &format!("{cpu} CPU, {ram} GB").into());
        set(&env, "SUPERCI_JIT", &jit.into());
        set(&env, "SUPERCI_DOCKER", &superci_core::docker::WRAPPER.into());
        // A failing runner (a job nothing here can run): why, for its job-started hook.
        if let Some(why) = body["fail"].as_str() { set(&env, "SUPERCI_FAIL", &why.into()); }
        // A queue with rules: the hook that asks whether the job it is given may use it (base64 of its script).
        // (One that is not base64 fails the job: never run without its check.)
        if let Some(check) = body["check"].as_str() {
            if check.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)) { set(&env, "SUPERCI_CHECK", &check.into()) }
            else { set(&env, "SUPERCI_FAIL", &"OjplcnJvciB0aXRsZT1TdXBlckNJIGRpZCBub3QgcnVuIHRoaXMgam9iOjppdHMgcXVldWUgY2hlY2sgd2FzIG5vdCByZWFkYWJsZQ==".into()) }
        }
        // GitHub's full image, loaded as it is read (checked again here: it goes into the start script's environment).
        if let Some(i) = body["image_url"].as_str().and_then(superci_core::plane::image_address) { set(&env, "SUPERCI_IMAGE", &i.into()); }
        set(&options, "env", &env);
    }
    set(&options, "enableInternet", &JsValue::TRUE);
    // (Started from a kept disk, which says itself what it was made on; or from the image.)
    match body["from"].as_str() {
        Some(id) => { let kept = Object::new(); set(&kept, "id", &id.into()); set(&options, "containerSnapshot", &kept) }
        None => set(&options, "image", &image),
    }
    let instance = Object::new();
    set(&instance, "vcpu", &cpu.into());
    set(&instance, "memoryMib", &(ram * 1024.0).into());
    set(&instance, "diskMb", &(n("disk_gb", 20) * 1000.0).into());
    set(&options, "instance", &instance);
    // A start that fails (an image or size Cloudflare refuses) says so, rather than leaving the job waiting.
    let started = operation(container, "start").call1(container.as_ref(), &options).map_err(|e| Error::RustError(format!("the container did not start: {}", js_message(&e))))?;
    if let Ok(promise) = started.dyn_into::<js_sys::Promise>() {
        wasm_bindgen_futures::JsFuture::from(promise).await.map_err(|e| Error::RustError(format!("the container did not start: {}", js_message(&e))))?;
    }
    // Cloudflare stops a container soon after its Durable Object goes idle unless told otherwise: it runs until the job
    // ends (or its time bound; Cloudflare's longest is 6 hours).
    let minutes = body["max_minutes"].as_u64().unwrap_or(70).min(360);
    // Cloudflare can answer "temporarily unavailable" right after a start: asked again, three times, a second apart.
    let keep = operation(container, "setInactivityTimeout");
    let mut tries = 0;
    loop {
        let last = match keep.call1(container.as_ref(), &((minutes * 60_000) as f64).into()) {
            Err(e) => js_message(&e),
            Ok(kept) => match kept.dyn_into::<js_sys::Promise>() {
                Ok(promise) => match wasm_bindgen_futures::JsFuture::from(promise).await { Ok(_) => return Ok(()), Err(e) => js_message(&e) },
                Err(_) => return Ok(()),
            },
        };
        tries += 1;
        if tries == 4 { return Err(Error::RustError(format!("the container cannot be kept running: {last}"))) }
        Delay::from(std::time::Duration::from_secs(1)).await
    }
}

/// What a JavaScript error says (its message), not how it is built.
fn js_message(e: &JsValue) -> String {
    match e.dyn_ref::<js_sys::Error>() {
        Some(err) => String::from(err.message()),
        None => e.as_string().unwrap_or_else(|| js_sys::JSON::stringify(e).map(String::from).unwrap_or_else(|_| "an error without a message".into())),
    }
}

/// The containers of one size from before 0.5.0: the class stays (Cloudflare keeps its namespace), with nothing in it.
#[durable_object]
pub struct Runner { _state: State }

impl DurableObject for Runner {
    fn new(state: State, _env: Env) -> Self { Runner { _state: state } }
    async fn fetch(&self, _req: Request) -> Result<Response> { Response::error("superseded by JobRunner", 410) }
}

/// GitLab's runner for one job, in Docker on the container's own network (no bridge networks here). The token and URL go
/// in the environment, not the command line.
fn gitlab_options(options: &Object, body: &serde_json::Value) {
    let gl = &body["gitlab"];
    set(options, "entrypoint", &Array::of3(&"bash".into(), &"-c".into(), &superci_core::gitlab::RUNNER_SCRIPT.into()));
    let env = Object::new();
    set(&env, "GL_URL", &gl["url"].as_str().unwrap_or_default().into());
    set(&env, "GL_TOKEN", &gl["token"].as_str().unwrap_or_default().into());
    set(&env, "DOCKERD_FLAGS", &"--iptables=false --ip6tables=false --ip-forward=false".into());
    set(&env, "GL_RUNNER_FLAGS", &"--docker-network-mode host".into());
    set(options, "env", &env);
}
