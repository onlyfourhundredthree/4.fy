#!/usr/bin/env python3
"""Puts all themes into the folder that the Themes page of the app loads its gallery from.

    python3 scripts/build-theme-gallery.py <folder> [pictures]

`themes.json` has the style sheets, the pictures of their authors on GitHub and the days they were made and
changed. `pictures` is what the test `pictures_of_the_themes` left: a folder for every theme.
`crates/rustify/src/themes.rs` reads all of it, and its tests check the themes.
"""
import datetime
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

FOLDER = Path(__file__).resolve().parent.parent / "themes"


def says(css, key):
    found = re.search(rf"^\W*@{key}[ \t]+(.+)$", css, re.M)
    return found.group(1).strip() if found else ""


def days(path):
    """When a file came and when it was last changed. One that is not committed yet is of today."""
    log = ["git", "log", "--follow", "--format=%cs", "--", path.name]
    found = subprocess.run(log, cwd=path.parent, capture_output=True, text=True, check=True).stdout.split()
    today = datetime.date.today().isoformat()
    return (found[-1], found[0]) if found else (today, today)


def avatar(author, known={}):
    """The picture of somebody on GitHub, or nothing when nobody there has that name."""
    if author not in known:
        known[author] = ""
        request = urllib.request.Request(f"https://api.github.com/users/{author}", headers={"Accept": "application/vnd.github+json", "User-Agent": "rustify-themes"})
        if os.environ.get("GITHUB_TOKEN"):
            request.add_header("Authorization", f"Bearer {os.environ['GITHUB_TOKEN']}")
        try:
            with urllib.request.urlopen(request, timeout=20) as answer:
                url = json.load(answer)["avatar_url"]
                known[author] = url + ("&" if "?" in url else "?") + "s=96"
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise
    return known[author]


def pictures(theme, source, out):
    """Copies the pictures of a theme. The end of an address changes with its picture, so that no old one
    is shown."""
    all = []
    for path in sorted((source / theme).glob("*.jpg")) if source else []:
        to = Path("pictures") / theme / path.name
        (out / to).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, out / to)
        all.append(f"{to.as_posix()}?{hashlib.sha256(path.read_bytes()).hexdigest()[:8]}")
    return all


def main():
    out = Path(sys.argv[1])
    source = Path(sys.argv[2]) if len(sys.argv) > 2 else None
    out.mkdir(parents=True, exist_ok=True)
    themes = []
    for path in FOLDER.glob("*.css"):
        css = path.read_text("utf-8").replace("\r\n", "\n")
        created, changed = days(path)
        entry = {"id": path.stem, "css": css, "avatar": avatar(says(css, "author")), "created": created, "changed": changed}
        if says(css, "base"):
            entry["pictures"] = pictures(path.stem, source, out)
            if source and not entry["pictures"]:
                sys.exit(f"there are no pictures of {path.stem}")
        themes.append(entry)
    themes.sort(key=lambda t: (says(t["css"], "name").lower(), t["id"]))
    file = out / "themes.json"
    file.write_text(json.dumps({"format": 1, "themes": themes}, ensure_ascii=False, indent=1) + "\n", "utf-8")
    print(f"{len(themes)} themes, {sum(len(t.get('pictures', [])) for t in themes)} pictures, {file.stat().st_size} bytes")


main()
