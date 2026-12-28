#!/bin/sh
# Erzeugt "@NAME@.app" (Spielekategorie + Game-Mode-Flag, damit macOS den Spielmodus anbieten kann).
# Der Spielmodus wird von macOS nur im Vollbild aktiv: grünen Fensterknopf drücken (oder Ctrl+Cmd+F).
set -e
cd "$(dirname "$0")/.."
ROOT="$(pwd)"
APP="$ROOT/@NAME@.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp launcher/build/@SLUG@ "$APP/Contents/MacOS/@SLUG@"
[ -d cover ] && cp cover/*.png "$APP/Contents/Resources/"   # Spielhülle für das F1-Menü, liegt nicht im Repo
cat > "$APP/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>@NAME@</string>
  <key>CFBundleDisplayName</key><string>@NAME@</string>
  <key>CFBundleIdentifier</key><string>local.@SLUG@.recomp</string>
  <key>CFBundleExecutable</key><string>@SLUG@</string>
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
printf 'cwd=%s\n' "$ROOT" > "$APP/Contents/Resources/launch.cfg"
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
echo "Fertig: $APP  (Start: open \"$APP\")"
