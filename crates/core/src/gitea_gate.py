# What stands before Docker on a machine whose queue has rules. Gitea hands a waiting job to any runner with its label, so the
# job this machine's runner took may be one its queue refuses. The runner reaches Docker through here alone: until the
# control plane, asked with this machine's own link, has looked up which job that is and said it may run, only "is Docker up"
# is answered. Refused, every request is, with why, which the runner writes in the job's log: no image is pulled,
# no service and no step starts.
import json, os, re, socket, sys, threading, time, urllib.request

AT, LINK = sys.argv[1:3]
DOCKER = os.environ.get("SUPERCI_GATE_DOCKER", "/var/run/docker.sock")
WAITS = float(os.environ.get("SUPERCI_GATE_WAITS", "90"))
UP = re.compile(r"^(GET|HEAD) (/v[0-9.]+)?/(_ping|version|info)(\?\S*)? HTTP/1\.[01]$")
lock, said = threading.Lock(), None


def may_run():
    """"" once the job may run, else why not. Kept once the control plane has said either."""
    global said
    with lock:
        end, last = time.time() + WAITS, "the control plane did not answer"
        while said is None:
            try:
                with urllib.request.urlopen(urllib.request.Request(LINK, data=b"", method="POST"), timeout=20) as r:
                    answer = r.read(4000).decode("utf-8", "replace").strip() if r.status == 200 else ""
                if answer == "ok":
                    said = ""
                elif answer.startswith("no: "):
                    said = answer[4:]
                elif answer:
                    last = answer
            except Exception as e:
                last = "the control plane did not answer (%s)" % type(e).__name__
            if said is None:
                if time.time() > end:
                    return last
                time.sleep(1)
        return said


def pour(a, b):
    try:
        while True:
            d = a.recv(65536)
            if not d:
                break
            b.sendall(d)
    except OSError:
        pass
    try:
        b.shutdown(socket.SHUT_WR)
    except OSError:
        pass


def serve(c):
    with c:
        head = b""
        while b"\r\n\r\n" not in head:
            d = c.recv(65536)
            if not d or len(head) > 65536:
                return
            head += d
        lines = head.split(b"\r\n\r\n", 1)[0].decode("latin-1").split("\r\n")
        up = UP.match(lines[0])
        if not up or said == "":
            why = may_run()
            if why:
                body = json.dumps({"message": "SuperCI did not run this job: " + why}).encode()
                c.sendall(b"HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: %d\r\n\r\n" % len(body) + body)
                return
            up = None
        with socket.socket(socket.AF_UNIX) as d:
            d.connect(DOCKER)
            if up:
                # This one request and no other on its connection: what comes after it would not be looked at.
                kept = [line for line in lines if not line.lower().startswith(("connection:", "content-length:", "transfer-encoding:", "upgrade:"))]
                d.sendall("\r\n".join(kept + ["Connection: close", "", ""]).encode("latin-1"))
                pour(d, c)
                return
            d.sendall(head)
            t = threading.Thread(target=pour, args=(c, d), daemon=True)
            t.start()
            pour(d, c)
            t.join()


def quiet(c):
    try:
        serve(c)
    except OSError:
        pass


if os.path.exists(AT):
    os.unlink(AT)
door = socket.socket(socket.AF_UNIX)
door.bind(AT)
os.chmod(AT, 0o600)
door.listen(64)
while True:
    threading.Thread(target=quiet, args=(door.accept()[0],), daemon=True).start()
