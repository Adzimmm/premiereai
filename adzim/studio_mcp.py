#!/usr/bin/env python3
"""Adzim's studio: the motion-graphics tools of Adzim-Ai-V1, as an MCP server (stdio) for Adzim's brain in VideoKraf.

Local (rendered on this Mac, then put on the timeline):
  overlay_render   write a three.js scene (an ES module) and render it as ProRes 4444 with alpha, with preview stills
The project's media folder (ADZIM_MEDIA_DIR, chosen per project): everything made goes there, in Overlays/, B-roll/,
Images/ and Mattes/, so the project and its media move to another computer together.
  set_media_folder change the open project's media folder
Cloud (Adzim-Ai-V1 on Claude Code cloud, delivered through Google Drive):
  cloud_brief      send a brief to the Adzim-Ai-V1 cloud studio; its render lands in Drive
  cloud_status     whether a brief's render is in Drive (synced to this Mac) yet, and its path
Media from the web:
  download_media   save a video or picture from a URL (a file, or a page yt-dlp knows) into a folder under the home folder
  keep_image       copy a picture ChatGPT generated (~/.codex/generated_images) into the editor's folder
  generate_image   make a picture with ChatGPT's image generation (Codex), whatever brain asks, and save it
Beta:
  cutout_matte     BETA: a black-and-white matte video of the people (or main subject) in a clip, by Apple Vision on this Mac

Only these tools: no shell. Progress shows in Adzim's menu in VideoKraf (adzim.task).
"""
import datetime, glob, json, os, re, shutil, socket, subprocess, sys, threading, time, urllib.parse, urllib.request
from pathlib import Path

UTF8 = {"text": True, "encoding": "utf-8", "errors": "replace"}   # a tool's output as text, whatever the PC's code page

HERE = Path(__file__).resolve().parent
DIR = Path(os.environ.get("ADZIM_DIR", Path.home() / "Library/Application Support/VideoKraf/adzim"))
WORK = DIR / "work"
THREE = DIR / "three"                      # the three.js studio (seeded from adzim/three), node_modules installed once
MEDIA_DIR = {"dir": os.environ.get("ADZIM_MEDIA_DIR", "")}   # the open project's media folder (set_media_folder changes it)


class NoMediaFolder(Exception): pass


def media_dir(sub):
    """<the project's media folder>/<sub>, made if missing"""
    if not MEDIA_DIR["dir"]:
        raise NoMediaFolder("the project has no media folder yet: ask the editor to save the project (File > Save) or to "
                            "choose one (Agent menu > Media folder), or call set_media_folder with the folder they name")
    d = Path(MEDIA_DIR["dir"]) / sub
    d.mkdir(parents=True, exist_ok=True)
    return d


def set_media_folder(a):
    f = Path(os.path.expanduser(str(a.get("folder") or ""))).resolve()
    if not str(a.get("folder") or "").strip() or not f.is_absolute():
        return err("`folder` must be an absolute path")
    if (Path.home() / "Library") in [f, *f.parents] or any(x.startswith(".") for x in f.parts[1:]):
        return err("not inside ~/Library or a hidden folder")
    f.mkdir(parents=True, exist_ok=True)
    MEDIA_DIR["dir"] = str(f)
    (DIR / "media_pick.json").write_text(json.dumps({"folder": str(f)}))   # the brain keeps it for the project and tells the panel
    return ok({"folder": str(f), "next": "From now on what you make for this project is saved there."})
STUDIO_REPO = Path(os.environ.get("ADZIM_STUDIO_REPO", Path.home() / "Developer/Adzim-Ai-V1"))
JOBS = DIR / "cloud_jobs.json"
SETTINGS = DIR / "settings.json"


def log(*a): print(*a, file=sys.stderr, flush=True)


# ---------------------------------------------------------------- VideoKraf (progress in Adzim's menu)

def vk(method, params=None):
    try:
        port = int((DIR / "port").read_text().strip()); token = (DIR / "token").read_text().strip()
        with socket.create_connection(("127.0.0.1", port), 3) as s:
            s.settimeout(10); f = s.makefile("rw", encoding="utf-8")
            f.write(json.dumps({"id": 1, "token": token, "method": method, "params": params or {}}) + "\n"); f.flush()
            return json.loads(f.readline() or "{}").get("result")
    except Exception as e:
        log("videokraf:", e)


def task(label=None, pct=None, detail=None, done=""):
    """Progress in Adzim's menu; task() alone clears it (with `done` as the note left behind)."""
    vk("adzim.task", {"done": True, "detail": done} if label is None else {"label": label, "pct": pct, "detail": detail or ""})


# ---------------------------------------------------------------- local overlays

