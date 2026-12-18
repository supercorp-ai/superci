#!/bin/bash
# The files a usual job opens first, on GitHub's own runner (the image as it is copied): the shell, git, the usual
# tools and each version of the set-up actions' tool cache, each run once under strace. One path a line, in the order
# first opened, regular files only (links followed), without the leading /. A Cloudflare job's image keeps them last,
# together, so that the start fetches them in one run of pieces (see squash.py).
#   bash hot-paths.sh > hot-paths.txt
set -u
log=$(mktemp -d)
n=0
try() { n=$((n + 1)); timeout 120 strace -f -qq -e trace=openat,open,execve -e status=successful -o "$log/$n" "$@" > /dev/null 2>&1 || true; }
work=$(mktemp -d) && cd "$work" || exit 1
try bash -lc 'echo; sed -n 1p /etc/environment; awk 1 /etc/os-release; grep -c . /etc/passwd; sort /etc/group | head -1'
try git init -q repo
try sh -c 'cd repo && echo a > a && git add a && git -c user.email=a@b -c user.name=a commit -qm a && git log --oneline && git status'
try sudo -n true
try curl --version
try sh -c 'echo x | gzip | gunzip; echo x | xz | unxz; echo x | zstd | unzstd; tar --version; unzip -v; zip -v'
try jq --version
try node -e 'require("https"); require("crypto"); require("zlib")'
try npm --version
try npx --version
try yarn --version
try python3 -c 'import ssl, json, sqlite3, venv, ctypes, hashlib, urllib.request'
try pip --version
try pipx --version
try go version
try java -version
try javac -version
try mvn -v
try gradle --version
try dotnet --info
try docker version
try docker compose version
try sh -c 'printf "int main(){return 0;}" > t.c && gcc t.c -o t && ./t && cc --version && g++ --version && make --version && cmake --version'
try clang --version
try rustc --version
try cargo --version
try ruby -e 'require "json"; require "openssl"'
try gem --version
try php -r 'echo 1;'
try perl -MJSON::PP -e 1
try kubectl version --client
try gh --version
try aws --version
# (Each version the set-up actions pick from, as setup-node, setup-python and setup-go run it.)
for d in /opt/hostedtoolcache/node/*/x64; do try "$d/bin/node" -e 'require("https")'; try "$d/bin/npm" --version; done
for d in /opt/hostedtoolcache/Python/*/x64; do try "$d/bin/python3" -c 'import ssl, json, venv'; done
for d in /opt/hostedtoolcache/go/*/x64; do try "$d/bin/go" version; done
cat "$log"/* | python3 -c '
import os, re, sys
seen = set()
for line in sys.stdin:
    m = re.search(r"(?:openat\([^,]+, |open\(|execve\()\"([^\"]+)\"", line)
    if not m: continue
    p = os.path.realpath(m.group(1))
    if p in seen or not os.path.isfile(p) or p.startswith(("/proc/", "/sys/", "/dev/", "/tmp/", "/run/", os.getcwd())): continue
    seen.add(p)
    print(p.lstrip("/"))
'
rm -rf "$log" "$work"
