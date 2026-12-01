# Flightroom 4.0 (testing)

The all-Rust rebuild of Flightroom, kept apart from the 3.x app so nothing
here starts Flightroom's builds or releases. Plan:
https://claude.ai/artifact/9HFexoiF1LyAjxHsVwxjYk

## Stage 1: the engine on wgpu (done)

- `crates/flightroom-core`: RAW decoding, camera profiles, ICC, lens data and
  sidecar reading (a copy of the crate 3.x's desktop side uses).
- `crates/flightroom-engine`: Develop's pipeline on wgpu, ported from 3.x's
  renderer, running 3.x's own shaders (`shaders/wgsl.gen.js`, copied from
  Flightroom by `tools/sync-shaders.sh`).
- `fr4`, the command-line tool:
  - `fr4 export <photo> [<sidecar.xmp>] <out.jpg> [edge] [quality]` develops
    a RAW file with its sidecar's settings and exports a JPEG (edge 0 = full
    size), in full-resolution tiles as 3.x's Export does.
  - `fr4 inputs`, `fr4 region`: what 3.x's window gets for a photo.
  - `fr4 replay`, `fr4 check`: compare with 3.x's recordings.

Not in 4.0 yet: masks, looks (.cube), Retouch layers, AI Denoise, Exif in exports.

## Proving it matches 3.x

`crates/flightroom-engine/parity/record.mjs` runs 3.x's own renderer in
headless Chromium (software WebGPU) for each case in `parity/cases.json` and
records every draw, table and picture. It needs a Flightroom checkout
(`FLIGHTROOM=<path>`, default `../Flightroom`, npm packages installed) and a
data folder with `photos/` (the RAW files) and `in/<photo>/` (from
`fr4 inputs`):

```sh
cargo build --release
for p in photos/*; do target/release/fr4 inputs "$p" "data/in/$(basename "${p%.*}")"; done
node crates/flightroom-engine/parity/record.mjs data data/rec
FR4_DATA=data cargo test --release        # add FR4_SOFTWARE=1 without a graphics card
```

The test passes when 4.0 makes the same draws with the same uniforms and
tables as 3.x, and its pictures are within one 8-bit step (grain, a sine hash
each graphics chip computes its own way, is compared by its statistics).