def node_env():
    env = dict(os.environ)
    extra = [os.environ["ADZIM_TOOLS"]] if os.environ.get("ADZIM_TOOLS") else []   # a client build's own tools\\
    if os.name != "nt": extra += [str(Path.home() / ".local/bin"), "/opt/homebrew/bin", "/usr/local/bin"]
    env["PATH"] = os.pathsep.join([*extra, env.get("PATH", "")])
    return env


def ensure_workspace():
    """The three.js studio in the data folder: the template's files, then npm install once (three, puppeteer and its
    headless Chrome, the fonts)."""
    src = HERE / "three"
    THREE.mkdir(parents=True, exist_ok=True)
    for rel in ("package.json", "page.html", "lib.js", "render.mjs"):
        a, b = src / rel, THREE / rel
        if not b.exists() or a.read_bytes() != b.read_bytes():
            shutil.copyfile(a, b)
            if rel == "package.json": shutil.rmtree(THREE / "node_modules", ignore_errors=True)
    if not (THREE / "node_modules/puppeteer").exists() or not (THREE / "node_modules/three").exists():
        task("Setting up the studio", None, "Installing three.js and its renderer (first time only)")
        # its own npm cache: the user's ~/.npm may hold root-owned files from old npm versions
        r = subprocess.run(["npm", "install", "--no-audit", "--no-fund", "--loglevel=error", "--cache", str(DIR / "npm-cache")],
                           cwd=THREE, env=node_env(), capture_output=True, timeout=1800, shell=os.name == "nt", **UTF8)
        if r.returncode: raise RuntimeError("npm install failed: " + (r.stderr or r.stdout)[-800:])
    old = DIR / "overlay"   # the Remotion studio from before: not used any more
    if old.is_dir(): shutil.rmtree(old, ignore_errors=True)


def cutout_tool():
    """adzim/cutout.swift, compiled once into VideoKraf's data folder."""
    exe, src = DIR / "bin/cutout", HERE / "cutout.swift"
    if not exe.exists() or exe.stat().st_mtime < src.stat().st_mtime:
        exe.parent.mkdir(parents=True, exist_ok=True)
        task("Setting up the studio", None, "Preparing cutouts (first time only)")
        r = subprocess.run(["swiftc", "-O", str(src), "-o", str(exe)], capture_output=True, text=True)
        if r.returncode: raise RuntimeError("could not build the cutout tool: " + r.stderr[-500:])
    return str(exe)


def comp_id(name):
    s = re.sub(r"[^A-Za-z0-9-]+", "-", name).strip("-")[:48] or "Overlay"
    return s if s[0].isalpha() else "O-" + s


def overlay_render(a):
    name, code = a.get("name") or "overlay", a.get("code") or ""
    if "export default" not in code:
        return err("`code` must be an ES module whose `export default` is the scene's setup function (see STUDIO.md)")
    if re.search(r"""from\s+['"](react|remotion|@remotion)""", code):
        return err("the studio is plain three.js now: no React or Remotion imports (see STUDIO.md)")
    dur = float(a.get("durationSec") or 3)
    if not 0.2 <= dur <= 120: return err("durationSec must be between 0.2 and 120")
    w, h, fps = int(a.get("width") or 1080), int(a.get("height") or 1920), float(a.get("fps") or 30)
    cid = comp_id(name)
    try: out_dir = media_dir("Overlays")
    except NoMediaFolder as e: return err(str(e))
    task("Making motion graphic", 0.0, cid)
    try:
        ensure_workspace()
        # pictures and models the scene uses (the editor's cutouts, textures, .glb): load('<file name>') in the scene
        assets = THREE / "assets" / cid
        shutil.rmtree(assets, ignore_errors=True); assets.mkdir(parents=True)
        for f in a.get("assets") or []:
            src = Path(os.path.expanduser(f))
            if not src.is_file(): return err(f"asset not found: {f}")
            shutil.copyfile(src, assets / src.name)
        for f in a.get("cutouts") or []:   # the subject cut out of its background (macOS Vision), as <name>-cutout.png
            src = Path(os.path.expanduser(f))
            if not src.is_file(): return err(f"picture not found: {f}")
            r = subprocess.run([cutout_tool(), str(src), str(assets / f"{src.stem}-cutout.png")], capture_output=True, text=True)
            if r.returncode: return err(f"could not cut out {src.name}: {r.stderr.strip()}")
        n = 1
        while (out_dir / f"{cid}-v{n}.mov").exists(): n += 1
        out = out_dir / f"{cid}-v{n}.mov"
        scene = out.with_suffix(".js")   # the scene's source beside its render: it can be changed and rendered again anywhere
        scene.write_text(code, encoding="utf-8")
        args = ["node", str(THREE / "render.mjs"), "--scene", str(scene), "--out", str(out), "--width", str(w), "--height", str(h),
                "--fps", f"{fps:g}", "--duration", f"{dur:g}", "--assets", str(assets)]
        p = subprocess.Popen(args, cwd=THREE, env=node_env(), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                             encoding="utf-8", errors="replace")
        tail = []
        for line in p.stdout:
            tail = (tail + [line.rstrip()])[-40:]
            m = re.match(r"frame (\d+)/(\d+)", line)
            if m and int(m[2]): task("Making motion graphic", min(0.99, int(m[1]) / int(m[2])), cid)
        if p.wait() or not out.exists():
            out.unlink(missing_ok=True)
            return err("render failed:\n" + "\n".join(l for l in tail if l.strip() and not l.startswith("frame "))[-2500:])
        previews = stills(out, dur, w, h)
        return ok({"file": str(out), "scene": str(scene), "durationSec": dur, "width": w, "height": h, "fps": fps, "alpha": True,
                   "previews": previews,
                   "next": "Look at the previews (Read). Then import the file and put it on a video track ABOVE the footage at its time."})
    finally:
        task()


