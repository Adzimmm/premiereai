#!/usr/bin/env python3
"""adzim-otak: Adzim's brain for VideoKraf (AdzimKraf).

Reads the editor's messages from VideoKraf's Adzim panel over the token-protected control channel (adzim.inbox),
asks the brain the editor picked in the panel (adzim.settings: "claude" = Claude Code, "chatgpt" = Codex CLI, both run
here with the editor's own logins, no API keys), and puts the answer in the chat (adzim.reply). Both brains get the same
instructions (ADZIM.md) and the same tool: VideoKraf's MCP server (mcp-videokraf.sh), and nothing else.

  python3 -I adzim_otak.py          (the launcher `videokraf` starts it)

State lives in ~/Library/Application Support/VideoKraf/adzim/ (ADZIM_DIR): port, token (mode 600, written by the
launcher), settings.json (the brain picked), sessions.json, history.json, work/ (the brains' folder), otak.log."""
import hashlib, json, os, platform, random, re, shutil, signal, socket, subprocess, sys, tempfile, threading, time, zipfile
from pathlib import Path

# UTF-8 everywhere, not the PC's code page (cp1252 on Windows, which lacks many characters an answer, a file name or a
# tool's output can hold): the log (this program's stdout), the files it keeps, and what it reads from each tool
for _s in (sys.stdout, sys.stderr):
    try: _s.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError): pass
UTF8 = {"text": True, "encoding": "utf-8", "errors": "replace"}   # for subprocess: a tool's output as text

DIR = Path(os.environ.get("ADZIM_DIR") or Path.home() / "Library/Application Support/VideoKraf/adzim")
HERE = Path(__file__).resolve().parent
WORK = DIR / "work"
TPS = 254016000000                      # VideoKraf ticks per second
LABEL = {"claude": "Claude", "chatgpt": "ChatGPT"}
# AiClient (the editor's own build for Windows, ADZIM_CLIENT=1 from its launcher): the brain is picked by the work,
# not in the panel (see route): motion graphics go to Claude Opus, everything else to ChatGPT Sol
CLIENT = os.environ.get("ADZIM_CLIENT") == "1"
# the assistant's name on screen and in its guide: "Bots" in a client build (AiClient), "Agent" in the general app
NAME = "Bots" if CLIENT else "Agent"
WIN = os.name == "nt"


def claude_open(): return True


def brains(): return ("claude", "chatgpt")


DEFAULT_BRAIN = "claude"


NO_WINDOW = {"creationflags": 0x08000000} if WIN else {}   # CREATE_NO_WINDOW: no console flashing up


def exe(name):
    """a tool's full path (the app's own tools\\ folder is first on PATH in a client build; codex.cmd from npm on Windows;
    Claude Code's own installer puts claude in ~/.local/bin, which may not be on the app's PATH)"""
    local = Path.home() / ".local/bin" / (name + (".exe" if WIN else ""))
    return shutil.which(name) or (str(local) if local.exists() else name)
TIMEOUT = 15 * 60                       # one message at most this long
CONTEXT_LINES = 10                      # chat lines handed to a brain the editor just switched to


def log(msg): print(time.strftime("%H:%M:%S"), msg, flush=True)


def read_json(path, default):
    try: return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError): return default


def write_json(path, value):
    tmp = Path(str(path) + ".tmp"); tmp.write_text(json.dumps(value, ensure_ascii=False), encoding="utf-8"); tmp.replace(path)


# ---------------------------------------------------------------- VideoKraf's control channel
def call(method, params=None, timeout=30):
    port = int((DIR / "port").read_text().strip())
    token = (DIR / "token").read_text().strip()
    with socket.create_connection(("127.0.0.1", port), 3) as s:
        s.settimeout(timeout)
        f = s.makefile("rw", encoding="utf-8")
        f.write(json.dumps({"id": 1, "token": token, "method": method, "params": params or {}}) + "\n"); f.flush()
        line = f.readline()
    if not line: raise ConnectionError("VideoKraf did not answer")
    r = json.loads(line)
    if not r.get("ok"): raise RuntimeError(str(r.get("error"))[:300])
    return r.get("result")


def ex(command, params=None): return call("engine.execute", {"command": command, "params": params or {}})


def sec(t): return f"{(t or 0) / TPS:.1f}"


def state():
    """the open project in a few lines, sent with every message"""
    try:
        p = ex("project.inspect") or {}
        lines = [f"Project: {p.get('name')} ({p.get('path') or 'not saved yet'})"]
        if p.get("activeSequence") is None:
            lines.append("Active sequence: none")
        else:
            q = ex("sequence.inspect") or {}; st = q.get("settings", {}); fr = st.get("frame_rate", {})
            lines.append(f"Active sequence: {q.get('name')}, {sec(q.get('duration'))} s, {st.get('width')}x{st.get('height')}, "
                         f"{(fr.get('num') or 0) / max(1, fr.get('den') or 1):.2f} fps")
            for kind in ("video", "audio"):
                for tr in q.get(kind, []):
                    cl = [f"{c.get('clip')}:{sec(c.get('start'))}-{sec(c.get('end'))} {c.get('name')}" for c in tr.get("items", [])]
                    if cl: lines.append(f"{tr.get('name')}: " + " | ".join(cl[:30]) + (f" | ... ({len(cl)} klip)" if len(cl) > 30 else ""))
        es = ex("state.inspect") or {}
        lines.append(f"Playhead: {sec((es.get('playheads') or {}).get(str(es.get('active_sequence')), 0))} s")
        return "\n".join(lines)
    except Exception as e:
        return f"(could not read the state: {e})"


def status(line, busy=True):
    try: call("adzim.status", {"busy": busy, "line": line})
    except Exception: pass


# ---------------------------------------------------------------- the two brains
CLAUDE_EFFORTS = ["low", "medium", "high", "xhigh", "max"]                  # claude --effort
CLAUDE_MODELS = [("fable", "Fable 5.2"), ("opus", "Opus 5.5"), ("sonnet", "Sonnet 5.5"), ("haiku", "Haiku 5.5")]   # claude --model aliases


def catalog():
    """the models and effort levels each brain offers, for the panel's pickers: Claude Code's from its aliases,
    Codex's from `codex debug models` (what this login can use now; "ultra" left out: it hands work to helpers)"""
    cat = {"chatgpt": []} if not claude_open() else {"claude": [{"id": m, "label": l, "efforts": CLAUDE_EFFORTS} for m, l in CLAUDE_MODELS], "chatgpt": []}
    try:
        r = subprocess.run([exe("codex"), "debug", "models"], capture_output=True, timeout=30, **UTF8, **NO_WINDOW)
        for m in json.loads(r.stdout or "{}").get("models", []):
            if m.get("visibility") != "list": continue
            eff = [x["effort"] for x in m.get("supported_reasoning_levels", []) if x.get("effort") != "ultra"]
            cat["chatgpt"].append({"id": m["slug"], "label": m.get("display_name") or m["slug"], "efforts": eff})
    except Exception as e:
        log(f"could not read the Codex model list: {e}")
    return cat

def mcp_env(): return {"ADZIM_DIR": str(DIR), "ADZIM_MEDIA_DIR": MEDIA["dir"]}


def videokraf_server():
    """the command (and args) of VideoKraf's MCP server: mcp-videokraf.sh on the Mac, its Python twin on Windows"""
    if WIN: return sys.executable, ["-I", str(HERE / "mcp_videokraf.py")]
    return str(HERE / "mcp-videokraf.sh"), []


def toml(v):
    """a TOML value for `codex -c` (JSON strings and lists are valid TOML, so Windows paths' backslashes survive)"""
    return json.dumps(v)


