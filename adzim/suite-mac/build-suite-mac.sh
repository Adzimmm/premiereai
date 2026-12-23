#!/bin/bash
# Make AI Suite for the Mac (the window that installs, opens and updates the apps): AI Suite.app, in a disk image to open
# and drag into Applications, and beside it a .json with its entry for suite-mac.json (publish-mac.sh reads it). Run it on
# a Mac. It installs and publishes nothing.
#   bash adzim/suite-mac/build-suite-mac.sh [--skip-build] [--universal]
# --skip-build uses the last build. --universal makes one for Apple silicon and Intel (compiles everything twice);
# without it: Apple silicon only.
#
# Signing, from the environment only (never write these in a file of the repo), as in ../installer/build-mac.sh:
#   MACOS_SIGN_IDENTITY   "Developer ID Application: Name (TEAMID)". Without it: ad hoc, and the first start on another
#                         Mac has to be allowed by hand (README.md).
#   MACOS_NOTARY_PROFILE  the name of a notarytool keychain profile. With it, and an identity, Apple notarises the app
#                         and the disk image.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; ROOT="$(cd "$HERE/../.." && pwd)"; HUB="$ROOT/apps/aiclient-hub"
BUILD=build; ARCH=arm64
while [ $# -gt 0 ]; do
  case "$1" in
    --skip-build) BUILD=skip ;;
    --universal) ARCH=universal ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac; shift
done
[ "$(uname -s)" = Darwin ] || { echo "build-suite-mac.sh runs on a Mac" >&2; exit 1; }
export PATH="$PATH:$HOME/.cargo/bin"
for t in hdiutil codesign ditto plutil lipo sips iconutil python3 git cargo rustup; do
  command -v "$t" >/dev/null || { echo "$t is missing (README.md, Before you start)" >&2; exit 1; }
done
# shellcheck source=../installer/mac-common.sh
. "$ROOT/adzim/installer/mac-common.sh"
IDENTITY="${MACOS_SIGN_IDENTITY:--}"; PROFILE="${MACOS_NOTARY_PROFILE:-}"
[ -z "$PROFILE" ] || [ "$IDENTITY" != - ] || { echo "MACOS_NOTARY_PROFILE needs MACOS_SIGN_IDENTITY too" >&2; exit 1; }

NAME="AI Suite"; BUNDLE_ID=my.adzim.aisuite
VERSION="$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$HUB/Cargo.toml" | head -1)"
COMMIT="$(git -C "$ROOT" rev-parse HEAD)"; BUILT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
[ -n "$VERSION" ] || { echo "no version in $HUB/Cargo.toml" >&2; exit 1; }
OUT="$ROOT/dist/suite-mac"; WORK="$HUB/target/suite-mac"; STAGE="$WORK/$NAME"; APP="$STAGE/$NAME.app"
SUFFIX=mac; [ "$ARCH" = arm64 ] || SUFFIX="mac-$ARCH"
DMG="$OUT/AI-Suite-$VERSION-$SUFFIX.dmg"
rm -rf "$WORK"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/adzim" "$OUT"
rm -f "$DMG" "${DMG%.dmg}.json"

# which commit the programs are of, and what was not committed then (publish-mac.sh refuses such a build)
STAMP="$HUB/target/suite-mac-built"
DIRTY="$(git -C "$ROOT" status --porcelain -- apps/aiclient-hub adzim/suite-mac adzim/installer/mac-common.sh NOTICE LICENSE-MIT LICENSE-APACHE)"
if [ "$BUILD" = skip ]; then
  [ "$(head -1 "$STAMP" 2>/dev/null)" = "$COMMIT" ] || { echo "The last build is not of this commit: leave --skip-build out" >&2; exit 1; }
  DIRTY="$(printf '%s\n%s\n' "$(tail -n +2 "$STAMP")" "$DIRTY" | sed '/^$/d' | sort -u)"
else rm -f "$STAMP"; fi

# ---- the program
mac_build_flags "$ROOT"
TARGETS=aarch64-apple-darwin; [ "$ARCH" = arm64 ] || TARGETS="aarch64-apple-darwin x86_64-apple-darwin"
for t in $TARGETS; do
  if [ "$BUILD" = build ]; then
    rustup target add "$t"
    ( cd "$HUB" && cargo build --release --locked --target "$t" --target-dir "$HUB/target" )
  fi
  [ -f "$HUB/target/$t/release/aiclient-hub" ] || { echo "no build for $t: leave --skip-build out" >&2; exit 1; }
done
printf '%s\n%s\n' "$COMMIT" "$DIRTY" > "$STAMP"
if [ "$ARCH" = universal ]; then
  lipo -create -output "$APP/Contents/MacOS/$NAME" "$HUB/target/aarch64-apple-darwin/release/aiclient-hub" "$HUB/target/x86_64-apple-darwin/release/aiclient-hub"
else
  cp "$HUB/target/aarch64-apple-darwin/release/aiclient-hub" "$APP/Contents/MacOS/$NAME"
fi
chmod 755 "$APP/Contents/MacOS/$NAME"
lipo -archs "$APP/Contents/MacOS/$NAME"
# the program is a binary, which mac_check_private does not read
if LC_ALL=C grep -aqF "$HOME/" "$APP/Contents/MacOS/$NAME"; then echo "The program holds a path of your user folder. Build it again without --skip-build." >&2; exit 1; fi

