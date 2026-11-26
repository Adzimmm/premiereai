#!/bin/zsh
# Build VideoKraf.app (VideoKraf + Adzim in one app you can find in Spotlight and Launchpad) and install it.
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
WORK=target/videokraf-app; APP=$WORK/VideoKraf.app
rm -rf $WORK; mkdir -p $APP/Contents/{MacOS,Resources/adzim}

cp target/release/filmcraft $APP/Contents/MacOS/videokraf-engine
cp adzim/app-launcher.zsh $APP/Contents/MacOS/VideoKraf
chmod 755 $APP/Contents/MacOS/VideoKraf
cp assets/app-icon/filmcraft.icns $APP/Contents/Resources/VideoKraf.icns
cp NOTICE LICENSE-MIT LICENSE-APACHE $APP/Contents/Resources/
cp adzim/{adzim_otak.py,whisper_worker.py,studio_mcp.py,cutout.swift,ADZIM.md,STUDIO.md,mcp-videokraf.sh} target/release/filmcraft-cli $APP/Contents/Resources/adzim/
cp -R adzim/styles $APP/Contents/Resources/adzim/
# this build, for the version in Adzim's menu and its auto-update (adzim/update.sh)
cat > $APP/Contents/Resources/adzim/build.json <<JSON
{"version": "$VERSION", "commit": "$(git rev-parse HEAD)", "branch": "$(git rev-parse --abbrev-ref HEAD)", "repo": "$ROOT", "built": "$(date -u +%Y-%m-%dT%H:%M:%SZ)"}
JSON
# the overlay template (Remotion); its node_modules are installed on first use in VideoKraf's data folder
mkdir -p $APP/Contents/Resources/adzim/overlay/src
cp adzim/overlay/package.json $APP/Contents/Resources/adzim/overlay/
cp adzim/overlay/src/{index.ts,lib.tsx,Root.tsx} $APP/Contents/Resources/adzim/overlay/src/

# FilmCraft's Info.plist, as VideoKraf. The project file type stays FilmCraft's, imported rather than exported, so
# FilmCraft.app keeps owning it if it is installed too.
sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/${VERSION%%-*}/g" -e "s/@BUILD_SHA@/$(git rev-parse HEAD)/g" \
    -e 's|<string>ai.storyteller.filmcraft</string>|<string>my.adzim.videokraf</string>|' \
    -e 's|<string>FilmCraft</string>|<string>VideoKraf</string>|g' \
    -e 's|FilmCraft uses the microphone|VideoKraf uses the microphone|' \
    -e 's|Copyright © the FilmCraft authors.|VideoKraf (AdzimKraf), built on FilmCraft © the FilmCraft authors.|' \
    -e 's|UTExportedTypeDeclarations|UTImportedTypeDeclarations|' \
    packaging/macos/Info.plist.in > $APP/Contents/Info.plist
plutil -lint $APP/Contents/Info.plist >/dev/null
printf 'APPL????' > $APP/Contents/PkgInfo
codesign --force --sign - $APP/Contents/MacOS/videokraf-engine $APP/Contents/Resources/adzim/filmcraft-cli
codesign --force --sign - $APP
codesign --verify --strict $APP

rm -rf "$DEST/VideoKraf.app"
ditto $APP "$DEST/VideoKraf.app"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$DEST/VideoKraf.app"
mdimport "$DEST/VideoKraf.app" 2>/dev/null || true
echo "Installed $DEST/VideoKraf.app ($VERSION)"
