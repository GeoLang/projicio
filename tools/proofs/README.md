# Proofs

Each script compares projicio with PROJ 9.9.0 over the whole registry, or with GDAL where GDAL is the reference, and ends with `PROOF PASS` or `PROOF FAIL`. A case listed in [`deliberate_differences.tsv`](../proj-agreement/deliberate_differences.tsv), where projicio gives the right answer and PROJ does not, counts as passing.

They need:

- PROJ 9.9.0 installed under one prefix, with `projinfo`, `cs2cs` and `cct` in `bin` and `proj.db` in `share/proj`
- the proj-data grids, for example `/usr/share/proj`
- [proj-datumgrid-1.8](https://download.osgeo.org/proj/proj-datumgrid-1.8.zip), unpacked
- for `wkt1-with-axes`, `cf-grid-mapping`, `geokeys` and `auto-identify`: GDAL 3.12 or later with its Python bindings, linked against `libproj.so.25`, and `gdal_translate`, `ncdump` and `ncgen`

Build the examples and the CLI, then run every proof:

```bash
cargo build --release --examples -p projicio-core
cargo build --release -p projicio-cli
tools/proofs/run.sh target/release /path/to/proj-9.9.0 /usr/share/proj /path/to/proj-datumgrid-1.8 /tmp/proofs
```

Each proof prints one line, and its full output goes to `<log directory>/<proof>.log`.