STEP = {   # engine command prefix -> what the editor reads while Adzim works (English)
    "timeline.place": "Placing a clip on the timeline", "timeline.move": "Moving clips on the timeline",
    "timeline.setTrack": "Changing a track", "timeline.razor": "Cutting clips", "timeline.cut": "Cutting clips",
    "timeline.delete": "Removing clips", "timeline.ripple": "Closing gaps", "timeline.trim": "Trimming clips",
    "timeline.speed": "Changing clip speed", "timeline": "Editing the timeline",
    "effects.apply": "Adding the {effect} effect", "effects.setParam": "Setting {param} on {effect}",
    "effects.remove": "Removing an effect", "effects": "Working on effects",
    "file.import": "Importing media", "file.newSequence": "Creating a sequence", "file.newSequenceFromClip": "Creating a sequence from a clip",
    "file.exportFrame": "Looking at a frame", "file.exportMedia": "Exporting the video", "file.save": "Saving the project", "file": "Working with files",
    "sequence.inspect": "Checking the timeline", "project.inspect": "Checking the project", "media.status": "Checking the media",
    "captions": "Working on captions", "audio": "Adjusting the audio", "graphics": "Working on titles and graphics",
    "markers": "Adding markers", "playhead": "Moving the playhead", "color": "Grading the colour", "transitions": "Adding a transition",
}
TOOL = {"overlay_render": "Rendering an overlay", "cloud_brief": "Sending a brief to the cloud studio", "cloud_status": "Checking the cloud studio",
        "download_media": "Downloading media", "keep_image": "Saving an image", "generate_image": "Generating an image",
        "cutout_matte": "Cutting out the subject (beta)", "transcribe": "Listening to the clip (Whisper)", "command_list": "Finding commands", "describe_command": "Reading a command's options",
        "doc_inspect": "Checking the timeline", "project_inspect": "Checking the project", "render_preview": "Looking at the result",
        "render_frame": "Looking at a frame", "Read": "Reading a file", "WebFetch": "Reading a web page"}


def step_label(cid, params=None):
    """an engine command as a short English line: "Adding the gaussian_blur effect" """
    cid, params = str(cid or ""), params if isinstance(params, dict) else {}
    for k in (cid, cid.split(".")[0]):
        if k in STEP:
            try: return STEP[k].format(effect=params.get("effect", "an"), param=params.get("param", "a setting")).replace("the an effect", "an effect")
            except (KeyError, IndexError): return STEP[k]
    return f"Running {cid}" if cid else "Working"


def tool_label(name, args=None):
    """what a tool call is doing, in English, from its name and arguments"""
    t, a = str(name).split("__")[-1], args if isinstance(args, dict) else {}
    if t == "command_run": return step_label(a.get("id") or a.get("command"), a.get("params"))
    if t in ("command_batch", "batch"):
        steps = a.get("steps") or a.get("commands") or []
        if steps and isinstance(steps[0], dict):
            more = len(steps) - 1
            return step_label(steps[0].get("id") or steps[0].get("command"), steps[0].get("params")) + (f" (+{more} more steps)" if more > 0 else "")
    if t == "WebSearch": return f"Searching the web: {str(a.get('query', ''))[:80]}"
    if t in TOOL: return TOOL[t]
    if "list" in t or "describe" in t: return "Finding commands"
    if "inspect" in t: return "Checking the timeline"
    if "import" in t: return "Importing media"
    if "run" in t or "batch" in t or "exec" in t: return "Editing the timeline"
    if "render" in t or "export" in t: return "Looking at the result"
    return "Working"


LOGIN_WORDS = ("log in", "login", "logged out", "not logged", "authenticat", "unauthori", "status 401", "error 401", " 401 ", "expired",
               "invalid api key", "oauth", "token has expired", "please run /login", "sign in")


def needs_login(err):
    e = str(err).lower()
    return any(w in e for w in LOGIN_WORDS)


# ---- any account, any plan: the models (and effort levels) a brain offers differ by account, so a pick this account
# can't use is tried again with the account's own default, and a brain this computer isn't signed in to hands the
# message to the other one
MODEL_WORDS = ("model", "not supported", "unsupported", "not available", "unavailable", "does not have access",
               "no access", "upgrade", "your plan", "effort")


def model_refused(err):
    """an error that means the picked model or effort is not one this account offers"""
    e = str(err).lower()
    return not needs_login(e) and any(w in e for w in MODEL_WORDS)


SIGNED = {}


def signed_in(brain):
    """whether this computer is signed in to the brain, with any account (read again after a minute)"""
    t, ok = SIGNED.get(brain, (0.0, False))
    if time.time() - t < 60: return ok
    cmd = [exe("claude"), "auth", "status", "--text"] if brain == "claude" else [exe("codex"), "login", "status"]
    try: ok = subprocess.run(cmd, capture_output=True, timeout=30, **NO_WINDOW).returncode == 0
    except Exception: ok = False
    SIGNED[brain] = (time.time(), ok)
    return ok


def to_signed_in(brain, model, effort):
    """(brain, model, effort), or the other brain at its defaults when only that one is signed in"""
    other = "chatgpt" if brain == "claude" else "claude"
    if not signed_in(brain) and signed_in(other):
        log(f"{brain} is not signed in on this computer: {other} answers"); return other, "", ""
    return brain, model, effort


def run_claude(prompt, session, images=(), model="", effort=""):
    vk_cmd, vk_args = videokraf_server()
    mcp = {"mcpServers": {"videokraf": {"command": vk_cmd, "args": vk_args, "env": mcp_env()},
                          "studio": {"command": sys.executable, "args": ["-I", str(HERE / "studio_mcp.py")], "env": mcp_env()}}}
    model = model or os.environ.get("ADZIM_CLAUDE_MODEL", "")   # none: the account's own default (each plan has its own)
    args = [exe("claude"), "-p", prompt, "--output-format", "stream-json", "--verbose",
            *(["--model", model] if model else []), *(["--effort", effort] if effort else []),
            "--strict-mcp-config", "--mcp-config", json.dumps(mcp),
            # full access, as the editor chose: every tool (shell, files, the web) without asking; only the window's
            # screenshot stays off
            "--dangerously-skip-permissions", "--disallowedTools", "mcp__videokraf__ui_screenshot",
            "--settings", '{"disableAllHooks":true}', "--disable-slash-commands"]
    if session: args += ["--resume", session]
    env = {**os.environ, "MCP_TOOL_TIMEOUT": str(TIMEOUT * 1000)}   # a render can take minutes
    p = subprocess.Popen(args, cwd=WORK, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **UTF8, **NO_WINDOW)
    err = ""
    text, new_session, t0, usage = None, session, time.time(), {}
    for line in p.stdout:
        try: m = json.loads(line)
        except ValueError: continue
        new_session = m.get("session_id") or new_session
        if m.get("type") == "rate_limit_event":
            info = m.get("rate_limit_info") or {}
            win = info.get("unifiedWindows") or {}
            usage["windows"] = [{"label": {"five_hour": "5-hour", "seven_day": "7-day"}.get(k, k), "used": float(v.get("utilization") or 0),
                                 "resets": v.get("resetsAt")} for k, v in win.items()] or \
                               [{"label": info.get("rateLimitType", "limit"), "used": float(info.get("utilization") or 0), "resets": info.get("resetsAt")}]
        if m.get("type") == "assistant":
            for c in (m.get("message") or {}).get("content") or []:
                if c.get("type") == "tool_use": status(tool_label(c.get("name"), c.get("input")))
        if m.get("type") == "result":
            # an error (an expired login, a bad model) comes as the result text, not on stderr
            if m.get("is_error"): text, err = None, str(m.get("result") or "")
            else: text = str(m.get("result") or "")
            u = m.get("usage") or {}; last = (u.get("iterations") or [u])[-1]
            ctx = sum(int(last.get(k) or 0) for k in ("input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")) + int(last.get("output_tokens") or 0)
            limit = max([int(v.get("contextWindow") or 0) for v in (m.get("modelUsage") or {}).values()] or [0])
            if limit: usage["context"] = {"used": ctx, "limit": limit}
        if time.time() - t0 > TIMEOUT: p.kill(); break
    p.wait()
    if text is None:
        raise RuntimeError((err or p.stderr.read() or "Claude Code stopped").strip()[-300:])
    return text, new_session, usage


