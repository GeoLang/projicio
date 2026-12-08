use std::path::Path;

use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::{Criterion, Crs, WktDialect, WktLayout};
use projicio_core::operation_factory::{CandidateOperation, CandidateOperations, proj_string_text};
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

fn converted(source: &str, target: &str, point: [f64; 3]) -> [f64; 3] {
    let converted = Transform::new(source, target)
        .and_then(|transform| transform.convert(Coord3d::new(point[0], point[1], point[2])))
        .unwrap_or_else(|error| panic!("{source} to {target}: {error}"));
    [converted.x, converted.y, converted.z]
}

fn assert_close(actual: [f64; 3], expected: [f64; 3], tolerance: f64) {
    let close = actual
        .iter()
        .zip(expected)
        .all(|(actual, expected)| (actual - expected).abs() <= tolerance);
    assert!(
        close,
        "{actual:?} is not within {tolerance} of {expected:?}"
    );
}

#[test]
fn operations_through_a_projected_proj_string_extension_run_it() {
    // proj990.sh cs2cs -d 12 prints 4.849604715365 49.578079305856 at 200000 5500000, and 4.849604715229 49.578079306339 without +algo=evenden_snyder
    let extension = "+proj=tmerc +algo=evenden_snyder +lat_0=0 +lon_0=9 +k=0.9996 +x_0=500000 +ellps=GRS80 +units=m";
    let point = converted(
        extension,
        "+proj=longlat +ellps=GRS80",
        [200_000.0, 5_500_000.0, 0.0],
    );
    assert_close(point, [4.849604715365, 49.578079305856, 0.0], 1e-12);
}

#[test]
fn operations_through_geographic_and_geocentric_proj_string_extensions_run_them() {
    // proj990.sh cs2cs -d 9 at 12 50 0 and at 1000000 2000000 3000000
    let geographic = "+proj=longlat +ellps=GRS80 +lon_0=10 +type=crs";
    let utm = converted(geographic, "EPSG:32632", [12.0, 50.0, 0.0]);
    assert_close(utm, [1430226.7801842, 5620112.89047953, 0.0], 1e-6);
    let geocentric = "+proj=geocent +ellps=GRS80 +lon_0=5 +type=crs";
    let wgs84 = converted(
        geocentric,
        "EPSG:4978",
        [1_000_000.0, 2_000_000.0, 3_000_000.0],
    );
    assert_close(wgs84, [821883.212582, 2079545.138894, 3000000.261602], 1e-6);
}

#[test]
fn the_operation_through_a_proj_string_extension_writes_projinfos_pipeline() {
    // proj990.sh projinfo -s EPSG:2263 -t "+proj=longlat +ellps=GRS80 +lon_0=10 +type=crs" -o PROJ -q --single-line
    let source = create_coordinate_reference_system(2263).unwrap();
    let target = Crs::from_proj_string("+proj=longlat +ellps=GRS80 +lon_0=10 +type=crs").unwrap();
    let operations = CandidateOperations::new(&source, &target).unwrap();
    let operations: Vec<&CandidateOperation> = operations.operations().collect();
    let [operation] = operations.as_slice() else {
        panic!("{} operations", operations.len());
    };
    assert_eq!(
        operation.name(),
        "Transformation from NAD83 / New York Long Island (ftUS) to unknown"
    );
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +inv +proj=lcc +lat_0=40.1666666666667 +lon_0=-74 +lat_1=41.0333333333333 +lat_2=40.6666666666667 +x_0=300000 +y_0=0 +ellps=GRS80 +units=us-ft +step +proj=longlat +ellps=GRS80 +lon_0=10 +step +proj=unitconvert +xy_in=rad +xy_out=deg"
    );
}

