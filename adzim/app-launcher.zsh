#!/bin/zsh
# PremiereAI.app's main executable: starts Adzim's brain beside VideoKraf, then becomes VideoKraf (exec, so the Dock,
# the menu bar and "Quit" all belong to this app). Installed by adzim/make_app.sh as Contents/MacOS/VideoKraf.
# A fresh control token per start, kept only in a private file (mode 600) that the brain and its MCP server read.
CONTENTS=${0:A:h:h}
RES="$CONTENTS/Resources/adzim"
DIR="${ADZIM_DIR:-$HOME/Library/Application Support/VideoKraf/adzim}"
PORT=${VIDEOKRAF_PORT:-9877}
NAME="PremiereAI"
export ADZIM_DIR="$DIR"

# Apps opened from Finder or Spotlight get a bare PATH: add the places claude, codex, uv and python3 live
path=($HOME/.local/bin /opt/homebrew/bin /usr/local/bin $HOME/.npm-global/bin $HOME/.bun/bin $path)
export PATH

# Restart after an update (the Adzim panel opens a new VideoKraf with `--videokraf-after <pid>`): wait, up to two minutes
# (a save prompt), for the old one to quit
if [[ $1 == --videokraf-after ]]; then
  OLD=$2; shift 2
  for i in {1..240}; do kill -0 $OLD 2>/dev/null || break; sleep 0.5; done
  sleep 1
fi

mkdir -p "$DIR"; chmod 700 "$DIR"
if nc -z 127.0.0.1 $PORT 2>/dev/null; then
  osascript -e "display alert \"$NAME is already open\" message \"Port $PORT is in use. Close the other $NAME first.\"" >/dev/null 2>&1
  exit 1
fi
# Adzim's chat is kept per project (DIR/projects): the brain loads the open project's when it starts
print -r -- $PORT > "$DIR/port"
TOK=$(openssl rand -hex 32)
( umask 077; print -r -- $TOK > "$DIR/token" )

# this app's own brain left from before (its pid file: another PremiereAI's brain is not touched)
if [[ -s "$DIR/brain.pid" ]]; then
  BPID=$(<"$DIR/brain.pid")
  # started by agent_boot.py; adzim_otak.py itself in builds before that
  [[ $BPID == <-> ]] && ps -p $BPID -o command= 2>/dev/null | grep -qE '(agent_boot|adzim_otak)\.py' && kill $BPID 2>/dev/null
fi
[ -s "$DIR/otak.log" ] && mv -f "$DIR/otak.log" "$DIR/otak.prev.log"
rm -f "$DIR"/{login,login_cancel,logout,login.json}   # the brain checks the login again when it starts
( sleep 3; exec python3 -I "$RES/agent_boot.py" adzim_otak ) > "$DIR/otak.log" 2>&1 &!
print -r -- $! > "$DIR/brain.pid"

export FILMCRAFT_CONTROL_TOKEN=$TOK
unset TOK
exec "$CONTENTS/MacOS/videokraf-engine" --control $PORT "$@" 2>> "$DIR/app.log"
