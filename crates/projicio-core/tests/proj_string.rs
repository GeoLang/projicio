use std::path::Path;

use projicio_core::iso19111::{Criterion, Crs};
use projicio_core::{Coord3d, Transform};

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

#[test]
fn operations_through_a_proj_string_extension_raise_naming_it() {
    // proj990.sh cs2cs runs the CRS's extension, +algo=evenden_snyder included, in place of its Transverse Mercator conversion
    let extension = "+proj=tmerc +algo=evenden_snyder +lat_0=0 +lon_0=9 +k=0.9996 +x_0=500000 +ellps=GRS80 +units=m";
    let result = Transform::new(extension, "+proj=longlat +ellps=GRS80")
        .and_then(|transform| transform.convert(Coord3d::new(500_000.0, 5_500_000.0, 0.0)));
    let error = result.unwrap_err();
    assert!(error.to_string().contains(extension), "{error}");
}