#[test]
fn wkt1_writes_the_proj_string_a_geographic_crs_keeps() {
    // proj990.sh projinfo "+proj=longlat +ellps=GRS80 +lat_ts=5 +k=2 +type=crs" -o WKT1_GDAL keeps +k, which pj_init reads, and drops +lat_ts
    let crs = Crs::from_proj_string("+proj=longlat +ellps=GRS80 +lat_ts=5 +k=2 +type=crs").unwrap();
    let wkt = crs
        .to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
        .unwrap();
    assert!(
        wkt.ends_with(r#"EXTENSION["PROJ4","+proj=longlat +ellps=GRS80 +k=2"]]"#),
        "{wkt}"
    );
}

#[test]
fn tmerc_approx_runs_evenden_snyder_and_wkt1_writes_it() {
    // echo "12 47" | proj990.sh cs2cs -d 6 EPSG:4258 "proj=tmerc approx lon_0=9 ellps=GRS80 type=crs" prints 4445792.388695 1672307.202519, and 4446081.781844 1672634.354904 without approx
    let target = "+proj=tmerc +approx +lon_0=9 +ellps=GRS80 +type=crs";
    let point = converted("EPSG:4258", target, [47.0, 12.0, 0.0]);
    assert_close(point, [4445792.388695, 1672307.202519, 0.0], 1e-6);
    // proj990.sh projinfo on the same string -o WKT1_GDAL
    let wkt = Crs::from_proj_string(target)
        .unwrap()
        .to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
        .unwrap();
    assert!(
        wkt.ends_with(r#"EXTENSION["PROJ4","+proj=tmerc +approx +lat_0=0 +lon_0=9 +k=1 +x_0=0 +y_0=0 +ellps=GRS80 +units=m +no_defs"]]"#),
        "{wkt}"
    );
}

#[test]
fn utm_approx_runs_its_extension_and_wkt1_writes_it() {
    // echo "12 47" | proj990.sh cs2cs -d 6 EPSG:4258 "proj=utm zone=32 approx ellps=GRS80 type=crs" prints 4944014.071739 1671638.279638, and 4944303.349132 1671965.301162 without approx
    let target = "+proj=utm +zone=32 +approx +ellps=GRS80 +type=crs";
    let point = converted("EPSG:4258", target, [47.0, 12.0, 0.0]);
    assert_close(point, [4944014.071739, 1671638.279638, 0.0], 1e-6);
    // proj990.sh projinfo on the same string -o WKT1_GDAL
    let wkt = Crs::from_proj_string(target)
        .unwrap()
        .to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
        .unwrap();
    assert!(
        wkt.ends_with(r#"EXTENSION["PROJ4","+proj=utm +zone=32 +approx +ellps=GRS80"]]"#),
        "{wkt}"
    );
}

#[test]
fn conversions_with_no_epsg_projection_run_their_proj_string() {
    // echo "12 47" | proj990.sh cs2cs -d 6 EPSG:4258 on each string without the leading +
    let expected = [
        (
            "+proj=robin +ellps=GRS80 +type=crs",
            [4411774.113519, 1283423.066989],
        ),
        (
            "+proj=moll +ellps=GRS80 +type=crs",
            [4646666.172953, 1479576.905500],
        ),
        (
            "+proj=stere +lat_0=45 +lon_0=10 +k=0.9 +ellps=GRS80 +type=crs",
            [3970014.364793, -2724633.442807],
        ),
        (
            "+proj=omerc +lat_1=40 +lon_1=10 +lat_2=45 +lon_2=15 +ellps=GRS80 +type=crs",
            [7165398.387777, 2678837.103191],
        ),
        (
            "+proj=ortho +f=0 +lat_0=45 +lon_0=10 +ellps=GRS80 +type=crs",
            [3754579.134979, -2585469.159527],
        ),
        (
            "+proj=peirce_q +ellps=GRS80 +type=crs",
            [8016436.783635, -7343293.730603],
        ),
        (
            "+proj=bertin1953 +ellps=GRS80 +type=crs",
            [2871862.356178, -2697188.338760],
        ),
        (
            "+proj=bonne +lat_1=30 +ellps=GRS80 +type=crs",
            [4988190.167402, -1002031.851863],
        ),
        (
            "+proj=eqdc +lat_1=20 +lat_2=60 +ellps=GRS80 +type=crs",
            [5139795.465670, 2685788.743649],
        ),
    ];
    for (target, [x, y]) in expected {
        let point = converted("EPSG:4258", target, [47.0, 12.0, 0.0]);
        assert_close(point, [x, y, 0.0], 1e-6);
    }
}
