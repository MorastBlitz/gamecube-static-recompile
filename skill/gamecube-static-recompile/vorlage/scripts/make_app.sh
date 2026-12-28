#!/bin/sh
# Erzeugt "@NAME@.app" (Spielekategorie + Game-Mode-Flag, damit macOS den Spielmodus anbieten kann).
# Der Spielmodus wird von macOS nur im Vollbild aktiv: grünen Fensterknopf drücken (oder Ctrl+Cmd+F).
set -e
cd "$(dirname "$0")/.."
ROOT="$(pwd)"
DEST="$ROOT/@NAME@.app"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
APP="$TMP/@NAME@.app"   # lokal bauen und signieren: auf Netzlaufwerken scheitert codesign gelegentlich
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp launcher/build/@SLUG@ "$APP/Contents/MacOS/@SLUG@"
[ -f icon/AppIcon.icns ] && cp icon/AppIcon.icns "$APP/Contents/Resources/"   # eigenes Symbol, falls vorhanden (iconutil -c icns)
[ -d cover ] && cp cover/*.png "$APP/Contents/Resources/"   # Spielhülle für das F1-Menü, liegt nicht im Repo
for f in startup/*.mp4; do [ -f "$f" ] && cp "$f" "$APP/Contents/Resources/startup.mp4" && break; done   # Startanimation, liegt nicht im Repo
cat > "$APP/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>@NAME@</string>
  <key>CFBundleDisplayName</key><string>@NAME@</string>
  <key>CFBundleIdentifier</key><string>local.@SLUG@.recomp</string>
  <key>CFBundleExecutable</key><string>@SLUG@</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleShortVersionString</key><string>0.1</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.games</string>
  <key>LSSupportsGameMode</key><true/>
  <key>GCSupportsGameMode</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict></plist>
PL
codesign --force --sign - "$APP"
rm -rf "$DEST"
cp -R "$APP" "$DEST"
codesign --verify "$DEST"
echo "Fertig: $DEST  (Start: open \"$DEST\")"
