#!/bin/zsh
# Build PremiereAI.app (VideoKraf + Adzim in one app you can find in Spotlight and Launchpad) and install it.
#   adzim/make_app.sh [--skip-build] [--dest /Applications] [--arch arm64|universal] [--stage DIR]
# --stage only leaves the finished app in DIR, for other Macs (adzim/installer/build-mac.sh): nothing is installed here.
# The app holds its own copy of Adzim's brain, so rerun this after changing the code. Signed ad hoc, for this Mac only, unless MACOS_SIGN_IDENTITY is set.
set -e
ROOT=${0:A:h:h}
SKIP=build; DEST=/Applications; ARCH=""; STAGE=""
while (( $# )); do
  case $1 in --skip-build) SKIP=skip;; --dest) DEST=$2; shift;; --arch) ARCH=$2; shift;; --stage) STAGE=$2; shift;; *) echo "unknown argument: $1"; exit 2;; esac; shift
done
cd "$ROOT"
. "$ROOT/adzim/installer/mac-common.sh"
mac_check_brain adzim_otak.py
mac_build_flags "$ROOT"
mac_build "$ARCH" "-p filmcraft -p filmcraft-cli" filmcraft filmcraft-cli $SKIP
VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)   # the workspace version
NAME=PremiereAI; BUNDLE_ID=my.adzim.videokraf
WORK=target/videokraf-app; APP="$WORK/$NAME.app"
rm -rf $WORK; mkdir -p $APP/Contents/{MacOS,Resources/adzim}

cp "$MAC_BIN"/filmcraft $APP/Contents/MacOS/videokraf-engine
cp adzim/app-launcher.zsh "$APP/Contents/MacOS/$NAME"
chmod 755 "$APP/Contents/MacOS/$NAME"
cp adzim/brand/PremiereAI.icns "$APP/Contents/Resources/$NAME.icns"   # CFBundleIconFile is the name
cp NOTICE LICENSE-MIT LICENSE-APACHE $APP/Contents/Resources/
cp adzim/{whisper_worker.py,studio_mcp.py,mcp_videokraf.py,cutout.swift,vision_matte.swift,ADZIM.md,STUDIO.md,mcp-videokraf.sh} "$MAC_BIN"/filmcraft-cli $APP/Contents/Resources/adzim/
mac_copy_brain $APP/Contents/Resources/adzim   # shared by all the apps (adzim-agent, beside this repo)
# release notes: every PremiereAI commit since the fork began (newest first), one build version per day of
# development (1.0 the first day), shown in the header's "What's new"
FIRST=$(git log --format=%H --grep='^VideoKraf: rebrand the fork' | tail -1)
python3 adzim/release_notes.py > $WORK/release-notes.json
PAI_VERSION=$(python3 -c 'import json,sys; r=json.load(open(sys.argv[1])); print(r[0]["version"] if r else "1.0")' $WORK/release-notes.json)
cp $WORK/release-notes.json $APP/Contents/Resources/adzim/
# this build, for the version in Adzim's menu and its auto-update (adzim/update.sh)
cat > $APP/Contents/Resources/adzim/build.json <<JSON
{"version": "$VERSION", "pai_version": "$PAI_VERSION", "commit": "$(git rev-parse HEAD)", "branch": "$(git rev-parse --abbrev-ref HEAD)", "repo": "$(mac_repo_field "$ROOT" "$STAGE")", "built": "$(date -u +%Y-%m-%dT%H:%M:%SZ)", "app_name": "$NAME", "port": 9877, "engine": "videokraf-engine"}
JSON
# the three.js studio (motion graphics); its node_modules are installed on first use in the data folder
mkdir -p $APP/Contents/Resources/adzim/three
cp adzim/three/{package.json,page.html,lib.js,render.mjs} $APP/Contents/Resources/adzim/three/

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
mac_sign $APP/Contents/Resources/adzim/filmcraft-cli
mac_build_menubar $APP/Contents/MacOS "$ARCH"
mac_sign $APP/Contents/MacOS/agent-menubar
mac_sign --entitlements packaging/macos/entitlements.plist $APP/Contents/MacOS/videokraf-engine
mac_sign --entitlements packaging/macos/entitlements.plist $APP
codesign --verify --strict $APP
if [[ -n $STAGE ]]; then
  mkdir -p "$STAGE"; rm -rf "$STAGE/PremiereAI.app"; ditto "$APP" "$STAGE/PremiereAI.app"
  echo "Made $STAGE/PremiereAI.app ($VERSION)"; exit 0
fi

rm -rf "$DEST/$NAME.app"
ditto "$APP" "$DEST/$NAME.app"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$DEST/$NAME.app"
mdimport "$DEST/$NAME.app" 2>/dev/null || true
echo "Installed $DEST/$NAME.app ($VERSION)"
# the app was renamed from VideoKraf: the old one goes to the Trash (its settings and chats stay, in the same data folder)
if [[ -d "$DEST/VideoKraf.app" ]] && pgrep -f "$DEST/VideoKraf.app/" >/dev/null; then
  echo "The old $DEST/VideoKraf.app is still open: close it, then move it to the Trash"
elif [[ -d "$DEST/VideoKraf.app" ]]; then
  osascript -e "tell application \"Finder\" to delete POSIX file \"$DEST/VideoKraf.app\"" >/dev/null 2>&1 || mv "$DEST/VideoKraf.app" ~/.Trash/
  echo "Moved the old $DEST/VideoKraf.app (old name) to the Trash"
fi
