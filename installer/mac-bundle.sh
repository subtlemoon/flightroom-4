#!/bin/bash
# Makes "Flightroom 4.0.app" from a release build, and what people download:
#   mac-bundle.sh <flightroom4 program> <folder with the AI runtime> <version> <out folder>
# The app carries the AI runtime (ONNX Runtime and its WebGPU plugin) inside it. It's signed "ad hoc" (no Apple
# developer account), which Apple silicon needs to run it at all.
set -euo pipefail
bin=$1 ort=$2 version=$3 out=$4
here=$(cd "$(dirname "$0")" && pwd)
app="$out/Flightroom 4.0.app"
rm -rf "$out" && mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$app/Contents/Frameworks"
cp "$bin" "$app/Contents/MacOS/flightroom4"
strip -x "$app/Contents/MacOS/flightroom4"
cp "$ort"/libonnxruntime.dylib "$ort"/libonnxruntime_providers_webgpu.dylib "$app/Contents/Frameworks/"
cp "$here/../assets/icon.icns" "$app/Contents/Resources/icon.icns"
cat > "$app/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Flightroom 4.0</string>
<key>CFBundleDisplayName</key><string>Flightroom 4.0</string>
<key>CFBundleIdentifier</key><string>com.jaewon.flightroom4</string>
<key>CFBundleExecutable</key><string>flightroom4</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${version%%-*}</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>LSApplicationCategoryType</key><string>public.app-category.photography</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSRequiresAquaSystemAppearance</key><false/>
<key>LSAppNapIsDisabled</key><true/>
<key>NSDesktopFolderUsageDescription</key><string>Flightroom reads the photos you open and saves your edits beside them.</string>
<key>NSDocumentsFolderUsageDescription</key><string>Flightroom reads the photos you open and saves your edits beside them.</string>
<key>NSDownloadsFolderUsageDescription</key><string>Flightroom reads the photos you open and saves your edits beside them.</string>
<key>NSRemovableVolumesUsageDescription</key><string>Flightroom reads the photos on cards and drives you open and saves your edits beside them.</string>
<key>NSNetworkVolumesUsageDescription</key><string>Flightroom reads the photos you open and saves your edits beside them.</string>
</dict></plist>
P
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"/Contents/Frameworks/*.dylib
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

zip="Flightroom-4.0-Mac-$version.zip"
ditto -c -k --keepParent "$app" "$out/$zip"
sha=$(shasum -a 256 "$out/$zip" | cut -d' ' -f1)
printf '{"version":"%s","file":"%s","sha256":"%s"}' "$version" "$zip" "$sha" > "$out/latest.json"

# The disk image: the app beside a link to Applications.
dmg=$(mktemp -d)
cp -R "$app" "$dmg/"
ln -s /Applications "$dmg/Applications"
hdiutil create -quiet -volname "Flightroom 4.0" -srcfolder "$dmg" -format ULFO -ov "$out/Flightroom-4.0-Mac-$version.dmg"
rm -rf "$dmg"
cp "$here/mac-install.sh" "$out/install.sh"
ls -la "$out"
