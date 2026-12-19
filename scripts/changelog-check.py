#!/usr/bin/env python3
"""Refuses a CHANGELOG.md whose people, issues or addresses are not links.

The changelog is shown on superci.dev, in GitHub's release notes and in the dashboard, and only a Markdown link is a link
in all three. Write a person as `[@name](https://github.com/name)`, an issue or pull request as
`[#54](https://github.com/supercorp-ai/superci/issues/54)`, any other address as `[text](https://…)`; a command in `code`.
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
if bad:
    print("\n".join(bad))
    print(__doc__.split("\n\n")[1].split("  python3")[0].strip(), file=sys.stderr)
    sys.exit(1)
