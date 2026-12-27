#!/usr/bin/env python3
"""Writes `assets/showcase/CREDITS.md` from `assets/showcase/photos/CREDITS.json`."""

import json
from pathlib import Path

SHOWCASE = Path(__file__).resolve().parent.parent.parent / "assets" / "showcase"


def cell(text):
    return text.replace("|", "\\|").strip()


def main():
    photos = json.loads((SHOWCASE / "photos" / "CREDITS.json").read_text(encoding="utf-8"))
    lines = [
        "# Photos in the screenshots",
        "",
        "The screenshots of the repository page show these photos. All of them are in the public domain under",
        "[CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). They are used only to make the pictures and are",
        "not part of the program.",
        "",
        "Made from `photos/CREDITS.json` by `tools/showcase/credits.py`; do not edit by hand.",
        "",
        "| File | Title | Author | Source | License |",
        "| --- | --- | --- | --- | --- |",
    ]
    for photo in sorted(photos, key=lambda p: p["file"]):
        if photo["license"].lower() != "cc0":
            raise SystemExit(f"{photo['file']} is not CC0")
        lines.append(
            f"| `{photo['file']}` | {cell(photo['title'])} | {cell(photo['creator'] or 'not named')} "
            f"| [{photo['source']}]({photo['page'].replace('(', '%28').replace(')', '%29')}) | CC0 |"
        )
    (SHOWCASE / "CREDITS.md").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