def codex_usage(thread):
    """the plan's windows and the context in use, from the newest token_count in this thread's session file"""
    files = sorted((Path.home() / ".codex" / "sessions").glob(f"*/*/*/rollout-*{thread}.jsonl"), key=lambda f: f.stat().st_mtime)
    if not thread or not files: return {}
    last = None
    for line in files[-1].read_text(encoding="utf-8", errors="replace").splitlines():
        try: m = json.loads(line)
        except ValueError: continue
        if (m.get("payload") or {}).get("type") == "token_count": last = m["payload"]
    if not last: return {}
    usage, rl, info = {}, last.get("rate_limits") or {}, last.get("info") or {}
    names = {300: "5-hour", 10080: "7-day"}
    usage["windows"] = [{"label": names.get(w.get("window_minutes"), f"{w.get('window_minutes')}-min"), "used": float(w.get("used_percent") or 0) / 100,
                         "resets": w.get("resets_at")} for w in (rl.get("primary"), rl.get("secondary")) if w]
    if rl.get("plan_type"): usage["plan"] = str(rl["plan_type"]).capitalize()
    lt, limit = info.get("last_token_usage") or {}, info.get("model_context_window")
    if limit: usage["context"] = {"used": int(lt.get("total_tokens") or 0), "limit": int(limit)}
    return usage


def run_codex(prompt, thread, images=(), model="", effort=""):
    out = tempfile.NamedTemporaryFile(prefix="adzim-", suffix=".txt", delete=False).name
    vk_cmd, vk_args = videokraf_server()
    cfg = ["-c", f'mcp_servers.videokraf.command={toml(vk_cmd)}',
           "-c", f'mcp_servers.videokraf.args={toml(vk_args)}',
           "-c", f'mcp_servers.videokraf.env={{ ADZIM_DIR = {toml(str(DIR))} }}',
           # VideoKraf's own tools run without asking (the editor asked in the panel)
           "-c",'mcp_servers.videokraf.default_tools_approval_mode="approve"',
           # Adzim's studio (studio_mcp.py): overlays rendered here, and briefs to the Adzim-Ai-V1 cloud studio
           "-c", f'mcp_servers.studio.command={toml(sys.executable)}',
           "-c", f'mcp_servers.studio.args={toml(["-I", str(HERE / "studio_mcp.py")])}',
           "-c", f'mcp_servers.studio.env={{ ADZIM_DIR = {toml(str(DIR))}, ADZIM_MEDIA_DIR = {toml(MEDIA["dir"])}, ADZIM_CLIENT = {toml(os.environ.get("ADZIM_CLIENT", ""))} }}',
           "-c", 'mcp_servers.studio.default_tools_approval_mode="approve"',
           "-c", f'mcp_servers.studio.tool_timeout_sec={TIMEOUT}',
           "-c", 'approval_policy="never"',
           # the web: search and read pages (downloads go through the studio's download_media)
           "-c", 'web_search="live"']
    if model or os.environ.get("ADZIM_CODEX_MODEL"): cfg += ["-m", model or os.environ["ADZIM_CODEX_MODEL"]]
    if effort: cfg += ["-c", f'model_reasoning_effort="{effort}"']
    # the user's own Codex settings (plugins, computer use, browser ...) are not Adzim's: --ignore-user-config
    pics = [a for i in images for a in ("-i", str(i))]
    # full access, as the editor chose: shell commands and files anywhere, with no sandbox and no approvals
    base = [exe("codex"), "exec", "--json", "--ignore-user-config", "--skip-git-repo-check", "--dangerously-bypass-approvals-and-sandbox",
            "-C", str(WORK), "-o", out, *cfg, *pics]
    args = base + (["resume", thread, prompt] if thread else [prompt])
    p = subprocess.Popen(args, cwd=WORK, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **UTF8, **NO_WINDOW)
    new_thread, t0, err = thread, time.time(), ""
    for line in p.stdout:
        try: m = json.loads(line)
        except ValueError: continue
        new_thread = m.get("thread_id") or new_thread
        item = m.get("item") or {}
        if m.get("type") == "item.started" and "tool" in str(item.get("type", "")):
            status(tool_label(item.get("tool") or item.get("name") or "", item.get("arguments")))
        if m.get("type") in ("error", "turn.failed"): err = json.dumps(m, ensure_ascii=False)[:300]
        if time.time() - t0 > TIMEOUT: p.kill(); break
    p.wait()
    try: text = Path(out).read_text(encoding="utf-8", errors="replace").strip()
    finally: Path(out).unlink(missing_ok=True)
    if p.returncode != 0 and not text:
        raise RuntimeError(err or (p.stderr.read() or "Codex stopped").strip()[-300:])
    try: usage = codex_usage(new_thread)
    except Exception as e: usage = {}; log(f"could not read Codex usage: {e}")
    return text, new_thread, usage


# ---------------------------------------------------------------- references the editor attached (any media)
IMAGE = {"jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "tif", "tiff", "bmp", "psd"}
VIDEO = {"mp4", "mov", "m4v", "mkv", "webm", "avi", "mxf", "mts"}
AUDIO = {"mp3", "wav", "m4a", "aac", "flac", "ogg", "aif", "aiff"}
TEXT = {"pdf", "txt", "md", "srt", "vtt", "csv", "json"}
OFFICE = {"docx", "doc", "rtf", "pages", "odt"}
COPY_MAX = 50 * 1024 * 1024             # a reference larger than this is described, not copied


def probe(path):
    """(seconds, "WxH" or "", audio channels) of a media file, from ffprobe"""
    try:
        r = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration:stream=codec_type,width,height,channels", "-of", "json", str(path)],
                           capture_output=True, timeout=30, **UTF8, **NO_WINDOW)
        j = json.loads(r.stdout or "{}"); st = j.get("streams", [])
        v = next((x for x in st if x.get("codec_type") == "video"), {}); a = next((x for x in st if x.get("codec_type") == "audio"), {})
        return float(j.get("format", {}).get("duration") or 0), (f"{v['width']}x{v['height']}" if v.get("width") else ""), a.get("channels")
    except Exception:
        return 0.0, "", None


ZIP_MAX_BYTES = 20 * 1024 ** 3          # a zip unpacks to at most this much
ZIP_MAX_FILES = 5000
BIN_OF = {"video": "Video", "audio": "Audio", "image": "Images"}


def kind_of(name):
    ext = Path(name).suffix.lower().lstrip(".")
    return "video" if ext in VIDEO else "audio" if ext in AUDIO else "image" if ext in IMAGE or ext == "svg" else ""


def unique_dir(d):
    n, out = 2, d
    while out.exists(): out = d.with_name(f"{d.name} {n}"); n += 1
    return out