def stills(mov, dur, w, h):
    """Three frames over grey (the transparent parts), small, for the brain to look at."""
    out = []
    for i, f in enumerate((0.2, 0.55, 0.9)):
        (WORK / "previews").mkdir(parents=True, exist_ok=True)   # not in the project's media folder
        png = WORK / "previews" / f"{mov.stem}-preview{i + 1}.png"
        raw = png.with_suffix(".rgba.png")
        # two steps: the frame with its alpha, then over grey (one filter graph with a seek lost the overlay's frames)
        a = subprocess.run(["ffmpeg", "-v", "error", "-y", "-ss", f"{dur * f:.3f}", "-i", str(mov), "-frames:v", "1", str(raw)],
                           capture_output=True, env=node_env())
        b = a.returncode or subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"color=c=0x3c3c3c:s={w}x{h}", "-i", str(raw),
                                            "-filter_complex", "[0][1]overlay=format=auto,scale=540:-2", "-frames:v", "1", str(png)],
                                           capture_output=True, env=node_env()).returncode
        raw.unlink(missing_ok=True)
        if not b and png.exists(): out.append(str(png))
    return out


# ---------------------------------------------------------------- cloud studio (Adzim-Ai-V1 on Claude Code cloud)

def drive_root():
    if os.environ.get("ADZIM_DRIVE_ROOT"): return Path(os.environ["ADZIM_DRIVE_ROOT"])
    for p in sorted(glob.glob(str(Path.home() / "Library/CloudStorage/GoogleDrive-*/My Drive/claude/motion-archive/Adzim-Ai-V1"))):
        return Path(p)


def jobs():
    try: return json.loads(JOBS.read_text(encoding="utf-8"))
    except Exception: return {}


def save_jobs(j):
    JOBS.write_text(json.dumps(j, indent=1, ensure_ascii=False), encoding="utf-8")


def cloud_session():
    """The cloud session the editor picked (an ID or URL), if any; otherwise each brief starts a new session."""
    try: return (json.loads(SETTINGS.read_text(encoding="utf-8")).get("cloud_session") or "").strip()
    except Exception: return ""


def cloud_brief(a):
    brief = (a.get("brief") or "").strip()
    if not brief: return err("`brief` is empty")
    if not (STUDIO_REPO / ".git").exists():
        return err(f"The Adzim-Ai-V1 studio is not on this Mac ({STUDIO_REPO}). Clone it there first.")
    preset = a.get("preset") or "standard"; orient = a.get("orientation") or "vertical"
    job = datetime.datetime.now().strftime("vk-%Y%m%d-%H%M%S")
    folder = f"Renders/VideoKraf/{job}"
    msg = (f"{brief}\n\n---\nFrom VideoKraf (Adzim). Use the motion-director skill. Preset: {preset}, orientation: {orient}"
           + (f", duration: {a['durationSec']} s" if a.get("durationSec") else "") + ".\n"
           f"Delivery: upload ONLY the final QC-passed MP4 with `bash scripts/drive.sh upload <file> {folder}` and verify it "
           f"with `bash scripts/drive.sh verify <file> {folder}`. VideoKraf watches that Drive folder and puts the video on "
           f"the editor's timeline. If Drive delivery fails, say so plainly.")
    sess = cloud_session()
    args = ["claude", "--cloud", sess, "-p", msg] if sess else ["claude", "--cloud", msg]
    task("Sending brief to the cloud studio", None, job)
    try:
        r = subprocess.run(args, cwd=STUDIO_REPO, env=node_env(), stdin=subprocess.DEVNULL, capture_output=True, timeout=120, **UTF8)
    except subprocess.TimeoutExpired as e:
        r = subprocess.CompletedProcess(args, 0, (e.stdout or b"").decode() if isinstance(e.stdout, bytes) else (e.stdout or ""), "")
    finally:
        task()
    text = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", (r.stdout or "") + (r.stderr or ""))
    url = (re.findall(r"https://claude\.ai/code/\S+", text) or [sess or ""])[0].rstrip(").,")
    if r.returncode and not url:
        return err("could not reach the cloud studio: " + text.strip()[-600:])
    j = jobs(); j[job] = {"brief": brief[:500], "preset": preset, "orientation": orient, "folder": folder, "session": url,
                          "sent": time.time()}
    save_jobs(j)
    return ok({"job": job, "session": url, "driveFolder": folder,
               "next": "The cloud studio works on its own (minutes). Tell the editor it was sent; check with cloud_status later."})


