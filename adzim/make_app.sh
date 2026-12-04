#!/bin/zsh
# Build PremiereAI.app (VideoKraf + Adzim in one app you can find in Spotlight and Launchpad) and install it.
#   adzim/make_app.sh [--skip-build] [--dest /Applications]
# The app holds its own copy of Adzim's brain, so rerun this after changing the code. Signed ad hoc: for this Mac only.
set -e
ROOT=${0:A:h:h}
SKIP=0; DEST=/Applications
while (( $# )); do
  case $1 in --skip-build) SKIP=1;; --dest) DEST=$2; shift;; *) echo "unknown argument: $1"; exit 2;; esac; shift
done
cd "$ROOT"
(( SKIP )) || cargo build --release -p filmcraft -p filmcraft-cli
VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)   # the workspace version
WORK=target/videokraf-app; APP=$WORK/PremiereAI.app
rm -rf $WORK; mkdir -p $APP/Contents/{MacOS,Resources/adzim}

cp target/release/filmcraft $APP/Contents/MacOS/videokraf-engine
cp adzim/app-launcher.zsh $APP/Contents/MacOS/PremiereAI
chmod 755 $APP/Contents/MacOS/PremiereAI
cp adzim/brand/PremiereAI.icns $APP/Contents/Resources/PremiereAI.icns
cp NOTICE LICENSE-MIT LICENSE-APACHE $APP/Contents/Resources/
cp adzim/{adzim_otak.py,whisper_worker.py,studio_mcp.py,cutout.swift,vision_matte.swift,ADZIM.md,STUDIO.md,mcp-videokraf.sh} target/release/filmcraft-cli $APP/Contents/Resources/adzim/
cp -R adzim/styles $APP/Contents/Resources/adzim/
# release notes: every PremiereAI commit since the fork began (newest first), one build version per day of
# development (1.0 the first day), shown in the header's "What's new"
FIRST=$(git log --format=%H --grep='^VideoKraf: rebrand the fork' | tail -1)
git log --first-parent --format='%H%x1f%cI%x1f%s%x1f%b%x1e' ${FIRST:+$FIRST^..}HEAD | python3 -c '
import json, sys
notes = []
for rec in sys.stdin.read().split("\x1e"):
    f = rec.strip("\n").split("\x1f")
    if len(f) < 4: continue
    body = "\n".join(l for l in f[3].strip().splitlines() if not l.startswith("Co-Authored-By"))
    subj = f[2]
    if subj.startswith("Merge"):   # the FilmCraft changes brought in, one line
        subj, body = "FilmCraft update: the latest fixes and features from upstream FilmCraft", ""
    notes.append({"commit": f[0], "date": f[1], "subject": subj, "body": body.strip()})
days = sorted({n["date"][:10] for n in notes})
rel = [{"version": f"1.{i}", "date": d, "notes": [n for n in notes if n["date"][:10] == d]} for i, d in enumerate(days)]
print(json.dumps(rel[::-1], ensure_ascii=False))
' > $WORK/release-notes.json
PAI_VERSION=$(python3 -c 'import json,sys; r=json.load(open(sys.argv[1])); print(r[0]["version"] if r else "1.0")' $WORK/release-notes.json)
cp $WORK/release-notes.json $APP/Contents/Resources/adzim/
# this build, for the version in Adzim's menu and its auto-update (adzim/update.sh)
cat > $APP/Contents/Resources/adzim/build.json <<JSON
{"version": "$VERSION", "pai_version": "$PAI_VERSION", "commit": "$(git rev-parse HEAD)", "branch": "$(git rev-parse --abbrev-ref HEAD)", "repo": "$ROOT", "built": "$(date -u +%Y-%m-%dT%H:%M:%SZ)"}
JSON
# the overlay template (Remotion); its node_modules are installed on first use in VideoKraf's data folder
mkdir -p $APP/Contents/Resources/adzim/overlay/src
cp adzim/overlay/package.json $APP/Contents/Resources/adzim/overlay/
cp adzim/overlay/src/{index.ts,lib.tsx,Root.tsx} $APP/Contents/Resources/adzim/overlay/src/

# FilmCraft's Info.plist, as VideoKraf. The project file type stays FilmCraft's, imported rather than exported, so
# FilmCraft.app keeps owning it if it is installed too.
sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/${VERSION%%-*}/g" -e "s/@BUILD_SHA@/$(git rev-parse HEAD)/g" \
    -e 's|<string>ai.storyteller.filmcraft</string>|<string>my.adzim.videokraf</string>|' \
    -e 's|<string>FilmCraft</string>|<string>PremiereAI</string>|g' \
    -e 's|FilmCraft uses the microphone|PremiereAI uses the microphone|' \
    -e 's|Copyright © the FilmCraft authors.|PremiereAI (AdzimKraf), built on FilmCraft © the FilmCraft authors.|' \
    -e 's|UTExportedTypeDeclarations|UTImportedTypeDeclarations|' \
    packaging/macos/Info.plist.in > $APP/Contents/Info.plist
plutil -lint $APP/Contents/Info.plist >/dev/null
printf 'APPL????' > $APP/Contents/PkgInfo
codesign --force --sign - $APP/Contents/MacOS/videokraf-engine $APP/Contents/Resources/adzim/filmcraft-cli
codesign --force --sign - $APP
codesign --verify --strict $APP

rm -rf "$DEST/PremiereAI.app"
ditto $APP "$DEST/PremiereAI.app"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$DEST/PremiereAI.app"
mdimport "$DEST/PremiereAI.app" 2>/dev/null || true
echo "Installed $DEST/PremiereAI.app ($VERSION)"
# the app was renamed from VideoKraf: the old one goes to the Trash (its settings and chats stay, in the same data folder)
if [[ -d "$DEST/VideoKraf.app" ]] && pgrep -f "$DEST/VideoKraf.app/" >/dev/null; then
  echo "The old $DEST/VideoKraf.app is still open: close it, then move it to the Trash"
elif [[ -d "$DEST/VideoKraf.app" ]]; then
  osascript -e "tell application \"Finder\" to delete POSIX file \"$DEST/VideoKraf.app\"" >/dev/null 2>&1 || mv "$DEST/VideoKraf.app" ~/.Trash/
  echo "Moved the old $DEST/VideoKraf.app (old name) to the Trash"
fi
