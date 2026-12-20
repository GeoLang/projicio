#![cfg(feature = "registry")]

mod compound_crs;
mod proj_data;

use std::path::Path;

use compound_crs::compound;
use proj_data::proj_data_directory;
use projicio_core::GeodeticCoord;
use projicio_core::horizontal_shift_grid;
use projicio_core::operation_factory::{CandidateOperation, CandidateOperations};
use projicio_core::registry::OperationCode;

// cct and cs2cs -d 9 print nine decimals of a degree, cct -d 6 six of a metre
const DEGREE_TOLERANCE: f64 = 1e-8;
const METRE_TOLERANCE: f64 = 1e-5;
const HEIGHT_TOLERANCE: f64 = 1e-3;

struct CctCase {
    input: [f64; 3],
    forward: [f64; 3],
    // cct -I at the same input
    inverse: [f64; 3],
}

fn register(grid_names: &[&str]) -> bool {
    let Some(directory) = proj_data_directory(grid_names) else {
        return false;
    };
    for grid_name in grid_names {
        horizontal_shift_grid::register_from_directory(&directory, grid_name).unwrap();
    }
    true
}

fn assert_close(actual: [f64; 3], expected: [f64; 3], horizontal_tolerance: f64) {
    assert!(
        (actual[0] - expected[0]).abs() < horizontal_tolerance
            && (actual[1] - expected[1]).abs() < horizontal_tolerance
            && (actual[2] - expected[2]).abs() < HEIGHT_TOLERANCE,
        "{actual:?} is not {expected:?}"
    );
}

fn assert_runs_as_cct(code: u32, cases: &[CctCase], horizontal_tolerance: f64) {
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(code)).unwrap();
    let inverse = operation.inverse().unwrap();
    for case in cases {
        assert_close(
            operation.convert(case.input).unwrap(),
            case.forward,
            horizontal_tolerance,
        );
        assert_close(
            inverse.convert(case.input).unwrap(),
            case.inverse,
            horizontal_tolerance,
        );
    }
}

// cct -d 6 $(projinfo -o PROJ -q --single-line urn:ogc:def:coordinateOperation:EPSG::10703), that is
// cct -d 6 +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=tinshift +file=fi_nls_ykj_etrs35fin.json
const KKJ_TIN_FORWARD: [([f64; 3], [f64; 3]); 3] = [
    (
        [6700000.0, 3400000.0, 0.0],
        [399871.200417, 6697188.081306, 0.0],
    ),
    (
        [7200000.0, 3450000.0, 0.0],
        [449847.741243, 7196986.787206, 0.0],
    ),
    (
        [6900000.0, 3300000.0, 0.0],
        [299910.289729, 6897106.516686, 0.0],
    ),
];
// the same pipeline with cct -I -d 6
const KKJ_TIN_INVERSE: [([f64; 3], [f64; 3]); 3] = [
    (
        [399871.2, 6697188.08, 0.0],
        [6699999.998693, 3399999.999583, 0.0],
    ),
    (
        [449847.74, 7196986.79, 0.0],
        [7200000.002795, 3449999.998756, 0.0],
    ),
    (
        [299910.29, 6897106.52, 0.0],
        [6900000.003315, 3300000.000271, 0.0],
    ),
];

#[test]
fn cartesian_grid_offsets_by_tin_run_epsg_10703_as_cct() {
    if !register(&["fi_nls_ykj_etrs35fin.json"]) {
        return;
    }
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(10703)).unwrap();
    let inverse = operation.inverse().unwrap();
    for (input, expected) in KKJ_TIN_FORWARD {
        assert_close(operation.convert(input).unwrap(), expected, METRE_TOLERANCE);
    }
    for (input, expected) in KKJ_TIN_INVERSE {
        assert_close(inverse.convert(input).unwrap(), expected, METRE_TOLERANCE);
    }
}

#[test]
fn point_outside_the_kkj_triangulation_is_refused() {
    if !register(&["fi_nls_ykj_etrs35fin.json"]) {
        return;
    }
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(10703)).unwrap();
    // cct answers "TRANSFORMATION ERROR" for 6000000 3400000 0 through the EPSG:10703 pipeline
    let error = operation
        .convert([6000000.0, 3400000.0, 0.0])
        .unwrap_err()
        .to_string();
    assert!(error.contains("fi_nls_ykj_etrs35fin.json"), "{error}");
}