def cloud_status(a):
    j = jobs()
    job = a.get("job") or (max(j, key=lambda k: j[k]["sent"]) if j else "")
    if job not in j: return err("unknown job" if j else "no brief has been sent yet")
    root = drive_root()
    if not root: return err("Google Drive for desktop is not set up on this Mac (no My Drive/claude/motion-archive/Adzim-Ai-V1)")
    d = root / j[job]["folder"]
    vids = [p for p in sorted(d.glob("*")) if p.suffix.lower() in (".mp4", ".mov", ".m4v", ".webm")] if d.exists() else []
    ready = []
    for p in vids:
        s1 = p.stat().st_size; time.sleep(1.0); s2 = p.stat().st_size   # still syncing while it grows
        if s1 == s2 and s2 > 0:
            try:   # a copy in the project's media folder, so it moves with the project
                keep = media_dir("Overlays") / p.name
                if not keep.exists() or keep.stat().st_size != s2: shutil.copyfile(p, keep)
                p = keep
            except NoMediaFolder: pass
            ready.append({"file": str(p), "sizeMB": round(s2 / 1e6, 1)})
    mins = round((time.time() - j[job]["sent"]) / 60, 1)
    return ok({"job": job, "minutesAgo": mins, "session": j[job].get("session"), "ready": ready,
               "state": "ready" if ready else ("syncing" if vids else "working"),
               "next": "Import the ready file and put it where the editor wants it." if ready else "Not in Drive yet: try again later."})


# ---------------------------------------------------------------- media from the web

MEDIA_EXT = {".mp4", ".mov", ".m4v", ".webm", ".mkv", ".jpg", ".jpeg", ".png", ".webp", ".gif", ".mp3", ".m4a", ".wav"}
MAX_BYTES = 2 * 1024 ** 3


def target_folder(folder):
    """A folder the editor named, inside their home folder (not ~/Library or a hidden folder): made if missing."""
    f = Path(os.path.expanduser(str(folder or ""))).resolve()
    home = Path.home().resolve()
    if not f.is_absolute() or home not in f.parents:
        raise ValueError(f"the folder must be inside {home}")
    rel = f.relative_to(home).parts
    if rel[0] == "Library" or any(x.startswith(".") for x in rel):
        raise ValueError("not inside ~/Library or a hidden folder")
    f.mkdir(parents=True, exist_ok=True)
    return f


def safe_name(name):
    return re.sub(r"[^\w .()+-]", "_", name).strip(" .")[:120] or "media"


def download_media(a):
    url = str(a.get("url") or "")
    if urllib.parse.urlparse(url).scheme not in ("http", "https"):
        return err("`url` must be an http(s) link")
    try: folder = target_folder(a["folder"]) if a.get("folder") else media_dir("B-roll")
    except NoMediaFolder as e: return err(str(e))
    name = safe_name(str(a.get("name") or ""))
    task("Downloading", 0.0, url[:80])
    try:
        ext = Path(urllib.parse.urlparse(url).path).suffix.lower()
        req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 (Macintosh)"})
        if ext in MEDIA_EXT:   # a direct file: stream it
            out = folder / ((name if Path(name).suffix else name + ext) if a.get("name") else safe_name(Path(urllib.parse.urlparse(url).path).name))
            n = 0
            with urllib.request.urlopen(req, timeout=60) as r, open(out, "wb") as f:
                total = int(r.headers.get("Content-Length") or 0)
                while chunk := r.read(1 << 20):
                    n += len(chunk)
                    if n > MAX_BYTES: raise ValueError("bigger than 2 GB")
                    f.write(chunk)
                    if total: task("Downloading", n / total, out.name)
            return ok({"files": [str(out)], "bytes": n})
        # a page (a product listing, a video page): yt-dlp finds its media
        tmpl = (name + ".%(ext)s") if a.get("name") else "%(title).80B.%(ext)s"
        cmd = ["yt-dlp", "--no-playlist", "--max-filesize", "2G", "-f", "bv*+ba/b", "--merge-output-format", "mp4",
               "-P", str(folder), "-o", tmpl, "--print", "after_move:filepath", "--no-progress", url]
        p = subprocess.run(cmd, env=node_env(), capture_output=True, timeout=1800, **UTF8)
        files = [l for l in p.stdout.splitlines() if l.strip() and Path(l).exists()]
        if not files:
            return err(f"no media found at that page: {(p.stderr or p.stdout).strip()[-400:]}")
        return ok({"files": files})
    finally:
        task(done="Download finished")


