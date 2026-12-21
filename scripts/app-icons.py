#!/usr/bin/env python3
"""SuperCI's icons for its Linux and Windows apps, as SVG, from the mark's outline (`mark_path!` in
crates/core/src/page.rs, the one superci.dev, the dashboard and the Mac app draw):
  - dev.superci.SuperCI.svg: the app's icon, the mark in white on the dashboard's blue tile (as Mark.appIcon draws it
    for the Mac: the tile 824 of 1024, corners 185, gradient #3d8bff to #0a5cff, the mark half the tile, its straight
    lines curved through their middles);
  - dev.superci.SuperCI-<look>-symbolic.svg: the tray's icon for each look (out, joining, idle, running, paused,
    attention), as Mark.image draws the Mac's menu bar icon.
  python3 scripts/app-icons.py FOLDER     # writes them there
  python3 scripts/app-icons.py --check FOLDER   # says whether those there are as written (CI)
"""
import os, re, sys

here = os.path.dirname(os.path.abspath(__file__))
page = open(os.path.join(here, "..", "crates", "core", "src", "page.rs")).read()
path = re.search(r'macro_rules! mark_path \{ \(\) => \{ "([^"]+)" \} \}', page).group(1)
points = [tuple(float(v) for v in p.split()) for p in re.split(r"[MLZ]", path) if p.strip()]

def f(v): return f"{v:.2f}".rstrip("0").rstrip(".")

def smooth(at):
    """The outline with each corner a quadratic curve's control, through each line's middle."""
    mid = lambda a, b: ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)
    start = mid(at[-1], at[0])
    d = [f"M{f(start[0])} {f(start[1])}"]
    for i, p in enumerate(at):
        m = mid(p, at[(i + 1) % len(at)])
        d.append(f"Q{f(p[0])} {f(p[1])} {f(m[0])} {f(m[1])}")
    return "".join(d) + "Z"

def app_icon():
    tile, side = 824, 1024
    scale = tile * 0.52 / 19
    at = [(side / 2 + (x - 12) * scale, side / 2 + (y - 12) * scale) for x, y in points]
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
<defs><linearGradient id="g" x1="0.33" y1="0" x2="0.67" y2="1"><stop offset="0" stop-color="#3d8bff"/><stop offset="1" stop-color="#0a5cff"/></linearGradient>
<filter id="s" x="-10%" y="-10%" width="120%" height="130%"><feDropShadow dx="0" dy="10" stdDeviation="12" flood-color="#0a3399" flood-opacity="0.35"/></filter></defs>
<rect x="100" y="100" width="824" height="824" rx="185" fill="#0a5cff" filter="url(#s)"/>
<rect x="100" y="100" width="824" height="824" rx="185" fill="url(#g)"/>
<path fill="#fff" d="{smooth(at)}"/>
</svg>
'''

def tray(look):
    # (The mark 16 of 18 units, centred, as on the Mac's menu bar; drawn in the theme's foreground: symbolic.)
    scale, size = 16 / 18 * 18 / 19, 18
    at = [(size / 2 + (x - 12) * scale, size / 2 + (y - 12) * scale) for x, y in points]
    d = "M" + "L".join(f"{f(x)} {f(y)}" for x, y in at) + "Z"
    fg = 'fill="#2e3436"'
    body = {
        "out": f'<path d="{d}" fill="none" stroke="#2e3436" stroke-width="1.4" stroke-linejoin="round" stroke-dasharray="2.2 1.8"/>',
        "joining": f'<path d="{d}" fill="none" stroke="#2e3436" stroke-width="1.4" stroke-linejoin="round" opacity="0.45"/>',
        "idle": f'<path d="{d}" fill="none" stroke="#2e3436" stroke-width="1.4" stroke-linejoin="round"/>',
        "running": f'<path d="{d}" {fg}/>',
        "paused": f'<path d="{d}" {fg} opacity="0.35"/>',
        "attention": f'<mask id="m"><rect width="18" height="18" fill="#fff"/><circle cx="14.25" cy="14.25" r="4.95" fill="#000"/></mask>'
                     f'<path d="{d}" fill="none" stroke="#2e3436" stroke-width="1.4" stroke-linejoin="round" mask="url(#m)"/><circle cx="14.25" cy="14.25" r="3.75" {fg}/>',
    }[look]
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" width="18" height="18">{body}</svg>\n'

LOOKS = ["out", "joining", "idle", "running", "paused", "attention"]
files = {"dev.superci.SuperCI.svg": app_icon(), **{f"dev.superci.SuperCI-{l}-symbolic.svg": tray(l) for l in LOOKS}}

if __name__ == "__main__":
    args = sys.argv[1:]
    check = args[:1] == ["--check"]
    folder = (args[1:] if check else args)[0]
    stale = []
    for name, text in files.items():
        p = os.path.join(folder, name)
        if check:
            if not os.path.exists(p) or open(p).read() != text: stale.append(name)
        else:
            os.makedirs(folder, exist_ok=True)
            open(p, "w").write(text)
    if stale:
        print("Not as scripts/app-icons.py writes them (run it): " + ", ".join(stale), file=sys.stderr)
        sys.exit(1)
