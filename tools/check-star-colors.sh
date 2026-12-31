#!/bin/bash
# "Colors from the stars" with the real Siril (FR4_SIRIL) on a made-up sky. The public star
# servers are too often down to test with, so Siril is kept off the internet and finds each
# list it asks for among the ones it has already downloaded.
set -u
sky=$(mktemp -d)
python3 tools/made-up-sky.py "$sky" || python tools/made-up-sky.py "$sky" || exit 1
export https_proxy=http://127.0.0.1:9 http_proxy=http://127.0.0.1:9 FR4_SAY=1 FR4_STARS="$sky/stars.csv"
if [[ "${RUNNER_OS:-}" == Windows ]]; then FR4_STARS="$(cygpath -w "$FR4_STARS")"; fi
bin=$1
for _ in 1 2 3 4 5 6; do
  "$bin" colors_from_the_stars --include-ignored --nocapture > "$sky/said.txt" 2>&1 && { grep "against green" "$sky/said.txt"; exit 0; }
  want=$(sed -n 's/.*Cannot create catalogue file \(.*\.csv\) (.*/\1/p' "$sky/said.txt" | head -1)
  [ -n "$want" ] || break
  echo "Siril wants $want"
  case "$want" in *cat_01_*) cp "$sky/nomad.csv" "$want" ;; *) cp "$sky/cat.csv" "$want" ;; esac
done
tail -80 "$sky/said.txt"
exit 1
