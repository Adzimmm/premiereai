#!/usr/bin/env python3
"""adzim-otak: Adzim's brain for VideoKraf (AdzimKraf).

Reads the editor's messages from VideoKraf's Adzim panel over the token-protected control channel (adzim.inbox),
asks the brain the editor picked in the panel (adzim.settings: "claude" = Claude Code, "chatgpt" = Codex CLI, both run
here with the editor's own logins, no API keys), and puts the answer in the chat (adzim.reply). Both brains get the same
instructions (ADZIM.md) and the same tool: VideoKraf's MCP server (mcp-videokraf.sh), and nothing else.

  python3 -I adzim_otak.py          (the launcher `videokraf` starts it)

State lives in ~/Library/Application Support/VideoKraf/adzim/ (ADZIM_DIR): port, token (mode 600, written by the
launcher), settings.json (the brain picked), sessions.json, history.json, work/ (the brains' folder), otak.log."""
import json, os, shutil, socket, subprocess, sys, tempfile, time
from pathlib import Path

DIR = Path(os.environ.get("ADZIM_DIR") or Path.home() / "Library/Application Support/VideoKraf/adzim")
HERE = Path(__file__).resolve().parent
WORK = DIR / "work"
TPS = 254016000000                      # VideoKraf ticks per second
LABEL = {"claude": "Claude", "chatgpt": "ChatGPT"}
TIMEOUT = 15 * 60                       # one message at most this long
CONTEXT_LINES = 10                      # chat lines handed to a brain the editor just switched to


def log(msg): print(time.strftime("%H:%M:%S"), msg, flush=True)


def read_json(path, default):
    try: return json.loads(Path(path).read_text())
    except (OSError, ValueError): return default


def write_json(path, value):
    tmp = Path(str(path) + ".tmp"); tmp.write_text(json.dumps(value, ensure_ascii=False)); tmp.replace(path)


# ---------------------------------------------------------------- VideoKraf's control channel
def call(method, params=None, timeout=30):
    port = int((DIR / "port").read_text().strip())
    token = (DIR / "token").read_text().strip()
    with socket.create_connection(("127.0.0.1", port), 3) as s:
        s.settimeout(timeout)
        f = s.makefile("rw", encoding="utf-8")
        f.write(json.dumps({"id": 1, "token": token, "method": method, "params": params or {}}) + "\n"); f.flush()
        line = f.readline()
    if not line: raise ConnectionError("VideoKraf tidak menjawab")
    r = json.loads(line)
    if not r.get("ok"): raise RuntimeError(str(r.get("error"))[:300])
    return r.get("result")


def ex(command, params=None): return call("engine.execute", {"command": command, "params": params or {}})


def sec(t): return f"{(t or 0) / TPS:.1f}"


def state():
    """the open project in a few lines, sent with every message"""
    try:
        p = ex("project.inspect") or {}
        lines = [f"Projek: {p.get('name')} ({p.get('path') or 'belum disimpan'})"]
        if p.get("activeSequence") is None:
            lines.append("Urutan aktif: tiada")
        else:
            q = ex("sequence.inspect") or {}; st = q.get("settings", {}); fr = st.get("frame_rate", {})
            lines.append(f"Urutan aktif: {q.get('name')}, {sec(q.get('duration'))} s, {st.get('width')}x{st.get('height')}, "
                         f"{(fr.get('num') or 0) / max(1, fr.get('den') or 1):.2f} fps")
            for kind in ("video", "audio"):
                for tr in q.get(kind, []):
                    cl = [f"{c.get('clip')}:{sec(c.get('start'))}-{sec(c.get('end'))} {c.get('name')}" for c in tr.get("items", [])]
                    if cl: lines.append(f"{tr.get('name')}: " + " | ".join(cl[:30]) + (f" | ... ({len(cl)} klip)" if len(cl) > 30 else ""))
        es = ex("state.inspect") or {}
        lines.append(f"Playhead: {sec((es.get('playheads') or {}).get(str(es.get('active_sequence')), 0))} s")
        return "\n".join(lines)
    except Exception as e:
        return f"(keadaan tak dapat dibaca: {e})"