#[test]
fn geographic_2d_offsets_by_tin_run_epsg_10854_as_cct() {
    if !register(&["no_kv_ETRS89NO_NGO48_TIN.json"]) {
        return;
    }
    // cct -d 9 $(projinfo -o PROJ -q --single-line urn:ogc:def:coordinateOperation:EPSG::10854), and with cct -I, that is
    // +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=tinshift +file=no_kv_ETRS89NO_NGO48_TIN.json +step +proj=axisswap +order=2,1
    let cases = [
        CctCase {
            input: [59.91, 10.75, 0.0],
            forward: [59.909212395, 10.754823050, 0.0],
            inverse: [59.910787353, 10.745177249, 0.0],
        },
        CctCase {
            input: [63.43, 10.39, 0.0],
            forward: [63.429579199, 10.395284331, 0.0],
            inverse: [63.430420598, 10.384716023, 0.0],
        },
        CctCase {
            input: [69.65, 18.96, 0.0],
            forward: [69.649909229, 18.967472208, 0.0],
            inverse: [69.650090479, 18.952528374, 0.0],
        },
    ];
    assert_runs_as_cct(10854, &cases, DEGREE_TOLERANCE);
}

#[test]
fn concatenated_kkj_to_euref_fin_through_the_tin_runs_as_cct() {
    if !register(&["fi_nls_ykj_etrs35fin.json"]) {
        return;
    }
    // cct -d 9 $(projinfo -o PROJ -q --single-line urn:ogc:def:coordinateOperation:EPSG::10778), and with cct -I, that is
    // tmerc +lon_0=27 +x_0=3500000 +ellps=intl, then tinshift +file=fi_nls_ykj_etrs35fin.json, then inverse utm +zone=35 +ellps=GRS80
    let cases = [
        CctCase {
            input: [60.17, 24.94, 0.0],
            forward: [60.170170555, 24.936846149, 0.0],
            inverse: [60.169829369, 24.943153658, 0.0],
        },
        CctCase {
            input: [64.0, 26.0, 0.0],
            forward: [64.000352889, 25.996423357, 0.0],
            inverse: [63.999647028, 26.003576384, 0.0],
        },
    ];
    assert_runs_as_cct(10778, &cases, DEGREE_TOLERANCE);
}

#[test]
fn kkj_to_euref_fin_selects_the_tin_operation_as_cs2cs() {
    if !register(&["fi_nls_ykj_etrs35fin.json"]) {
        return;
    }
    let operations = CandidateOperations::from_epsg(4123, 10690).unwrap();
    // cs2cs -d 9 EPSG:4123 EPSG:10690 at 60.17 24.94, through EPSG:10778
    assert_close(
        operations.convert([60.17, 24.94, 0.0]).unwrap(),
        [60.170170555, 24.936846149, 0.0],
        DEGREE_TOLERANCE,
    );
}

#[test]
fn ngo_1948_to_etrs89_selects_the_inverse_tin_operation_as_cs2cs() {
    if !register(&["no_kv_ETRS89NO_NGO48_TIN.json"]) {
        return;
    }
    let operations = CandidateOperations::from_epsg(4273, 10875).unwrap();
    // cs2cs -d 9 EPSG:4273 EPSG:10875 at 59.91 10.75, through INVERSE(EPSG):10854
    assert_close(
        operations.convert([59.91, 10.75, 0.0]).unwrap(),
        [59.910787353, 10.745177249, 0.0],
        DEGREE_TOLERANCE,
    );
}