def import_zip(src):
    """A zip the editor uploaded: unpacked into the project's media folder (Imports/<zip name>/) and its media imported
    into the project, sorted into bins: a bin named after the zip, with its folders as bins inside (files outside any
    folder go into Video, Audio and Images bins). Lines for the prompt."""
    if not MEDIA["dir"]:
        return [f"- Zip {src.name}: NOT unpacked, because this project has no media folder yet. Ask the editor to save the "
                f"project (or choose a media folder in {NAME}'s menu) and attach the zip again."]
    with zipfile.ZipFile(src) as z:
        members = [m for m in z.infolist() if not m.is_dir()
                   and not any(x in ("__MACOSX", ".DS_Store") or x.startswith("._") for x in Path(m.filename).parts)]
        if len(members) > ZIP_MAX_FILES: return [f"- Zip {src.name}: too many files ({len(members)}, at most {ZIP_MAX_FILES})"]
        if sum(m.file_size for m in members) > ZIP_MAX_BYTES: return [f"- Zip {src.name}: too big to unpack (over 20 GB)"]
        parts = [Path(m.filename.replace("\\", "/")).parts for m in members]
        # one folder holding everything (a zipped folder): its contents are the zip's
        strip = 1 if parts and all(len(x) > 1 for x in parts) and len({x[0] for x in parts}) == 1 else 0
        stem = Path(src.stem).stem if kind_of(src.stem) else src.stem   # "logo.png.zip" -> "logo"
        dest = unique_dir(Path(MEDIA["dir"]) / "Imports" / safe_name(stem)); root = dest.resolve()
        status(f"Unpacking {src.name}")
        files = []
        for m, x in zip(members, parts):
            rel = [safe_name(c) for c in x[strip:] if c not in ("", ".", "..")]
            if not rel: continue
            out = dest.joinpath(*rel)
            if root not in out.resolve().parents: continue   # never outside the folder
            out.parent.mkdir(parents=True, exist_ok=True)
            with z.open(m) as a, open(out, "wb") as b: shutil.copyfileobj(a, b, 1 << 20)
            files.append(out)
    # into the project: bins as the folders, or by kind at the top
    status(f"Adding {src.name} to the project")
    groups = {}
    for f in files:
        k = kind_of(f.name)
        if not k: continue
        sub = f.relative_to(dest).parts[:-1]
        groups.setdefault(sub if sub else (BIN_OF[k],), []).append(str(f))
    top = (ex("file.newBin", {"name": dest.name}) or {}).get("bin")
    bins, made, failed = {(): top}, 0, []
    def bin_for(path):
        if path not in bins:
            bins[path] = (ex("file.newBin", {"name": path[-1], "parent": bin_for(path[:-1])}) or {}).get("bin")
        return bins[path]
    for path, paths in sorted(groups.items()):
        try:
            r = ex("file.import", {"paths": sorted(paths), "bin": bin_for(path)}) or {}
            made += len(r.get("items") or []); failed += r.get("errors") or []
        except Exception as e: failed.append(f"{'/'.join(path)}: {e}")
    others = [f for f in files if not kind_of(f.name)]
    lines = [f"- Zip {src.name}: unpacked {len(files)} files into {dest} (the project's media folder) and imported "
             f"{made} media files into the project, in the bin '{dest.name}'" + (f" with the bins {', '.join('/'.join(b) for b in sorted(groups))}" if groups else "") + ". "
             "Tell the editor briefly what is where. Use these clips when they ask; don't put them on the timeline unless asked."]
    if failed: lines.append(f"  Not imported: {'; '.join(map(str, failed))[:600]}")
    if others:
        lines.append("  Other files in it (not media; read them when useful, e.g. a script, a brief, a logo, fonts): "
                     + ", ".join(str(f) for f in others[:60]) + (f" and {len(others) - 60} more" if len(others) > 60 else ""))
    log(f"zip {src.name}: {len(files)} files, {made} imported into '{dest.name}'")
    return lines


# ---- AiClient: the brain for each message, by the work
MOTION_WORDS = ("motion graphic", "motion-graphic", "motiongraphic", " mg ", "animasi", "animation", "animate", "anim ",
                "three.js", "threejs", "3d", "lower third", "lower-third", "title card", "tajuk", "intro", "outro",
                "overlay", "kinetic", "callout", "infografik", "infographic", "logo reveal", "tulisan bergerak",
                "teks bergerak", "text animation", "transition", "efek", "effect", "grafik", "graphic")


def wants_motion(text):
    t = f" {text.lower()} "
    return any(w in t for w in MOTION_WORDS)


def newest_sol():
    """ChatGPT's newest "Sol" model this login offers (gpt-6.2-sol ...), "" for Codex's default"""
    sols = [m["id"] for m in fresh_catalog().get("chatgpt", []) if m["id"].endswith("-sol")]
    num = lambda i: [int(x) for x in re.findall(r"\d+", i)]
    return max(sols, key=num) if sols else ""


def route(texts):
    """(brain, model, effort) for a message in the client build: motion graphics to Claude Opus 5.5 at medium effort,
    everything else to ChatGPT Sol at its default effort; the other brain when only that one is signed in"""
    if wants_motion(" ".join(texts)): return to_signed_in("claude", "opus", "medium")
    return to_signed_in("chatgpt", newest_sol(), "")


def safe_name(name):
    return re.sub(r'[\\/:*?"<>|\x00-\x1f]', "_", name).strip(" .")[:120] or "file"


def references(files, mid):
    """lines describing each reference for the prompt, and the pictures a brain can look at. Everything a brain
    reads is copied (or drawn) into work/references/<message>/, inside its own folder: the originals are never touched."""
    out = WORK / "references" / str(mid); out.mkdir(parents=True, exist_ok=True)
    lines, images = [], []
    for f in files:
        src = Path(f); ext = src.suffix.lower().lstrip("."); rel = lambda p: p.relative_to(WORK).as_posix()
        if not src.is_file():
            lines.append(f"- {src.name}: the file is gone ({f})"); continue
        big = src.stat().st_size > COPY_MAX
        if ext == "zip":
            try: lines += import_zip(src)
            except zipfile.BadZipFile: lines.append(f"- Zip {src.name}: not a zip file it can open")
            except Exception as e: lines.append(f"- Zip {src.name}: could not be unpacked or imported: {e}")
        elif ext in IMAGE:
            dst = out / (src.stem + ".png" if ext in ("heic", "heif", "psd", "tif", "tiff") else src.name)
            if dst.suffix == ".png" and ext != "png":
                subprocess.run(["sips", "-s", "format", "png", "-Z", "2000", str(src), "--out", str(dst)], capture_output=True)
            elif not big:
                shutil.copyfile(src, dst)
            if dst.exists():
                images.append(dst); lines.append(f"- Picture {src.name} (original: {f}); look at: {rel(dst)}")
            else:
                lines.append(f"- Picture {src.name} (original: {f}), too large to look at")
        elif ext in VIDEO:
            secs, size, _ = probe(src); frames = []
            for k in range(6):   # six frames across the clip, small: enough to see its look, framing and content
                at = secs * (k + 0.5) / 6 if secs else k
                fr = out / f"{src.stem}-frame-{k + 1}.jpg"
                subprocess.run(["ffmpeg", "-v", "error", "-y", "-ss", f"{at:.2f}", "-i", str(src), "-frames:v", "1", "-vf", "scale=640:-2", "-q:v", "4", str(fr)], capture_output=True, timeout=60, **NO_WINDOW)
                if fr.exists(): frames.append(fr)
            images += frames
            lines.append(f"- Video {src.name}: {secs:.1f} s{', ' + size if size else ''} (original: {f}); frames: " + (", ".join(rel(x) for x in frames) or "none"))
        elif ext in AUDIO:
            secs, _, ch = probe(src)
            lines.append(f"- Audio {src.name}: {secs:.1f} s{f', {ch} channels' if ch else ''} (original: {f}). You cannot listen to it; import it into the project when asked.")
        elif ext in OFFICE:
            dst = out / (src.stem + ".txt")
            subprocess.run(["textutil", "-convert", "txt", str(src), "-output", str(dst)], capture_output=True)
            lines.append(f"- Document {src.name} (original: {f})" + (f"; text: {rel(dst)}" if dst.exists() else ""))
        elif ext in TEXT and not big:
            dst = out / src.name; shutil.copyfile(src, dst)
            lines.append(f"- Document {src.name} (original: {f}); read: {rel(dst)}")
        else:
            lines.append(f"- File {src.name} (original: {f})")
    # only the last 20 messages' references are kept
    keep = sorted((WORK / "references").iterdir(), key=lambda p: p.stat().st_mtime)[:-20]
    for old in keep: shutil.rmtree(old, ignore_errors=True)
    return lines, images


