#![cfg(feature = "registry")]

use std::path::Path;

use projicio_core::GeodeticCoord;
use projicio_core::horizontal_shift_grid;
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::{CompoundCrs, Crs};
use projicio_core::operation_factory::{CandidateOperation, CandidateOperations};

const PROJ_DATA: &str = "/usr/share/proj";
// cct and cs2cs -d 9 print nine decimals
const DEGREE_TOLERANCE: f64 = 1e-8;
const METRE_TOLERANCE: f64 = 1e-3;

// values cct printed for the pipeline projinfo -k operation gives, and cs2cs printed between the two CRS codes
const CCT_10084_FORWARD: [f64; 3] = [48.850000000, 2.350000000, 55.433092041];
const CCT_10084_INVERSE: [f64; 3] = [48.850000000, 2.350000000, 144.566907959];
const CCT_7969_FORWARD: [f64; 3] = [-110.000000000, 40.000000000, 101.191406965];
const CCT_7969_INVERSE: [f64; 3] = [-110.000000000, 40.000000000, 98.808593035];
const CS2CS_5498_4979: [f64; 3] = [39.000004880, -95.000007464, 66.889211071];
const CS2CS_4979_5498: [f64; 3] = [38.999995121, -94.999992537, 133.110793342];
const CS2CS_5498_9707: [f64; 3] = [39.000004880, -95.000007464, 99.739878413];
const CCT_8556_FORWARD: [f64; 3] = [38.999997922, -95.000000037, 100.000000000];
const CCT_8556_INVERSE: [f64; 3] = [39.000002078, -94.999999963, 100.000000000];
const CCT_8861_FORWARD: [f64; 3] = [34.000001606, -118.000001549, 100.000000000];
const CCT_8861_INVERSE: [f64; 3] = [33.999998394, -117.999998451, 100.000000000];
const CCT_FBN_GRIDSHIFT_FORWARD: [f64; 3] = [-118.000001549, 34.000001606, 99.988801199];
const CCT_FBN_GRIDSHIFT_INVERSE: [f64; 3] = [-117.999998451, 33.999998394, 100.011198801];
// cs2cs -d 9 EPSG:5498 EPSG:4979 at 50 10 100, through the ballpark operation
const CS2CS_5498_4979_OUTSIDE: [f64; 3] = [50.000000000, 10.000000000, 100.000000000];
// cs2cs -d 9 EPSG:4269+7968 EPSG:4269+5703 at 40 -110 100
const CS2CS_4269_7968_TO_4269_5703: [f64; 3] = [40.000000000, -110.000000000, 101.191406965];
// cct -d 12 on the pipeline projinfo -k operation EPSG:10905 -o PROJ -q prints, forward and with -I, at 52.135 10.65 150
const CCT_10905_FORWARD: [f64; 3] = [52.136379611196, 10.651315318921, 106.731850771233];
const CCT_10905_INVERSE: [f64; 3] = [52.133620559542, 10.648684957531, 193.275103597902];

fn proj_data_has(file_names: &[&str]) -> bool {
    let missing: Vec<&str> = file_names
        .iter()
        .copied()
        .filter(|file_name| !Path::new(PROJ_DATA).join(file_name).is_file())
        .collect();
    if !missing.is_empty() {
        println!(
            "skipped: {} absent from {PROJ_DATA}, proj-data is not installed",
            missing.join(", ")
        );
    }
    missing.is_empty()
}

fn register_grids_of(operations: &[&CandidateOperation]) {
    for operation in operations {
        for grid in operation.operation().grids_needed() {
            // grids proj-data lacks stay unregistered, as cs2cs runs without them
            let present = horizontal_shift_grid::accepted_names(grid.file_name)
                .iter()
                .any(|name| Path::new(PROJ_DATA).join(name).is_file());
            if present {
                horizontal_shift_grid::register_from_directory(
                    Path::new(PROJ_DATA),
                    grid.file_name,
                )
                .unwrap();
            }
        }
    }
}

fn assert_close(actual: [f64; 3], expected: [f64; 3]) {
    assert!(
        (actual[0] - expected[0]).abs() < DEGREE_TOLERANCE
            && (actual[1] - expected[1]).abs() < DEGREE_TOLERANCE
            && (actual[2] - expected[2]).abs() < METRE_TOLERANCE,
        "{actual:?} is not {expected:?}"
    );
}

