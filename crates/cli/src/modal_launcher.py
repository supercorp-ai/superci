# A SuperCI launcher in your Modal workspace: one sandbox per job (GitHub's runner, registered just in time
# for that job), started when your control plane asks. It trusts that control plane the way AWS does: a token it signed
# (ES256, its public keys pinned here when the dashboard set this agent up), for this agent's URL, from its subject.
# Deployed by the SuperCI dashboard with Modal's own `modal deploy`; the sandboxes are Modal's official SDK.
import asyncio
import base64
import hashlib
import json
import os
import time
import warnings

# The image builder version every image here is built with (the runner's too), whatever the workspace's own is: the one
# SuperCI's Modal client was tested with (`IMAGE_BUILDER` in modal.rs). A client refuses a newer one than it knows, and
# a new workspace has Modal's newest. Read by Modal's client, so before it is imported.
os.environ["MODAL_IMAGE_BUILDER_VERSION"] = "__IMAGE_BUILDER__"

import modal

# What Modal says beside its answers (a client release it will stop taking): its client issues each as a ServerWarning.
# Heard here for the control plane, which keeps it for its status (`cloud:says`), so the dashboard says it before Modal
# stops taking it.
heard = []
_shown = warnings.showwarning


def hear(message, category, *rest, **kw):
    if issubclass(category, modal.exception.ServerWarning) and str(message) not in heard:
        heard.append(str(message))
    _shown(message, category, *rest, **kw)


warnings.showwarning = hear

TRUST = json.loads(base64.b64decode("__TRUST__"))  # {"issuer", "subject", "keys": {"keys": [...]}}

# __RUNNER_COMMAND__

NAME = "__NAME__"

app = modal.App(NAME)
web_image = modal.Image.debian_slim(python_version="3.12").pip_install("fastapi[standard]==0.118.0", "cryptography==46.0.1")
# GitHub's runner image; the runner refuses root unless told it may (sandboxes start as root). With what GitHub's own
# runners have that it lacks and common actions use: xz and zstd (setup-zig's and others' archives, the cache's), zip,
# jq, git, and a C compiler (a Rust or Node build links with it).
runner_image = (
    modal.Image.from_registry("ghcr.io/actions/actions-runner:latest")
    .dockerfile_commands(["USER root", "RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends xz-utils zstd zip unzip jq git wget build-essential pkg-config && rm -rf /var/lib/apt/lists/*"])
    .env({"RUNNER_ALLOW_RUNASROOT": "1"})
)

# An image of the control plane's own (`superci runner_images`): a registry's address, made FROM GitHub's runner image
# with what a repository's jobs use in it already. Modal makes it once and keeps it by its address (a tag pushed again is
# not fetched again). The one thing checked is the runner, which starts the job: an image without it is not made, and
# the job says why.
NO_RUNNER = "test -x /home/runner/run.sh || { echo 'This image has no GitHub runner at /home/runner/run.sh: make it FROM ghcr.io/actions/actions-runner' >&2; exit 1; }"


def job_image(reference=None, secret=None):
    """The image a job's sandbox starts from: GitHub's runner image, or one of the control plane's own at `reference`
    (`secret`: the name of a Modal Secret with REGISTRY_USERNAME and REGISTRY_PASSWORD, for a private registry)."""
    if not reference:
        return runner_image
    return (
        modal.Image.from_registry(reference, secret=modal.Secret.from_name(secret) if secret else None)
        .dockerfile_commands(["USER root", f"RUN {NO_RUNNER}"])
        .env({"RUNNER_ALLOW_RUNASROOT": "1"})
    )


