"""Publishes Mac packages into the release "suite" of Adzimmm/AI-Suite (publish-mac.sh starts it; Python 3.9 is enough).

The rules are those of ../publish-apps.ps1: nothing public changes without --publish; only the named entries change, every
other one stays the one that was read; the files go up first and the list last, under another name, so that only two
renames happen while there is no suite-mac.json; nothing is deleted; it stops when somebody else published meanwhile.
"""
import argparse, copy, datetime, hashlib, json, os, re, shutil, stat, struct, subprocess, sys, tempfile, time, zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO, TAG, SUITE, LIST = "Adzimmm/AI-Suite", "suite", "AI Suite", "suite-mac.json"
PUBLIC = f"https://github.com/{REPO}/releases/latest/download/{LIST}"
MAX_ASSET, MAX_UNPACKED, MAX_ICON, MAX_LIST = 2 << 30, 8 << 30, 512 << 10, 1 << 20   # GitHub's and the launcher's (update.rs)
SIGN_INS = {"auth.json", ".credentials.json", "credentials.json", ".claude.json", ".env"}
FOLDERS = {".codex", ".claude", ".git", ".ssh"}
KEPT = re.compile(r"suite-mac-(\d+)(?:-(\d+))?\.json")   # an earlier list, by its revision


class Stop(Exception):
    """why nothing was published"""


def say(text=""): print(text, flush=True)
def warn(text): print(f"WARNING: {text}", file=sys.stderr, flush=True)
def sha(data): return hashlib.sha256(data).hexdigest()


def sha_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for part in iter(lambda: f.read(1 << 20), b""): h.update(part)
    return h.hexdigest()


class Hub:
    """GitHub: everything that goes over the network is here, and only `send` and `rename` change anything"""

    def gh(self, what, *args):
        r = subprocess.run([shutil.which("gh") or "gh", *args], stdin=subprocess.DEVNULL, capture_output=True, encoding="utf-8", errors="replace")
        if r.returncode: raise Stop(f"{what}: {r.stderr.strip() or r.stdout.strip()}")
        return r.stdout

    def release(self):
        """{isDraft, assets}, or None when there is no such release; no connection is an error, not None"""
        try: return json.loads(self.gh(f"read the release {TAG}", "release", "view", TAG, "-R", REPO, "--json", "isDraft,assets"))
        except Stop as e:
            if "release not found" in str(e): return None
            raise

    def latest(self): return json.loads(self.gh("read the latest release", "api", f"repos/{REPO}/releases/latest")).get("tag_name")

    def read(self, name):
        """a small file of the release, as it is there"""
        with tempfile.TemporaryDirectory() as d:
            to = Path(d) / "file"
            self.gh(f"download {name}", "release", "download", TAG, "-R", REPO, "-p", name, "-O", str(to), "--clobber")
            return to.read_bytes()

    def public(self):
        """what AI Suite itself reads"""
        r = subprocess.run([shutil.which("curl") or "curl", "-qfsSL", "--max-time", "30", "-H", "Cache-Control: no-cache", PUBLIC], capture_output=True)
        if r.returncode: raise Stop(r.stderr.decode("utf-8", "replace").strip())
        return r.stdout

    # (over one of that name an upload that was cut off left there; `run` lets no name of the public list come here)
    def send(self, path): self.gh(f"upload {Path(path).name}", "release", "upload", TAG, str(path), "--clobber", "-R", REPO)

    def rename(self, asset, to):
        self.gh(f"rename {asset['name']} to {to}", "api", "-X", "PATCH", asset["apiUrl"].replace("https://api.github.com/", ""), "-f", f"name={to}")


def find(release, name): return next((a for a in release["assets"] if a["name"] == name), None)