fn candidates_with_grids(source_code: u32, target_code: u32) -> CandidateOperations {
    // the plans are compiled when the candidates are built, so the grids go in first
    let first = CandidateOperations::from_epsg(source_code, target_code).unwrap();
    register_grids_of(&first.operations().collect::<Vec<_>>());
    CandidateOperations::from_epsg(source_code, target_code).unwrap()
}

#[test]
fn egm96_geoid_operation_runs_forward_and_inverse_as_cct() {
    if !proj_data_has(&["us_nga_egm96_15.tif"]) {
        return;
    }
    let operation = CandidateOperation::from_epsg(10084).unwrap();
    register_grids_of(&[&operation]);
    assert_close(
        operation.convert([48.85, 2.35, 100.0]).unwrap(),
        CCT_10084_FORWARD,
    );
    assert_close(
        operation
            .inverse()
            .unwrap()
            .convert([48.85, 2.35, 100.0])
            .unwrap(),
        CCT_10084_INVERSE,
    );
}

#[test]
fn vertcon_vertical_offset_grid_operation_runs_as_cct() {
    if !proj_data_has(&["us_noaa_vertconw.tif"]) {
        return;
    }
    let operation = CandidateOperation::from_epsg(7969).unwrap();
    register_grids_of(&[&operation]);
    assert_close(
        operation.convert([-110.0, 40.0, 100.0]).unwrap(),
        CCT_7969_FORWARD,
    );
    assert_close(
        operation
            .inverse()
            .unwrap()
            .convert([-110.0, 40.0, 100.0])
            .unwrap(),
        CCT_7969_INVERSE,
    );
}

#[test]
fn point_outside_the_vertical_grid_is_refused() {
    if !proj_data_has(&["us_noaa_vertconw.tif"]) {
        return;
    }
    let operation = CandidateOperation::from_epsg(7969).unwrap();
    register_grids_of(&[&operation]);
    // cct answers "Coordinate to transform falls outside grid" here
    let error = operation
        .convert([-95.0, 39.0, 100.0])
        .unwrap_err()
        .to_string();
    assert!(error.contains("outside"), "{error}");
}

#[test]
fn geoid_operation_without_its_grid_is_refused_naming_the_grid() {
    // nothing in this test binary registers AUSGeoid98
    let operation = CandidateOperation::from_epsg(10035).unwrap();
    let error = operation
        .convert([-25.0, 135.0, 100.0])
        .unwrap_err()
        .to_string();
    assert!(error.contains("au_ga_AUSGeoid98.tif"), "{error}");
}

#[test]
fn nad83_navd88_to_wgs84_3d_and_back_matches_cs2cs() {
    if !proj_data_has(&["us_noaa_geoid03_conus.tif"]) {
        return;
    }
    let forward = candidates_with_grids(5498, 4979);
    assert_close(
        forward.convert([39.0, -95.0, 100.0]).unwrap(),
        CS2CS_5498_4979,
    );
    let inverse = candidates_with_grids(4979, 5498);
    assert_close(
        inverse.convert([39.0, -95.0, 100.0]).unwrap(),
        CS2CS_4979_5498,
    );
}

#[test]
fn nad83_navd88_to_wgs84_egm96_compound_matches_cs2cs() {
    if !proj_data_has(&["us_noaa_geoid03_conus.tif", "us_nga_egm96_15.tif"]) {
        return;
    }
    let operations = candidates_with_grids(5498, 9707);
    assert_close(
        operations.convert([39.0, -95.0, 100.0]).unwrap(),
        CS2CS_5498_9707,
    );
}

#[test]
fn nad83_navd88_point_outside_every_grid_gets_no_ballpark_height() {
    if !proj_data_has(&["us_noaa_geoid03_conus.tif"]) {
        return;
    }
    // cs2cs keeps the height here through a ballpark operation, which convert refuses
    let operations = candidates_with_grids(5498, 4979);
    assert!(operations.convert([50.0, 10.0, 100.0]).is_err());
    assert_close(
        operations
            .convert_allowing_ballpark([50.0, 10.0, 100.0])
            .unwrap(),
        CS2CS_5498_4979_OUTSIDE,
    );
}

fn compound(horizontal_code: u32, vertical_code: u32) -> Crs {
    // cs2cs builds EPSG:a+b as a compound CRS named after its two components
    let horizontal = create_coordinate_reference_system(horizontal_code).unwrap();
    let vertical = create_coordinate_reference_system(vertical_code).unwrap();
    Crs::Compound(CompoundCrs {
        name: format!("{} + {}", horizontal.name(), vertical.name()),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components: vec![horizontal, vertical],
    })
}