def image_refused(reference, e):
    """What a job is told when Modal could not make a sandbox from an image of the control plane's own (it is not in
    its registry, its registry is private and its Secret is missing or wrong, or it has no runner), or None when what
    failed was not the image (a build cut short, or timed out, is tried again)."""
    said = str(e)
    if isinstance(e, modal.exception.NotFoundError) or (isinstance(e, modal.exception.RemoteError) and said.startswith("Image build") and " failed" in said):
        return (f"Modal could not start from the image {reference}: Modal must be able to pull it (a private registry with a Modal Secret, "
                f"see `superci help runner_images`), and it must be made FROM ghcr.io/actions/actions-runner. Modal: {said}")
    return None



# __OWN_IMAGES__

# Jobs as Modal Functions (`superci runners update modal --mode=function`): deployed apart, as `superci-jobs-<id>` (see
# modal_jobs.py), one Function per image, named by its address.
def function_name(reference=None, secret=None):
    """The Function a job's image runs as: `run` for GitHub's runner image, else `run_` and the first 12 hex digits of
    the SHA-256 of its address and Secret (the same in the control plane's and the launcher's code)."""
    if not reference:
        return "run"
    return "run_" + hashlib.sha256(f"{reference}\n{secret or ''}".encode()).hexdigest()[:12]


def cores_of(body):
    # The cores the control plane sends; a control plane before 0.26.0 sends none, only CPUs as GitHub counts them
    # (vCPUs), which it then took as Modal's cores of two each: so a launcher made by a newer CLI starts its jobs as
    # that control plane always did, until it is updated.
    return float(body["cores"]) if body.get("cores") else float(body.get("cpu") or 2) / 2


async def start_function(jobs, q, cores, ram_gb, max_minutes, gpu):
    """A job's runner as a preemptible Function call of the app `jobs`, told the link it says a preemption with; its
    call's id (`fc-…`). A Function not deployed (Function mode set, or an image changed, and not deployed since) is
    said, as Modal refusing it."""
    name = function_name(q.get("image"), q.get("image_secret"))
    try:
        f = modal.Function.from_name(jobs, name).with_options(cpu=(cores,) * 2, memory=(ram_gb * 1024,) * 2, timeout=max_minutes * 60, gpu=gpu)
        call = await f.spawn.aio(q["jit"], q.get("fail"), q.get("notice"), *([q["check"]] if q.get("check") else []))
    except modal.exception.NotFoundError as e:
        return None, (f"Modal refused: no Function {name} in the app {jobs} (Function mode deploys one per image: "
                      f"`superci runners create modal`, or `modal --account=WORKSPACE`, deploys them again). Modal: {e}")
    return call.object_id, None


async def stop_machine(id):
    """Ends a job's sandbox (`sb-…`) or Function call (`fc-…`, its container with it)."""
    if id.startswith("fc-"):
        await modal.FunctionCall.from_id(id).cancel.aio(terminate_containers=True)
    else:
        sandbox = await modal.Sandbox.from_id.aio(id)
        await sandbox.terminate.aio()


# (This launcher's own name, superci-runners-<id>, says its control plane's.)
FUNCTIONS = NAME.replace("superci-runners-", "superci-functions-", 1)

def b64url(s: str) -> bytes:
    return base64.urlsafe_b64decode(s + "=" * (-len(s) % 4))


def verify(authorization: str, audience: str) -> None:
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec
    from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature

    if not authorization.startswith("Bearer "):
        raise PermissionError("no token")
    header, payload, signature = authorization[7:].split(".")
    raw = b64url(signature)
    der = encode_dss_signature(int.from_bytes(raw[:32], "big"), int.from_bytes(raw[32:], "big"))
    for jwk in TRUST["keys"]["keys"]:
        key = ec.EllipticCurvePublicNumbers(int.from_bytes(b64url(jwk["x"]), "big"), int.from_bytes(b64url(jwk["y"]), "big"), ec.SECP256R1()).public_key()
        try:
            key.verify(der, f"{header}.{payload}".encode(), ec.ECDSA(hashes.SHA256()))
        except InvalidSignature:
            continue
        claims = json.loads(b64url(payload))
        if claims.get("exp", 0) < time.time():
            raise PermissionError("expired")
        if claims.get("iss") != TRUST["issuer"] or claims.get("sub") != TRUST["subject"] or claims.get("aud") != audience:
            raise PermissionError("token for another agent or control plane")
        return
    raise PermissionError("bad token")


