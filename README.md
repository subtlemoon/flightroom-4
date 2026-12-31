# Flightroom 4.0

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

## Stage 2: Library and Culling (preview)

- `crates/flightroom-app` (`flightroom4`): the window, egui on wgpu. Library
  (every photo in the folders you add, search and filters), Culling (one photo
  big, filmstrip, stars from the keyboard) and Settings.
- Stars go where 3.x and Lightroom read them (the sidecar, or a lone JPEG's own
  XMP), so both apps see each other's ratings. 4.0 keeps its own settings,
  catalog and thumbnails in `%LOCALAPPDATA%\com.jaewon.flightroom4` (the
  catalog starts as a copy of 3.x's).
- Pictures of the window without a screen:
  `FR4_HOME=<empty dir> FR4_SHOOT=<photos> FR4_SHOTS=<out> cargo test --release -p flightroom-app shots -- --ignored`
- Each push to main builds the Windows installer (`.github/workflows/build.yml`,
  Inno Setup): a per-user install next to 3.x that never updates by itself.

## Stage 3: Develop (preview)

`crates/flightroom-app/src/develop/`: the Develop tab, opened with D (or the
Develop button) from Culling and the Library, on the photos shown there.

- `engine.rs`: the stage 1 engine on its own thread and graphics device. It
  opens a RAW file (decode, camera info, as-shot white balance, settings from
  the sidecar) and draws the newest request only: the whole photo fitted from
  the overview, or the part under the screen at 100% from the full RAW.
- `panels.rs`: 3.x's right panel as a table (Basic, Tone Curve, Color Mixer,
  Color Grading, Detail, Lens, Transform, Effects, Calibration) and its sliders.
- `mod.rs`: the view, histogram, before/after (\\), undo/redo (one step per
  drag), stars, filmstrip. Edits save to the sidecar a moment after the last
  change, through `flightroom_engine::save`, which writes exactly what 3.x's
  `toXmp` writes and leaves masks, Retouch layers and denoise untouched.

Not in 4.0 Develop yet: looks (.cube), presets, copy/paste settings,
crop tool on the photo, JPEG/HEIC/PSD files, export.

## Stage 4: AI

- `crates/flightroom-ai`: 3.x's `ai.rs` without Tauri (model downloads from the
  `ai-models-1` release, checked by hash; masks; AI Denoise; its result cache)
  and `vision.rs`, SmolVLM on ONNX Runtime with the same prompt and greedy
  decoding transformers.js used. Models live in 3.x's folder when it has one, so
  they download once for both (`FR4_AI` overrides).
- `flightroom-engine/src/masks.rs`: masks drawn as 3.x draws them (gated in the
  parity test); `mood.rs`: 3.x's `mood.js` (AI grade solver) with its tests.
- App: the mask panel (M), AI masks, AI Denoise in Detail, AI grade at the top of
  the right panel, an AI card in Settings.
- Headless checks with real models: `cargo test --release -p flightroom-ai
  denoise_runs describes -- --ignored` (FR4_AI, FR4_PIC) and the app's
  `shots`, `denoise_shots`, `grade_shots` tests.

