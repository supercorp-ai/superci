# What modal_launcher.py and modal_plane.py start a job's sandbox from: GitHub's runner image, or an image of the
# control plane's own (`superci runner_images`). Run by `modal::tests` with the file's source on stdin and its kind
# ("launcher" or "plane") as the argument, against stand-ins for Modal and FastAPI: nothing reaches Modal.
import asyncio, os, subprocess, sys, tempfile, types
from unittest import mock

# Modal and FastAPI as stand-ins: what the file asks of them is recorded, nothing is called.
modal = mock.MagicMock()
class NotFoundError(Exception): pass
class RemoteError(Exception): pass
class InvalidError(Exception): pass
modal.exception.NotFoundError, modal.exception.RemoteError, modal.exception.InvalidError = NotFoundError, RemoteError, InvalidError
class HTTPException(Exception):
    def __init__(self, status_code, detail): self.status_code, self.detail = status_code, detail
routes = {}
class FastAPI:
    def _route(self, path, **_):
        def keep(f): routes[path] = f; return f
        return keep
    get = post = api_route = _route
fastapi = types.ModuleType("fastapi")
fastapi.FastAPI, fastapi.HTTPException, fastapi.Request, fastapi.Response = FastAPI, HTTPException, object, object
sys.modules["modal"], sys.modules["fastapi"] = modal, fastapi
# (Modal's decorators give back what they decorate, so the launcher's routes are its own functions.)
same = lambda *_, **__: (lambda f: f)
modal.App.return_value.function, modal.concurrent, modal.asgi_app = same, same, same
kind, source = sys.argv[1], sys.stdin.read()
ns = {"__name__": "superci_" + kind}
exec(compile(source, kind, "exec"), ns)
job_image, image_refused, NO_RUNNER = ns["job_image"], ns["image_refused"], ns["NO_RUNNER"]
# (A control plane's jobs' own app: found by Modal's client, here a stand-in.)
if "jobs" in ns:
    async def jobs(): return modal.App.lookup.return_value
    ns["jobs"] = jobs

# GitHub's runner image unless one is named; one named is from its registry, with its Secret, checked for the runner.
assert job_image() is ns["runner_image"] and job_image(None, "s") is ns["runner_image"]
modal.reset_mock()
job_image("ghcr.io/acme/ci@sha256:0f1e", "ghcr-read")
modal.Secret.from_name.assert_called_once_with("ghcr-read")
modal.Image.from_registry.assert_called_once_with("ghcr.io/acme/ci@sha256:0f1e", secret=modal.Secret.from_name.return_value)
built = modal.Image.from_registry.return_value
built.dockerfile_commands.assert_called_once_with(["USER root", "RUN " + NO_RUNNER])
built.dockerfile_commands.return_value.env.assert_called_once_with({"RUNNER_ALLOW_RUNASROOT": "1"})
modal.reset_mock()
job_image("docker.io/acme/node-ci:22")
modal.Image.from_registry.assert_called_once_with("docker.io/acme/node-ci:22", secret=None)
modal.Secret.from_name.assert_not_called()

# The check fails an image without the runner, saying why, and passes one with it.
no = subprocess.run(["sh", "-c", NO_RUNNER.replace("/home/runner/run.sh", "/nonexistent/run.sh")], capture_output=True, text=True)
assert no.returncode == 1 and "has no GitHub runner" in no.stderr and "FROM ghcr.io/actions/actions-runner" in no.stderr, no
with tempfile.TemporaryDirectory() as d:
    run = os.path.join(d, "run.sh")
    open(run, "w").write("#!/bin/sh\n"); os.chmod(run, 0o755)
    assert subprocess.run(["sh", "-c", NO_RUNNER.replace("/home/runner/run.sh", run)]).returncode == 0

# What Modal says of an image it could not make is said with the image; a build cut short is not (it is tried again).
assert "ghcr.io/acme/ci:1" in image_refused("ghcr.io/acme/ci:1", RemoteError("Image build for im-1 failed. See build logs for more details."))
assert "FROM ghcr.io/actions/actions-runner" in image_refused("x/y:1", NotFoundError("Secret 'ghcr-read' not found"))
assert image_refused("x/y:1", RemoteError("Image build for im-1 terminated due to external shut-down. Please try again.")) is None
assert image_refused("x/y:1", RemoteError("Image build for im-1 timed out.")) is None
assert image_refused("x/y:1", RemoteError("something else failed")) is None

