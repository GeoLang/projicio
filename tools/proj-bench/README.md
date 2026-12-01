# proj-bench

Times projicio against the system PROJ on the same 250,000 points per pair, in one process. Needs libproj and its headers, PROJ 9.8.1 for comparable numbers, and the grids in the directory passed as the first argument. Run it on a quiet machine, pinned to one core.

```sh
cargo build --release --manifest-path tools/proj-bench/Cargo.toml
env -u PROJ_DATA taskset -c 4 tools/proj-bench/target/release/proj-bench /usr/share/proj
```

A second argument, `helmert`, `grid`, `projected` or `wkt`, runs one pair.

Columns: the first `Transform::new` and `proj_create_crs_to_crs` of the pair, the median of 20 more, the median of 5 batch runs in ns per point, and the largest difference between the two outputs in the target CRS's unit. projicio's first build in the process includes loading the EPSG registry. PROJ's builds include `proj_normalize_for_visualization`, so both take longitude or easting first.

For a profile, build with `--config 'profile.release.debug="line-tables-only"'` and run under `perf record -e cycles:u`, which works at `perf_event_paranoid` 2. `perf record -g` fails at 2.

## wasm

`wasm/` times the same pairs in headless Chromium through projicio-wasm's `transform_coordinates`, and writes a `.cpuprofile` per pair that opens in Chrome DevTools' performance panel. It needs a Playwright package with its Chromium installed, for example the one in viewtopia's `node_modules`. From the projicio root:

```sh
wasm-pack build crates/projicio-wasm --target web --release --out-dir $PWD/tools/proj-bench/wasm/pkg
taskset -c 4-7 node tools/proj-bench/wasm/run.mjs <playwright package dir> tools/proj-bench/wasm/pkg /usr/share/proj <profile dir>
```

`transform_coordinates` builds the `Transform` on every call, so ns/pt has one repeat build taken off.

wasm-pack strips the name section, so that profile shows only `wasm-function[N]`. For function names, build without wasm-opt and pass `tools/proj-bench/wasm/pkg-named` instead. wasm-bindgen has to be the version in Cargo.lock, and wasm-pack keeps one under `~/.cache/.wasm-pack`.

```sh
CARGO_TARGET_DIR=target/wasm-named CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build -p projicio-wasm --target wasm32-unknown-unknown --release
wasm-bindgen --target web --keep-debug --out-dir tools/proj-bench/wasm/pkg-named target/wasm-named/wasm32-unknown-unknown/release/projicio_wasm.wasm
```
