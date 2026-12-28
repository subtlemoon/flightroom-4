# Installs a downloaded Mac update: waits for Flightroom to close, swaps the
# app for the one in the zip, and opens it again if asked.
# $1 Flightroom's process, $2 the zip, $3 the app, $4 "1" to open it after, $5 the log.
log() { echo "$(date +%s)000 swap: $1" >>"$LOG"; }
LOG=$5
app=$3
n=0
while kill -0 "$1" 2>/dev/null; do
  n=$((n + 1))
  [ $n -gt 600 ] && { log "Flightroom is still open; left as it was"; exit 1; }
  sleep 0.1
done
# Beside the app, so the swap itself is only two renames.
tmp=$(mktemp -d "$(dirname "$app")/.flightroom-update.XXXXXX") || { log "no permission to write beside $app"; exit 1; }
if /usr/bin/ditto -x -k "$2" "$tmp" && new=$(ls -d "$tmp"/*.app | head -1) && /usr/bin/codesign --verify --deep "$new"; then
  if mv "$app" "$tmp/old" && mv "$new" "$app"; then
    log "installed"
    rm -f "$2"
  else
    [ -d "$app" ] || mv "$tmp/old" "$app"
    log "couldn't replace $app; left as it was"
  fi
else
  log "the downloaded app didn't check out; left as it was"
fi
# The old copy goes only once there is an app in its place.
[ -d "$app" ] && rm -rf "$tmp"
[ "$4" = 1 ] && /usr/bin/open "$app"
exit 0
