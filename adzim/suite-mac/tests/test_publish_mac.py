"""publish_mac.py against a GitHub that is only a dictionary: python3 adzim/suite-mac/tests/test_publish_mac.py"""
import contextlib, io, json, struct, subprocess, sys, tempfile, unittest, zipfile, zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import publish_mac as pm

ARM = b"\xcf\xfa\xed\xfe" + struct.pack("<I", 0x0100000C) + b"\0" * 24


def png(shade):
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    rows = b"".join(b"\0" + bytes([shade]) * 256 for _ in range(256))
    return pm.PNG + chunk(b"IHDR", struct.pack(">IIBBBBB", 256, 256, 8, 0, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


class FakeHub:
    """a release of files; `trouble` is asked before (False) and after (True) each rename, and may raise"""
    def __init__(self):
        self.files, self.next, self.changes, self.tag = {}, 1, [], "suite"
        self.trouble = lambda after, to: None
        self.after_send = lambda name: None
        self.stale = False

    def put(self, name, data): self.files[name] = (f"https://api.github.com/repos/x/releases/assets/{self.next}", data); self.next += 1
    def release(self):
        assets = [{"name": n, "apiUrl": u, "digest": f"sha256:{pm.sha(d)}"} for n, (u, d) in self.files.items()]
        return {"isDraft": False, "assets": assets}
    def latest(self): return self.tag
    def read(self, name):
        if name not in self.files: raise pm.Stop("no such file")
        return self.files[name][1]
    def public(self):
        if self.stale: raise pm.Stop("404")
        return self.read(pm.LIST)
    def send(self, path):
        self.changes.append(Path(path).name); self.put(Path(path).name, Path(path).read_bytes()); self.after_send(Path(path).name)
    def rename(self, asset, to):
        self.trouble(False, to)
        if to in self.files: raise pm.Stop("HTTP 422 already_exists")
        name = next((n for n, (u, _) in self.files.items() if u == asset["apiUrl"]), None)
        if name is None: raise pm.Stop("HTTP 404")
        self.files = {(to if n == name else n): v for n, v in self.files.items()}
        self.changes.append(f"{name} -> {to}")
        self.trouble(True, to)

    def list(self): return json.loads(self.files[pm.LIST][1])


class Publish(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory(); self.addCleanup(d.cleanup)
        self.top = Path(d.name).resolve(); self.out = self.top / "out"
        apps = [{"name": n, "title": n, "tagline": "Work", "description": "It works.", "order": i, "repo": n.lower(), "icon": "icon.png"} for i, n in enumerate(("PhotoAI", "GridAI"))]
        self.catalog = self.top / "apps.json"
        self.catalog.write_text(json.dumps({"public_repos": ["AI-Suite", "photoai"], "apps": apps}))
        for r in ("photoai", "gridai", "adzim-agent"):
            repo = self.top / r; repo.mkdir()
            (repo / ".gitignore").write_text("/dist\n"); (repo / "icon.png").write_bytes(png(9))
            self.git(repo, "init", "-q"); self.commit(repo)
        self.hub = FakeHub()
        self.hub.put("suite.json", b'{"schema": 1, "packages": []}'); self.hub.put("PhotoAI-aaaaaaaa.zip", b"windows")

    def git(self, repo, *a):
        return subprocess.run(["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", *a], check=True, capture_output=True, encoding="utf-8").stdout.strip()
    def commit(self, repo): self.git(repo, "add", "-A"); self.git(repo, "commit", "-q", "--allow-empty", "-m", "x"); return self.git(repo, "rev-parse", "HEAD")

    def build(self, name, minute, extra=None, links=None, engine=ARM, **change):
        """what build-mac.sh leaves of a new commit"""
        repo = self.top / name.lower(); commit = self.commit(repo); built = f"2026-12-23T10:{minute:02}:00Z"
        files = {"Contents/MacOS/" + name: b"#!/bin/zsh\n", "Contents/MacOS/x-engine": engine,
                 "Contents/Resources/adzim/build.json": json.dumps({"app_name": name, "commit": commit, "built": built}).encode(), **(extra or {})}
        out = repo / "dist" / "installer"; out.mkdir(parents=True, exist_ok=True)
        package = out / f"{name}-{commit[:8]}-mac-arm64.zip"
        with zipfile.ZipFile(package, "w") as z:
            z.writestr(f"{name}.app/", "")
            for f, d in files.items(): z.writestr(f"{name}.app/{f}", d)
            z.writestr(f"__MACOSX/{name}.app/._Contents", "attributes")
            for f, to in (links or {}).items():
                i = zipfile.ZipInfo(f"{name}.app/{f}"); i.create_system = 3; i.external_attr = 0o120755 << 16; z.writestr(i, to)
        unpacked = sum(map(len, files.values())) + sum(map(len, (links or {}).values()))
        e = {"name": name, "version": f"1.{minute}", "commit": commit, "built": built, "file": package.name, "size": package.stat().st_size,
             "unpacked": unpacked, "sha256": pm.sha_file(package), "arch": "arm64", **change}
        package.with_suffix(".json").write_text(json.dumps(e))
        return e

    def publisher(self): return pm.Publisher(self.hub, self.catalog, self.top, self.out, wait=0)
    def go(self, *names, publish=True, **more):
        said = io.StringIO()
        with contextlib.redirect_stdout(said), contextlib.redirect_stderr(said): self.publisher().run(list(names), publish=publish, **more)
        return said.getvalue()
    def stopped(self, *names, **more):
        with self.assertRaises(pm.Stop) as c: self.go(*names, **more)
        return str(c.exception)
    def names(self): return {p["name"]: p for p in self.hub.list()["packages"]}

    def test_a_dry_run_changes_nothing(self):
        self.build("PhotoAI", 1)
        self.assertIn("Nothing was published", self.go("PhotoAI", publish=False))
        self.assertEqual(self.hub.changes, [])

    def test_only_the_named_app_changes_and_windows_files_stay(self):
        windows = {n: self.hub.files[n] for n in ("suite.json", "PhotoAI-aaaaaaaa.zip")}
        self.build("PhotoAI", 1); self.go("PhotoAI")
        self.assertEqual((self.hub.list()["revision"], list(self.names())), (1, ["PhotoAI"]))
        photo = self.names()["PhotoAI"]
        self.assertEqual((photo["needs"], photo["arch"]), ([], "arm64"))
        self.assertIn(photo["icon"], self.hub.files)
        # something a later format added to another entry stays too
        l = self.hub.list(); l["packages"][0]["later"] = {"a": 1}; l["future"] = 5
        url = self.hub.files[pm.LIST][0]; self.hub.files[pm.LIST] = (url, json.dumps(l).encode())
        self.build("GridAI", 2); self.go("GridAI")
        self.assertEqual(self.names()["PhotoAI"], {**photo, "later": {"a": 1}})
        self.assertEqual((self.hub.list()["revision"], self.hub.list()["future"]), (2, 5))
        self.assertIn("suite-mac-1.json", self.hub.files)
        self.assertEqual({n: self.hub.files[n] for n in windows}, windows)
        lasts = [c for c in self.hub.changes if c.endswith(f"-> {pm.LIST}")]
        self.assertEqual(self.hub.changes[-1], lasts[-1], "the list goes last")

    def test_text_only_keeps_the_version(self):
        self.build("PhotoAI", 1); self.go("PhotoAI"); was = self.names()["PhotoAI"]
        c = json.loads(self.catalog.read_text()); c["apps"][0]["tagline"] = "Pictures"; self.catalog.write_text(json.dumps(c))
        self.go("PhotoAI", text_only=True)
        self.assertEqual(self.names()["PhotoAI"], {**was, "tagline": "Pictures"})

    def test_a_build_that_is_not_newer_or_not_committed_is_refused(self):
        self.build("PhotoAI", 5); self.go("PhotoAI"); before = list(self.hub.changes)
        self.assertIn("public already", self.stopped("PhotoAI"))
        old = self.build("PhotoAI", 1)
        for f in (self.top / "photoai/dist/installer").glob("*.json"):
            if old["commit"][:8] not in f.name: f.unlink()
        self.assertIn("built later", self.stopped("PhotoAI"))
        self.build("PhotoAI", 9); (self.top / "adzim-agent" / "new.py").write_text("x")
        self.assertIn("not committed", self.stopped("PhotoAI"))
        self.assertEqual(self.hub.changes, before)

    def test_a_wrong_package_is_refused(self):
        me = str(self.top).encode()
        cases = [({"extra": {"Contents/Resources/a.txt": b"see github.com/Adzimmm/vectorai"}}, "private repo"),
                 ({"extra": {"Contents/Resources/a.txt": b"x" + me + b"/photoai"}}, "private repo"),
                 ({"extra": {"Contents/Resources/auth.json": b"{}"}}, "sign-in"),
                 ({"links": {"Contents/out": "../../../x"}}, "leads out"), ({"links": {"Contents/out": "/etc/hosts"}}, "leads out"),
                 ({"engine": ARM.replace(struct.pack("<I", 0x0100000C), struct.pack("<I", 0x01000007))}, "not built for"),
                 ({"unpacked": 5}, "bytes unpacked"), ({"sha256": "0" * 64}, "not the file"), ({"arch": "x86_64"}, "not right")]
        for minute, (change, why) in enumerate(cases, 1):
            with self.subTest(why=why, n=minute):
                self.build("PhotoAI", minute, **change)
                self.assertIn(why, self.stopped("PhotoAI"))
        self.assertEqual(self.hub.changes, [])
        self.build("PhotoAI", 30, extra={"Contents/Resources/a.txt": b"github.com/Adzimmm/photoai is public"}, links={"Contents/in": "Resources/a.txt"})
        self.go("PhotoAI")

    def test_somebody_else_who_publishes_meanwhile_is_not_overwritten(self):
        self.build("PhotoAI", 1); self.go("PhotoAI")
        theirs = json.dumps({**self.hub.list(), "revision": 2}).encode()
        def meanwhile(name):
            if name.startswith("suite-mac-next"): del self.hub.files[pm.LIST]; self.hub.put(pm.LIST, theirs)
        self.hub.after_send = meanwhile
        self.build("GridAI", 2)
        self.assertIn("in the meantime", self.stopped("GridAI"))
        self.assertEqual(self.hub.files[pm.LIST][1], theirs)

    def test_a_rename_that_worked_but_whose_answer_was_lost_goes_on(self):
        self.build("PhotoAI", 1); self.go("PhotoAI")
        for minute, name in ((2, "suite-mac-1.json"), (3, pm.LIST)):
            with self.subTest(name=name):
                lost = []
                def trouble(after, to):
                    if after and to == name and not lost: lost.append(to); raise pm.Stop("HTTP 502")
                self.hub.trouble = trouble
                self.build("GridAI", minute); self.go("GridAI")
                self.assertTrue(lost)
                self.assertEqual((self.hub.list()["revision"], self.names()["GridAI"]["version"]), (minute, f"1.{minute}"))

    def test_when_the_new_list_cannot_go_in_the_old_one_comes_back(self):
        self.build("PhotoAI", 1); self.go("PhotoAI"); was = self.hub.files[pm.LIST]
        new = []
        def trouble(after, to):   # GitHub takes the old list away, and never puts the new one in its place
            if not after and to == pm.LIST and len(new) < 4: new.append(to); raise pm.Stop("HTTP 502")
        self.hub.trouble = trouble
        self.build("GridAI", 2)
        self.assertIn("the old one is back", self.stopped("GridAI"))
        self.assertEqual(self.hub.files[pm.LIST], was)
        # the next one is not held up by what that left
        self.hub.trouble = lambda after, to: None
        self.go("GridAI")
        self.assertEqual(self.hub.list()["revision"], 2)

    def test_with_no_public_list_left_it_says_how_to_repair_it(self):
        self.build("PhotoAI", 1); self.go("PhotoAI")
        def trouble(after, to):
            if not after and to == pm.LIST: raise pm.Stop("HTTP 502")
        self.hub.trouble = trouble
        self.build("GridAI", 2)
        why = self.stopped("GridAI")
        kept = self.hub.files["suite-mac-1.json"][0].replace("https://api.github.com/", "")
        self.assertIn(f"gh api -X PATCH {kept} -f name={pm.LIST}", why)
        # and does not start an empty list over it
        self.hub.trouble = lambda after, to: None
        self.assertIn("To put it back", self.stopped("GridAI"))

    def test_an_earlier_list_of_the_same_revision_is_in_nobodys_way(self):
        self.build("PhotoAI", 1); self.go("PhotoAI")
        for n in ("suite-mac-1.json", "suite-mac-1-2.json"): self.hub.put(n, b"after a repair by hand")
        self.build("GridAI", 2); self.go("GridAI")
        self.assertIn("suite-mac-1-3.json", self.hub.files)
        self.assertEqual(self.hub.files["suite-mac-1.json"][1], b"after a repair by hand")
        self.build("GridAI", 3); self.go("GridAI")
        self.assertEqual(self.hub.list()["revision"], 3)

    def test_another_latest_release_or_a_slow_address_is_said(self):
        self.build("PhotoAI", 1); self.hub.tag = "v0.21"
        self.assertIn("latest release", self.stopped("PhotoAI"))
        self.hub.tag = "suite"; self.hub.stale = True
        self.assertIn("does not give it yet", self.stopped("PhotoAI"))
        self.assertIn("PhotoAI", self.names())

    def test_ai_suite_itself(self):
        repo = self.top / "filmcraft-adzim"; repo.mkdir(); (repo / ".gitignore").write_text("/dist\n"); self.git(repo, "init", "-q")
        def build(version, minute, **more):
            out = repo / "dist" / "suite-mac"; out.mkdir(parents=True, exist_ok=True); commit = self.commit(repo)
            dmg = out / f"AI-Suite-{version}-mac.dmg"; dmg.write_bytes(version.encode())
            dmg.with_suffix(".json").write_text(json.dumps({"name": pm.SUITE, "kind": "suite", "version": version, "commit": commit, "built": f"2026-12-23T10:{minute:02}:00Z",
                "file": dmg.name, "size": len(version), "unpacked": 9, "sha256": pm.sha(version.encode()), "arch": "arm64", "dirty": [], **more}))
        build("0.24.0", 1, dirty=[" M a.rs"]); self.assertIn("not committed", self.stopped(launcher=True))
        build("0.24.0", 2); self.go(launcher=True)
        self.assertEqual(self.names()[pm.SUITE]["kind"], "suite"); self.assertNotIn("dirty", self.names()[pm.SUITE])
        build("0.24.0", 3); self.assertIn("not newer", self.stopped(launcher=True))


if __name__ == "__main__": unittest.main()
