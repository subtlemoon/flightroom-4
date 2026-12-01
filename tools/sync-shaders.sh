#!/bin/sh
# Copies 3.x's generated shaders (Flightroom's src/develop/gpu/wgsl.gen.js) into
# the engine. Run after shaders change in 3.x, then re-run the parity test.
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
src=${FLIGHTROOM:-$here/../Flightroom}
cp "$src/src/develop/gpu/wgsl.gen.js" "$here/crates/flightroom-engine/shaders/wgsl.gen.js"
echo "shaders copied from $src"
