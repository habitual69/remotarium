"""Collects the licence texts of everything that is built into the program.

Usage: python packaging/licences.py OUTPUT            for the desktop
       python packaging/licences.py OUTPUT android    for the Android app
"""

import json
import pathlib
import subprocess
import sys

NAMES = ("license", "licence", "copying", "notice", "unlicense", "copyright", "ofl")


def texts(folder):
    for path in sorted(folder.rglob("*")):
        inside = path.relative_to(folder)
        if path.is_file() and path.name.lower().startswith(NAMES) and len(inside.parts) < 4:
            if path.suffix.lower() not in (".rs", ".py", ".toml", ".html"):
                yield path.read_text(encoding="utf-8", errors="replace").strip()


def main(output, android):
    root = pathlib.Path(__file__).resolve().parent.parent
    run = ["cargo", "metadata", "--format-version", "1", "--locked"]
    host = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    host = next(l.split()[1] for l in host.splitlines() if l.startswith("host:"))
    if android:
        host = "aarch64-linux-android"
    program = "rt-mobile" if android else "rt-app"
    run += ["--filter-platform", host]
    data = subprocess.run(run, cwd=root, capture_output=True, check=True).stdout
    data = json.loads(data)
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}

    # What only tests and build scripts use does not end up in the program.
    todo = [i for i, p in packages.items() if p["name"] == program]
    seen = set(todo)
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            normal = any(k["kind"] is None for k in dep["dep_kinds"])
            if normal and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])

    by_text, missing = {}, []
    for i in seen:
        p = packages[i]
        if p["source"] is None:
            continue
        name = f"{p['name']} {p['version']}"
        found = list(texts(pathlib.Path(p["manifest_path"]).parent))
        for t in found:
            by_text.setdefault(t, set()).add(name)
        if not found:
            missing.append(f"{name}: {p['license'] or 'see its page'} {p['repository'] or ''}")
    for folder, font in (("plex", "IBM Plex Sans"), ("figtree", "Figtree")):
        for t in texts(root / "crates" / "rt-app" / "assets" / "fonts" / folder):
            by_text.setdefault(t, set()).add(font)

    if android:
        by_text.setdefault((root / "LICENSE-APACHE").read_text(encoding="utf-8").strip(), set()).add("the Android libraries")
        for path in sorted((root / "android" / "notices").glob("*.txt")):
            by_text[path.read_text(encoding="utf-8").strip()] = {path.stem}

    line = "\n" + "=" * 80 + "\n"
    parts = ["Remotarium contains the following software and fonts, under these licences."]
    if missing:
        parts.append("Without a licence text in their package:\n" + "\n".join(sorted(missing)))
    for t, names in sorted(by_text.items(), key=lambda x: sorted(x[1])[0].lower()):
        parts.append(", ".join(sorted(names)) + "\n\n" + t)
    pathlib.Path(output).write_text(line.join(parts) + "\n", encoding="utf-8")
    print(f"{len(seen)} packages, {len(by_text)} texts, {len(missing)} without a text")


main(sys.argv[1], sys.argv[2:] == ["android"])
