#!/usr/bin/env python3
"""The VideoKraf MCP server for Adzim's brain on Windows: mcp-videokraf.sh's twin (no bash there). Runs the CLI bridged
to the running app, with the control token read here from the private file, so it never appears on a command line or
in the brain's settings. Stdin and stdout pass straight through (MCP over stdio).

  python -I mcp_videokraf.py        (codex starts it; ADZIM_DIR says where port and token are)"""
import os, subprocess, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
DIR = Path(os.environ.get("ADZIM_DIR") or Path.home() / "Library/Application Support/VideoKraf/adzim")


def main():
    exe = ".exe" if os.name == "nt" else ""
    cli = Path(os.environ.get("VIDEOKRAF_CLI") or HERE / f"filmcraft-cli{exe}")
    if not cli.exists(): cli = HERE.parent / "target/release" / f"filmcraft-cli{exe}"   # the source tree
    try: port = (DIR / "port").read_text().strip()
    except OSError: port = "9877"
    env = {**os.environ, "FILMCRAFT_CONTROL_TOKEN": (DIR / "token").read_text().strip()}
    sys.exit(subprocess.call([str(cli), "mcp", "--bridge", f"127.0.0.1:{port}"], env=env))


if __name__ == "__main__":
    main()
