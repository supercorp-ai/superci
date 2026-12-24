#!/usr/bin/env python3
"""Whether each provider's sources still say what providers/ took from them.

For every source of every live provider (providers/<id>/provider.json): its page still answers, the words its row
quotes (`quote`: the page's own words, pieces of it joined by " … ") are still on it, and it was read in the last
READ_DAYS days. Coming providers are checked for answers and age only: nothing is built from them yet. Prints what moved, one line each, and, in GitHub Actions, a table in
the run's summary; exits 1 when anything did, so a failed daily run says which pages to read again.

A page that did not answer, or not with its words, is asked again (AGAIN) before it is said to have moved: a site is
now and then down for a moment.

A run of SuperCI's own (a measurement, `/actions/runs/`) does not change and is not read. A site that refuses
automated readers (403, 429) is listed as not read, without failing the run: its pages are read by a person.

A page that is built in the browser (its words not in what it sends) cannot hold a quote here: its quote is said as
not found, the same as one that changed. Read it, and when the words are there, the run's failure is the page's way
of sending, not a price moved: drop that quote, or say it as the page sends it.
"""
import datetime, html, json, os, pathlib, re, sys, time, urllib.error, urllib.request
from concurrent.futures import ThreadPoolExecutor

READ_DAYS = 120
AGAIN = (10, 60)  # Seconds waited before each further time.
ROOT = pathlib.Path(__file__).resolve().parent.parent / "providers"


def words(text: str) -> str:
    """A page's or a quote's words: tags and scripts out, entities read, quotes and dashes plain, spaces one."""
    text = re.sub(r"(?is)<(script|style)\b.*?</\1>", " ", text)
    text = html.unescape(re.sub(r"(?s)<[^>]+>", " ", text))
    for a, b in (("’", "'"), ("‘", "'"), ("“", '"'), ("”", '"'), ("–", "-"), ("—", "-"), (" ", " ")):
        text = text.replace(a, b)
    text = re.sub(r"\s+", " ", text)
    # (A tag between words leaves a space before a stop or after a dollar sign: "2026 ." and "$ 29".)
    return re.sub(r"\$ (?=\d)", "$", re.sub(r" (?=[.,;:!?)])", "", text)).strip().lower()


def fetch(url: str) -> tuple[int, str]:
    req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 (compatible; SuperCI providers check)", "Accept": "text/html,application/json,*/*"})
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            return r.status, r.read(8_000_000).decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        return e.code, ""
    except Exception as e:  # (A name that does not resolve, a timeout, a refused connection.)
        return 0, str(e)


def moved_how(status: int, body: str, quote: str | None) -> str | None:
    """What a page no longer does: answer, or say its row's quote; None when it does both."""
    if status == 0 or status >= 400:
        return f"answered {status}" if status else f"did not answer ({body[:80]})"
    if quote and not all(words(piece) in body for piece in quote.split("…")):
        return f"no longer says \"{quote[:80]}\""
    return None


def main() -> int:
    today = datetime.date.today()
    checks = []
    for f in sorted(ROOT.glob("*/provider.json")):
        p = json.loads(f.read_text())
        coming = p.get("status") == "coming"
        for sid, s in p.get("sources", {}).items():
            if "/actions/runs/" in s["url"]:
                continue
            checks.append((p["id"], sid, s["url"], None if coming else s.get("quote"), s.get("read_on")))
    pages = {}
    asked = sorted({c[2] for c in checks})
    for wait in (0, *AGAIN):
        if not asked:
            break
        time.sleep(wait)
        with ThreadPoolExecutor(8) as pool:
            for url, got in zip(asked, pool.map(fetch, asked)):
                pages[url] = (got[0], words(got[1]) if 200 <= got[0] < 400 else got[1])
        # (One that refuses automated readers would again.)
        asked = sorted({url for _, _, url, quote, _ in checks if pages[url][0] != 403 and moved_how(*pages[url], quote)})
    moved, refused = [], []
    for provider, sid, url, quote, read_on in checks:
        status, body = pages[url]
        if status in (403, 429):
            refused.append((provider, sid, url))
        elif how := moved_how(status, body, quote):
            moved.append((provider, sid, url, how))
        if read_on and (today - datetime.date.fromisoformat(read_on)).days > READ_DAYS:
            moved.append((provider, sid, url, f"read on {read_on}, over {READ_DAYS} days ago"))
    for m in moved:
        print(f"{m[0]}/{m[1]}: {m[3]} ({m[2]})")
    print(f"{len(checks)} sources, {len(pages)} pages; {len(moved)} to read again; {len(refused)} not read (the site refuses automated readers: "
          + ", ".join(sorted({p for p, *_ in refused})) + ")." if refused else f"{len(checks)} sources, {len(pages)} pages; {len(moved)} to read again.")
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary and moved:
        with open(summary, "a") as out:
            out.write("| Provider | Source | What | Page |\n|---|---|---|---|\n")
            out.writelines(f"| {p} | {s} | {w.replace('|', '/')} | {u} |\n" for p, s, u, w in moved)
    return 1 if moved else 0


if __name__ == "__main__":
    sys.exit(main())
