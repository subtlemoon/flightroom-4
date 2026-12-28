#!/bin/bash
# Opens the built Mac app for real and checks that its window draws:
#   mac-check.sh <out folder of mac-bundle.sh>
set -euo pipefail
app="$1/Flightroom 4.0.app"
export FR4_HOME; FR4_HOME=$(mktemp -d)
said="$FR4_HOME/said"
# FR4_CHILD_GPU makes it say "ready" after its first frames, as for the Windows watcher.
FR4_CHILD_GPU=metal "$app/Contents/MacOS/flightroom4" > "$said" 2> "$said.err" &
pid=$!
for _ in $(seq 60); do
  if grep -q ready "$said"; then
    sleep 3
    kill -0 $pid || { echo "It closed by itself"; cat "$said.err"; exit 1; }
    echo "The window opened and drew"
    cat "$said.err"
    kill $pid
    exit 0
  fi
  kill -0 $pid 2>/dev/null || break
  sleep 1
done
echo "The window never drew"; cat "$said.err" "$FR4_HOME"/logs/* 2>/dev/null
exit 1
