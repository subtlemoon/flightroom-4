# Flightroom 4.0

The all-Rust rebuild of Flightroom (egui + wgpu, no WebView). New features go here;
3.x (subtlemoon/Flightroom) gets fixes only. The two install side by side and share
sidecars, so ratings and edits must read the same in both. `README.md` maps the
crates and lists the headless checks for each area.

## Matching 3.x

4.0 should look and behave like 3.x. Port 3.x's code for a feature rather than
approximating it from memory, and use the app's own widgets (`widgets.rs`), not
stock egui ones. A Flightroom checkout beside this one is the reference.

Some differences are deliberate, because Jaewon asked for them: a click off a
placed gradient doesn't redraw it, radial masks have a rotate dot, and AI grade
understands instructions as well as moods.

## Commands

- What CI runs: `cargo test --release -p flightroom-core -p flightroom-app`
- CI does not run the engine's parity test. After touching `flightroom-engine` or
  its shaders, run it yourself (README, "Proving it matches 3.x").
- To see the window, run an ignored `*_shots` test, for example
  `FR4_HOME=<empty dir> FR4_SHOOT=<photos> FR4_SHOTS=<out> cargo test --release -p flightroom-app audit_shots -- --ignored`.
  `FR4_ONLY=cull,develop` limits `audit_shots`. In a cloud container, first
  `apt-get install mesa-vulkan-drivers` and set
  `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`.

## Finding code

Use graphify to find where something lives or what it touches:
`graphify query "<question>"`, `graphify explain "<name>"`, `graphify path "<A>" "<B>"`.
Then read the lines it names. Grep is for exact text. The graph is in `graphify-out/`
(gitignored). Run `graphify update .` to build it, or to refresh it after code
changes; it takes seconds and no tokens. If the command is missing:
`uv tool install graphifyy`.

## Releases

- A push to `main` builds the installer and a prerelease here. It reaches people only
  when that installer and its `latest.json` are copied to the `flightroom-4`
  prerelease of subtlemoon/Flightroom.
- Bump the version in `crates/flightroom-app/Cargo.toml` (and `Cargo.lock`) before
  any build that may be published. The updater compares version numbers, so a second
  build under the same number never reaches anyone.
- That prerelease must never become Flightroom's "latest" release: 3.x updates from
  "latest", and moving to 4.0 is each person's own choice.
- Put `[skip ci]` in commits that don't need a build.

## Easy to get wrong

- `crates/flightroom-engine/shaders/wgsl.gen.js` is copied from 3.x by
  `tools/sync-shaders.sh`. Change shaders in 3.x, then sync.
- An idle window must not redraw: animate only while something is working or pointed
  at. The ignored `idle` test checks it.
- Things drawn over the photo belong on a Middle layer, or the photo covers them.