def status(line, busy=True):
    try: call("adzim.status", {"busy": busy, "line": line})
    except Exception: pass


# ---------------------------------------------------------------- the two brains
def mcp_env(): return {"ADZIM_DIR": str(DIR)}


def tool_label(name):
    t = str(name).split("__")[-1]
    if "list" in t or "describe" in t: return "Cari arahan"
    if "inspect" in t: return "Semak timeline"
    if "import" in t: return "Import media"
    if "run" in t or "batch" in t or "exec" in t: return "Edit timeline"
    if "render" in t or "export" in t: return "Tengok hasil"
    return "Sedang buat"


def run_claude(prompt, session):
    mcp = {"mcpServers": {"videokraf": {"command": str(HERE / "mcp-videokraf.sh"), "args": [], "env": mcp_env()}}}
    args = ["claude", "-p", prompt, "--output-format", "stream-json", "--verbose",
            "--model", os.environ.get("ADZIM_CLAUDE_MODEL", "opus"),
            "--strict-mcp-config", "--mcp-config", json.dumps(mcp),
            "--allowedTools", "mcp__videokraf", "--disallowedTools", "mcp__videokraf__ui_screenshot",
            "--settings", '{"disableAllHooks":true}', "--disable-slash-commands"]
    if session: args += ["--resume", session]
    p = subprocess.Popen(args, cwd=WORK, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    text, new_session, t0 = None, session, time.time()
    for line in p.stdout:
        try: m = json.loads(line)
        except ValueError: continue
        new_session = m.get("session_id") or new_session
        if m.get("type") == "assistant":
            for c in (m.get("message") or {}).get("content") or []:
                if c.get("type") == "tool_use": status(f"{tool_label(c.get('name'))} (Claude)")
        if m.get("type") == "result":
            text = None if m.get("is_error") else str(m.get("result") or "")
        if time.time() - t0 > TIMEOUT: p.kill(); break
    p.wait()
    if text is None:
        raise RuntimeError((p.stderr.read() or "Claude Code berhenti").strip()[-300:])
    return text, new_session


def run_codex(prompt, thread):
    out = tempfile.NamedTemporaryFile(prefix="adzim-", suffix=".txt", delete=False).name
    cfg = ["-c", f'mcp_servers.videokraf.command="{HERE / "mcp-videokraf.sh"}"',
           "-c", f'mcp_servers.videokraf.env={{ ADZIM_DIR = "{DIR}" }}',
           # VideoKraf's own tools run without asking (the editor asked in the panel); everything else stays
           # refused: no approvals, and a read-only sandbox for any shell command
           "-c", 'mcp_servers.videokraf.default_tools_approval_mode="approve"',
           "-c", 'approval_policy="never"']
    if os.environ.get("ADZIM_CODEX_MODEL"): cfg += ["-m", os.environ["ADZIM_CODEX_MODEL"]]
    # the user's own Codex settings (plugins, computer use, browser ...) are not Adzim's: --ignore-user-config
    base = ["codex", "exec", "--json", "--ignore-user-config", "--skip-git-repo-check", "-s", "read-only", "-C", str(WORK), "-o", out, *cfg]
    args = base + (["resume", thread, prompt] if thread else [prompt])
    p = subprocess.Popen(args, cwd=WORK, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    new_thread, t0, err = thread, time.time(), ""
    for line in p.stdout:
        try: m = json.loads(line)
        except ValueError: continue
        new_thread = m.get("thread_id") or new_thread
        item = m.get("item") or {}
        if m.get("type") == "item.started" and "tool" in str(item.get("type", "")):
            status(f"{tool_label(item.get('tool') or item.get('name') or '')} (ChatGPT)")
        if m.get("type") in ("error", "turn.failed"): err = json.dumps(m, ensure_ascii=False)[:300]
        if time.time() - t0 > TIMEOUT: p.kill(); break
    p.wait()
    try: text = Path(out).read_text().strip()
    finally: Path(out).unlink(missing_ok=True)
    if p.returncode != 0 and not text:
        raise RuntimeError(err or (p.stderr.read() or "Codex berhenti").strip()[-300:])
    return text, new_thread


# ---------------------------------------------------------------- one message (or several typed meanwhile)
def answer(texts, brain, sessions, history, last_brain):
    parts = [f"Keadaan sekarang:\n{state()}"]
    if last_brain and last_brain != brain and history:
        recent = "\n".join(f"{'Editor' if h['who'] == 'editor' else 'Adzim'}: {h['text'][:400]}" for h in history[-CONTEXT_LINES:])
        parts.append(f"(Perbualan sebelum ini, dengan otak {LABEL.get(last_brain, last_brain)}:\n{recent})")
    parts.append("Mesej editor: " + "\n".join(texts))
    prompt = "\n\n".join(parts)
    status(f"Adzim berfikir ({LABEL[brain]})")
    if brain == "chatgpt":
        text, sessions["chatgpt"] = run_codex(prompt, sessions.get("chatgpt"))
    else:
        text, sessions["claude"] = run_claude(prompt, sessions.get("claude"))
    return text.strip() or "Siap."


def main():
    for tool in ("claude", "codex"):
        if not shutil.which(tool): log(f"amaran: '{tool}' tiada dalam PATH")
    WORK.mkdir(parents=True, exist_ok=True)
    for name in ("CLAUDE.md", "AGENTS.md"):   # the same instructions for both brains
        shutil.copyfile(HERE / "ADZIM.md", WORK / name)
    settings = read_json(DIR / "settings.json", {})
    sessions = read_json(DIR / "sessions.json", {})
    history = read_json(DIR / "history.json", [])
    connected, gone_since, last_brain = False, None, settings.get("last_brain")
    log("adzim-otak mula")
    while True:
        try:
            if not connected:
                call("adzim.settings", {"brain": settings.get("brain", "claude")})   # the choice saved last time
                try: call("ui.panel.show", {"panel": "AdzimAi"})
                except Exception: pass
                connected, gone_since = True, None
                log("bersambung dengan VideoKraf")
            brain = (call("adzim.settings") or {}).get("brain", "claude")
            if brain != settings.get("brain"):
                settings["brain"] = brain; write_json(DIR / "settings.json", settings); log(f"otak: {brain}")
            msgs = (call("adzim.inbox") or {}).get("messages") or []
        except (OSError, ConnectionError, ValueError) as e:
            if connected: log(f"terputus: {e}")
            connected = False
            gone_since = gone_since or time.time()
            if time.time() - gone_since > 60: log("VideoKraf ditutup: adzim-otak tamat"); return
            time.sleep(2); continue
        if not msgs:
            time.sleep(0.8); continue
        texts = [m["text"] for m in msgs]
        for t in texts: history.append({"who": "editor", "text": t, "brain": brain, "t": time.time()})
        log(f"mesej ({brain}): {texts[-1][:120]!r}")
        t0 = time.time()
        try:
            reply = answer(texts, brain, sessions, history[:-len(texts)], last_brain)
        except Exception as e:
            reply = f"Maaf, otak {LABEL.get(brain, brain)} ada masalah: {str(e)[:200]}"
            log(f"ralat: {e}")
        last_brain = brain; settings["last_brain"] = brain
        history.append({"who": "adzim", "text": reply, "brain": brain, "t": time.time()})
        history = history[-200:]
        write_json(DIR / "sessions.json", sessions); write_json(DIR / "history.json", history); write_json(DIR / "settings.json", settings)
        try: call("adzim.reply", {"text": reply})
        except Exception as e: log(f"jawapan tak sampai: {e}")
        log(f"jawab dalam {time.time() - t0:.0f} s")


if __name__ == "__main__":
    try: main()
    except KeyboardInterrupt: sys.exit(0)