GENERATED = Path.home() / ".codex/generated_images"


def keep_image(a):
    """a picture made by ChatGPT's image generation, copied out of Codex's own folder into one the editor can use"""
    src = Path(os.path.expanduser(str(a.get("path") or ""))).resolve()
    if GENERATED.resolve() not in src.parents or not src.is_file():
        return err(f"`path` must be a picture ChatGPT generated, inside {GENERATED}")
    try: folder = target_folder(a["folder"]) if a.get("folder") else media_dir("Images")
    except NoMediaFolder as e: return err(str(e))
    name = safe_name(str(a.get("name") or src.stem))
    out = folder / (name + src.suffix.lower())
    n = 2
    while out.exists():
        out = folder / f"{name}-{n}{src.suffix.lower()}"; n += 1
    shutil.copyfile(src, out)
    return ok({"file": str(out), "next": "Import it if the editor wants it in the edit."})



def generate_image(a):
    """a picture from ChatGPT's image generation (Codex CLI on the editor's own sign-in), for either brain"""
    prompt = str(a.get("prompt") or "").strip()
    if not prompt:
        return err("`prompt` is empty")
    shape = {"9:16": "portrait 9:16", "16:9": "landscape 16:9", "1:1": "square 1:1", "4:5": "portrait 4:5"}.get(str(a.get("aspect") or ""), "")
    try: folder = target_folder(a["folder"]) if a.get("folder") else media_dir("Images")
    except NoMediaFolder as e: return err(str(e))
    t0 = time.time()
    task("Making a picture", None, prompt[:80])
    try:
        ask = (f"Generate one image{(' in ' + shape) if shape else ''}: {prompt}\n"
               "Use image generation only (no code, no files). Reply with nothing but the image's file path.")
        p = subprocess.run(["codex", "exec", "--ignore-user-config", "--skip-git-repo-check", "-s", "read-only",
                            "-c", 'approval_policy="never"', ask],
                           cwd=str(WORK), env=node_env(), stdin=subprocess.DEVNULL, capture_output=True, timeout=600, **UTF8)
        made = sorted((f for f in GENERATED.glob("*/*") if f.is_file() and f.stat().st_mtime >= t0 - 1),
                      key=lambda f: f.stat().st_mtime)
        if not made:
            return err("no picture came back: " + (p.stderr or p.stdout).strip()[-400:])
        r = keep_image({"path": str(made[-1]), "folder": str(folder), "name": a.get("name") or "gambar"})
        return r
    finally:
        task(done="Picture ready")


# ---------------------------------------------------------------- BETA: cutout mattes (Apple Vision)



def vision_matte_tool():
    """adzim/vision_matte.swift, compiled once into the data folder (rebuilt when the source is newer)."""
    exe, src = DIR / "bin/vision_matte", HERE / "vision_matte.swift"
    if not exe.exists() or exe.stat().st_mtime < src.stat().st_mtime:
        exe.parent.mkdir(parents=True, exist_ok=True)
        task("Cutout (beta)", None, "Preparing Apple Vision (first time only)")
        r = subprocess.run(["swiftc", "-O", str(src), "-o", str(exe)], capture_output=True, text=True)
        if r.returncode: raise RuntimeError("could not build the matte tool: " + r.stderr[-500:])
    return str(exe)


