use std::path::Path;

use projicio_core::iso19111::{Criterion, Crs};

#[test]
fn proj_strings_read_as_projinfo_reads_them() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/proj_string");
    let mut differing = Vec::new();
    for line in include_str!("data/proj_string/strings.tsv").lines() {
        let (name, proj_string) = line.split_once('\t').unwrap();
        let projjson = std::fs::read_to_string(fixtures.join(format!("{name}.json"))).unwrap();
        let expected = Crs::from_projjson(&projjson).unwrap();
        let read = Crs::from_proj_string(proj_string)
            .unwrap_or_else(|error| panic!("{name}: {proj_string} raised {error}"));
        if !read.is_equivalent_to(&expected, Criterion::Equivalent) {
            differing.push(name);
        }
    }
    assert!(differing.is_empty(), "differ from projinfo: {differing:?}");
}
