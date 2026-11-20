#!/bin/bash
# The VideoKraf MCP server for Adzim's brain (Claude Code or Codex): the CLI bridged to the running VideoKraf. The control
# token is read here from a private file, so it never appears on a command line or in the brains' settings.
set -euo pipefail
DIR="${ADZIM_DIR:-$HOME/Library/Application Support/VideoKraf/adzim}"
HERE="$(cd "$(dirname "$0")" && pwd)"
CLI="${VIDEOKRAF_CLI:-$HERE/../target/release/filmcraft-cli}"
PORT="$(cat "$DIR/port" 2>/dev/null || echo 9877)"
FILMCRAFT_CONTROL_TOKEN="$(cat "$DIR/token")"
export FILMCRAFT_CONTROL_TOKEN
exec "$CLI" mcp --bridge "127.0.0.1:$PORT"
