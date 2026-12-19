# What Modal is asked for each job a control plane sends: run by tests/planes.rs with the program's kind ("launcher", the
# Modal runners' launcher; "plane", a control plane on Modal), its source's path and its runner command's (put in as
# the CLI puts it in when it deploys) as arguments, and the bodies the
# control plane sent (a JSON list) on stdin. Against stand-ins for Modal and FastAPI: nothing reaches Modal. Prints, for
# each body, what was made (a sandbox or a Function call) and with what cores, memory, GPU and time.
import asyncio, json, sys, types
from unittest import mock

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
same = lambda *_, **__: (lambda f: f)
modal.App.return_value.function, modal.concurrent, modal.asgi_app = same, same, same
import base64
kind, path, runner = sys.argv[1], sys.argv[2], sys.argv[3]
source = open(path).read().replace("# __RUNNER_COMMAND__", open(runner).read())
for name, value in {"__TRUST__": base64.b64encode(b"{}").decode(), "__NAME__": "superci-runners-abc", "__PLANE_ID__": "abc", "__LABEL__": "superci", "__JOBS__": "superci-jobs-abc"}.items():
    source = source.replace(f'"{name}"', json.dumps(value))
ns = {"__name__": "superci_" + kind}
exec(compile(source, path, "exec"), ns)
if "jobs" in ns:
    async def jobs(): return modal.App.lookup.return_value
    ns["jobs"] = jobs
if kind == "launcher":
    ns["verify"] = lambda *_: None
    ns["web"]()

def made(call, what):
    if call is None: return None
    k = call.kwargs
    # (What the sandbox runs, the job's environment: its command, with the runner's configuration in it.)
    return {"made": what, "cores": list(k.get("cpu") or []), "memory_mb": list(k.get("memory") or []), "gpu": k.get("gpu"), "timeout_s": k.get("timeout"),
            "command": "\n".join(str(a) for a in call.args), "workdir": k.get("workdir")}

async def ask(body):
    modal.reset_mock()
    modal.Sandbox.create.aio = mock.AsyncMock(return_value=mock.Mock(object_id="sb-1"))
    modal.Function.from_name.return_value.with_options.return_value.spawn.aio = mock.AsyncMock(return_value=mock.Mock(object_id="fc-1"))
    try:
        if kind == "launcher":
            request = mock.Mock(headers={"authorization": "Bearer t"}, url=mock.Mock(hostname="l.example"), json=mock.AsyncMock(return_value=body))
            said = await routes["/launch"](request)
        else:
            said = await ns["plane"].answer({"op": "sandbox_start", **body})
    except HTTPException as e:
        said = {"error": e.detail}
    except Exception as e:
        said = {"error": f"{type(e).__name__}: {e}"}
    options = modal.Function.from_name.return_value.with_options
    return {"said": {k: v for k, v in (said or {}).items() if k == "error"},
            "asked": made(modal.Sandbox.create.aio.call_args, "sandbox") or made(options.call_args, "function")}

print(json.dumps([asyncio.run(ask(b)) for b in json.load(sys.stdin)]))
