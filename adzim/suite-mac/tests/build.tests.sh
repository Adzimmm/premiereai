#!/bin/bash
# build-suite-mac.sh with stand-ins for the Mac's tools, in a made-up repo: bash adzim/suite-mac/tests/build.tests.sh
# It sees that the right things are made in the right order and that a failure stops it. What the real tools make of it can
# only be seen on a Mac (README.md, the checklist).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; REAL="$(cd "$HERE/../../.." && pwd)"
TOP="$(mktemp -d)"; trap 'rm -rf "$TOP"' EXIT
R="$TOP/filmcraft-adzim"; BIN="$TOP/bin"; LOG="$TOP/log"; PY="$(command -v python3 || command -v python)"
python3 -c '' 2>/dev/null || PY="$(command -v python)"
mkdir -p "$BIN" "$R/adzim/installer" "$R/apps/aiclient-hub/art" "$TOP/home"
cp -R "$REAL/adzim/suite-mac" "$R/adzim/"; cp "$REAL/adzim/installer/mac-common.sh" "$R/adzim/installer/"
cp "$REAL/NOTICE" "$REAL/LICENSE-MIT" "$REAL/LICENSE-APACHE" "$R/"
cp "$REAL/apps/aiclient-hub/Cargo.toml" "$R/apps/aiclient-hub/"; cp "$REAL/apps/aiclient-hub/art/robot.png" "$R/apps/aiclient-hub/art/"
printf '/dist\n/apps/aiclient-hub/target\n' > "$R/.gitignore"
git -C "$R" init -q; git -C "$R" add -A 2>/dev/null
commit() { git -C "$R" -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -q --allow-empty -m x; }
commit

fake() { { echo '#!/bin/bash'; echo "echo \"\$(basename \"\$0\") \$*\" >> \"$LOG\""; cat; } > "$BIN/$1"; chmod +x "$BIN/$1"; }
fake uname <<<'echo Darwin'
fake rustup <<<':'
fake cargo <<<'while [ $# -gt 0 ]; do case "$1" in --target) T=$2;; --target-dir) D=$2;; esac; shift; done; mkdir -p "$D/$T/release"; echo "program for $T ${LEAK:-}" > "$D/$T/release/aiclient-hub"'
fake lipo <<<'[ "$1" = -create ] && cat "$4" "$5" > "$3" || echo "arm64"'
fake sips <<<'cp "$7" "$9"'
fake iconutil <<<'cp "$3/icon_16x16.png" "$5"'
fake plutil <<<'grep -q "</plist>" "$2"'
fake codesign <<<'if [ "$1" = --verify ]; then [ -z "${BAD:-}" ]; else for last; do :; done; [ -e "$last" ]; fi'
fake ditto <<<'echo zip > "${@: -1}"'
fake ln <<<'echo link > "$3"'
fake xcrun <<<'[ "$1" = stapler ] || echo "status: ${NOTARY:-Accepted}"'
fake hdiutil <<<'case "$1" in create) for last; do :; done; tar -cf "$last" -C "$5" .;; attach) tar -xf "$2" -C "$6";; esac'
printf '#!/bin/bash\nexec "%s" "$@"\n' "$PY" > "$BIN/python3"; chmod +x "$BIN/python3"

run() { : > "$LOG"; PATH="$BIN:$PATH" HOME="$TOP/home" bash "$R/adzim/suite-mac/build-suite-mac.sh" "$@" > "$TOP/said" 2>&1; }
fail() { echo "FAILED: $1"; cat "$TOP/said"; exit 1; }
V="$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$R/apps/aiclient-hub/Cargo.toml" | head -1)"
D="$R/dist/suite-mac/AI-Suite-$V-mac"
field() { "$PY" -c 'import json, sys; print(json.load(open(sys.argv[1], encoding="utf-8"))[sys.argv[2]])' "$1" "$2"; }

run || fail "an ad hoc build"
[ "$(field "$D.json" version) $(field "$D.json" arch) $(field "$D.json" dirty)" = "$V arm64 []" ] || fail "its entry"
[ "$(field "$D.json" commit)" = "$(git -C "$R" rev-parse HEAD)" ] || fail "its commit"
tar -xf "$D.dmg" -C "$TOP/home" && A="$TOP/home/AI Suite.app/Contents"
for f in "MacOS/AI Suite" "Resources/AI Suite.icns" Resources/LICENSE-MIT Resources/NOTICE PkgInfo; do [ -s "$A/$f" ] || fail "no $f in the app"; done
[ "$(field "$A/Resources/adzim/build.json" app_name)" = "AI Suite" ] || fail "build.json"
"$PY" - "$A/Info.plist" "$V" <<'P' || fail "Info.plist"
import plistlib, sys
p = plistlib.load(open(sys.argv[1], "rb"))
assert p["CFBundleShortVersionString"] == sys.argv[2] and p["NSHighResolutionCapable"] is True and p["CFBundleExecutable"] == p["CFBundleName"] == "AI Suite"
P
ls "$TOP/home" | grep -q "first time" || fail "no text for the first start"
grep -q "codesign --force --sign - " "$LOG" || fail "not signed ad hoc"
[ ! -e "$R/apps/aiclient-hub/target/suite-mac" ] || fail "it left its work"

run --skip-build || fail "the last build again"
! grep -q "^cargo" "$LOG" || fail "--skip-build compiled"
commit; ! run --skip-build || fail "a build of another commit was used"
run --universal || fail "a universal build"
[ "$(field "$D-universal.json" arch)" = universal ] && grep -q "x86_64-apple-darwin" "$LOG" || fail "universal is not both"

export MACOS_SIGN_IDENTITY="Developer ID Application: Test (TEAM)"
MACOS_NOTARY_PROFILE=p run || fail "a notarised build"
grep -q -- "--options runtime --timestamp" "$LOG" && [ "$(grep -c "notarytool submit" "$LOG")" = 2 ] && [ "$(grep -c "stapler staple" "$LOG")" = 2 ] || fail "the app and the disk image are not both notarised"
! NOTARY=Invalid MACOS_NOTARY_PROFILE=p run || fail "Apple's no was not heard"
unset MACOS_SIGN_IDENTITY
! MACOS_NOTARY_PROFILE=p run || fail "a notary profile without an identity"
! BAD=1 run || fail "a bad signature"
! LEAK="$TOP/home/secret.rs" run || fail "a path of this Mac in the program"
[ ! -e "$D.json" ] || fail "a failed build left an entry"
echo x >> "$R/apps/aiclient-hub/Cargo.toml"; run || fail "a build with changes"
[ "$(field "$D.json" dirty)" != "[]" ] || fail "changes that are not committed are not told"
echo "build-suite-mac.sh: all right"
