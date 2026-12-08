#!/bin/zsh
# AiClient Monitor: the owner's Mac app that watches every AiClient computer (apps/aiclient-monitor).
# Builds it and installs /Applications/AiClient Monitor.app.   zsh adzim/make_monitor.sh
set -e
cd "${0:A:h}/.."
cargo build --release -p aiclient-monitor
APP="/Applications/AiClient Monitor.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/aiclient-monitor "$APP/Contents/MacOS/AiClient Monitor"
cp adzim/brand/AiClient-Monitor.icns "$APP/Contents/Resources/AiClient Monitor.icns"
VERSION=$(date +%Y.%m.%d)
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>AiClient Monitor</string>
  <key>CFBundleDisplayName</key><string>AiClient Monitor</string>
  <key>CFBundleIdentifier</key><string>com.adzimkraf.aiclient-monitor</string>
  <key>CFBundleExecutable</key><string>AiClient Monitor</string>
  <key>CFBundleIconFile</key><string>AiClient Monitor</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --deep -s - "$APP" 2>/dev/null
echo "Installed $APP"