# ---- the icon, from the robot (art/robot.png, drawn by our own examples/robot3d.rs)
ICONS="$WORK/robot.iconset"; mkdir -p "$ICONS"
for s in 16 32 128 256 512; do
  sips -s format png -z $s $s "$HUB/art/robot.png" --out "$ICONS/icon_${s}x${s}.png" >/dev/null
  [ $s = 512 ] || sips -s format png -z $((s * 2)) $((s * 2)) "$HUB/art/robot.png" --out "$ICONS/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONS" -o "$APP/Contents/Resources/$NAME.icns"

# ---- what it is
cp "$ROOT/LICENSE-MIT" "$ROOT/LICENSE-APACHE" "$ROOT/NOTICE" "$APP/Contents/Resources/"
printf '{"version": "%s", "commit": "%s", "built": "%s", "app_name": "%s"}\n' "$VERSION" "$COMMIT" "$BUILT" "$NAME" > "$APP/Contents/Resources/adzim/build.json"
printf 'APPL????' > "$APP/Contents/PkgInfo"
FILES="AI Suite shows your last projects here, so it looks whether they still exist. It only reads their names and dates."
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundleIconFile</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHumanReadableCopyright</key><string>AI Suite, developed by Adzim. MIT or Apache-2.0.</string>
  <key>NSDesktopFolderUsageDescription</key><string>$FILES</string>
  <key>NSDocumentsFolderUsageDescription</key><string>$FILES</string>
  <key>NSDownloadsFolderUsageDescription</key><string>$FILES</string>
  <key>NSNetworkVolumesUsageDescription</key><string>$FILES</string>
  <key>NSRemovableVolumesUsageDescription</key><string>$FILES</string>
</dict>
</plist>
PLIST
plutil -lint "$APP/Contents/Info.plist"
mac_check_private "$APP"
mac_sign "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

notarise() {   # $1: a .zip or .dmg
  echo "==> notarising ${1##*/} (some minutes)"
  xcrun notarytool submit "$1" --keychain-profile "$PROFILE" --wait --timeout 1h | tee "$WORK/notary.txt"
  # notarytool ends well even when Apple says no
  grep -q 'status: Accepted' "$WORK/notary.txt" || {
    echo "Apple did not accept it. Why: xcrun notarytool log <the id above> --keychain-profile $PROFILE" >&2; exit 1; }
}
if [ -n "$PROFILE" ]; then
  ditto -c -k --keepParent "$APP" "$WORK/notary.zip"
  notarise "$WORK/notary.zip"
  xcrun stapler staple "$APP"
fi

# ---- the disk image
ln -s /Applications "$STAGE/Applications"
if [ "$IDENTITY" = - ]; then cat > "$STAGE/Open it the first time.txt" <<TXT
1. Drag $NAME into Applications.
2. Open it. macOS says it cannot check the app: click Done (not Move to Trash).
3. Open System Settings, Privacy & Security, scroll down and click Open Anyway beside $NAME.
   (macOS 14 and older: right-click $NAME, choose Open, then Open again.)
Then click Install on the apps you want.
TXT
fi
echo "==> $DMG"
hdiutil create -volname "$NAME" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG"
if [ "$IDENTITY" != - ]; then codesign --force --sign "$IDENTITY" --timestamp "$DMG"; fi
if [ -n "$PROFILE" ]; then notarise "$DMG"; xcrun stapler staple "$DMG"; fi
hdiutil verify "$DMG"
# what a user gets: the signature must have survived the disk image
MNT="$WORK/mnt"; mkdir -p "$MNT"
hdiutil attach "$DMG" -readonly -nobrowse -mountpoint "$MNT"
OK=1; codesign --verify --deep --strict "$MNT/$NAME.app" || OK=0
hdiutil detach "$MNT"
[ "$OK" = 1 ] || { echo "The app in the disk image is not signed right" >&2; exit 1; }

# ---- its entry in the Mac's list
python3 - "$APP" "$DMG" "$ARCH" "$DIRTY" > "${DMG%.dmg}.json.part" <<'PY'
import hashlib, json, os, sys
app, dmg, arch, dirty = sys.argv[1:]
b = json.load(open(os.path.join(app, "Contents/Resources/adzim/build.json"), encoding="utf-8"))
sha = hashlib.sha256()
with open(dmg, "rb") as f:
    for part in iter(lambda: f.read(1 << 20), b""): sha.update(part)
files = [os.path.join(d, f) for d, _, fs in os.walk(app) for f in fs]
print(json.dumps({"name": b["app_name"], "kind": "suite", "version": b["version"], "commit": b["commit"], "built": b["built"],
    "file": os.path.basename(dmg), "size": os.path.getsize(dmg), "unpacked": sum(os.lstat(f).st_size for f in files),
    "sha256": sha.hexdigest(), "arch": arch, "dirty": dirty.splitlines()}, indent=2))
PY
mv "${DMG%.dmg}.json.part" "${DMG%.dmg}.json"
rm -rf "$WORK"
[ -z "$DIRTY" ] || echo "Not committed yet, so this one is only for trying out: $DIRTY"
echo "Done: $DMG (and .json, for publish-mac.sh)"