#[test]
fn vertical_offset_by_tin_runs_epsg_10704_and_10705_as_cct() {
    if !register(&["fi_nls_n43_n60.json", "fi_nls_n60_n2000.json"]) {
        return;
    }
    // cct -d 6 $(projinfo -o PROJ -q --single-line urn:ogc:def:coordinateOperation:EPSG::10704), and with cct -I, that is
    // +proj=tinshift +file=fi_nls_n43_n60.json, on YKJ easting and northing
    let n43_to_n60 = [
        CctCase {
            input: [3435000.0, 6695000.0, 100.0],
            forward: [3435000.0, 6695000.0, 100.043],
            inverse: [3435000.0, 6695000.0, 99.957],
        },
        CctCase {
            input: [3500000.0, 7000000.0, 100.0],
            forward: [3500000.0, 7000000.0, 100.098],
            inverse: [3500000.0, 7000000.0, 99.902],
        },
        CctCase {
            input: [3380000.0, 6720000.0, 100.0],
            forward: [3380000.0, 6720000.0, 100.08048],
            inverse: [3380000.0, 6720000.0, 99.91952],
        },
    ];
    assert_runs_as_cct(10704, &n43_to_n60, METRE_TOLERANCE);
    // the same for EPSG::10705, +proj=tinshift +file=fi_nls_n60_n2000.json
    let n60_to_n2000 = [
        CctCase {
            input: [3435000.0, 6695000.0, 100.0],
            forward: [3435000.0, 6695000.0, 100.246944],
            inverse: [3435000.0, 6695000.0, 99.753056],
        },
        CctCase {
            input: [3500000.0, 7300000.0, 100.0],
            forward: [3500000.0, 7300000.0, 100.351888],
            inverse: [3500000.0, 7300000.0, 99.648112],
        },
    ];
    assert_runs_as_cct(10705, &n60_to_n2000, METRE_TOLERANCE);
}

#[test]
fn ykj_with_n43_height_to_ykj_with_n60_height_runs_the_vertical_tin_as_cs2cs() {
    if !register(&["fi_nls_n43_n60.json"]) {
        return;
    }
    // projinfo -s EPSG:2393+8675 -t EPSG:2393+5717 --summary lists "N43 height to N60 height (1) using Inverse of Finland Uniform Coordinate System + Finland Uniform Coordinate System" first
    // printf '6695000 3435000 100\n' | cs2cs -d 6 EPSG:2393+8675 EPSG:2393+5717
    let operations =
        CandidateOperations::new(&compound(2393, 8675), &compound(2393, 5717)).unwrap();
    assert_close(
        operations.convert([6695000.0, 3435000.0, 100.0]).unwrap(),
        [6695000.0, 3435000.0, 100.043],
        METRE_TOLERANCE,
    );
}

#[test]
fn malformed_json_grid_is_refused_at_registration() {
    let name = "projicio-test-tin-without-components.json";
    let error = horizontal_shift_grid::register_bytes(
        name,
        br#"{"file_type": "triangulation_file", "format_version": "1.0"}"#,
    )
    .unwrap_err()
    .to_string();
    // tinshift.cpp logs "invalid model: " followed by the parser's message
    assert!(
        error.contains(name) && error.contains("Missing \"transformed_components\" key"),
        "{error}"
    );
    assert!(!horizontal_shift_grid::is_registered(name));
}

// the NADCON5 (3D) operations whose files hold a HORIZONTAL_OFFSET grid and an ELLIPSOIDAL_HEIGHT_OFFSET grid,
// each value from cct -d 9 $(projinfo -o PROJ -q --single-line urn:ogc:def:coordinateOperation:EPSG::<code>) and its cct -I,
// a gridshift +no_z_transform step on the file named beside the code

fn check_nadcon5_3d(code: u32, grid_name: &str, case: CctCase) {
    if !register(&[grid_name]) {
        return;
    }
    assert_runs_as_cct(code, &[case], DEGREE_TOLERANCE);
}

#[test]
fn nadcon5_harn_to_nsrs2007_alaska_runs_as_cct() {
    // EPSG:8551, us_noaa_nadcon5_nad83_1992_nad83_2007_alaska.tif
    check_nadcon5_3d(
        8551,
        "us_noaa_nadcon5_nad83_1992_nad83_2007_alaska.tif",
        CctCase {
            input: [61.295, -161.17, 100.0],
            forward: [61.295000220, -161.170000308, 100.0],
            inverse: [61.294999780, -161.169999692, 100.0],
        },
    );
}

