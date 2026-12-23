#!/bin/zsh
# VideoKraf's auto-update (the Adzim panel's "Update"): build this fork as it is now and install it over
# /Applications/VideoKraf.app, writing its progress to STATUS (one line, "<state>\t<text>": building, installing,
# done, failed). The running VideoKraf keeps working; the panel then asks the editor to restart.
#   adzim/update.sh <status file>
STATUS=${1:?status file}
ROOT=${0:A:h:h}
# a launchd job gets a bare PATH: where cargo, git and Homebrew's tools live
path=($HOME/.cargo/bin /opt/homebrew/bin /usr/local/bin $path)
export PATH
say() { print -r -- "$1	$2" > "$STATUS.tmp" && mv -f "$STATUS.tmp" "$STATUS"; }
fail() { say failed "$1"; exit 1; }
cd "$ROOT" || fail "The fork is gone: $ROOT"
[[ -z $(git diff --name-only --diff-filter=U) ]] || fail "The fork has an unfinished merge"
TOTAL=$(cat "$STATUS.total" 2>/dev/null || echo 0)
say building "Building…"
N=0
. "$ROOT/adzim/installer/mac-common.sh" || fail "adzim/installer is missing"
mac_build_flags "$ROOT"   # as make_app.sh builds, or each would compile everything again
# low priority and two jobs: an 8 GB Mac stays usable while it builds
CARGO_BUILD_JOBS=2 nice -n 10 cargo build --release -p filmcraft -p filmcraft-cli 2>&1 | while IFS= read -r line; do
  print -r -- "$line"
  if [[ $line == *Compiling* ]]; then
    (( N++ ))
    if (( TOTAL > 0 )); then say building "Building $(( N * 100 / TOTAL > 99 ? 99 : N * 100 / TOTAL ))%"; else say building "Building ($N parts)"; fi
  fi
done
(( ${pipestatus[1]} == 0 )) || fail "The build failed (see update.log in VideoKraf's adzim folder)"
(( N > TOTAL )) && print $N > "$STATUS.total"   # the most a build compiled: the % of the next one
say installing "Installing…"
"$ROOT/adzim/make_app.sh" --skip-build || fail "Could not install VideoKraf.app"
say done "$(git rev-parse --short HEAD)"