#[test]
fn ngvd29_to_navd88_with_nad83_runs_vertcon_through_operation_selection_as_cs2cs() {
    if !proj_data_has(&["us_noaa_vertconw.tif"]) {
        return;
    }
    let (source, target) = (compound(4269, 7968), compound(4269, 5703));
    let first = CandidateOperations::new(&source, &target).unwrap();
    register_grids_of(&first.operations().collect::<Vec<_>>());
    let operations = CandidateOperations::new(&source, &target).unwrap();
    assert_close(
        operations.convert([40.0, -110.0, 100.0]).unwrap(),
        CS2CS_4269_7968_TO_4269_5703,
    );
}

#[test]
fn coordinate_frame_rotation_from_geographic_3d_to_compound_runs_as_cct() {
    // EPSG:10905 ETRS89/DREF91/2016 to Asse 2025 + Asse 2025 height (1), method 1149
    let operation = CandidateOperation::from_epsg(10905).unwrap();
    assert_close(
        operation.convert([52.135, 10.65, 150.0]).unwrap(),
        CCT_10905_FORWARD,
    );
    assert_close(
        operation
            .inverse()
            .unwrap()
            .convert([52.135, 10.65, 150.0])
            .unwrap(),
        CCT_10905_INVERSE,
    );
}

#[test]
fn geographic_3d_to_vertical_only_crs_is_refused_as_cs2cs_refuses_it() {
    // cs2cs stops with "CRS has no geodetic CRS"
    assert!(CandidateOperations::from_epsg(4979, 5703).is_err());
}

#[test]
fn nadcon5_2d_operation_as_general_shift_gtiff_runs_as_cct() {
    if !proj_data_has(&["us_noaa_nadcon5_nad83_1986_nad83_harn_conus.tif"]) {
        return;
    }
    let operation = CandidateOperation::from_epsg(8556).unwrap();
    register_grids_of(&[&operation]);
    assert_close(
        operation.convert([39.0, -95.0, 100.0]).unwrap(),
        CCT_8556_FORWARD,
    );
    assert_close(
        operation
            .inverse()
            .unwrap()
            .convert([39.0, -95.0, 100.0])
            .unwrap(),
        CCT_8556_INVERSE,
    );
}

#[test]
fn nadcon5_3d_operation_between_2d_crs_skips_the_height_band_as_cct() {
    if !proj_data_has(&["us_noaa_nadcon5_nad83_harn_nad83_fbn_conus.tif"]) {
        return;
    }
    // projinfo writes gridshift +no_z_transform for EPSG:8861, whose source CRS is 2D
    let operation = CandidateOperation::from_epsg(8861).unwrap();
    register_grids_of(&[&operation]);
    assert_close(
        operation.convert([34.0, -118.0, 100.0]).unwrap(),
        CCT_8861_FORWARD,
    );
    assert_close(
        operation
            .inverse()
            .unwrap()
            .convert([34.0, -118.0, 100.0])
            .unwrap(),
        CCT_8861_INVERSE,
    );
}

#[test]
fn general_shift_grid_applies_the_ellipsoidal_height_band_as_cct() {
    let file_name = "us_noaa_nadcon5_nad83_harn_nad83_fbn_conus.tif";
    if !proj_data_has(&[file_name]) {
        return;
    }
    horizontal_shift_grid::register_from_directory(Path::new(PROJ_DATA), file_name).unwrap();
    let transformation = horizontal_shift_grid::general_shift_grid_transformation(
        file_name,
        horizontal_shift_grid::HeightOffset::Applied,
    )
    .unwrap();
    let point = GeodeticCoord {
        longitude: (-118.0_f64).to_radians(),
        latitude: 34.0_f64.to_radians(),
        height: 100.0,
    };
    let degrees = |shifted: GeodeticCoord| {
        [
            shifted.longitude.to_degrees(),
            shifted.latitude.to_degrees(),
            shifted.height,
        ]
    };
    assert_close(
        degrees(transformation.forward(point, None).unwrap()),
        CCT_FBN_GRIDSHIFT_FORWARD,
    );
    assert_close(
        degrees(transformation.inverse(point, None).unwrap()),
        CCT_FBN_GRIDSHIFT_INVERSE,
    );
}