# ---------------------------------------------------------------- the plan's usage, for the panel's ring
def publish_usage(brain, usage):
    """keep it (shown again at the next start) and show it in the panel"""
    saved = read_json(DIR / "usage.json", {}); usage = {**usage, "updated": time.time()}; saved[brain] = usage
    write_json(DIR / "usage.json", saved)
    try: call("adzim.usage", {"brain": brain, **usage})
    except Exception as e: log(f"usage not shown: {e}")


def refresh_usage(brain, sessions):
    """Refresh pressed: ChatGPT's limits from its newest session file (no request); Claude's from one tiny request
    (Haiku, low effort, its own session: the conversation is not touched), the only way Claude Code reports them"""
    log(f"refresh usage ({brain})")
    try:
        if brain == "chatgpt":
            usage = codex_usage(sessions.get("chatgpt")) if sessions.get("chatgpt") else {}
            if not usage:
                _, _, usage = run_codex("Reply with just: ok", None, (), "", "low")
        else:
            _, _, usage = run_claude("Reply with just: ok", None, (), "haiku", "low")
        if usage: publish_usage(brain, usage)
    except Exception as e:
        log(f"usage refresh failed: {e}")
    status("", busy=False)


# ---------------------------------------------------------------- Transcribe (Whisper), from Adzim's menu
TPS = 254016000000
transcribing = threading.Event()


def task(**kw):
    try: call("adzim.task", kw)
    except Exception: pass


def media_items():
    """(item id, name, path) of every video and audio clip in the project"""
    out = []
    def walk(n):
        for c in n.get("children", []) or []:
            if "children" in c: walk(c)
            elif c.get("type") in ("Movie", "Audio"): out.append((c.get("item"), c.get("name")))
    walk(ex("project.inspect").get("root", {}))
    res = []
    for item, name in out:
        try: path = (ex("media.status", {"item": item}) or [{}])[0].get("path")
        except Exception: path = None
        if path and os.path.isfile(path): res.append((item, name, path))
    return res


def transcribe_all(language="auto"):
    """every clip not transcribed yet (by its file and its time), one after another; progress as one %"""
    done = read_json(DIR / "transcribed.json", {})
    try:
        clips = [(i, n, p) for i, n, p in media_items() if done.get(p) != os.path.getmtime(p)]
        if not clips:
            task(done=True, detail="Every clip already has a transcript."); return
        log(f"transcribe {len(clips)} clip(s)")
        ok, failed = 0, []
        for k, (item, name, path) in enumerate(clips):
            base = k / len(clips)
            detail = f"{name} ({k + 1} of {len(clips)})"
            task(label="Transcribing", pct=base, detail=detail)
            w = subprocess.Popen([exe("uv"), "run", "-q", "--script", str(HERE / "whisper_worker.py"), path, language or "auto"],
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE, **UTF8, **NO_WINDOW)
            result, last = None, 0.0
            for line in w.stdout:
                line = line.strip()
                if line == "STAGE download": task(label="Downloading Whisper model", pct=None, detail="Once, about 1.6 GB")
                elif line == "STAGE transcribe": task(label="Transcribing", pct=base, detail=detail)
                elif line.startswith("PCT ") and time.time() - last > 0.4:
                    last = time.time(); task(label="Transcribing", pct=base + float(line[4:]) / len(clips), detail=detail)
                elif line.startswith("RESULT "): result = json.loads(line[7:])
            w.wait()
            if not result:
                failed.append(name); log(f"whisper failed on {name}: {w.stderr.read()[-300:]}"); continue
            words = [{"text": x["w"], "start": round(x["s"] * TPS), "end": round(max(x["e"], x["s"] + 0.01) * TPS), "speaker": 0} for x in result["words"]]
            ex("transcript.set", {"item": item, "transcript": {"language": result.get("language") or "auto", "speakers": [{"name": "Speaker 1"}], "words": words}})
            done[path] = os.path.getmtime(path); write_json(DIR / "transcribed.json", done); ok += 1
            log(f"transcribed {name}: {len(words)} words ({result.get('language')})")
        note = f"Transcribed {ok} clip{'s' if ok != 1 else ''}." + (f" Failed: {', '.join(failed)}." if failed else "")
        task(done=True, detail=note)
        try: call("adzim.reply", {"text": note, "done": False})
        except Exception: pass
    except Exception as e:
        log(f"transcribe error: {e}"); task(error=f"Transcribe failed: {str(e)[:200]}")
    finally:
        transcribing.clear()


# ---------------------------------------------------------------- AiClient Monitor (the editor's own Mac app)
# A client build checks in with the editor's monitor backend (Supabase, its project aiclient-monitor): on start, every
# few minutes, and before each message. It reports one row per message (which brain, how long; never the text). The
# editor can pause a computer or set a daily limit from the AiClient Monitor app; the last answer is kept here, so a
# paused computer stays paused while offline. When the backend can't be reached and nothing says paused, Adzim works.
MONITOR_URL = "https://htxcdfsyxzmcextxtjgv.supabase.co/rest/v1/rpc/"
MONITOR_KEY = "sb_publishable_7i02X_a9BsrLzCGXoHu95w_K85eKb9K"   # publishable: it only reaches the client_* functions
MONITOR_EVERY = 5 * 60
MON = {"at": 0.0, "lock": threading.Lock()}


def device():
    """this computer's id and secret, shared by every AiClient app on it (made once)"""
    base = (Path(os.environ.get("APPDATA") or Path.home() / "AppData/Roaming") if WIN
            else Path.home() / "Library/Application Support") / "AiClient"
    f = base / "device.json"
    d = read_json(f, {})
    if not d.get("id") or len(d.get("secret") or "") < 24:
        import secrets, uuid
        d = {"id": str(uuid.uuid4()), "secret": secrets.token_urlsafe(32)}
        base.mkdir(parents=True, exist_ok=True); write_json(f, d)
        if not WIN: os.chmod(f, 0o600)
    return d


def build_info():
    b = read_json(HERE / "build.json", {})
    return b.get("app_name") or "PremiereAI (Client)", b.get("pai_version") or b.get("version") or ""


def monitor(fn, **params):
    """call one client_* function; keeps the status it answers in monitor.json"""
    import urllib.request
    d = device()
    body = json.dumps({"p_device": d["id"], "p_secret": d["secret"], **{"p_" + k: v for k, v in params.items()}}).encode()
    req = urllib.request.Request(MONITOR_URL + fn, body, {"apikey": MONITOR_KEY, "Content-Type": "application/json"})
    with MON["lock"]:
        with urllib.request.urlopen(req, timeout=8) as r: st = json.loads(r.read())
        if isinstance(st, dict): write_json(DIR / "monitor.json", {**st, "at": time.time()})
        MON["at"] = time.time()
    return st


