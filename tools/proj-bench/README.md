# proj-bench

Times projicio against the system PROJ on the same 250,000 points per pair, in one process. Needs libproj and its headers, PROJ 9.8.1 for comparable numbers, and the grids in the directory passed as the first argument. Run it on a quiet machine, pinned to one core.

```sh
cargo build --release --manifest-path tools/proj-bench/Cargo.toml
env -u PROJ_DATA taskset -c 4 tools/proj-bench/target/release/proj-bench /usr/share/proj
```

A second argument, `helmert`, `grid`, `projected` or `wkt`, runs one pair.

Columns: the first `Transform::new` and `proj_create_crs_to_crs` of the pair, the median of 20 more, the median of 5 batch runs in ns per point, and the largest difference between the two outputs in the target CRS's unit. projicio's first build in the process includes loading the EPSG registry. PROJ's builds include `proj_normalize_for_visualization`, so both take longitude or easting first.

For a profile, build with `--config 'profile.release.debug="line-tables-only"'` and run under `perf record -e cycles:u`, which works at `perf_event_paranoid` 2. `perf record -g` fails at 2.
