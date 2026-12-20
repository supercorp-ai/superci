#!/usr/bin/env python3
"""Refuses a CHANGELOG.md whose people, issues or addresses are not links, or a release with no title.

The changelog is shown on superci.dev, in GitHub's release notes and in the dashboard, and only a Markdown link is a link
in all three. Write a person as `[@name](https://github.com/name)`, an issue or pull request as
`[#54](https://github.com/supercorp-ai/superci/issues/54)`, any other address as `[text](https://…)`; a command in `code`.
Each release starts with its title, the whole release in one short sentence, on the line under its heading (the
dashboard shows it as the release's name; GitHub's release notes and superci.dev, above its changes).
  python3 scripts/changelog-check.py [CHANGELOG.md]
"""
import re, sys

path = sys.argv[1] if len(sys.argv) > 1 else "CHANGELOG.md"
LINK = re.compile(r"\[[^\]\n]+\]\(https://[^)\s]+\)")
bad = []
for n, line in enumerate(open(path, encoding="utf-8"), 1):
    text = re.sub(r"`[^`\n]*`", "", line)  # code is said as it is
    text = LINK.sub("", text)
    for what, rule in (("an address", r"https?://\S+|\b(?:www\.)?github\.com/\S+"), ("an issue or pull request", r"(?<![\w&/])#\d+\b")):
        for m in re.finditer(rule, text):
            bad.append(f"{path}:{n}: {what} that is no link: {m.group(0)}")
# Each release's title: the first line under its heading that is not empty, before its changes; at most 90 characters.
lines = open(path, encoding="utf-8").read().split("\n")
for n, line in enumerate(lines, 1):
    if not line.startswith("## ") or line == "## Unreleased":
        continue
    first = next(((k, l) for k, l in enumerate(lines[n:], n + 1) if l.strip()), (n, ""))
    if first[1].startswith(("- ", "## ")) or not first[1]:
        bad.append(f"{path}:{n}: {line[3:]} has no title (a line under its heading, before its changes)")
    elif len(first[1]) > 90:
        bad.append(f"{path}:{first[0]}: {line[3:]}'s title is longer than 90 characters")
if bad:
    print("\n".join(bad))
    print(__doc__.split("\n\n")[1].split("  python3")[0].strip(), file=sys.stderr)
    sys.exit(1)