@app.function(image=web_image)
@modal.concurrent(max_inputs=50)
@modal.asgi_app(label=NAME)
def web():
    from fastapi import FastAPI, HTTPException, Request

    api = FastAPI()

    async def check(request: Request) -> dict:
        audience = f"https://{request.url.hostname}"
        try:
            verify(request.headers.get("authorization", ""), audience)
        except PermissionError as e:
            raise HTTPException(status_code=401, detail=f"not allowed: {e}")
        return await request.json()

    @api.get("/health")
    async def health():
        return {"agent": "modal"}

    @api.post("/launch")
    async def launch(request: Request):
        body = await check(request)
        size = dict(cpu=(cores_of(body),) * 2, memory=(int(body.get("ram_gb") or 8) * 1024,) * 2, timeout=int(body.get("max_minutes", 70)) * 60, gpu=body.get("gpu"))
        if "order" in body:
            try:
                sandbox = await own_sandbox(app, body, **size)
            except (modal.exception.InvalidError, modal.exception.NotFoundError, modal.exception.RemoteError) as e:
                raise HTTPException(status_code=400, detail=f"Modal: {e}")
            return {"id": sandbox.object_id, "kind": "sandbox"} if sandbox else {"fetching": True}
        if "jit" not in body:  # GitLab's jobs run in Docker, which Modal's sandboxes do not have
            raise HTTPException(status_code=400, detail="Modal runs no Docker for GitLab jobs")
        if body.get("function"):
            id, error = await start_function(FUNCTIONS, body, cores_of(body), int(body.get("ram_gb") or 8), int(body.get("max_minutes", 70)), body.get("gpu"))
            if error:
                raise HTTPException(status_code=400, detail=error)
            # (A launcher from before Function mode says back a sandbox: the control plane stops it, see `kind`.)
            return {"id": id, "kind": "function", "image": body.get("image")}
        try:
            image = job_image(body.get("image"), body.get("image_secret"))
            if body.get("image") and body.get("waits") and not await fetched(app, body["image"], image, body["waits"]):
                return {"fetching": True}
            sandbox = await modal.Sandbox.create.aio(
                *runner_command(body["jit"], body.get("fail"), body.get("check"), body),
                app=app, image=image, workdir="/home/runner",
                # The cores the control plane sends: as many as the CPUs the job asks for, as a job sees them (one a
                # core, see providers/modal). Held to what it asks for, so it is billed exactly that (Modal bills the
                # higher of reserved and used).
                # Its GPU: one of Modal's ("T4", "L4", …), or none.
                **size,
            )
        except modal.exception.InvalidError as e:
            # Modal refuses what was asked (a GPU without a payment method on the workspace): said as it says it.
            raise HTTPException(status_code=400, detail=f"Modal: {e}")
        except (modal.exception.NotFoundError, modal.exception.RemoteError) as e:
            refused = body.get("image") and image_refused(body["image"], e)
            if not refused:
                raise
            raise HTTPException(status_code=400, detail=refused)
        # (The image it started from, said back: a control plane knows a launcher from before images of one's own by
        # its saying none.)
        return {"id": sandbox.object_id, "kind": "sandbox", "image": body.get("image")}

    @api.post("/snapshot")
    async def snapshot(request: Request):
        body = await check(request)
        try:
            return {"snapshot": await keep_disk(body["id"])}
        except modal.exception.Error as e:
            raise HTTPException(status_code=400, detail=f"Modal: {e}")

    @api.post("/stop")
    async def stop(request: Request):
        body = await check(request)
        await stop_machine(body["id"])
        return {"stopped": True, "cloud_says": heard[-10:]}

    return api
