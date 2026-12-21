# A container registry as ghcr.io answers for what anyone may read, standing in for it in reader.sh and start.sh:
# every file under the folder given is a blob, named by its own SHA-256, of repository `r` (and `norealm`, which
# refuses without saying where a token is had; `emptyrealm`, whose challenge names no realm; `deadrealm`, whose token
# service is not there; `failrealm`, `junkrealm` and `bare`, whose token service fails, answers what is not JSON (or cut short, `cutrealm`), or
# JSON with no token; `refuses`, which refuses even a fresh token; `hangup`, which hangs up on a request with one;
# `nohot`, which has every blob but the hot list's).
# `/locked/` is a folder that refuses (401) without being a registry. Tag `today` of `r` is a manifest naming the folder's index.json
# (`dev.superci.index`, as push-pieces.py tags one); tag `nothing`, one naming none. A blob is asked for with a token, taken from /token without a
# sign-in, and good for a few requests only (as ghcr.io's end); it answers with a redirect to another host, where the bytes are, which
# refuses a request that carries the token on (as the storage behind ghcr.io does). Tokens given: in tokens.txt, where it was started.
#   python3 registry.py <port> <folder> <requests a token is good for>
import hashlib, http.server, json, os, sys, threading
port, root, uses = int(sys.argv[1]), sys.argv[2], int(sys.argv[3])
blobs = {}
for d, _, files in os.walk(root):
    for f in files:
        p = os.path.join(d, f)
        blobs[hashlib.sha256(open(p, 'rb').read()).hexdigest()] = p
index = next((s for s, p in blobs.items() if os.path.basename(p) == 'index.json'), '')
hot = (json.load(open(blobs[index])).get('hot') or '').removeprefix('sha256:') if index else ''
realm = lambda path: 'Bearer realm="http://127.0.0.1:%d/%s",service="test",scope="repository:r:pull"' % (port, path)
lock, tokens, given = threading.Lock(), {}, [0]
class Registry(http.server.BaseHTTPRequestHandler):
    def answer(self, code, body=b'', headers={}):
        self.send_response(code)
        for k, v in headers.items(): self.send_header(k, v)
        self.send_header('Content-Length', str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_GET(self):
        p = self.path
        if p.startswith('/token?'):
            with lock:
                given[0] += 1; t = 't%d' % given[0]; tokens[t] = uses
                open('tokens.txt', 'w').write(str(given[0]))
            return self.answer(200, json.dumps({'token': t, 'expires_in': 300}).encode())
        if p.startswith('/token-fails?'): return self.answer(500, b'down')
        if p.startswith('/token-junk?'): return self.answer(200, b'not json')
        if p.startswith('/token-cut?'):
            # (Its answer cut short: it says more than it sends, and the connection ends.)
            self.send_response(200); self.send_header('Content-Length', '100'); self.end_headers(); self.wfile.write(b'{"tok'); self.wfile.flush()
            self.close_connection = True; return
        if p.startswith('/token-bare?'): return self.answer(200, b'{"expires_in": 300}')
        if p.startswith('/locked/'): return self.answer(401, b'')
        if p.startswith('/data/'):
            if self.headers.get('Authorization'): return self.answer(400, b'a token where none belongs')
            return self.answer(200, open(blobs[p[6:]], 'rb').read())
        for repo, said in [('r', realm('token')), ('nohot', realm('token')), ('refuses', realm('token')), ('norealm', None), ('emptyrealm', 'Bearer service="test"'),
                           ('deadrealm', 'Bearer realm="http://127.0.0.1:1/token"'), ('failrealm', realm('token-fails')), ('junkrealm', realm('token-junk')), ('cutrealm', realm('token-cut')), ('bare', realm('token-bare')), ('hangup', realm('token'))]:
            prefix, tags = '/v2/%s/blobs/sha256:' % repo, '/v2/%s/manifests/' % repo
            if not p.startswith((prefix, tags)): continue
            t = (self.headers.get('Authorization') or '').removeprefix('Bearer ')
            with lock:
                ok = tokens.get(t, 0) > 0 and repo != 'refuses'
                if ok: tokens[t] -= 1
            if not ok: return self.answer(401, b'{"errors":[{"code":"UNAUTHORIZED"}]}', {'WWW-Authenticate': said} if said else {})
            if repo == 'hangup': self.close_connection = True; return
            if p.startswith(tags):
                notes = {'today': {'dev.superci.index': 'sha256:' + index}, 'nothing': {}}.get(p[len(tags):])
                if notes is None: return self.answer(404, b'{"errors":[{"code":"MANIFEST_UNKNOWN"}]}')
                return self.answer(200, json.dumps({'schemaVersion': 2, 'layers': [], 'annotations': notes}, indent=1).encode(), {'Content-Type': 'application/vnd.oci.image.manifest.v1+json'})
            sum = p[len(prefix):]
            if sum not in blobs or (repo == 'nohot' and sum == hot): return self.answer(404, b'{"errors":[{"code":"BLOB_UNKNOWN"}]}')
            return self.answer(307, b'', {'Location': 'http://localhost:%d/data/%s' % (port, sum)})
        self.answer(404)
    def log_message(self, *a): pass
http.server.ThreadingHTTPServer(('127.0.0.1', port), Registry).serve_forever()