- Culling auto-rate (4.0.0-preview.4): `flightroom-core/src/autorate.rs` is
  3.x's `analyze.js`, `subject.js` and `subjects.js` (sharpness, full-size blur
  judged at a person's head, exposure, bursts, suggested stars, subject groups;
  the same JSON, checked against 3.x's own functions). `flightroom-ai/src/detect.rs`
  runs the detector 3.x uses (MediaPipe's EfficientDet-Lite2, int8, Apache-2.0),
  converted to ONNX with tf2onnx and built into the app
  (`crates/flightroom-ai/models/detector.onnx`), decoded with MediaPipe's anchors
  and per-class suppression. It needs only the AI runtime (a small download).
  Results are kept per folder in the data folder's `autorate/`.
- AI-done notifications (`src/notify.rs`): a Windows notification and a taskbar
  flash when Denoise, an AI mask, an AI grade, a download or auto-rate finishes
  while the window is in the background. Settings turns it off.
- Checks: `cargo test -p flightroom-core autorate`, and with real photos and models
  `measures_a_folder` and `autorate_shots` (FR4_SHOOT, FR4_AI) and
  `flightroom-ai finds_people` (FR4_PIC).

## Stage 5: Retouch and Photoshop files (preview)

- Engine: `compose.rs` (3.x `compose.js`), `retouch.rs` (layers, brushes,
  selections, adjustments, filters), `raster.rs` (text, shapes, placed pictures,
  a Photoshop document's own layers as `psd:<layer>`). Parity cases `7451-rt-*`
  and `export-7530-retouch`.
- App: Retouch is a Develop mode (Ctrl+E, or Retouch in the sidebar):
  `develop/retouch.rs` (tools, layers panel, masks), `develop/rtmenu.rs` (menu
  bar, filters, Layer Style).
- Pictures that aren't camera RAWs open through `Raw::picture`
  (`flightroom-core/src/raw.rs`, linear through their colour profile).
  A Photoshop file's layers are rebuilt in Retouch by `develop/psdlayers.rs`.
- Retouch documents (4.0.0-preview.5): Photoshop files in Pictures\Flightroom
  Retouch (`FR4_RETOUCH` overrides). `develop/psdsave.rs` makes them (new, a
  copy of a picture, or of a developed photo) and writes Retouch's work into
  them 2 s after the last change: `export::render_document` reads back each
  layer's own pixels and mask as it's drawn, `flightroom-core/src/psdwrite.rs`
  (3.x's) writes the file, Flightroom's own layers kept beside Photoshop's.
- Headless checks: `retouch_shots` (FR4_SHOOT) and `psd_shots` (FR4_RETOUCH,
  FR4_PICK_FILE: a Photoshop file to open).

## Stage 6: the rest, and the beta (4.0.0-beta.1)

- Export (`export_dialog.rs`, engine `export.rs`): JPEG, TIFF or PNG with Exif,
  one photo or many, on the Develop engine's thread.
- Looks (engine `looks.rs`): the built-in looks and your own `.cube` files
  (3.x's looks folder when it exists). Parity cases `7451-look-*`.
- Copy/paste settings and presets (`develop/copy.rs`, `develop/copyui.rs`); 3.x's
  presets are read once from its WebView2 storage (`flightroom-core/src/webstore.rs`).
- Gear (`gearui.rs`, core `gear.rs`, `compat.rs`): My Gear, Catalog, News,
  groups and kits with the compatibility report, same answers as 3.x for 309
  recorded kits (`tests/gear_parity.rs`). 3.x's gear, groups and kits carry over.
- Updates (`updater.rs`): 4.0 reads `latest.json` from the `flightroom-4`
  prerelease of the public Flightroom repo, downloads the installer in the
  background, checks its SHA-256 and installs it silently when the app closes
  (or with Restart now). Every build here makes `latest.json` beside the
  installer; copying both to that prerelease publishes an update. 3.x never
  reads that prerelease.
- Review: AI outlines only move while working or pointed at, so an idle window
  never redraws; Develop lets go of its photo after 2 minutes on another page.
  Check: `idle` (FR4_HOME, FR4_SHOOT) and the engine's `opens_stay_flat`.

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

## On a Mac

The same app for Macs with an Apple chip, macOS 14 or later. To install it,
paste this into Terminal:

```
curl -fsSL https://github.com/subtlemoon/flightroom-4/releases/download/mac/install.sh | sh
```

- What differs from Windows is in `crates/flightroom-app/src/native.rs`: the
  names of keys and places, trackpad gestures, notifications.
- The engine draws with Metal. AI runs on the graphics chip through ONNX
  Runtime's WebGPU plugin, which is inside the app. Each model is compared with
  the processor once per macOS version and runs there if the chip's answer is
  wrong or slower (`Ai::checked` in `crates/flightroom-ai`).
- Select Subject uses a slimmed copy of its model on a Mac: the same masks with
  2 GB of memory instead of 7 (`tools/slim-subject.py`, published by
  `.github/workflows/models.yml`). It runs on the graphics chip on Macs with
  16 GB or more, and on the processor below that.
- `.github/workflows/mac.yml` tests and builds it on every push to main.
  Starting it by hand with "publish" ticked puts it on this repo's `mac`
  prerelease, which Macs install and update from. The Windows app reads the
  `flightroom-4` prerelease of the Flightroom repo instead, so publishing one
  never touches the other.
- The app is signed without an Apple developer account, so a copy downloaded in
  a browser is blocked until it's allowed in System Settings > Privacy &
  Security. The Terminal line above avoids that.

## Astro (4.0.0-beta.17)

- Stacking and processing are done by [Siril](https://siril.org) 1.4.6, unmodified,
  as a separate hidden program (`siril-cli`). It isn't in this repo or the
  installer: the Astro tab downloads the official build once, checked by hash
  (`src/astro/setup.rs`). Siril is GPL-3.0-or-later, so never copy or link its code
  here. Cite: C. Richard et al., Journal of Open Source Software, 2024, 9(102), 7242,
  https://doi.org/10.21105/joss.07242
- `crates/flightroom-astro`: talks to Siril (`siril.rs`), stacks (`stack.rs`), opens
  photos (`open.rs`), turns the sliders into Siril commands (`steps.rs`). The nebula
  colors, the nebula brush and the star sliders are our own (`nebula.rs`, `stars.rs`).
- `.github/workflows/siril-check.yml` (by hand) tests the download and every
  Siril step on Windows and Mac, and "Colors from the stars" on a made-up star field.
- Here: `FR4_SIRIL=<siril-cli> cargo test --release -p flightroom-astro -- --include-ignored`
  and the app's `astro_shots`.