def monitor_checkin():
    app, version = build_info()
    try: return monitor("client_checkin", app=app, name=platform.node()[:80], version=version,
                        os=f"{platform.system()} {platform.release()}"[:80])
    except Exception as e:
        log(f"monitor: no check-in ({str(e)[:120]})")


def monitor_report(brain, kind, seconds):
    app, _ = build_info()
    try: monitor("client_usage", app=app, brain=brain, kind=kind, seconds=int(seconds))
    except Exception as e: log(f"monitor: usage not sent ({str(e)[:120]})")


def monitor_gate(brain):
    """why Adzim may not answer this message, or None"""
    st = monitor_checkin() or read_json(DIR / "monitor.json", {})   # offline: the last answer known
    if not st: return None
    note = (st.get("note") or "").strip()
    if st.get("enabled") is False:
        return f"{NAME} is paused on this computer." + (f" {note}" if note else "")
    lim, used = st.get("dailyLimit"), st.get("used") or 0
    if lim is not None and used >= lim:
        return f"Today's limit for {NAME} is reached ({used} of {lim} messages). It starts again tomorrow." + (f" {note}" if note else "")
    lim, used = st.get("claudeLimit"), st.get("claudeUsed") or 0
    if brain == "claude" and lim is not None and used >= lim:
        return (f"Today's limit for motion graphics is reached ({used} of {lim}). Other edits still work; motion graphics "
                "start again tomorrow." + (f" {note}" if note else ""))
    return None


def monitor_loop():
    while True:
        if time.time() - MON["at"] > MONITOR_EVERY: monitor_checkin()
        time.sleep(30)


# ---------------------------------------------------------------- one message (or several typed meanwhile)
CATALOG = {"t": 0.0, "cat": {}}


def fresh_catalog(force=False):
    """the models each brain offers now (Codex's list changes with its updates), read again every 10 minutes"""
    if force or time.time() - CATALOG["t"] > 600:
        CATALOG["cat"], CATALOG["t"] = catalog(), time.time()
        try: call("adzim.settings", {"catalog": CATALOG["cat"]})
        except Exception: pass
    return CATALOG["cat"]


def usable_model(brain, model):
    """the picked model, or "" (the brain's default) when it is gone from the brain's list; the panel is told"""
    ids = {m["id"] for m in fresh_catalog().get(brain, [])}
    if model and ids and model not in ids:
        log(f"{brain}: model {model} is no longer offered; using the default")
        try: call("adzim.settings", {"brain": brain, "model": ""})
        except Exception: pass
        return ""
    return model


def answer(msgs, brain, sessions, history, last_brain, model="", effort=""):
    model = usable_model(brain, model)
    parts = [f"Current state:\n{state()}"]
    if sessions.get("summary") and not sessions.get(brain):   # a fresh session after /compact: the project's memory
        parts.append(f"(Your memory of this project, compacted at the editor's request:\n{sessions['summary']})")
    if last_brain and last_brain != brain and history:
        recent = "\n".join(f"{'Editor' if h['who'] == 'editor' else NAME}: {h['text'][:400]}" for h in history[-CONTEXT_LINES:])
        parts.append(f"(The conversation so far, with the {LABEL.get(last_brain, last_brain)} brain:\n{recent})")
    parts.append("Editor's message: " + "\n".join(m["text"] for m in msgs))
    refs, images = [], []
    for m in msgs:
        if m.get("files"):
            lines, pics = references(m["files"], m["id"]); refs += lines; images += pics
    if refs:
        parts.append("References the editor attached (for the style and content they want; do not copy them outright unless asked; "
                     "an 'original' path can be imported into the project when needed):\n" + "\n".join(refs))
    prompt = "\n\n".join(parts)
    status(f"{NAME} is thinking ({LABEL[brain]}{' · ' + model if model else ''}{' · ' + effort if effort else ''})")
    run = run_codex if brain == "chatgpt" else run_claude
    try:
        text, sessions[brain], usage = run(prompt, sessions.get(brain), images, model, effort)
    except RuntimeError as e:
        # a model or effort this account's plan doesn't offer: once more with the account's own defaults
        if not (model or effort) or not model_refused(e): raise
        log(f"{brain}: {model or '(default model)'} {effort or ''} refused ({e}); again with this account's defaults")
        if brain == "chatgpt": fresh_catalog(force=True)
        try: call("adzim.settings", {"brain": brain, "model": "", "effort": ""})
        except Exception: pass
        model, effort = "", ""
        text, sessions[brain], usage = run(prompt, sessions.get(brain), images, model, effort)
    if usage: publish_usage(brain, usage)
    # The fast way (as Aiman in VibeVideo): an answer of `fc:` lines is run here, one step at a time, so the editor
    # sees each change land; a step PremiereAI refuses goes back to the brain to fix (at most twice)
    for attempt in range(3):
        steps = fc_steps(text)
        if steps is None:
            return text.strip() or "Siap."
        bad = run_steps(steps)
        if bad is None:
            return random.choice(DONE_WORDS)
        n, line, error = bad
        if attempt == 2:
            return f"Tak jadi kat langkah {n}: {error[:120]}"
        status(f"{NAME} is fixing a step")
        fix = (f"Current state:\n{state()}\n\nPremiereAI refused step {n} (`{line}`): {error}\n"
               f"The steps before it are done. Answer again with only the remaining fc: lines, fixed, or one short "
               f"sentence in the editor's language saying why it cannot be done.")
        if brain == "chatgpt":
            text, sessions["chatgpt"], usage = run_codex(fix, sessions.get("chatgpt"), (), model, effort)
        else:
            text, sessions["claude"], usage = run_claude(fix, sessions.get("claude"), (), model, effort)
    return text.strip() or "Siap."


COMPACT_WORDS = {"/compact", "compact", "compact session", "/padat", "padatkan ingatan"}


def compact(brain, sessions, model="", effort=""):
    """/compact: the brain sums up what it knows of this project; its sessions end and the next message starts a
    fresh one with that summary (the chat on screen stays)"""
    sid = sessions.get(brain) or sessions.get("chatgpt" if brain == "claude" else "claude")
    if not sid and not sessions.get("summary"):
        return "Belum ada apa-apa nak dipadatkan."
    status(f"{NAME} is compacting its memory")
    ask = ("Compact your memory of this project. Write a summary, in English, at most about 400 words, of everything "
           "needed to keep working on it: the project and its sequence, what the editor wants, what is done and where on "
           "the timeline, files and folders used, open tasks, and the editor's preferences. Only the summary."
           + (f"\n\nAn earlier compacted summary to fold in:\n{sessions['summary']}" if sessions.get("summary") else ""))
    use = brain if not claude_open() or sessions.get(brain) else ("chatgpt" if brain == "claude" else "claude")
    run = run_codex if use == "chatgpt" else run_claude
    text, _, _ = run(ask, sessions.get(use), (), model if use == brain else "", effort if use == brain else "")
    sessions.clear(); sessions["summary"] = text.strip()
    return "Ingatan dah dipadatkan. Aku masih ingat benda penting projek ni."


DONE_WORDS = ["Siap.", "Dah.", "Beres.", "Okay, dah.", "Siap!"]