def cutout_matte(a):
    src = Path(os.path.expanduser(a.get("path") or "")).resolve()
    if not src.is_file():
        return err(f"no such video: {src}")
    mode = a.get("mode") or "person"
    if mode not in ("person", "subject"):
        return err("mode is person or subject")
    quality = a.get("quality") or "accurate"
    start, end = float(a.get("startSec") or 0), a.get("endSec")
    try: mattes = media_dir("Mattes")
    except NoMediaFolder as e: return err(str(e))
    tag = f"{int(start)}s" + (f"-{int(float(end))}s" if end is not None else "")
    out = mattes / f"{safe_name(src.stem)}-{mode}-{tag}-matte.mp4"
    cmd = [vision_matte_tool(), str(src), str(out), "--mode", mode, "--quality", quality, "--start", str(start)]
    if end is not None: cmd += ["--end", str(float(end))]
    task("Cutout (beta)", 0, f"Apple Vision: {src.name}")
    try:
        p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        frames = fps = None
        for line in p.stdout:
            w = line.split()
            if w[:1] == ["progress"] and len(w) == 3:
                task("Cutout (beta)", min(99, int(100 * int(w[1]) / max(1, int(w[2])))), f"Apple Vision: frame {w[1]}")
            elif w[:1] == ["done"]:
                frames, fps = int(w[-2]), float(w[-1])
        p.wait()
        if p.returncode or not out.exists():
            return err("the matte failed: " + p.stderr.read().strip()[-400:])
        return ok({"matte": str(out), "frames": frames, "fps": fps, "mode": mode, "startSec": start, "beta": True,
                   "how": "white = keep, black = cut away. Import it, place it on the track ABOVE the clip at the same "
                          "start (it starts at the source's startSec), set that track's output off, then give the clip "
                          "Track Matte Key with matte = that track and Composite Using = Matte Luma (Reverse to keep the "
                          "background instead). See 'Cutout (beta)' in your instructions."})
    finally:
        task(done="Cutout (beta) ready")


# ---------------------------------------------------------------- MCP plumbing

# ---------------------------------------------------------------- speech to text (Whisper, on this computer)
TPS = 254016000000                          # PremiereAI ticks per second


def ex(command, params=None):
    return vk("engine.execute", {"command": command, "params": params or {}})


def transcribe(a):
    """one clip's words with Whisper (whisper_worker.py: mlx-whisper on a Mac, faster-whisper on Windows), put in the
    project as the clip's transcript (transcript.set) when it is a project item, and handed back as timed lines"""
    item, path, lang = a.get("item"), str(a.get("path") or "").strip(), str(a.get("language") or "auto")
    if item and not path:
        st = ex("media.status", {"item": item})
        path = ((st or [{}])[0] or {}).get("path") or ""
    if not path or not os.path.isfile(path):
        return err("give the clip's project `item` id (from project.inspect) or its media file `path`; the file must be on this computer")
    name = Path(path).name
    task("Transcribing", None, name)
    try:
        w = subprocess.Popen([shutil.which("uv") or "uv", "run", "-q", "--script", str(HERE / "whisper_worker.py"), path, lang],
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
                             **({"creationflags": 0x08000000} if os.name == "nt" else {}))
    except FileNotFoundError:
        task(); return err("uv (which runs Whisper) is missing on this computer")
    result, last = None, 0.0
    for line in w.stdout:
        line = line.strip()
        if line == "STAGE download": task("Downloading the Whisper model", None, "Once, about 1.6 GB")
        elif line.startswith("PCT ") and time.time() - last > 0.5:
            last = time.time(); task("Transcribing", float(line[4:]), name)
        elif line.startswith("RESULT "): result = json.loads(line[7:])
    w.wait()
    if not result:
        task(done=f"Transcribe failed: {name}")
        return err(f"Whisper failed on {name}: {(w.stderr.read() or '').strip()[-400:]}")
    words = result.get("words") or []
    set_ok = False
    if item and words:
        tr = {"language": result.get("language") or "auto", "speakers": [{"name": "Speaker 1"}],
              "words": [{"text": x["w"], "start": round(x["s"] * TPS), "end": round(max(x["e"], x["s"] + 0.01) * TPS), "speaker": 0} for x in words]}
        set_ok = vk("engine.execute", {"command": "transcript.set", "params": {"item": item, "transcript": tr}}) is not None
        if set_ok:   # the menu's Transcribe skips it next time
            f = DIR / "transcribed.json"
            try: done = json.loads(f.read_text())
            except Exception: done = {}
            done[path] = os.path.getmtime(path); f.write_text(json.dumps(done))
    # timed lines: a new line at a pause of 0.6 s or more, or every ~14 words
    lines, cur, start = [], [], 0.0
    for i, x in enumerate(words):
        if not cur: start = x["s"]
        cur.append(x["w"].strip())
        gap = words[i + 1]["s"] - x["e"] if i + 1 < len(words) else 9
        if gap >= 0.6 or len(cur) >= 14:
            lines.append(f"[{start:.1f}-{x['e']:.1f}s] {' '.join(cur)}"); cur = []
    text = "\n".join(lines)
    task(done=f"Transcribed {name}")
    return ok({"file": path, "language": result.get("language"), "words": len(words),
               "inProject": set_ok, "lines": text[:30000] + ("\n…(cut)" if len(text) > 30000 else ""),
               "note": "times are seconds into the source file" + ("; the clip's transcript is in the project now "
                       "(transcript.inspect, captions)" if set_ok else "")})