#[test]
fn nadcon5_nsrs2007_to_2011_alaska_runs_as_cct() {
    // EPSG:8552, us_noaa_nadcon5_nad83_2007_nad83_2011_alaska.tif
    check_nadcon5_3d(
        8552,
        "us_noaa_nadcon5_nad83_2007_nad83_2011_alaska.tif",
        CctCase {
            input: [61.35, -158.785, 100.0],
            forward: [61.349999477, -158.784999536, 100.0],
            inverse: [61.350000523, -158.785000464, 100.0],
        },
    );
}

#[test]
fn nadcon5_harn_to_pa11_hawaii_runs_as_cct() {
    // EPSG:8661, us_noaa_nadcon5_nad83_1993_nad83_pa11_hawaii.tif
    check_nadcon5_3d(
        8661,
        "us_noaa_nadcon5_nad83_1993_nad83_pa11_hawaii.tif",
        CctCase {
            input: [21.3, -157.85, 100.0],
            forward: [21.299999843, -157.850000038, 100.0],
            inverse: [21.300000157, -157.849999962, 100.0],
        },
    );
}

#[test]
fn nadcon5_fbn_to_ma11_guam_runs_as_cct() {
    // EPSG:8866, us_noaa_nadcon5_nad83_2002_nad83_ma11_guamcnmi.tif
    check_nadcon5_3d(
        8866,
        "us_noaa_nadcon5_nad83_2002_nad83_ma11_guamcnmi.tif",
        CctCase {
            input: [13.45, 144.75, 100.0],
            forward: [13.449999847, 144.750000161, 100.0],
            inverse: [13.450000153, 144.749999839, 100.0],
        },
    );
}

#[test]
fn nadcon5_harn_corrected_to_fbn_prvi_runs_as_cct() {
    // EPSG:8867, us_noaa_nadcon5_nad83_1997_nad83_2002_prvi.tif
    check_nadcon5_3d(
        8867,
        "us_noaa_nadcon5_nad83_1997_nad83_2002_prvi.tif",
        CctCase {
            input: [18.095, -66.24, 100.0],
            forward: [18.095000422, -66.239998945, 100.0],
            inverse: [18.094999578, -66.240001055, 100.0],
        },
    );
}

#[test]
fn nadcon5_harn_to_harn_corrected_prvi_runs_as_cct() {
    // EPSG:9181, us_noaa_nadcon5_nad83_1993_nad83_1997_prvi.tif
    check_nadcon5_3d(
        9181,
        "us_noaa_nadcon5_nad83_1993_nad83_1997_prvi.tif",
        CctCase {
            input: [18.095, -66.24, 100.0],
            forward: [18.095000710, -66.239997251, 100.0],
            inverse: [18.094999290, -66.240002749, 100.0],
        },
    );
}

#[test]
fn general_shift_applies_the_separate_ellipsoidal_height_grid_as_cct() {
    let grid_name = "us_noaa_nadcon5_nad83_1993_nad83_1997_prvi.tif";
    if !register(&[grid_name]) {
        return;
    }
    let transformation = horizontal_shift_grid::general_shift_grid_transformation(
        grid_name,
        horizontal_shift_grid::HeightOffset::Applied,
    )
    .unwrap();
    let point = geodetic(-66.24, 18.095, 100.0);
    // cct -d 9 +proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad
    //   +step +proj=gridshift +grids=us_noaa_nadcon5_nad83_1993_nad83_1997_prvi.tif
    //   +step +proj=unitconvert +xy_in=rad +xy_out=deg, at -66.24 18.095 100, and with cct -I
    assert_close(
        degrees(transformation.forward(point, None).unwrap()),
        [-66.239997251, 18.095000710, 99.884379066],
        DEGREE_TOLERANCE,
    );
    assert_close(
        degrees(transformation.inverse(point, None).unwrap()),
        [-66.240002749, 18.094999290, 100.115620506],
        DEGREE_TOLERANCE,
    );
}

fn geodetic(longitude: f64, latitude: f64, height: f64) -> GeodeticCoord {
    GeodeticCoord {
        longitude: longitude.to_radians(),
        latitude: latitude.to_radians(),
        height,
    }
}