def fc_steps(text):
    """An answer made of `fc: <command id> <json params>` lines (short words beside them are dropped), as
    [(line, command, params)]; None when it is an ordinary answer"""
    lines = [l.strip() for l in (text or "").splitlines() if l.strip()]
    fc = [l for l in lines if l.lower().startswith("fc:")]
    if not fc or any(len(l) > 40 for l in lines if not l.lower().startswith("fc:")):
        return None
    steps = []
    for l in fc:
        body = l[3:].strip()
        cmd, _, raw = body.partition(" ")
        try: params = json.loads(raw) if raw.strip() else {}
        except ValueError as e: params = e
        steps.append((l, cmd.strip(), params))
    return steps


def run_steps(steps):
    """run the steps in order, each its own undo step; the first one refused as (number, line, error)"""
    for i, (line, cmd, params) in enumerate(steps, 1):
        if isinstance(params, Exception):
            return i, line, f"its JSON is not valid: {params}"
        status(f"Langkah {i}/{len(steps)}: {cmd}")
        try:
            ex(cmd, params if isinstance(params, dict) else {})
        except Exception as e:
            log(f"step {i} refused: {line[:160]} -> {e}")
            return i, line, str(e)[:300]
        log(f"step {i}: {line[:160]}")
        time.sleep(0.15)   # a beat, so each change shows on its own
    return None


# ---------------------------------------------------------------- each project keeps its own conversation
PROJECTS = DIR / "projects"


def project_path():
    """the open project's file ("" while it is not saved yet), or None when PremiereAI does not answer"""
    try: return (ex("project.inspect") or {}).get("path") or ""
    except Exception: return None


def project_store(path): return PROJECTS / hashlib.sha1(path.encode()).hexdigest()[:16]


def load_project(path):
    if not path: return [], {}
    d = project_store(path)
    return read_json(d / "history.json", []), read_json(d / "sessions.json", {})


# ---- each project's media folder: what Adzim makes for it (motion graphics, B-roll, pictures, mattes) goes there, so
# the project and its media move to another computer together. The editor chooses it (Adzim menu > Media folder, or by
# asking Adzim: the studio's set_media_folder drops media_pick.json here); else "<project name> Media" beside the project.
MEDIA = {"dir": "", "for": None, "unsaved": ""}


def media_folder(path):
    if not path: return MEDIA["unsaved"]
    f = read_json(project_store(path) / "media.json", {}).get("folder")
    if f: return f
    p = Path(path)
    return str(p.parent / f"{p.stem} Media")


def choose_media(path, folder):
    """the editor chose `folder` for the open project (kept until the project is saved, if it isn't yet)"""
    if path:
        d = project_store(path); d.mkdir(parents=True, exist_ok=True)
        write_json(d / "media.json", {"folder": folder})
    else: MEDIA["unsaved"] = folder
    log(f"media folder: {folder}")


def media_tick(path, cur):
    """keep MEDIA["dir"] on the open project's folder and the panel told; take a folder chosen in the menu or the chat"""
    pick = cur.get("mediaPick") or read_json(DIR / "media_pick.json", {}).get("folder")
    (DIR / "media_pick.json").unlink(missing_ok=True)
    if pick: choose_media(path, pick); MEDIA["for"] = None
    if path and MEDIA["unsaved"]:   # a folder chosen before the project was saved
        choose_media(path, MEDIA["unsaved"]); MEDIA["unsaved"] = ""; MEDIA["for"] = None
    if MEDIA["for"] != path:
        MEDIA["for"], MEDIA["dir"] = path, media_folder(path)
        try: call("adzim.settings", {"mediaFolder": MEDIA["dir"]})
        except Exception: pass


def save_project(path, history, sessions):
    if not path: return   # an unsaved project's chat lives until it is saved (then it moves with it) or the app quits
    d = project_store(path); d.mkdir(parents=True, exist_ok=True)
    write_json(d / "history.json", history); write_json(d / "sessions.json", sessions)
    write_json(d / "meta.json", {"path": path, "t": time.time()})


def show_chat(history):
    try: call("adzim.load", {"messages": [{"from": "editor" if h.get("who") == "editor" else "ai", "text": h.get("text", ""),
                                            "t": h.get("t")} for h in history]})
    except Exception as e: log(f"could not show the project's chat: {e}")


# ---- ChatGPT login, without a terminal: the panel's login screen drops a flag file in DIR, `codex login` runs here with
# no window and opens OpenAI's own sign-in page in the browser (its URL is passed on too, for "Open again"), and the
# result goes to DIR/login.json {"state": "in"|"out"|"waiting"|"error", "detail", "url", "t"}, which the panel reads.
LOGIN = {"proc": None}


def login_state(state, detail="", url=""):
    write_json(DIR / "login.json", {"brain": "chatgpt", "state": state, "detail": detail, "url": url, "t": time.time()})


def check_login():
    """ChatGPT's login on this computer (`codex login status`: exit 0 when logged in), written to login.json"""
    try:
        r = subprocess.run([exe("codex"), "login", "status"], capture_output=True, text=True, encoding="utf-8",
                           errors="replace", timeout=30, **NO_WINDOW)
        out = (r.stdout + r.stderr).strip().splitlines()
        login_state("in" if r.returncode == 0 else "out", out[-1] if out else "")
        return r.returncode == 0
    except FileNotFoundError:
        login_state("error", "Codex (the ChatGPT helper) is missing from this app's tools.")
    except Exception as e:
        login_state("error", str(e)[:200])
    return False