def ok(v): return {"content": [{"type": "text", "text": json.dumps(v, ensure_ascii=False)}]}
def err(m): return {"content": [{"type": "text", "text": str(m)}], "isError": True}


TOOLS = [
    {"name": "overlay_render",
     "description": "Render a motion graphic with three.js (plain three.js, no React, no Remotion) on a TRANSPARENT "
                    "frame as ProRes 4444 with alpha, for a video track above the footage. `code` is an ES module: "
                    "`export default async function setup({THREE, scene, camera, renderer, width, height, fps, duration, "
                    "load, text, ease, progress, clamp, random}) { ...; return (t, frame) => { ... } }` where t is seconds. "
                    "Imports from 'three' and 'three/addons/...' work. Read STUDIO.md first. Saved in the project's media "
                    "folder (Overlays/) with its .js source. Returns the .mov path and preview stills (transparent parts grey).",
     "inputSchema": {"type": "object", "required": ["name", "code", "durationSec"], "properties": {
         "name": {"type": "string", "description": "short name, e.g. hook-title"},
         "code": {"type": "string", "description": "the scene module's source (JavaScript)"},
         "durationSec": {"type": "number"},
         "width": {"type": "integer", "description": "the sequence's frame width (default 1080)"},
         "height": {"type": "integer", "description": "the sequence's frame height (default 1920)"},
         "fps": {"type": "number", "description": "the sequence's frame rate (default 30)"},
         "assets": {"type": "array", "items": {"type": "string"},
                    "description": "files the scene uses (pictures, .glb/.gltf models, .svg): each is `await load('<file name>')`"},
         "cutouts": {"type": "array", "items": {"type": "string"},
                     "description": "pictures whose subject is cut out of its background first (macOS Vision, on this Mac): "
                                    "each is `await load('<name without extension>-cutout.png')`, e.g. C2_wafer.png -> 'C2_wafer-cutout.png'"}}}},
    {"name": "set_media_folder",
     "description": "Change the open project's media folder, where everything you make for it is saved (motion graphics in "
                    "Overlays/, downloads in B-roll/, pictures in Images/, mattes in Mattes/). Only when the editor names a folder.",
     "inputSchema": {"type": "object", "required": ["folder"], "properties": {
         "folder": {"type": "string", "description": "absolute path of the folder"}}}},
    {"name": "cloud_brief",
     "description": "Send a motion-graphics brief to the Adzim-Ai-V1 cloud studio (Claude Code cloud, motion-director). "
                    "It renders a finished MP4 (no alpha) and delivers it to Google Drive; VideoKraf picks it up with "
                    "cloud_status. Use for full videos, intros, explainers or 4K pieces; for overlays on this edit use "
                    "overlay_render. Uses the editor's Claude plan.",
     "inputSchema": {"type": "object", "required": ["brief"], "properties": {
         "brief": {"type": "string", "description": "the full creative brief: topic, text, style, audio, references"},
         "preset": {"type": "string", "enum": ["draft", "standard", "high", "ultra"]},
         "orientation": {"type": "string", "enum": ["vertical", "horizontal"]},
         "durationSec": {"type": "number"}}}},
    {"name": "cloud_status",
     "description": "Whether a cloud brief's render has arrived in Google Drive on this Mac. Without `job`: the latest brief.",
     "inputSchema": {"type": "object", "properties": {"job": {"type": "string"}}}},
    {"name": "download_media",
     "description": "Save a video, picture or sound from the web into the project's media folder (B-roll/), or a "
                    "folder the editor named (inside their home folder). `url` is a direct file link (.mp4, .jpg ...) or a page "
                    "with a video (yt-dlp: YouTube, Shopee and many shops and sites). Find links with WebSearch/WebFetch "
                    "first. Returns the saved files' paths; import them afterwards if the editor wants them in the project.",
     "inputSchema": {"type": "object", "required": ["url"], "properties": {
         "url": {"type": "string"},
         "folder": {"type": "string", "description": "absolute path of another folder, only when the editor names one"},
         "name": {"type": "string", "description": "file name without extension (optional)"}}}},
    {"name": "keep_image",
     "description": "Copy a picture YOU generated with image generation (ChatGPT; it lands in ~/.codex/generated_images) "
                    "into a folder the editor can use: the project's media folder (Images/), or a folder they named. Returns "
                    "the new path, ready to import onto the timeline.",
     "inputSchema": {"type": "object", "required": ["path"], "properties": {
         "path": {"type": "string", "description": "the generated picture's path"},
         "folder": {"type": "string", "description": "absolute path of another folder, only when the editor names one (default: the project's media folder)"},
         "name": {"type": "string", "description": "file name without extension (optional)"}}}},
    {"name": "generate_image",
     "description": "Make a NEW picture with image generation (ChatGPT, on the editor's own sign-in): a background, a "
                    "product shot, an illustration, a thumbnail, a still for B-roll. Always use this for any picture to "
                    "be made. Takes 30-90 s. Returns the saved file, ready to import.",
     "inputSchema": {"type": "object", "required": ["prompt"], "properties": {
         "prompt": {"type": "string", "description": "the picture, fully, in English: subject, style, light, framing"},
         "aspect": {"type": "string", "enum": ["9:16", "16:9", "1:1", "4:5"], "description": "the sequence's shape"},
         "folder": {"type": "string", "description": "absolute path of another folder, only when the editor names one (default: the project's media folder)"},
         "name": {"type": "string", "description": "file name without extension (optional)"}}}},
    {"name": "transcribe",
     "description": "Listen to a clip: speech to text with Whisper on this computer (any language; Malay is \"ms\"). "
                    "Use it whenever you need to know what is said in a video or audio clip (a new VO, an interview) and "
                    "transcript.inspect has nothing. Give the project item id: the transcript is then stored in the "
                    "project too (for transcript.* and captions). Returns timed lines. The first use downloads the model.",
     "inputSchema": {"type": "object", "properties": {
         "item": {"type": "string", "description": "the clip's project item id (from project.inspect / timeline)"},
         "path": {"type": "string", "description": "or a media file's absolute path (not stored in the project)"},
         "language": {"type": "string", "description": "\"ms\", \"en\", ... default auto"}}}},
    {"name": "cutout_matte",
     "description": "BETA. Cut out the PEOPLE (mode person) or the MAIN SUBJECT (mode subject) of a video clip with "
                    "Apple Vision, on this Mac: makes a black-and-white matte video (white = keep) the same size and "
                    "timing as the source, for Track Matte Key. Use it for: cutout a person, remove/replace/blur/darken "
                    "the background, text behind a person. person mode takes everyone in the frame together (it can't "
                    "pick one person). About 14 frames a second. Tell the editor it is a beta feature.",
     "inputSchema": {"type": "object", "required": ["path"], "properties": {
         "path": {"type": "string", "description": "the clip's source media file (absolute path)"},
         "mode": {"type": "string", "enum": ["person", "subject"], "description": "default person"},
         "quality": {"type": "string", "enum": ["fast", "balanced", "accurate"], "description": "default accurate (about 14 frames a second); fast or balanced for long clips (about 30 a second)"},
         "startSec": {"type": "number", "description": "source time where the clip's in point is (default 0)"},
         "endSec": {"type": "number", "description": "source time of the clip's out point (default: the end)"}}}},
]
CALLS = {"overlay_render": overlay_render, "set_media_folder": set_media_folder, "cloud_brief": cloud_brief, "cloud_status": cloud_status, "download_media": download_media, "keep_image": keep_image, "generate_image": generate_image, "cutout_matte": cutout_matte, "transcribe": transcribe}
# a client build has no Adzim-Ai-V1 cloud studio (it is the editor's own); Windows has no Apple Vision for the cutout
HIDDEN = {"cutout_matte"} if os.name == "nt" else set()
TOOLS = [t for t in TOOLS if t["name"] not in HIDDEN]
CALLS = {k: v for k, v in CALLS.items() if k not in HIDDEN}


def main():
    if os.name == "nt":   # MCP over stdio: UTF-8 and bare "\n" line ends on Windows too
        sys.stdin.reconfigure(encoding="utf-8"); sys.stdout.reconfigure(encoding="utf-8", newline="\n")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")   # its log: any character
    for line in sys.stdin:
        try: m = json.loads(line)
        except ValueError: continue
        mid, method = m.get("id"), m.get("method", "")
        if mid is None: continue   # notifications
        if method == "initialize":
            res = {"protocolVersion": (m.get("params") or {}).get("protocolVersion", "2025-06-18"),
                   "capabilities": {"tools": {}}, "serverInfo": {"name": "adzim-studio", "version": "1.0"}}
        elif method == "tools/list":
            res = {"tools": TOOLS}
        elif method == "tools/call":
            p = m.get("params") or {}
            fn = CALLS.get(p.get("name"))
            try: res = fn(p.get("arguments") or {}) if fn else err("unknown tool")
            except Exception as e: res = err(f"{type(e).__name__}: {e}")
        elif method == "ping":
            res = {}
        else:
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "method not found"}}) + "\n")
            sys.stdout.flush(); continue
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": res}, ensure_ascii=False) + "\n"); sys.stdout.flush()


if __name__ == "__main__":
    main()
