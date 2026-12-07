#!/bin/zsh
# Build PremiereAI.app (VideoKraf + Adzim in one app you can find in Spotlight and Launchpad) and install it.
#   adzim/make_app.sh [--skip-build] [--dest /Applications] [--client]
# --client: "PremiereAI (Client)", the AiClient build given to clients (ChatGPT only, its own data folder and port,
# updates from the public release repo) — on the Mac to try it; clients get the Windows build (adzim/build-client.ps1).
# The app holds its own copy of Adzim's brain, so rerun this after changing the code. Signed ad hoc: for this Mac only.
set -e
ROOT=${0:A:h:h}
SKIP=0; DEST=/Applications; CLIENT=0
while (( $# )); do
  case $1 in --skip-build) SKIP=1;; --dest) DEST=$2; shift;; --client) CLIENT=1;; *) echo "unknown argument: $1"; exit 2;; esac; shift
done
cd "$ROOT"
(( SKIP )) || cargo build --release -p filmcraft -p filmcraft-cli
VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)   # the workspace version
NAME=PremiereAI; BUNDLE_ID=my.adzim.videokraf
(( CLIENT )) && NAME="PremiereAI (Client)" && BUNDLE_ID=my.adzim.aiclient.video
UPDATE_URL=https://raw.githubusercontent.com/Adzimmm/aiclient-releases/main/latest.json
WORK=target/videokraf-app; APP="$WORK/$NAME.app"
rm -rf $WORK; mkdir -p $APP/Contents/{MacOS,Resources/adzim}

cp target/release/filmcraft $APP/Contents/MacOS/videokraf-engine
cp adzim/app-launcher.zsh "$APP/Contents/MacOS/$NAME"
(( CLIENT )) && sed -i '' "s|^CLIENT_NAME=\"\"|CLIENT_NAME=\"$NAME\"|" "$APP/Contents/MacOS/$NAME"
chmod 755 "$APP/Contents/MacOS/$NAME"
# a client build has its own icon, with a red CLIENT ribbon (adzim/brand/make_client_icon.py), in the Dock while it runs
# too (Resources/adzim/app-icon.png, read by main.rs)
if (( CLIENT )); then
  cp adzim/brand/PremiereAI-Client.icns "$APP/Contents/Resources/$NAME.icns"   # CFBundleIconFile is the name
  cp adzim/brand/premiereai-client-512.png $APP/Contents/Resources/adzim/app-icon.png
else
  cp adzim/brand/PremiereAI.icns "$APP/Contents/Resources/$NAME.icns"
fi
cp NOTICE LICENSE-MIT LICENSE-APACHE $APP/Contents/Resources/
cp adzim/{adzim_otak.py,whisper_worker.py,studio_mcp.py,mcp_videokraf.py,claude-unlock.sha256,cutout.swift,vision_matte.swift,ADZIM.md,STUDIO.md,mcp-videokraf.sh} target/release/filmcraft-cli $APP/Contents/Resources/adzim/
cp -R adzim/styles $APP/Contents/Resources/adzim/
# release notes: every PremiereAI commit since the fork began (newest first), one build version per day of
# development (1.0 the first day), shown in the header's "What's new"
FIRST=$(git log --format=%H --grep='^VideoKraf: rebrand the fork' | tail -1)
python3 adzim/release_notes.py > $WORK/release-notes.json
PAI_VERSION=$(python3 -c 'import json,sys; r=json.load(open(sys.argv[1])); print(r[0]["version"] if r else "1.0")' $WORK/release-notes.json)
cp $WORK/release-notes.json $APP/Contents/Resources/adzim/
# this build, for the version in Adzim's menu and its auto-update (adzim/update.sh)
cat > $APP/Contents/Resources/adzim/build.json <<JSON
{"version": "$VERSION", "pai_version": "$PAI_VERSION", "commit": "$(git rev-parse HEAD)", "branch": "$(git rev-parse --abbrev-ref HEAD)", "repo": "$ROOT", "built": "$(date -u +%Y-%m-%dT%H:%M:%SZ)", "client": $( (( CLIENT )) && echo true || echo false), "app_name": "$NAME", "update_url": "$( (( CLIENT )) && echo $UPDATE_URL)"}
JSON
# the overlay template (Remotion); its node_modules are installed on first use in VideoKraf's data folder
mkdir -p $APP/Contents/Resources/adzim/overlay/src
cp adzim/overlay/package.json $APP/Contents/Resources/adzim/overlay/
cp adzim/overlay/src/{index.ts,lib.tsx,Root.tsx} $APP/Contents/Resources/adzim/overlay/src/

# FilmCraft's Info.plist, as VideoKraf. The project file type stays FilmCraft's, imported rather than exported, so
# FilmCraft.app keeps owning it if it is installed too.
sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/${VERSION%%-*}/g" -e "s/@BUILD_SHA@/$(git rev-parse HEAD)/g" \
    -e "s|<string>ai.storyteller.filmcraft</string>|<string>$BUNDLE_ID</string>|" \
    -e "s|<string>FilmCraft</string>|<string>$NAME</string>|g" \
    -e 's|FilmCraft uses the microphone|PremiereAI uses the microphone|' \
    -e 's|Copyright © the FilmCraft authors.|PremiereAI (AdzimKraf), built on FilmCraft © the FilmCraft authors.|' \
    -e 's|UTExportedTypeDeclarations|UTImportedTypeDeclarations|' \
    packaging/macos/Info.plist.in > $APP/Contents/Info.plist
plutil -lint $APP/Contents/Info.plist >/dev/null
printf 'APPL????' > $APP/Contents/PkgInfo
codesign --force --sign - $APP/Contents/MacOS/videokraf-engine $APP/Contents/Resources/adzim/filmcraft-cli
codesign --force --sign - $APP
codesign --verify --strict $APP

rm -rf "$DEST/$NAME.app"
ditto "$APP" "$DEST/$NAME.app"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$DEST/$NAME.app"
mdimport "$DEST/$NAME.app" 2>/dev/null || true
echo "Installed $DEST/$NAME.app ($VERSION)"
(( CLIENT )) && exit 0
# the app was renamed from VideoKraf: the old one goes to the Trash (its settings and chats stay, in the same data folder)
if [[ -d "$DEST/VideoKraf.app" ]] && pgrep -f "$DEST/VideoKraf.app/" >/dev/null; then
  echo "The old $DEST/VideoKraf.app is still open: close it, then move it to the Trash"
elif [[ -d "$DEST/VideoKraf.app" ]]; then
  osascript -e "tell application \"Finder\" to delete POSIX file \"$DEST/VideoKraf.app\"" >/dev/null 2>&1 || mv "$DEST/VideoKraf.app" ~/.Trash/
  echo "Moved the old $DEST/VideoKraf.app (old name) to the Trash"
fi
