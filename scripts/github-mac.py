#!/usr/bin/env python3
"""What GitHub's Macs have and SuperCI's image of one (crates/core/src/ours/xcode) has not, by GitHub's own lists.

    ./scripts/github-mac.py            what GitHub added since (nothing: it ends well)
    ./scripts/github-mac.py --all      what is left out on purpose too, each with why

Run before a release. What it names goes into that image, or into LEFT_OUT with its reason (and into the guide on images)."""
import json, pathlib, re, sys, urllib.request

LISTS = "https://raw.githubusercontent.com/actions/runner-images/main/images/macos/"
OURS = pathlib.Path(__file__).resolve().parent.parent / "crates/core/src/ours/xcode/Dockerfile"
LEFT_OUT = {
    "azure-cli": "0.7 GB: `brew install azure-cli`",
    "packer": "from HashiCorp's own list: `brew install hashicorp/tap/packer`",
    "tcl-tk@8": "comes with what needs it",
    "gcc": "1.3 GB: `brew install gcc@15`",
    "llvm": "1.4 GB: `brew install llvm@20`; Apple's clang is there",
    "php": "`brew install php`",
    "dotnet": "7.7 GB: actions/setup-dotnet",
    "ndk": "8.8 GB: `sdkmanager 'ndk;…'`, or Gradle fetches the one it needs",
    "toolcache": "actions/setup-python, -node, -go and -ruby fetch theirs in seconds",
    "Az": "0.5 GB: Install-Module Az",
}


def read(path):
    with urllib.request.urlopen(LISTS + path, timeout=30) as r:
        return r.read().decode()


def main():
    has = set(re.findall(r"[\w@.+-]+", OURS.read_text()))
    tools = json.loads(read("toolsets/toolset-26.json"))
    asked = {p: p for p in tools["brew"]["common_packages"] + tools["brew"]["cask_packages"]}
    asked |= {g: f"gem {g}" for g in tools["ruby"]["rubygems"]}
    asked |= {m["name"]: f"PowerShell's {m['name']}" for m in tools["powershellModules"]}
    asked |= {f"ruby@{tools['ruby']['default']}": "Ruby", f"node@{tools['node']['default']}": "Node"}
    asked |= {f"JAVA_HOME_{v}_arm64": f"Java {v}" for v in tools["java"]["arm64"]["versions"]}
    asked |= {k: k for k in tools if k in LEFT_OUT}
    asked |= {"ndk": "Android's NDK"} if tools["android"].get("ndk") else {}
    unknown = [k for k in tools if k not in LEFT_OUT and k not in ("xcode", "brew", "ruby", "node", "java", "android", "powershellModules", "pwsh")]
    new = [what for name, what in asked.items() if name not in has and name not in LEFT_OUT] + [f"a new part of the list: {k}" for k in unknown]
    if "--all" in sys.argv:
        for name in asked:
            if name in LEFT_OUT and name not in has:
                print(f"left out: {asked[name]} ({LEFT_OUT[name]})")
    for what in new:
        print(f"GitHub has it, ours not: {what}")
    return 1 if new else 0


if __name__ == "__main__":
    sys.exit(main())