async def launches(fails, **asked):
    """A sandbox started as /launch (the launcher) or sandbox_start (a Modal control plane) asks: what Modal was asked,
    and the answer, as the control plane gets it."""
    modal.reset_mock()
    modal.Sandbox.create.aio = mock.AsyncMock(side_effect=fails, return_value=mock.Mock(object_id="sb-1"))
    q = {"jit": "J", "cpu": 2, "cores": 2, "ram_gb": 8, "max_minutes": 60, **asked}
    if kind == "launcher":
        ns["verify"] = lambda *_: None
        ns["web"]()
        request = mock.Mock(headers={"authorization": "Bearer t"}, url=mock.Mock(hostname="l.example"), json=mock.AsyncMock(return_value=q))
        try:
            said = await routes["/launch"](request)
        except HTTPException as e:
            said = {"error": e.detail, "status": e.status_code}
    else:
        said = await ns["plane"].answer({"op": "sandbox_start", **q})
    return modal.Sandbox.create.aio.call_args, said

def launched(*a, **k): return asyncio.run(launches(*a, **k))

for image in [None, "ghcr.io/acme/ci:1"]:
    call, said = launched(None, **({"image": image, "image_secret": "ghcr-read"} if image else {}))
    assert said == ({"id": "sb-1", "kind": "sandbox", "image": image} if kind == "launcher" else {"id": "sb-1"}), said
    assert call.args[:2] == ("bash", "-c") and "machine='Modal, 2 CPU, 8 GB'" in call.args[2], call
    assert call.args[4] == "J" and call.kwargs["workdir"] == "/home/runner", call
    # (The cores the control plane sends, held to: a 2-CPU job sees 2.)
    assert call.kwargs["cpu"] == (2.0, 2.0), call
    if image:
        modal.Image.from_registry.assert_called_once_with(image, secret=modal.Secret.from_name.return_value)
        modal.Secret.from_name.assert_called_once_with("ghcr-read")
    else:
        modal.Image.from_registry.assert_not_called()
# (A launcher asked by a control plane before 0.26.0, which sends no cores: Modal's cores of two CPUs each, as it was.)
if kind == "launcher":
    call, _ = launched(None, cpu=4, cores=None)
    assert call.kwargs["cpu"] == (2.0, 2.0), call
# An image Modal could not make fails the job, saying why; the same with no image of its own is Modal's to say.
_, said = launched(RemoteError("Image build for im-1 failed. See build logs for more details."), image="ghcr.io/acme/ci:1")
assert said["error"].startswith("Modal could not start from the image ghcr.io/acme/ci:1:") and said.get("status", 400) == 400, said
try:
    launched(RemoteError("Image build for im-1 failed."))
    raise AssertionError("not raised")
except RemoteError:
    pass

# An image Modal fetches the first time takes it longer than a control plane waits: one that asks again (`waits`) is told
# so, and nothing is started; asked again, the same fetch is waited for. One from before that waits as it did.
async def fetches():
    go, asked = asyncio.Event(), []
    async def build(app):
        asked.append(app)
        await go.wait()
    async def ask(**q):
        q = {"jit": "J", "cpu": 2, "cores": 2, "ram_gb": 8, "max_minutes": 60, "image": "ghcr.io/acme/large:1", **q}
        if kind == "launcher":
            request = mock.Mock(headers={"authorization": "Bearer t"}, url=mock.Mock(hostname="l.example"), json=mock.AsyncMock(return_value=q))
            return await routes["/launch"](request)
        return await ns["plane"].answer({"op": "sandbox_start", **q})
    modal.reset_mock()
    modal.App.lookup.aio = mock.AsyncMock(return_value="the app")
    modal.Sandbox.create.aio = mock.AsyncMock(return_value=mock.Mock(object_id="sb-1"))
    image = modal.Image.from_registry.return_value.dockerfile_commands.return_value.env.return_value
    image.build.aio, image.object_id = build, "im-1"
    own = {"order": "{}", "start": "S"}
    for q in [{}, own, {}]:
        assert await ask(waits=0.01, **q) == {"fetching": True}
    assert len(asked) == 1 and not modal.Sandbox.create.aio.called, asked
    go.set()
    assert (await ask(waits=5))["id"] == "sb-1" and (await ask(waits=0.01, **own))["id"] == "sb-1" and len(asked) == 1
    assert modal.Sandbox.create.aio.call_args.kwargs["env"] == {"SUPERCI_BUILD": "im-1"}
    # One that cannot be fetched is said, and tried again when asked again.
    async def refused(app): raise NotFoundError("no such image")
    image.build.aio = refused
    for _ in range(2):
        try:
            said = await ask(waits=5, image="ghcr.io/acme/none:1")
        except HTTPException as e:
            said = {"error": e.detail}
        assert "could not start from the image ghcr.io/acme/none:1" in said["error"], said
asyncio.run(fetches())
print("ok", kind)
