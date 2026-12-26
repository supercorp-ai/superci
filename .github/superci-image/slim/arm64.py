"""GitHub's files of its small image, made to build it for arm64: GitHub has it for x64 alone, and its installers name
that. What each fetches is the same program's own arm64 build. Where GitHub changes one of these lines this stops, so
that none is left as it was; the image is then checked by GitHub's own test, as the x64 one is.

  python3 arm64.py FOLDER    (GitHub's images/ubuntu-slim, changed in place)
"""
import pathlib
import re
import sys

top = pathlib.Path(sys.argv[1])
# Ubuntu 22.04's own package, by the SHA-512 its signed index has for arm64 (GitHub checks x64's likewise).
ICU = "14ebf6ca091cdbda96aa15821eb02a72dc2156d5bcfa820e7cb9dad5e528f31452d9bdbd806c0cbd49b4d3a4d8dedc28ae52053727810e0ad74fd31bcf9b623c"
# (Microsoft's packages for Ubuntu have no PowerShell for arm64: its release's archive, as GitHub's arm64 machines have
# it. The newest of the version GitHub's file names.)
PWSH = r'''pwsh_tag=$(get_github_api_json "repos/PowerShell/PowerShell/releases?per_page=100" | jq -r --arg v "v$pwsh_version." '[.[] | select(.prerelease == false) | .tag_name | select(startswith($v))][0] // empty')
[ -n "$pwsh_tag" ] || { echo "PowerShell has no release of $pwsh_version"; exit 1; }
pwsh_name="powershell-${pwsh_tag#v}-linux-arm64.tar.gz"
pwsh_base="https://github.com/PowerShell/PowerShell/releases/download/$pwsh_tag"
pwsh_archive=$(download_with_retry "$pwsh_base/$pwsh_name")
pwsh_hash=$(curl -fsSL --retry 5 "$pwsh_base/hashes.sha256" | tr -d '\r\0' | grep -F "$pwsh_name" | grep -oiE '[0-9a-f]{64}' | head -1)
use_checksum_comparison "$pwsh_archive" "$pwsh_hash"
mkdir -p /opt/microsoft/powershell/7
tar -xzf "$pwsh_archive" -C /opt/microsoft/powershell/7
chmod 755 /opt/microsoft/powershell/7/pwsh
ln -sf /opt/microsoft/powershell/7/pwsh /usr/bin/pwsh
'''
SWAPS = {
    "install-azcopy.sh": [("downloadazcopy-v10-linux", "downloadazcopy-v10-linux-arm64")],
    "install-bicep.sh": [("bicep-linux-x64", "bicep-linux-arm64")],
    "install-yq.sh": [("yq_linux_amd64", "yq_linux_arm64")],
    "install-docker.sh": [("arch=amd64", "arch=arm64")],
    "install-github-cli.sh": [('contains(\\"amd64\\")', 'contains(\\"arm64\\")'), ("linux_amd64.deb", "linux_arm64.deb")],
    "install-aws-tools.sh": [("awscli-exe-linux-x86_64", "awscli-exe-linux-aarch64"), ("ubuntu_64bit", "ubuntu_arm64"), ("aws-sam-cli-linux-x86_64", "aws-sam-cli-linux-arm64")],
    "install-powershell.sh": [(re.compile(r"apt-get install powershell=\S*"), PWSH)],
    "configure-dpkg.sh": [("https://archive.ubuntu.com/ubuntu/pool", "https://ports.ubuntu.com/ubuntu-ports/pool"), ("libicu70_70.1-2_amd64.deb", "libicu70_70.1-2_arm64.deb"), (re.compile(r'(?<=EXPECTED_LIBICU_SHA512=")[0-9a-f]{128}(?=")'), ICU)],
    # (Ubuntu keeps its arm64 packages at addresses of their own, updates and security fixes among them.)
    "configure-apt-sources.sh": [("http://azure.archive.ubuntu.com/ubuntu/", "http://azure.ports.ubuntu.com/ubuntu-ports/"), ("https://archive.ubuntu.com/ubuntu/", "https://ports.ubuntu.com/ubuntu-ports/"), (re.compile(r"^printf \"https://security\.ubuntu\.com/ubuntu/.*\n", re.M), ""), (r"http://archive\.ubuntu\.com/ubuntu/", r"http://ports\.ubuntu\.com/ubuntu-ports/")],
}
for name, swaps in SWAPS.items():
    at = top / "scripts/build" / name
    text = at.read_text()
    for old, new in swaps:
        there = old.search(text) if isinstance(old, re.Pattern) else old in text
        if not there:
            sys.exit(f"{name} no longer has {getattr(old, 'pattern', old)!r}: see what GitHub changed, and change it here")
        text = old.sub(lambda _: new, text) if isinstance(old, re.Pattern) else text.replace(old, new)
    at.write_text(text)
# (The one that asks the machine which it is knows both; the tool cache's list is read by none of these.)
left = [f"{p.name}: {l.strip()}" for p in sorted((top / "scripts/build").glob("*.sh")) if p.name != "configure-image-data-file.sh" for l in p.read_text().splitlines() if re.search(r"amd64|x86_64|x64|64bit", l)]
if left:
    sys.exit("Still for x64:\n" + "\n".join(left))