fn degrees(point: GeodeticCoord) -> [f64; 3] {
    [
        point.longitude.to_degrees(),
        point.latitude.to_degrees(),
        point.height,
    ]
}

fn register_test_grid(grid_name: &str) {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/horizontal_shift_grid");
    horizontal_shift_grid::register_from_directory(&directory, grid_name).unwrap();
}

// the synthetic grids below are written by tests/data/horizontal_shift_grid/write_fixtures.py, and each cct value is
// cct -d 9 [-I] +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad
//   +step +proj=gridshift [+no_z_transform] +grids=$PWD/<grid> +step +proj=unitconvert +xy_in=rad +xy_out=deg
//   +step +proj=axisswap +order=2,1
// run on latitude longitude height, reordered here to longitude latitude height

#[test]
fn horizontal_offset_grid_applies_its_own_height_band_as_cct() {
    let grid_name = "gridshift_horizontal_offset_with_height.tif";
    register_test_grid(grid_name);
    let transformation = horizontal_shift_grid::general_shift_grid_transformation(
        grid_name,
        horizontal_shift_grid::HeightOffset::Applied,
    )
    .unwrap();
    // cct at 46.2 2.3 100 and 45.7 3.1 100, forward and with -I
    let cases = [
        (
            [2.3, 46.2],
            [2.300637845, 46.200488802, 307.8],
            [2.299362249, 46.199511146, -107.791667079],
        ),
        (
            [3.1, 45.7],
            [3.100645493, 45.700405628, 313.8],
            [3.099354605, 45.699594301, -113.791923257],
        ),
    ];
    for ([longitude, latitude], forward, inverse) in cases {
        let point = geodetic(longitude, latitude, 100.0);
        assert_close(
            degrees(transformation.forward(point, None).unwrap()),
            forward,
            DEGREE_TOLERANCE,
        );
        assert_close(
            degrees(transformation.inverse(point, None).unwrap()),
            inverse,
            DEGREE_TOLERANCE,
        );
    }
}

#[test]
fn separate_height_grid_is_read_where_the_horizontal_pass_lands_as_cct() {
    // the file shifts 0.5 degree east and 0.25 north, and its height grid holds 10 m a degree of longitude plus 4 m a degree of latitude,
    // so the forward lookup at 2.5 46.25 and the inverse one at 1.5 45.75 differ by 12 m
    let grid_name = "gridshift_separate_height.tif";
    register_test_grid(grid_name);
    let transformation = horizontal_shift_grid::general_shift_grid_transformation(
        grid_name,
        horizontal_shift_grid::HeightOffset::Applied,
    )
    .unwrap();
    let point = geodetic(2.0, 46.0, 100.0);
    // cct at 46 2 100 prints 46.25 2.5 310, and with -I 45.75 1.5 -98
    assert_close(
        degrees(transformation.forward(point, None).unwrap()),
        [2.5, 46.25, 310.0],
        DEGREE_TOLERANCE,
    );
    assert_close(
        degrees(transformation.inverse(point, None).unwrap()),
        [1.5, 45.75, -98.0],
        DEGREE_TOLERANCE,
    );
}

#[test]
fn point_landing_outside_the_height_grid_is_refused_with_the_height_skipped_as_cct() {
    let grid_name = "gridshift_separate_height.tif";
    register_test_grid(grid_name);
    let transformation = horizontal_shift_grid::general_shift_grid_transformation(
        grid_name,
        horizontal_shift_grid::HeightOffset::Skipped,
    )
    .unwrap();
    // with +no_z_transform cct prints 46.25 2.5 100 at 46 2 100, and "Coordinate to transform falls outside grid" at 46 3.8 100,
    // whose shifted longitude 4.3 is past the height grid's east edge at 4
    assert_close(
        degrees(
            transformation
                .forward(geodetic(2.0, 46.0, 100.0), None)
                .unwrap(),
        ),
        [2.5, 46.25, 100.0],
        DEGREE_TOLERANCE,
    );
    let error = transformation
        .forward(geodetic(3.8, 46.0, 100.0), None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(grid_name) && error.contains("outside"),
        "{error}"
    );
}