class Publisher:
    def __init__(self, hub, catalog, repos, out, wait=1.0):
        self.hub, self.repos, self.out, self.wait = hub, Path(repos).resolve(), Path(out), wait
        self.catalog = json.loads(Path(catalog).read_text(encoding="utf-8"))
        self.uploads = {}   # name in the release: (file here, its SHA-256)
        public = "|".join(re.escape(r) for r in self.catalog["public_repos"])
        # where the repos are on this Mac, and the owner's repos that are not public
        folder = "|".join(re.escape(p) for p in {str(self.repos), self.repos.as_posix()})
        self.private = re.compile(rf"(?:{folder})|github\.com[/:]Adzimmm/(?!(?:{public})(?![A-Za-z0-9_-]))[A-Za-z0-9_.-]+".encode(), re.I)
        self.home = str(Path.home()).encode()

    # ---- what may go out

    def git(self, folder, *args): return subprocess.run(["git", "-C", str(folder), *args], capture_output=True, encoding="utf-8", errors="replace")

    def check_committed(self, name, repo, entry, public):
        """the repos have no changes that are not committed, and the build is not older than the public one in their history"""
        folder = self.repos / repo
        for d in [folder] + ([self.repos / "adzim-agent"] if name != SUITE else []):   # an app has the brain in it
            r = self.git(d, "status", "--porcelain")
            if r.returncode: raise Stop(f"{name}: git status failed in {d}")
            if r.stdout.strip(): raise Stop(f"{name}: {d} has changes that are not committed ({'; '.join(r.stdout.split(chr(10))[:3]).strip()})")
        if self.git(folder, "cat-file", "-e", entry["commit"] + "^{commit}").returncode: raise Stop(f"{name}: its commit {entry['commit']} is not in {folder}")
        if not public: return
        if self.git(folder, "cat-file", "-e", public["commit"] + "^{commit}").returncode:
            warn(f"{name}: the public one's commit is not in {folder}, so only the build times are compared")
        elif self.git(folder, "merge-base", "--is-ancestor", public["commit"], entry["commit"]).returncode:
            raise Stop(f"{name}: the public one ({public['commit'][:8]}) has commits that this build ({entry['commit'][:8]}) lacks")

    def check_entry(self, name, e, package, public):
        """what update.rs accepts: an entry it would skip must not go out unnoticed"""
        text = lambda k: e.get(k) if isinstance(e.get(k), str) else ""
        right = (text("name") == name and len(name) <= 40 and re.fullmatch(r"[A-Za-z]+( [A-Za-z]+)*", name) and re.fullmatch("[0-9a-f]{40}", text("commit"))
                 and re.fullmatch(r"[0-9A-Za-z.+-]{1,32}", text("version")) and re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", text("built"))
                 and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,99}", text("file")) and e.get("arch") in ("arm64", "universal"))
        if not right: raise Stop(f"{name}: its entry is not right ({ {k: e.get(k) for k in ('name', 'version', 'commit', 'built', 'file', 'arch')} })")
        if not package.is_file(): raise Stop(f"{name}: {package} is not there. Build it again.")
        if e.get("size") != package.stat().st_size or e.get("sha256") != sha_file(package): raise Stop(f"{package} is not the file its .json was made with. Build it again.")
        if e["size"] >= MAX_ASSET: raise Stop(f"{package} is {e['size']} bytes: more than one file may have")
        if not isinstance(e.get("unpacked"), int) or not 0 < e["unpacked"] <= MAX_UNPACKED: raise Stop(f"{name}: {e.get('unpacked')} bytes unpacked is not what AI Suite takes")
        if public:
            if public["commit"] == e["commit"]: raise Stop(f"{name} {e['version']}: this commit is public already. Commit the change in its repo, then build it again.")
            if e["built"] <= public["built"]: raise Stop(f"{name}: the public one was built later ({public['built']}) than this one ({e['built']})")

    def check_zip(self, name, e, package):
        """the app in the zip: whole, for the Macs it says, and with nothing private in it"""
        top, size = f"{name}.app", 0
        with zipfile.ZipFile(package) as z:
            for i in z.infolist():
                parts = i.filename.rstrip("/").split("/")
                file = parts[-1]
                # what ditto keeps beside a file (attributes): no file of the app
                if parts[0] == "__MACOSX" or file.startswith("._"): continue
                if parts[0] != top or ".." in parts: raise Stop(f"{package.name}: {i.filename} is outside {top}")
                lower = file.lower()
                if FOLDERS & {p.lower() for p in parts} or lower in SIGN_INS or (lower.endswith((".pem", ".key", ".pfx", ".p12")) and lower != "cacert.pem"):
                    raise Stop(f"A sign-in or a key is in {package.name}, so nothing is published: {i.filename}")
                if i.is_dir(): continue
                size += i.file_size
                data = z.read(i)
                if stat.S_ISLNK(i.external_attr >> 16):
                    to = data.decode("utf-8", "replace")
                    at = os.path.normpath("/".join(parts[1:-1] + [to]))
                    if to.startswith("/") or not to or at.split(os.sep)[0] == "..": raise Stop(f"{package.name}: the link {i.filename} leads out of the app ({to})")
                    continue
                m = self.private.search(data)
                if m: raise Stop(f"{i.filename} in {package.name} holds '{m.group().decode('utf-8', 'replace')}': a folder of this Mac or a private repo")
                if self.home in data: warn(f"{i.filename} holds the path of your user folder")
                if len(parts) == 4 and parts[1:3] == ["Contents", "MacOS"] and not runs_on(data, e["arch"]): raise Stop(f"{i.filename} is not built for {e['arch']}")
            try: build = json.loads(z.read(f"{top}/Contents/Resources/adzim/build.json"))
            except (KeyError, ValueError): raise Stop(f"{package.name}: no readable build.json in it") from None
            if f"{top}/Contents/MacOS/{name}" not in z.namelist(): raise Stop(f"{package.name}: no Contents/MacOS/{name} in it")
        if build.get("app_name") != name or build.get("commit") != e["commit"] or build.get("built") != e["built"]: raise Stop(f"{package.name}: its build.json is another build's")
        if size != e["unpacked"]: raise Stop(f"{package.name}: {size} bytes unpacked, and its .json says {e['unpacked']}: AI Suite would refuse it")

    # ---- entries

    def set_text(self, e):
        """an app's texts and icon (apps.json), on its entry; a Mac app carries its tools, so it does not need them"""
        a = self.app(e["name"])
        if len(a.get("tagline") or "") > 60 or len(a.get("description") or "") > 240: raise Stop(f"{a['name']}: the tagline may have 60 characters and the description 240")
        for k in ("title", "tagline", "description", "icon", "icon_sha256", "needs", "min_suite", "order"): e.pop(k, None)
        for k in ("title", "tagline", "description", "min_suite", "order"):
            if a.get(k) is not None: e[k] = a[k]
        e["needs"] = [n for n in a.get("needs") or [] if n != "tools"]
        png = self.icon(self.repos / a["repo"] / a["icon"])
        e["icon_sha256"] = sha(png)
        e["icon"] = f"{a['name'].replace(' ', '-')}-icon-{e['icon_sha256'][:8]}.png"
        (self.out / e["icon"]).write_bytes(png)
        self.uploads[e["icon"]] = (self.out / e["icon"], e["icon_sha256"])

    def icon(self, art):
        """a PNG of 256 by 256 from the app's art, with the Mac's own sips"""
        if not art.is_file(): raise Stop(f"no {art}")
        data = art.read_bytes()
        if not (data.startswith(PNG) and side(data) == (256, 256)):
            to = self.out / "icon.png"
            to.unlink(missing_ok=True)
            r = subprocess.run([shutil.which("sips") or "sips", "-s", "format", "png", "-z", "256", "256", str(art), "--out", str(to)], capture_output=True, encoding="utf-8", errors="replace")
            if r.returncode or not to.is_file(): raise Stop(f"sips could not make a picture of {art}: {r.stderr.strip()}")
            data = to.read_bytes()
        if not data.startswith(PNG) or side(data) != (256, 256) or len(data) > MAX_ICON: raise Stop(f"{art}: no PNG of 256 x 256 and at most 512 KB came of it")
        return data

    def app(self, name):
        apps = self.catalog["apps"] + self.catalog.get("other_apps", [])   # other_apps: those that build themselves for Windows
        a = next((a for a in apps if a["name"] == name), None)
        if not a: raise Stop(f"no app '{name}' in apps.json (it has {', '.join(a['name'] for a in apps)})")
        return a

    def built(self, folder, pattern, how):
        """the last build's entry, and its file"""
        found = []
        for f in Path(folder).glob("*.json"):
            if re.fullmatch(pattern, f.name):
                try: e = json.loads(f.read_text(encoding="utf-8"))
                except ValueError: raise Stop(f"{f} can't be read. Build it again.") from None
                found.append((str(e.get("built")), e.get("arch") == "universal", str(f), e))
        if not found: raise Stop(f"no build in {folder}. First: {how}")
        e = max(found, key=lambda x: x[:3])[3]
        return e, Path(folder) / str(e.get("file"))

    def new_app(self, name, public):
        a = self.app(name)
        folder = self.repos / a["repo"] / "dist" / "installer"
        e, package = self.built(folder, re.escape(name) + r"-[0-9a-f]{8}-mac-(arm64|universal)\.json", f"bash adzim/installer/build-mac.sh, in {a['repo']}")
        self.check_entry(name, e, package, public)
        if e["file"] != f"{name.replace(' ', '-')}-{e['commit'][:8]}-mac-{e['arch']}.zip": raise Stop(f"{name}: {e['file']} is not the name its zip should have")
        self.check_committed(name, a["repo"], e, public)
        self.check_zip(name, e, package)
        entry = {"name": name, "kind": "app", **{k: e[k] for k in ("version", "commit", "built", "file", "size", "unpacked", "sha256", "arch")}}
        self.set_text(entry)
        self.uploads[entry["file"]] = (package, entry["sha256"])
        return entry

    def new_suite(self, public):
        folder = self.repos / "filmcraft-adzim" / "dist" / "suite-mac"
        e, package = self.built(folder, r"AI-Suite-.+-mac(-universal)?\.json", "bash adzim/suite-mac/build-suite-mac.sh")
        if e.get("dirty"): raise Stop(f"{SUITE} was built with changes that are not committed ({'; '.join(e['dirty'][:3])}). Commit, then build it again.")
        self.check_entry(SUITE, e, package, public)
        if not e["file"].endswith(".dmg"): raise Stop(f"{e['file']} is no .dmg")
        if public and numbers(e["version"]) <= numbers(public["version"]):
            raise Stop(f"{SUITE} {e['version']} is not newer than the public {public['version']}: raise the version in apps/aiclient-hub/Cargo.toml")
        self.check_committed(SUITE, "filmcraft-adzim", e, public)
        self.uploads[e["file"]] = (package, e["sha256"])
        return {"name": SUITE, "kind": "suite", **{k: e[k] for k in ("version", "commit", "built", "file", "size", "unpacked", "sha256", "arch")}}

    # ---- the release

    def read_list(self):
        raw = self.hub.read(LIST)
        try:
            m = json.loads(raw.decode("utf-8-sig"))
            if m["schema"] != 1 or not isinstance(m["packages"], list) or not m["packages"]: raise ValueError("it is not a list of packages")
            if len({p["name"] for p in m["packages"]}) != len(m["packages"]): raise ValueError("an app is in it twice")
        except (ValueError, KeyError, TypeError) as e: raise Stop(f"The public list could not be read, so nothing is published: {e}") from None
        return raw, m

    def holder(self, name):
        """the file that has a name in the release now"""
        for i in range(1, 5):
            try:
                release = self.hub.release()
                if release is None: raise Stop(f"the release {TAG} is not there")
                return find(release, name)
            except Stop:
                if i == 4: raise
                time.sleep(i * self.wait)

    def move(self, asset, to):
        """a rename. GitHub may do what it is asked and its answer get lost, so after an error the release itself tells how
        it went"""
        for i in range(1, 5):
            try: self.hub.rename(asset, to); return
            except Stop as e: why = e
            there = self.holder(to)
            if there and there["apiUrl"] == asset["apiUrl"]: return
            if there or i == 4: raise why
            time.sleep(i * self.wait)

    def repair_line(self, asset): return f"gh api -X PATCH {asset['apiUrl'].replace('https://api.github.com/', '')} -f name={LIST}"

    def restore(self, current, new):
        """puts the old list back when there is none, and says what is public now: new, old, other (someone else's), none"""
        try:
            if current and not self.holder(LIST): self.move(current, LIST)
        except Stop as e: warn(str(e))
        try: there = self.holder(LIST)
        except Stop: return "none"
        if not there: return "none"
        if there["apiUrl"] == new["apiUrl"]: return "new"
        return "old" if current and there["apiUrl"] == current["apiUrl"] else "other"

    def swap(self, current, new, revision):
        release = self.hub.release()
        names = {a["name"] for a in release["assets"]}
        # after a repair by hand a list with this revision may be there already: then the next free name
        kept, n = f"suite-mac-{revision}.json", 2
        while kept in names: kept, n = f"suite-mac-{revision}-{n}.json", n + 1
        try:
            if current: self.move(current, kept)
            self.move(new, LIST)
        except Stop as why:
            now = self.restore(current, new)
            if now == "old": raise Stop(f"The new list could not take its place, and the old one is back: {why}") from None
            if now == "other": raise Stop(f"Someone published in the meantime. Run it again: it starts from the new list. ({why})") from None
            if now == "none": raise Stop(f"The new list could not take its place. {self.repair(current)} ({why})") from None

    def repair(self, current):
        if not current: return "There is no Mac list yet: run it again."
        return f"There may be no public Mac list now. Put the old one back: {self.repair_line(current)}"

    def run(self, names, launcher=False, text_only=False, publish=False):
        if not names and not launcher: raise Stop("nothing to publish: name an app, or --launcher")
        if text_only and launcher: raise Stop("--text-only goes with apps")
        names = list(dict.fromkeys(self.app(n)["name"] for n in names))
        self.out.mkdir(parents=True, exist_ok=True)

        release, latest = self.hub.release(), self.hub.latest()
        if not release or release["isDraft"]: raise Stop(f"there is no public release '{TAG}' yet: the Windows apps are published first (publish-apps.ps1)")
        if latest != TAG: raise Stop(f"the latest release is '{latest}', not '{TAG}', so AI Suite finds no updates. Make it the latest again: gh release edit {TAG} -R {REPO} --latest")
        current = find(release, LIST)
        if current: raw, old = self.read_list()
        else:
            earlier = [a for a in release["assets"] if KEPT.fullmatch(a["name"])]
            if earlier:   # a publish that was cut off between the two renames
                last = max(earlier, key=lambda a: [int(n or 0) for n in KEPT.fullmatch(a["name"]).groups()])
                raise Stop(f"the release has no {LIST}, so AI Suite on the Mac finds nothing. The last one is there as {last['name']}. To put it back: {self.repair_line(last)}")
            say("There is no Mac list yet: this starts it.")
            raw, old = None, {"schema": 1, "revision": 0, "packages": []}
        revision = old.get("revision") if isinstance(old.get("revision"), int) else 0
        public = {p["name"]: p for p in old["packages"]}

        made = {}
        for n in names:
            if text_only:
                if n not in public: raise Stop(f"{n} is not public yet, so it has no text to change")
                made[n] = copy.deepcopy(public[n]); self.set_text(made[n])
            else: made[n] = self.new_app(n, public.get(n))
        if launcher: made[SUITE] = self.new_suite(public.get(SUITE))

        packages = [made.get(p["name"], p) for p in old["packages"]] + [e for n, e in made.items() if n not in public]
        new = {**{k: v for k, v in old.items() if k != "packages"}, "revision": revision + 1,
               "updated": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"), "packages": packages}
        data = json.dumps(new, ensure_ascii=False, indent=2).encode("utf-8")
        back = {p["name"]: p for p in json.loads(data)["packages"]}
        for n, p in public.items():
            if n not in made and json.dumps(back.get(n)) != json.dumps(p): raise Stop(f"the entry of {n} would change, though it was not asked for")
        if self.private.search(data) or self.home in data: raise Stop("the list holds a path of this Mac or a private repo")
        if len(data) > MAX_LIST: raise Stop("the list is over 1 MB, which AI Suite does not read")
        (self.out / LIST).write_bytes(data)

        say(f"\nThe Mac's list, revision {revision} -> {revision + 1}:")
        for p in packages:
            was = public.get(p["name"])
            if not was: change = f"new: {p['version']}"
            elif was["commit"] != p["commit"]: change = f"{was['version']} ({was['commit'][:8]}) -> {p['version']} ({p['commit'][:8]})"
            else: change = f"{p['version']}, only its text and icon" if was != p else f"{p['version']}, stays"
            say(f"  {p['name']:<12} {p['size'] / 1e6:7.1f} MB  {change}")

        # what the release must hold: every file the list names
        need = {p["file"]: p["sha256"] for p in packages}
        need.update({p["icon"]: p["icon_sha256"] for p in packages if p.get("icon")})
        def missing(r):
            there = {a["name"]: a.get("digest") for a in r["assets"]}
            return [f for f, s in need.items() if there.get(f) != f"sha256:{s}"]
        send = missing(release)
        listed = {p.get(k) for p in old["packages"] for k in ("file", "icon")}
        say("To upload: " + (", ".join(send) or "only the list"))
        for f in send:
            if f not in self.uploads: raise Stop(f"{f} is in the public list but not in the release")
            if f in listed: raise Stop(f"{f} is public already, and is not this file. Commit something new, then build it again.")
        if not publish:
            say(f"\nNothing was published. The files are in {self.out}. To publish: the same command with --publish.")
            self.unused(release, need); return

        for f in send:
            say(f"==> upload {f}")
            self.hub.send(self.uploads[f][0])
        left = missing(self.hub.release())
        if left: raise Stop(f"The upload of {', '.join(left)} did not arrive whole. The public list was not changed; run it again.")
        # the new list under another name, so that only two renames, no upload, happen while there is no suite-mac.json
        name = f"suite-mac-next-{sha(data)[:8]}.json"
        say("==> upload the list")
        (self.out / name).write_bytes(data)
        try: self.hub.send(self.out / name)
        finally: (self.out / name).unlink()
        release = self.hub.release()
        fresh = find(release, name)
        if not fresh or fresh.get("digest") != f"sha256:{sha(data)}": raise Stop("The new list did not arrive whole. The public list was not changed; run it again.")

        # someone else may have published while the files went up
        now = find(release, LIST)
        same = (now is None) if raw is None else (now and now["apiUrl"] == current["apiUrl"] and self.read_list()[0] == raw)
        if self.hub.latest() != latest or not same: raise Stop("Someone published in the meantime, so the list was not changed. Run it again: it starts from the new list.")
        self.swap(current, fresh, revision)
        self.verify(data, current, fresh)
        say(f"Published: revision {revision + 1}, https://github.com/{REPO}/releases/tag/{TAG}")
        self.unused(self.hub.release(), need)

    def verify(self, data, current, fresh):
        """what AI Suite now gets"""
        for i in range(12):
            try:
                if self.hub.public() == data: return
            except Stop as e: say(f"  not yet: {e}")
            if i < 11: time.sleep(5 * self.wait)
        now = self.restore(current, fresh)
        if now == "old": raise Stop("The new list is not in the release any more, and the old one is back. Run it again.")
        if now == "other": raise Stop("Someone else published right after this: look at the list, and run it again if need be.")
        if now == "none": raise Stop(f"The new list did not stay in the release. {self.repair(current)}")
        raise Stop(f"The new list is in the release, but the public address does not give it yet. Look again in some minutes: {PUBLIC}")

    def unused(self, release, need):
        """names what no list has any more; an icon only when the Windows list does not use it either"""
        icons = []
        try:
            windows = json.loads(self.hub.read("suite.json").decode("utf-8-sig"))
            icons = [a["name"] for a in release["assets"] if re.fullmatch(r"[A-Za-z-]+-icon-[0-9a-f]{8}\.png", a["name"])]
            icons = [n for n in icons if n not in {p.get("icon") for p in windows["packages"]}]
        except (Stop, ValueError, KeyError, TypeError, AttributeError) as e: warn(f"suite.json could not be read, so unused icons are not named: {e}")
        ours = re.compile(r"[A-Za-z-]+-[0-9a-f]{8}-mac-(arm64|universal)\.zip|AI-Suite-.+-mac(-universal)?\.dmg|suite-mac-(\d+(-\d+)?|next-[0-9a-f]{8})\.json")
        old = [a["name"] for a in release["assets"] if ours.fullmatch(a["name"]) and a["name"] not in need] + [n for n in icons if n not in need]
        if not old: return
        say("\nNo longer in the list. Someone may be downloading them now, so remove them in some days, one by one:")
        for n in old: say(f"  gh release delete-asset {TAG} {n} -R {REPO}")


PNG = b"\x89PNG\r\n\x1a\n"
def side(png): return struct.unpack(">II", png[16:24]) if len(png) >= 24 else None
def numbers(version): return [int(n) if n.isdigit() else 0 for n in version.split(".")]


def runs_on(program, arch):
    """whether a program is for the Macs `arch` says; a script (an app's launcher) runs on all"""
    arm, intel = 0x0100000C, 0x01000007
    if program[:4] == b"\xcf\xfa\xed\xfe": kinds = {struct.unpack("<I", program[4:8])[0]}
    elif program[:4] == b"\xca\xfe\xba\xbe":
        n = struct.unpack(">I", program[4:8])[0]
        kinds = {struct.unpack(">I", program[8 + 20 * i:12 + 20 * i])[0] for i in range(min(n, 8))}
    else: return program[:2] == b"#!"
    return kinds >= ({arm, intel} if arch == "universal" else {arm})


def main():
    p = argparse.ArgumentParser(prog="publish-mac.sh", description="Publish Mac packages of AI Suite. Without --publish it only says what would change.")
    p.add_argument("apps", nargs="*", metavar="APP", help="an app's name, such as PhotoAI")
    p.add_argument("--launcher", action="store_true", help="AI Suite itself (its .dmg)")
    p.add_argument("--text-only", action="store_true", help="only the names, texts and icons of ../apps.json")
    p.add_argument("--publish", action="store_true")
    a = p.parse_args()
    root = HERE.parent.parent
    try: Publisher(Hub(), HERE.parent / "apps.json", root.parent, root / "dist" / "suite-mac" / "publish").run(a.apps, a.launcher, a.text_only, a.publish)
    except Stop as e: sys.exit(f"Stopped: {e}")


if __name__ == "__main__": main()
