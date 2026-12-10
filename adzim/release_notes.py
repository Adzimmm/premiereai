#!/usr/bin/env python3
"""PremiereAI's release notes, shown in the header's "What's new": every commit since the fork began (newest first,
first-parent only), one build version per day of development (1.0 the first day). Merges of upstream FilmCraft become
one line. Prints the JSON. Used by make_app.sh (Mac) and build-windows.ps1 (Windows).

  python3 adzim/release_notes.py > release-notes.json      (run in the repo)"""
import json, subprocess, sys

FIRST = subprocess.run(["git", "log", "--format=%H", "--grep=^VideoKraf: rebrand the fork"], capture_output=True, text=True).stdout.split()
RANGE = f"{FIRST[-1]}^..HEAD" if FIRST else "HEAD"
log = subprocess.run(["git", "log", "--first-parent", "--format=%H%x1f%cI%x1f%s%x1f%b%x1e", RANGE], capture_output=True, text=True, encoding="utf-8").stdout
notes = []
for rec in log.split("\x1e"):
    f = rec.strip("\n").split("\x1f")
    if len(f) < 4: continue
    body = "\n".join(l for l in f[3].strip().splitlines() if not l.startswith("Co-Authored-By"))
    subj = f[2]
    if subj.startswith("Merge"):   # the FilmCraft changes brought in, one line
        subj, body = "FilmCraft update: the latest fixes and features from upstream FilmCraft", ""
    notes.append({"commit": f[0], "date": f[1], "subject": subj, "body": body.strip()})
days = sorted({n["date"][:10] for n in notes})
rel = [{"version": f"1.{i}", "date": d, "notes": [n for n in notes if n["date"][:10] == d]} for i, d in enumerate(days)]
sys.stdout.reconfigure(encoding="utf-8")
print(json.dumps(rel[::-1], ensure_ascii=False))