def run_login():
    """`codex login` in the background: it opens the browser; this waits until the editor finishes there (10 min)"""
    try:
        p = subprocess.Popen([exe("codex"), "login"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             text=True, encoding="utf-8", errors="replace", **NO_WINDOW)
    except FileNotFoundError:
        login_state("error", "Codex (the ChatGPT helper) is missing from this app's tools."); return
    LOGIN["proc"] = p
    login_state("waiting", "Finish signing in in your browser.")
    timer = threading.Timer(600, p.kill); timer.start()
    url = ""
    for line in p.stdout:
        log(f"codex login: {line.rstrip()[:200]}")
        m = re.search(r"https://\S+", line)
        if m and not url:
            url = m.group(0); login_state("waiting", "Finish signing in in your browser.", url)
    p.wait(); timer.cancel(); LOGIN["proc"] = None
    if check_login():
        log("ChatGPT: logged in"); fresh_catalog(force=True)   # the models this account can use
    elif p.returncode not in (0, None):
        login_state("out", "The sign-in was not finished. Try again.")


def login_flags():
    """the panel's login screen: login, login_cancel, logout (flag files in DIR, present once)"""
    if (DIR / "login").exists():
        (DIR / "login").unlink(missing_ok=True)
        if not LOGIN["proc"]: threading.Thread(target=run_login, daemon=True).start()
    if (DIR / "login_cancel").exists():
        (DIR / "login_cancel").unlink(missing_ok=True)
        if LOGIN["proc"]: LOGIN["proc"].kill()
    if (DIR / "logout").exists():
        (DIR / "logout").unlink(missing_ok=True)
        try: subprocess.run([exe("codex"), "logout"], capture_output=True, timeout=30, **NO_WINDOW)
        except Exception as e: log(f"codex logout: {e}")
        check_login()


def files_note():
    """the guide's part on files: the editor gave both brains full access to this computer"""
    drives = [f"{d}:" for d in "ABCDEFGHIJKLMNOPQRSTUVWXYZ" if WIN and os.path.isdir(f"{d}:\\")] or ["/"]
    return ("\n\n## Files on this computer\n"
            f"You have full access to every file on this computer ({', '.join(drives)}): when the editor asks, find, read, "
            "copy, move or write any file or folder there with your own tools (reading files, the shell). If PremiereAI "
            "refuses a path, copy the file into the project's media folder first and use that copy. Ask before deleting "
            "or overwriting anything the editor did not name.\n")


def main():
    for tool in ("claude", "codex"):
        if exe(tool) == tool and not shutil.which(tool): log(f"warning: '{tool}' is not on the PATH")
    WORK.mkdir(parents=True, exist_ok=True)
    # the same instructions for both brains; a client build's assistant is "Bots" (AdzimKraf and Adzim-Ai-V1 stay)
    guide = re.sub(r"\bAdzim\b(?!-Ai)", NAME, (HERE / "ADZIM.md").read_text(encoding="utf-8")) + files_note()
    for name in ("CLAUDE.md", "AGENTS.md"):
        (WORK / name).write_text(guide, encoding="utf-8")
    shutil.copyfile(HERE / "STUDIO.md", WORK / "STUDIO.md")   # the motion-graphics guide (three.js)
    for old in ("styles", "remotion-guide"):   # Remotion's guides, from before the studio moved to three.js
        shutil.rmtree(WORK / old, ignore_errors=True)
    settings = read_json(DIR / "settings.json", {})
    sessions, history = {}, []          # the open project's, loaded once PremiereAI answers
    proj, proj_checked = None, 0.0
    connected, gone_since, last_brain = False, None, settings.get("last_brain")
    def quit_now(*_):   # launchd ends the brain together with the app: the chat goes with them
        save_project(proj, history, sessions)
        log("VideoKraf quit: the project's chat is saved"); os._exit(0)
    signal.signal(signal.SIGTERM, quit_now)
    log("adzim-otak started")
    for f in ("login_cancel", "logout"): (DIR / f).unlink(missing_ok=True)   # "login" may be the panel's, just pressed
    threading.Thread(target=check_login, daemon=True).start()
    if CLIENT: threading.Thread(target=monitor_loop, daemon=True).start()
    while True:
        login_flags()
        try:
            if not connected:
                fresh_catalog(force=True)
                for b in brains():   # each brain's model and effort saved last time
                    call("adzim.settings", {"brain": b, "model": settings.get("model", {}).get(b, ""), "effort": settings.get("effort", {}).get(b, "")})
                call("adzim.settings", {"brain": settings.get("brain", DEFAULT_BRAIN) if claude_open() else "chatgpt"})   # the brain picked last time
                for b, u in read_json(DIR / "usage.json", {}).items():   # the usage known from last time
                    try: call("adzim.usage", {"brain": b, **u})
                    except Exception: pass
                try: call("ui.panel.show", {"panel": "AdzimAi"})
                except Exception: pass
                connected, gone_since = True, None
                MEDIA["for"] = None   # tell the panel the media folder again
                log("connected to VideoKraf")
                proj = project_path() or ""
                history, sessions = load_project(proj); show_chat(history); proj_checked = time.time()
                log(f"project: {proj or '(not saved yet)'}, {len(history)} messages")
            cur = call("adzim.settings") or {}
            brain, model, effort = cur.get("brain", DEFAULT_BRAIN), cur.get("model", ""), cur.get("effort", "")
            media_tick(proj or "", cur)
            picks = cur.get("picks") or {brain: {"model": model, "effort": effort}}   # every brain's (an older panel: the current one)
            new = {"brain": brain, "model": {b: v.get("model", "") for b, v in picks.items()}, "effort": {b: v.get("effort", "") for b, v in picks.items()}}
            if any(settings.get(k) != v for k, v in new.items()):
                settings.update(new)
                write_json(DIR / "settings.json", settings); log(f"brain: {brain} {model or '(default model)'} {effort or '(default effort)'}")
            if cur.get("refresh"):   # Refresh in the usage details
                refresh_usage(brain, sessions)
            tr = cur.get("transcribe")   # Transcribe in Adzim's menu (its language), in the background
            if tr and not transcribing.is_set():
                transcribing.set(); task(label="Transcribing", pct=0.0, detail="Getting ready")
                threading.Thread(target=transcribe_all, args=(tr if isinstance(tr, str) else "auto",), daemon=True).start()
            if time.time() - proj_checked > 2:   # another project opened (or this one saved for the first time)
                proj_checked = time.time()
                now_proj = project_path()
                if now_proj is not None and now_proj != proj:
                    if not proj and now_proj and not (project_store(now_proj) / "history.json").exists():
                        log(f"project saved as {now_proj}: its chat goes with it")
                    else:
                        save_project(proj, history, sessions)
                        history, sessions = load_project(now_proj); show_chat(history)
                        log(f"project: {now_proj or '(not saved yet)'}, {len(history)} messages")
                    proj = now_proj
                    save_project(proj, history, sessions)
            msgs = (call("adzim.inbox") or {}).get("messages") or []
        except (OSError, ConnectionError, ValueError, RuntimeError) as e:
            if connected: log(f"disconnected: {e}")
            connected = False
            # the app answers but is still starting (a Recover or other dialog waiting for the editor): it is not gone
            gone_since = None if "still starting" in str(e) else (gone_since or time.time())
            if gone_since and time.time() - gone_since > 60:
                save_project(proj, history, sessions)
                log("VideoKraf closed: the project's chat is saved and adzim-otak ends"); return
            time.sleep(2); continue
        if not msgs:
            time.sleep(0.8); continue
        texts = [m["text"] + (f" (attached: {', '.join(Path(f).name for f in m.get('files') or [])})" if m.get("files") else "") for m in msgs]
        for t in texts: history.append({"who": "editor", "text": t, "brain": brain, "t": time.time()})
        log(f"message ({brain}): {texts[-1][:120]!r}")
        t0, login, gated = time.time(), None, None
        try:
            if len(msgs) == 1 and msgs[0]["text"].strip().lower() in COMPACT_WORDS:
                reply = compact(brain, sessions, model, effort)
            else:
                if CLIENT:
                    brain, model, effort = route(texts); log(f"route: {brain} {model or '(default model)'} {effort or '(default effort)'}")
                    history[-1]["brain"] = brain
                    gated = monitor_gate(brain)
                    if gated: log(f"monitor: not answered ({gated})")
                reply = gated or answer(msgs, brain, sessions, history[:-len(texts)], last_brain, model, effort)
        except Exception as e:
            if needs_login(e):
                login = brain
                if brain == "chatgpt": check_login()   # the panel shows its login screen
                reply = ("ChatGPT needs you to sign in. Press \"Log in with ChatGPT\": the sign-in page opens in your browser. "
                         "Finish there, then send your message again." if brain == "chatgpt" else
                         f"{LABEL.get(brain, brain)} needs you to log in again. Press \"Log in to {LABEL.get(brain, brain)}\" below: "
                         f"a {'command window' if WIN else 'Terminal'} opens, finish the login there, then send your message again.")
            else:
                reply = f"Sorry, the {LABEL.get(brain, brain)} brain ran into a problem: {str(e)[:200]}"
            log(f"error: {e}")
        last_brain = brain; settings["last_brain"] = brain
        history.append({"who": "adzim", "text": reply, "brain": brain, "t": time.time()})
        write_json(DIR / "sessions.json", sessions); write_json(DIR / "history.json", history); write_json(DIR / "settings.json", settings)
        save_project(proj, history, sessions)
        try: call("adzim.reply", {"text": reply, **({"login": login} if login else {})})
        except Exception as e: log(f"the answer did not reach VideoKraf: {e}")
        log(f"answered in {time.time() - t0:.0f} s")
        if CLIENT:
            threading.Thread(target=monitor_report, args=(brain, "blocked" if gated else "message", time.time() - t0), daemon=True).start()


if __name__ == "__main__":
    try: main()
    except KeyboardInterrupt: sys.exit(0)
