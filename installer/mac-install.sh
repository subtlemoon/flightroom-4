#!/bin/sh
# Installs Flightroom 4.0 on an Apple silicon Mac, for this command in Terminal:
#   curl -fsSL https://github.com/subtlemoon/flightroom-4/releases/download/mac/install.sh | sh
# It downloads the app, checks it, puts it in Applications and opens it.
set -eu
main() {
  from=${FLIGHTROOM_FROM:-https://github.com/subtlemoon/flightroom-4/releases/download/mac}
  [ "$(uname -m)" = arm64 ] || { echo "Flightroom needs a Mac with an Apple chip (M1 or later)."; exit 1; }
  [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 14 ] || { echo "Flightroom needs macOS 14 or later. Update macOS in System Settings > General > Software Update, then try again."; exit 1; }
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL "$from/latest.json" -o "$tmp/latest.json"
  file=$(plutil -extract file raw -o - "$tmp/latest.json")
  sha=$(plutil -extract sha256 raw -o - "$tmp/latest.json")
  echo "Downloading $file"
  curl -fL --progress-bar "$from/$file" -o "$tmp/app.zip"
  [ "$(shasum -a 256 "$tmp/app.zip" | cut -d' ' -f1)" = "$sha" ] || { echo "The download was damaged. Please try again."; exit 1; }
  ditto -x -k "$tmp/app.zip" "$tmp/new"
  dir=/Applications
  [ -w "$dir" ] || { dir="$HOME/Applications"; mkdir -p "$dir"; }
  app="$dir/Flightroom 4.0.app"
  if pgrep -f "$app/Contents/MacOS/flightroom4" >/dev/null; then
    echo "Flightroom is open. Close it, then run this again."
    exit 1
  fi
  rm -rf "$app"
  mv "$tmp/new/Flightroom 4.0.app" "$app"
  echo "Installed in $dir. Opening Flightroom."
  [ -n "${FLIGHTROOM_NO_OPEN:-}" ] || open "$app"
}
main
