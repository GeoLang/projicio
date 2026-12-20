#![cfg(feature = "registry")]

mod compound_crs;
mod proj_data;

use std::path::Path;

use compound_crs::compound;
use proj_data::{PROJ_DATA, proj_data_directory};
use projicio_core::horizontal_shift_grid;
use projicio_core::iso19111::Crs;
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::operation_factory::{
    CandidateOperation, CandidateOperations, CrsToCrsOptions, GridAvailabilityUse,
    crs_to_crs_operations, proj_string_text,
};
use projicio_core::registry::{Authority, AuthorityCode, OperationCode};
use projicio_core::{Coord3d, GeodeticCoord, Transform};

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
// cs2cs -d 12 EPSG:4979 EPSG:7415 at 52.155 5.387 50, with proj.db, nl_nsgi_rdtrans2018.tif and nl_nsgi_nlgeo2018.tif alone in PROJ_DATA and PROJ_NETWORK=OFF
const CS2CS_4979_7415: [f64; 3] = [
    154_986.063_458_612_36,
    462_980.764_554_942,
    6.722_542_304_993,
];
// cs2cs -d 12 EPSG:7415 EPSG:4979 at CS2CS_4979_7415 with the same PROJ_DATA prints 52.155 5.387 50
const CS2CS_7415_4979: [f64; 3] = [52.155, 5.387, 50.0];
// cs2cs -d 12 EPSG:4979 EPSG:5773 at 48.85 2.35 100, with proj.db and us_nga_egm96_15.tif alone in PROJ_DATA and PROJ_NETWORK=OFF
const CS2CS_4979_5773: [f64; 3] = [48.85, 2.35, 55.433_092_041_016];
// cs2cs --no-ballpark -d 12 EPSG:5773 EPSG:4979 at CS2CS_4979_5773 with the same PROJ_DATA prints 48.85 2.35 100
const CS2CS_5773_4979: [f64; 3] = [48.85, 2.35, 100.0];
// cs2cs -d 9 EPSG:4979 EPSG:6649 at 62.335 -90.87 100, through ITRF2008 to CGVD2013(CGG2013) height (1) and ballpark geographic offsets
const CS2CS_4979_6649: [f64; 3] = [62.335000000, -90.870000000, 146.527829781];
// cs2cs -d 9 "$(cat tests/data/identify/egm2008_height_bound_crs.wkt)" EPSG:4979 at 45 10 100
const CS2CS_EGM2008_HEIGHT_BOUND_CRS_4979: [f64; 3] = [45.000000000, 10.000000000, 139.375400543];
// cs2cs -d 9 "$(cat tests/data/wkt/projjson/navd88_height_geoid_grid.json)" EPSG:4979 at 40 -100 100
const CS2CS_NAVD88_HEIGHT_BOUND_CRS_4979: [f64; 3] = [40.000000000, -100.000000000, 75.444599152];
// cs2cs -d 9 "$(cat tests/data/candidate_operations/nad83_navd88_height_geoid_grid.json)" EPSG:4979 at 40 -100 100
const CS2CS_NAD83_NAVD88_HEIGHT_BOUND_COMPOUND_4979: [f64; 3] =
    [39.999998598, -99.999999177, 75.444598755];
// cs2cs -d 9 "$(cat tests/data/vertical_operations/nad83_csrs_cgvd28_compd_cs.json)" EPSG:4955 at -100 50 100
const CS2CS_NAD83_CSRS_CGVD28_COMPD_CS_4955: [f64; 3] =
    [50.000000000, -100.000000000, 76.565000057];
// cs2cs -d 9 "$(cat tests/data/vertical_operations/nad83_csrs_utm_14n_cgvd28_compd_cs.json)" EPSG:4955 at 428333.552 5539109.82 100
const CS2CS_NAD83_CSRS_UTM_14N_CGVD28_COMPD_CS_4955: [f64; 3] =
    [50.000000043, -100.000000008, 76.564999982];
// PROJ_NETWORK=OFF projinfo -s "$(cat tests/data/vertical_operations/intl_towgs84_ggm10_geoidgrids.json)" -t EPSG:4326+5773 --spatial-test intersects --grid-check known_available --summary
const PROJINFO_INTL_GGM10_TO_4326_5773: [&str; 2] = [
    "Transformation from unknown to WGS84 + unknown to WGS 84 ellipsoidal height + WGS 84 to EGM96 height (1)",
    "Transformation from unknown to WGS84 + unknown to WGS 84 ellipsoidal height + Inverse of Transformation from EGM96 height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction)",
];
// the same projinfo command with -s and -t swapped
const PROJINFO_4326_5773_TO_INTL_GGM10: [&str; 2] = [
    "Inverse of WGS 84 to EGM96 height (1) + Inverse of unknown to WGS 84 ellipsoidal height + Inverse of Transformation from unknown to WGS84",
    "Transformation from EGM96 height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction) + Inverse of unknown to WGS 84 ellipsoidal height + Inverse of Transformation from unknown to WGS84",
];
// PROJ_NETWORK=OFF cs2cs -d 9 "$(cat tests/data/vertical_operations/intl_towgs84_ggm10_geoidgrids.json)" EPSG:4326+5773 at -99.13 19.43 100
const CS2CS_INTL_GGM10_TO_4326_5773: [f64; 3] = [19.428120533, -99.130669809, 98.734271239];
// PROJ_NETWORK=OFF cs2cs -d 9 EPSG:4326+5773 "$(cat tests/data/vertical_operations/intl_towgs84_ggm10_geoidgrids.json)" at 19.43 -99.13 100
const CS2CS_4326_5773_TO_INTL_GGM10: [f64; 3] = [-99.129330140, 19.431879615, 101.265766072];
const WGS84_GGM10_HEIGHT_FTUS_COMPD_CS: &str = r#"COMPD_CS["WGS 84 + height (ftUS)",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433],AXIS["Latitude",NORTH],AXIS["Longitude",EAST]],VERT_CS["height (ftUS)",VERT_DATUM["unknown",2005,EXTENSION["PROJ4_GRIDS","mx_inegi_ggm10.tif"]],UNIT["US survey foot",0.304800609601219],AXIS["Up",UP]]]"#;
// PROJ_NETWORK=OFF cs2cs -d 9 "$WGS84_GGM10_HEIGHT_FTUS_COMPD_CS" EPSG:4979 at 19.43 -99.13 328.083333333
const CS2CS_WGS84_GGM10_HEIGHT_FTUS_TO_4979: [f64; 3] = [19.430000000, -99.130000000, 94.512029595];
// PROJ_NETWORK=OFF cs2cs -d 9 EPSG:4979 "$WGS84_GGM10_HEIGHT_FTUS_COMPD_CS" at 19.43 -99.13 100
const CS2CS_4979_TO_WGS84_GGM10_HEIGHT_FTUS: [f64; 3] =
    [19.430000000, -99.130000000, 346.088449570];
// PROJ_NETWORK=OFF projinfo -s "$(cat tests/data/vertical_operations/intl_towgs84_auckland_1946_height_compd_cs.json)" -t "$(cat tests/data/vertical_operations/grs80_towgs84_nzvd2009_height_compd_cs.json)" --spatial-test intersects --grid-check known_available --summary
const PROJINFO_AUCKLAND_1946_TO_NZVD2009_COMPD_CS: [&str; 2] = [
    "Transformation from unknown to WGS84 + Inverse of NZVD2009 height to Auckland 1946 height (1) + Inverse of Transformation from unknown to WGS84",
    "Transformation from unknown to WGS84 + Transformation from Auckland 1946 height to NZVD2009 height (ballpark vertical transformation) + Inverse of Transformation from unknown to WGS84",
];
// PROJ_NETWORK=OFF cs2cs -d 9 with the same two files at 174.76 -36.85 100
const CS2CS_AUCKLAND_1946_TO_NZVD2009_COMPD_CS: [f64; 3] =
    [174.760181153, -36.848198126, 99.660000000];
// PROJ_NETWORK=OFF projinfo -s "$(cat tests/data/vertical_operations/intl_towgs84_egm96_height_compd_cs.json)" -t EPSG:4326+7651 --spatial-test intersects --grid-check known_available --summary
const PROJINFO_INTL_TOWGS84_EGM96_COMPD_CS_TO_4326_7651: [&str; 1] =
    ["Transformation from Local to WGS84 + EGM96 height to Kumul 34 height (1)"];
// printf '143.5 -6.5 100\n' | PROJ_NETWORK=OFF cs2cs -d 9 "$(cat tests/data/vertical_operations/intl_towgs84_egm96_height_compd_cs.wkt)" EPSG:4326+7651
const CS2CS_INTL_TOWGS84_EGM96_COMPD_CS_TO_4326_7651: [f64; 3] =
    [-6.499108225, 143.499832843, 99.130000000];
// cs2cs refuses EPSG:4979 to EPSG:7651 with "Mismatched units between step 4 and 5", so this is cct -d 9 at -6.5 143.5 100 on projinfo's pipeline with its geogoffset step moved before the steps back to degrees:
// +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids=us_nga_egm96_15.tif +multiplier=1 +step +proj=geogoffset +dh=-0.87 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1
const CCT_4979_7651: [f64; 3] = [-6.500000000, 143.500000000, 19.570025330];
// PROJ_NETWORK=OFF projinfo -s "$(cat tests/data/vertical_operations/nad83_csrs_cgvd28_compd_cs.json)" -t EPSG:4979 --spatial-test intersects --grid-check known_available --summary
const PROJINFO_NAD83_CSRS_CGVD28_COMPD_CS_TO_4979: &str = "CGVD28 height to NAD83(CSRS) ellipsoidal height + Transformation from NAD83(CSRS) to WGS84 + Null geographic offset from WGS 84 to WGS 84";
// PROJ_NETWORK=OFF cs2cs -d 9 between the same two CRSs at -100 50 100, and back at 50 -100 100
const CS2CS_NAD83_CSRS_CGVD28_COMPD_CS_4979: [f64; 3] =
    [50.000000000, -100.000000000, 76.565000057];
const CS2CS_4979_NAD83_CSRS_CGVD28_COMPD_CS: [f64; 3] =
    [-100.000000000, 50.000000000, 123.434999943];
// the same projinfo and cs2cs commands with -t "$(cat tests/data/vertical_operations/nad83_csrs_cgvd28_ht2_2002_compd_cs.json)", at -100 50 100
const PROJINFO_NAD83_CSRS_CGVD28_COMPD_CS_TO_HT2_2002: &str = "CGVD28 height to NAD83(CSRS) ellipsoidal height + Inverse of CGVD28 height to NAD83(CSRS) ellipsoidal height";
const CS2CS_NAD83_CSRS_CGVD28_COMPD_CS_TO_HT2_2002: [f64; 3] =
    [-100.000000000, 50.000000000, 100.009000301];
// cct -d 9 on the first pipeline projinfo lists to EPSG:5703, at 40 -100 328.083333333
const CCT_NAD83_2011_FEET_TO_5703: [f64; 3] = [40.000000000, -100.000000000, 124.555400848];
// cs2cs -d 9 from NAD83(2011) + NAVD88 height with GEOIDMODEL["GEOID18"] to EPSG:6319 at 40 -100 100, in metres and in US survey feet
const CS2CS_NAVD88_HEIGHT_GEOID18_6319: [f64; 3] = [40.000000000, -100.000000000, 75.444599152];
const CS2CS_NAVD88_HEIGHT_FEET_GEOID18_6319: [f64; 3] = [40.000000000, -100.000000000, 5.924660112];
// PROJ_NETWORK=OFF projinfo -s EPSG:4937 -t <the VERTCRS of the test> --spatial-test intersects --grid-check known_available --summary, and cct -d 9 on the first pipeline at 56 10 100
const PROJINFO_4937_TO_DVR90_WITHOUT_ID: [&str; 3] = [
    "ETRS89 to DVR90(2023) height (1) + Inverse of DVR90 height to DVR90(2023) height",
    "ETRS89 to DVR90(2013) height (1) + Inverse of DVR90 height to DVR90(2013) height",
    "ETRS89 to DVR90(2002) height (1) + Inverse of DVR90 height to DVR90(2002) height",
];
const CCT_4937_DVR90: [f64; 3] = [56.000000000, 10.000000000, 60.571990317];

fn installed_proj_data(grid_names: &[&str]) -> Option<&'static Path> {
    let directory = Path::new(PROJ_DATA);
    grid_names
        .iter()
        .all(|grid_name| directory.join(grid_name).is_file())
        .then_some(directory)
}

fn register_grids_of(directory: &Path, operations: &[&CandidateOperation]) {
    for operation in operations {
        for grid in operation.operation().grids_needed() {
            // grids proj-data lacks stay unregistered, as cs2cs runs without them
            let present = horizontal_shift_grid::accepted_names(grid.file_name)
                .iter()
                .any(|name| directory.join(name).is_file());
            if present {
                horizontal_shift_grid::register_from_directory(directory, grid.file_name).unwrap();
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

fn operations_with_known_grids(source: &Crs, target: &Crs) -> Vec<CandidateOperation> {
    crs_to_crs_operations(
        source,
        target,
        None,
        None,
        CrsToCrsOptions::default(),
        GridAvailabilityUse::KnownAvailable,
    )
    .unwrap()
}

fn register_grids_between(directory: &Path, source: &Crs, target: &Crs) {
    let listed = operations_with_known_grids(source, target);
    register_grids_of(directory, &listed.iter().collect::<Vec<_>>());
}

fn first_listed_operation_with_grids(
    directory: &Path,
    source: &Crs,
    target: &Crs,
) -> CandidateOperation {
    let first = operations_with_known_grids(source, target)
        .into_iter()
        .next()
        .unwrap();
    register_grids_of(directory, &[&first]);
    first
}

fn candidates_with_grids(
    directory: &Path,
    source_code: u32,
    target_code: u32,
) -> CandidateOperations {
    let source = create_coordinate_reference_system(source_code).unwrap();
    let target = create_coordinate_reference_system(target_code).unwrap();
    register_grids_between(directory, &source, &target);
    CandidateOperations::new(&source, &target).unwrap()
}

fn candidates_with_listed_grids(
    directory: &Path,
    source: &Crs,
    target: &Crs,
) -> CandidateOperations {
    register_grids_between(directory, source, target);
    CandidateOperations::new(source, target).unwrap()
}

fn epsg_candidates_with_listed_grids(
    directory: &Path,
    source_code: u32,
    target_code: u32,
) -> CandidateOperations {
    candidates_with_listed_grids(
        directory,
        &create_coordinate_reference_system(source_code).unwrap(),
        &create_coordinate_reference_system(target_code).unwrap(),
    )
}

fn cct_rows(file_name: &str) -> Vec<[f64; 3]> {
    let path = format!(
        "{}/tests/data/vertical_operations/{file_name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .lines()
        .map(|line| {
            let numbers: Vec<f64> = line
                .split_whitespace()
                .map(|value| value.parse().unwrap())
                .collect();
            [numbers[0], numbers[1], numbers[2]]
        })
        .collect()
}

fn assert_runs_as_cct(code: OperationCode<'_>, fixture: &str) {
    let operation = CandidateOperation::from_registry(code).unwrap();
    let inverse = operation.inverse().unwrap();
    let input = cct_rows(&format!("{fixture}.input.txt"));
    let cct_forward = cct_rows(&format!("{fixture}.cct_forward.txt"));
    let cct_inverse = cct_rows(&format!("{fixture}.cct_inverse.txt"));
    assert!(
        !input.is_empty() && input.len() == cct_forward.len() && input.len() == cct_inverse.len()
    );
    for (given, expected) in input.iter().zip(&cct_forward) {
        assert_close(operation.convert(*given).unwrap(), *expected);
    }
    for (given, expected) in cct_forward.iter().zip(&cct_inverse) {
        assert_close(inverse.convert(*given).unwrap(), *expected);
    }
}

#[test]
fn proj_authority_geoid_operation_runs_forward_and_inverse_as_cct() {
    let Some(directory) = proj_data_directory(&["us_nga_egm08_25.tif"]) else {
        return;
    };
    horizontal_shift_grid::register_from_directory(&directory, "us_nga_egm08_25.tif").unwrap();
    assert_runs_as_cct(
        OperationCode::Proj("WGS_84_G1762_TO_EGM2008"),
        "proj_wgs_84_g1762_to_egm2008",
    );
}

#[test]
fn proj_authority_vertical_offset_runs_forward_and_inverse_as_cct() {
    // proj.db gives every PROJ-authority Vertical Offset between EPSG CRSs an offset of 0, which projinfo writes as +proj=noop
    assert_runs_as_cct(
        OperationCode::Proj("BI_HEIGHT_TO_ODN_HEIGHT"),
        "proj_bi_height_to_odn_height",
    );
}

#[test]
fn nonzero_vertical_offset_runs_forward_and_inverse_as_cct() {
    // projinfo writes EPSG:4442 NZVD2009 height to Auckland 1946 height (1) as +proj=geogoffset +dh=0.34
    assert_runs_as_cct(OperationCode::Epsg(4442), "epsg_4442");
}

#[test]
fn egm96_geoid_operation_runs_forward_and_inverse_as_cct() {
    let Some(directory) = installed_proj_data(&["us_nga_egm96_15.tif"]) else {
        return;
    };
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(10084)).unwrap();
    register_grids_of(directory, &[&operation]);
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
    let Some(directory) = installed_proj_data(&["us_noaa_vertconw.tif"]) else {
        return;
    };
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(7969)).unwrap();
    register_grids_of(directory, &[&operation]);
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
    let Some(directory) = installed_proj_data(&["us_noaa_vertconw.tif"]) else {
        return;
    };
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(7969)).unwrap();
    register_grids_of(directory, &[&operation]);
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
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(10035)).unwrap();
    let error = operation
        .convert([-25.0, 135.0, 100.0])
        .unwrap_err()
        .to_string();
    assert!(error.contains("au_ga_AUSGeoid98.tif"), "{error}");
}

#[test]
fn nad83_navd88_to_wgs84_3d_and_back_matches_cs2cs() {
    let Some(directory) = installed_proj_data(&["us_noaa_geoid03_conus.tif"]) else {
        return;
    };
    let forward = candidates_with_grids(directory, 5498, 4979);
    assert_close(
        forward.convert([39.0, -95.0, 100.0]).unwrap(),
        CS2CS_5498_4979,
    );
    let inverse = candidates_with_grids(directory, 4979, 5498);
    assert_close(
        inverse.convert([39.0, -95.0, 100.0]).unwrap(),
        CS2CS_4979_5498,
    );
}

#[test]
fn nad83_navd88_to_wgs84_egm96_compound_matches_cs2cs() {
    let Some(directory) =
        installed_proj_data(&["us_noaa_geoid03_conus.tif", "us_nga_egm96_15.tif"])
    else {
        return;
    };
    let operations = candidates_with_grids(directory, 5498, 9707);
    assert_close(
        operations.convert([39.0, -95.0, 100.0]).unwrap(),
        CS2CS_5498_9707,
    );
}

#[test]
fn nad83_navd88_point_outside_every_grid_keeps_its_height_unless_ballpark_is_refused() {
    let Some(directory) = installed_proj_data(&["us_noaa_geoid03_conus.tif"]) else {
        return;
    };
    let operations = candidates_with_grids(directory, 5498, 4979);
    assert_close(
        operations.convert([50.0, 10.0, 100.0]).unwrap(),
        CS2CS_5498_4979_OUTSIDE,
    );
    // echo 50 10 100 | cs2cs --no-ballpark -d 9 EPSG:5498 EPSG:4979 prints "* * inf"
    let no_ballpark = CrsToCrsOptions {
        allow_ballpark: false,
        ..CrsToCrsOptions::default()
    };
    let without_ballpark = CandidateOperations::with_options(
        &create_coordinate_reference_system(5498).unwrap(),
        &create_coordinate_reference_system(4979).unwrap(),
        no_ballpark,
    )
    .unwrap();
    assert!(without_ballpark.convert([50.0, 10.0, 100.0]).is_err());
}

#[test]
fn ngvd29_to_navd88_with_nad83_runs_vertcon_through_operation_selection_as_cs2cs() {
    let Some(directory) = installed_proj_data(&["us_noaa_vertconw.tif"]) else {
        return;
    };
    let (source, target) = (compound(4269, 7968), compound(4269, 5703));
    register_grids_between(directory, &source, &target);
    let operations = CandidateOperations::new(&source, &target).unwrap();
    assert_close(
        operations.convert([40.0, -110.0, 100.0]).unwrap(),
        CS2CS_4269_7968_TO_4269_5703,
    );
}

#[test]
fn coordinate_frame_rotation_from_geographic_3d_to_compound_runs_as_cct() {
    // EPSG:10905 ETRS89/DREF91/2016 to Asse 2025 + Asse 2025 height (1), method 1149
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(10905)).unwrap();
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
fn geographic_3d_to_a_vertical_crs_with_a_single_operation_runs_once_its_grid_is_registered() {
    let Some(directory) = installed_proj_data(&["us_nga_egm96_15.tif"]) else {
        return;
    };
    let operations = epsg_candidates_with_listed_grids(directory, 4979, 5773);
    assert_close(
        operations.convert([48.85, 2.35, 100.0]).unwrap(),
        CS2CS_4979_5773,
    );
}

#[test]
fn ballpark_candidates_keep_their_geoid_chains_when_the_grids_are_registered_first() {
    let Some(directory) = installed_proj_data(&["ca_nrc_CGG2013i08.tif", "ca_nrc_CGG2013n83.tif"])
    else {
        return;
    };
    let operations = epsg_candidates_with_listed_grids(directory, 4979, 6649);
    assert_close(
        operations.convert([62.335, -90.87, 100.0]).unwrap(),
        CS2CS_4979_6649,
    );
}

#[test]
fn bound_crs_of_a_vertical_crs_to_its_geographic_hub_adds_the_geoid_height_as_cs2cs() {
    let Some(directory) = installed_proj_data(&["us_nga_egm08_25.tif"]) else {
        return;
    };
    let source =
        Crs::from_wkt(include_str!("data/identify/egm2008_height_bound_crs.wkt").trim_end())
            .unwrap();
    let target = create_coordinate_reference_system(4979).unwrap();
    let operations = candidates_with_listed_grids(directory, &source, &target);
    assert_close(
        operations.convert([45.0, 10.0, 100.0]).unwrap(),
        CS2CS_EGM2008_HEIGHT_BOUND_CRS_4979,
    );
}

#[test]
fn bound_crs_of_a_vertical_crs_runs_its_gravity_related_height_to_geographic_3d_grid_as_cs2cs() {
    let Some(directory) = installed_proj_data(&["us_noaa_g2018u0.tif"]) else {
        return;
    };
    let source = Crs::from_projjson(include_str!(
        "data/wkt/projjson/navd88_height_geoid_grid.json"
    ))
    .unwrap();
    let target = create_coordinate_reference_system(4979).unwrap();
    assert_close(
        candidates_with_listed_grids(directory, &source, &target)
            .convert([40.0, -100.0, 100.0])
            .unwrap(),
        CS2CS_NAVD88_HEIGHT_BOUND_CRS_4979,
    );
    let compound = Crs::from_projjson(include_str!(
        "data/candidate_operations/nad83_navd88_height_geoid_grid.json"
    ))
    .unwrap();
    assert_close(
        candidates_with_listed_grids(directory, &compound, &target)
            .convert([40.0, -100.0, 100.0])
            .unwrap(),
        CS2CS_NAD83_NAVD88_HEIGHT_BOUND_COMPOUND_4979,
    );
}

#[test]
fn compound_crs_with_bound_crs_components_to_their_own_datum_runs_as_cs2cs() {
    let Some(directory) = installed_proj_data(&["ca_nrc_HT2_1997.tif"]) else {
        return;
    };
    let target = create_coordinate_reference_system(4955).unwrap();
    // projinfo -q -o PROJJSON --single-line of the COMPD_CS beside it, whose GEOGCS has a TOWGS84 and VERT_CS a PROJ4_GRIDS extension
    let geographic = Crs::from_projjson(include_str!(
        "data/vertical_operations/nad83_csrs_cgvd28_compd_cs.json"
    ))
    .unwrap();
    assert_close(
        candidates_with_listed_grids(directory, &geographic, &target)
            .convert([-100.0, 50.0, 100.0])
            .unwrap(),
        CS2CS_NAD83_CSRS_CGVD28_COMPD_CS_4955,
    );
    let projected = Crs::from_projjson(include_str!(
        "data/vertical_operations/nad83_csrs_utm_14n_cgvd28_compd_cs.json"
    ))
    .unwrap();
    assert_close(
        candidates_with_listed_grids(directory, &projected, &target)
            .convert([428333.552, 5539109.82, 100.0])
            .unwrap(),
        CS2CS_NAD83_CSRS_UTM_14N_CGVD28_COMPD_CS_4955,
    );
}

#[test]
fn compd_cs_with_a_proj4_grids_extension_runs_as_cs2cs() {
    let Some(directory) = proj_data_directory(&["mx_inegi_ggm10.tif"]) else {
        return;
    };
    let compound = Crs::from_wkt(WGS84_GGM10_HEIGHT_FTUS_COMPD_CS).unwrap();
    let wgs84_3d = create_coordinate_reference_system(4979).unwrap();
    assert_close(
        candidates_with_listed_grids(&directory, &compound, &wgs84_3d)
            .convert([19.43, -99.13, 328.083333333])
            .unwrap(),
        CS2CS_WGS84_GGM10_HEIGHT_FTUS_TO_4979,
    );
    assert_close(
        candidates_with_listed_grids(&directory, &wgs84_3d, &compound)
            .convert([19.43, -99.13, 100.0])
            .unwrap(),
        CS2CS_4979_TO_WGS84_GGM10_HEIGHT_FTUS,
    );
}

#[test]
fn compound_crs_with_bound_crs_components_to_another_datum_goes_through_its_hubs_as_cs2cs() {
    let Some(directory) = installed_proj_data(&["ca_nrc_HT2_1997.tif"]) else {
        return;
    };
    let compound = Crs::from_projjson(include_str!(
        "data/vertical_operations/nad83_csrs_cgvd28_compd_cs.json"
    ))
    .unwrap();
    let wgs84_3d = create_coordinate_reference_system(4979).unwrap();
    assert_eq!(
        candidate_names(&compound, &wgs84_3d),
        [PROJINFO_NAD83_CSRS_CGVD28_COMPD_CS_TO_4979]
    );
    assert_close(
        candidates_with_listed_grids(directory, &compound, &wgs84_3d)
            .convert([-100.0, 50.0, 100.0])
            .unwrap(),
        CS2CS_NAD83_CSRS_CGVD28_COMPD_CS_4979,
    );
    assert_close(
        candidates_with_listed_grids(directory, &wgs84_3d, &compound)
            .convert([50.0, -100.0, 100.0])
            .unwrap(),
        CS2CS_4979_NAD83_CSRS_CGVD28_COMPD_CS,
    );
}

#[test]
fn compound_crs_pair_with_bound_crs_components_on_other_geoid_grids_goes_through_the_wgs84_hub() {
    let Some(directory) = installed_proj_data(&["ca_nrc_HT2_1997.tif", "ca_nrc_HT2_2002v70.tif"])
    else {
        return;
    };
    let source = Crs::from_projjson(include_str!(
        "data/vertical_operations/nad83_csrs_cgvd28_compd_cs.json"
    ))
    .unwrap();
    let target = Crs::from_projjson(include_str!(
        "data/vertical_operations/nad83_csrs_cgvd28_ht2_2002_compd_cs.json"
    ))
    .unwrap();
    assert_eq!(
        candidate_names(&source, &target),
        [PROJINFO_NAD83_CSRS_CGVD28_COMPD_CS_TO_HT2_2002]
    );
    assert_close(
        candidates_with_listed_grids(directory, &source, &target)
            .convert([-100.0, 50.0, 100.0])
            .unwrap(),
        CS2CS_NAD83_CSRS_CGVD28_COMPD_CS_TO_HT2_2002,
    );
}

const WGS84_3D_IN_US_SURVEY_FEET: &str = r#"GEOGCRS["WGS 84 (ftUS)",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,3],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],AXIS["ellipsoidal height (h)",up,ORDER[3],LENGTHUNIT["US survey foot",0.304800609601219]]]"#;

fn assert_wgs84_3d_to_feet_runs_as_proj(
    target: &Crs,
    proj_string: &str,
    has_ballpark_transformation: bool,
    expected: [f64; 3],
) {
    let operations =
        CandidateOperations::new(&create_coordinate_reference_system(4979).unwrap(), target)
            .unwrap();
    let listed: Vec<&CandidateOperation> = operations.operations().collect();
    let [operation] = listed.as_slice() else {
        panic!("{} operations to {}", listed.len(), target.name());
    };
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        proj_string
    );
    assert_eq!(
        operation.has_ballpark_transformation(),
        has_ballpark_transformation
    );
    let given = [50.0, 2.0, 100.0];
    assert_close(operation.convert(given).unwrap(), expected);
    assert_close(
        operation.inverse().unwrap().convert(expected).unwrap(),
        given,
    );
}

#[test]
fn geographic_3d_to_the_same_crs_in_feet_changes_the_height_unit_as_cs2cs() {
    // projinfo 9.9.0 -s EPSG:4979 -t <crs> -o PROJ --single-line, and cs2cs -d 9 at 50 2 100
    let change_of_height_unit = "+proj=unitconvert +z_in=m +z_out=us-ft";
    let expected = [50.0, 2.0, 328.083_333_333];
    assert_wgs84_3d_to_feet_runs_as_proj(
        &Crs::from_wkt(WGS84_3D_IN_US_SURVEY_FEET).unwrap(),
        change_of_height_unit,
        false,
        expected,
    );
    let other_datum =
        WGS84_3D_IN_US_SURVEY_FEET.replace("World Geodetic System 1984", "Other datum");
    assert_wgs84_3d_to_feet_runs_as_proj(
        &Crs::from_wkt(&other_datum).unwrap(),
        change_of_height_unit,
        true,
        expected,
    );
}

#[test]
fn geographic_3d_to_feet_and_another_axis_order_or_prime_meridian_runs_as_proj() {
    // projinfo 9.9.0 -s EPSG:4979 -t <crs> -o PROJ --single-line, and cct -d 9 on it at 50 2 100
    assert_wgs84_3d_to_feet_runs_as_proj(
        &Crs::from_proj_string("+proj=longlat +datum=WGS84 +vunits=us-ft +type=crs").unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=deg +z_out=us-ft",
        false,
        [2.0, 50.0, 328.083_333_333],
    );
    let paris = WGS84_3D_IN_US_SURVEY_FEET
        .replace("World Geodetic System 1984", "Other Paris")
        .replace(r#""Greenwich",0"#, r#""Paris",2.33722917"#);
    assert_wgs84_3d_to_feet_runs_as_proj(
        &Crs::from_wkt(&paris).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +proj=longlat +ellps=WGS84 +pm=paris +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=us-ft +step +proj=axisswap +order=2,1",
        true,
        [50.0, -0.337_229_167, 328.083_333_333],
    );
}

#[test]
fn geographic_3d_in_degrees_to_grads_and_feet_converts_the_angles_where_proj_leaves_them() {
    // projinfo 9.9.0 writes +proj=unitconvert +z_in=m +z_out=us-ft alone, so 50 degrees comes out as 50 grads
    let grad = r#"ANGLEUNIT["grad",0.015707963267949]"#;
    let degree = r#"ANGLEUNIT["degree",0.0174532925199433]"#;
    let grads_and_feet = WGS84_3D_IN_US_SURVEY_FEET
        .replace(&format!("ORDER[1],{degree}"), &format!("ORDER[1],{grad}"))
        .replace(&format!("ORDER[2],{degree}"), &format!("ORDER[2],{grad}"));
    let operations = CandidateOperations::new(
        &create_coordinate_reference_system(4979).unwrap(),
        &Crs::from_wkt(&grads_and_feet).unwrap(),
    )
    .unwrap();
    let [latitude_in_degrees, longitude_in_degrees] = [45.0, 1.8];
    assert_close(
        operations
            .convert([latitude_in_degrees, longitude_in_degrees, 100.0])
            .unwrap(),
        [50.0, 2.0, 328.083_333_333],
    );
}

#[test]
fn geographic_3d_in_feet_to_navd88_height_converts_the_height_unit_before_the_geoid_as_cct() {
    let Some(directory) = installed_proj_data(&["us_noaa_g2018u0.tif"]) else {
        return;
    };
    let source = WGS84_3D_IN_US_SURVEY_FEET
        .replace("WGS 84 (ftUS)", "NAD83(2011) ft")
        .replace(
            "World Geodetic System 1984",
            "NAD83 (National Spatial Reference System 2011)",
        )
        .replace(
            r#""WGS 84",6378137,298.257223563"#,
            r#""GRS 1980",6378137,298.257222101"#,
        );
    // cs2cs refuses a vertical target with more than one candidate
    let operation = first_listed_operation_with_grids(
        directory,
        &Crs::from_wkt(&source).unwrap(),
        &create_coordinate_reference_system(5703).unwrap(),
    );
    assert_close(
        operation.convert([40.0, -100.0, 328.083_333_333]).unwrap(),
        CCT_NAD83_2011_FEET_TO_5703,
    );
}

fn nad83_2011_and_navd88_height_with_geoid_model(geoid_model: &str, feet: bool) -> Crs {
    let (vertical_name, unit) = if feet {
        (
            "NAVD88 height (ftUS)",
            r#"LENGTHUNIT["US survey foot",0.304800609601219]"#,
        )
    } else {
        ("NAVD88 height", r#"LENGTHUNIT["metre",1]"#)
    };
    Crs::from_wkt(&format!(
        r#"COMPOUNDCRS["NAD83(2011) + {vertical_name}",GEOGCRS["NAD83(2011)",DATUM["NAD83 (National Spatial Reference System 2011)",ELLIPSOID["GRS 1980",6378137,298.257222101]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",6318]],VERTCRS["{vertical_name}",VDATUM["North American Vertical Datum 1988"],CS[vertical,1],AXIS["gravity-related height (H)",up,{unit}],GEOIDMODEL["{geoid_model}"]]]"#
    ))
    .unwrap()
}

#[test]
fn geoid_model_without_identifier_is_looked_up_by_name_as_cs2cs() {
    let Some(directory) = installed_proj_data(&["us_noaa_g2018u0.tif"]) else {
        return;
    };
    let target = create_coordinate_reference_system(6319).unwrap();
    // projinfo 9.9.0 -s <crs> -t EPSG:6319 --spatial-test intersects --grid-check known_available --summary lists these first
    for (geoid_model, feet, first_name, expected) in [
        (
            "GEOID18",
            false,
            "Inverse of NAD83(2011) to NAVD88 height (3)",
            CS2CS_NAVD88_HEIGHT_GEOID18_6319,
        ),
        (
            "GEOID18",
            true,
            "Conversion from NAVD88 height (ftUS) to NAVD88 height + Inverse of NAD83(2011) to NAVD88 height (3)",
            CS2CS_NAVD88_HEIGHT_FEET_GEOID18_6319,
        ),
        (
            "PROJ us_noaa_g2018u0.tif",
            false,
            "Transformation from NAVD88 height to NAD83(2011)",
            CS2CS_NAVD88_HEIGHT_GEOID18_6319,
        ),
        (
            "PROJ us_noaa_g2018u0.tif",
            true,
            "Conversion from NAVD88 height (ftUS) to NAVD88 height + Transformation from NAVD88 height to NAD83(2011)",
            CS2CS_NAVD88_HEIGHT_FEET_GEOID18_6319,
        ),
    ] {
        let source = nad83_2011_and_navd88_height_with_geoid_model(geoid_model, feet);
        let operations = candidates_with_listed_grids(directory, &source, &target);
        let first = operations.operations().next().unwrap();
        assert_eq!(first.name(), first_name);
        assert_eq!(first.accuracy(), Some(0.015), "{first_name}");
        assert_close(operations.convert([40.0, -100.0, 100.0]).unwrap(), expected);
    }
}

#[test]
fn nrcan_operation_runs_as_cct() {
    let Some(directory) = installed_proj_data(&["ca_nrc_HT2_1997.tif"]) else {
        return;
    };
    let operation = CandidateOperation::from_registry(OperationCode::Authority(AuthorityCode {
        authority: Authority::Nrcan,
        code: "HT2_1997_NAD83CSRSV7",
    }))
    .unwrap();
    register_grids_of(directory, &[&operation]);
    // echo "50 -115 100" | cct -d 9 NRCAN:HT2_1997_NAD83CSRSV7
    assert_close(
        operation.convert([50.0, -115.0, 100.0]).unwrap(),
        [50.000000000, -115.000000000, 112.686249971],
    );
}

fn nad83_2011_and_navd88_height_with_geoid_model_identifier(identifier: &str) -> Crs {
    Crs::from_wkt(&format!(
        r#"COMPOUNDCRS["NAD83(2011) + NAVD88 height",GEOGCRS["NAD83(2011)",DATUM["NAD83 (National Spatial Reference System 2011)",ELLIPSOID["GRS 1980",6378137,298.257222101]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",6318]],VERTCRS["NAVD88 height",VDATUM["North American Vertical Datum 1988"],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["metre",1]],GEOIDMODEL["GEOID18",ID[{identifier}]]]]"#
    ))
    .unwrap()
}

#[test]
fn geoid_model_identifier_of_any_authority_is_looked_up_as_projinfo_does() {
    // projinfo 9.9.0 -s <crs> -t EPSG:6319 --spatial-test intersects --grid-check known_available --summary
    let target = create_coordinate_reference_system(6319).unwrap();
    let conus = "Inverse of NAD83(2011) to NAVD88 height (3)";
    let alaska = "Inverse of NAD83(2011) to NAVD88 height (2)";
    let ballpark = "Transformation from NAVD88 height to NAD83(2011) (ballpark vertical transformation, without ellipsoid height to vertical height correction)";
    for (identifier, expected) in [
        (r#""EPSG",9229"#, vec![conus, ballpark]),
        (r#""epsg",9229"#, vec![conus, ballpark]),
        // EPSG:16031 is the conversion UTM zone 31N
        (r#""EPSG",16031"#, vec![conus, alaska, ballpark]),
        (r#""IGNF","TSG1164""#, vec![ballpark]),
    ] {
        let source = nad83_2011_and_navd88_height_with_geoid_model_identifier(identifier);
        assert_eq!(candidate_names(&source, &target), expected, "{identifier}");
    }
}

#[test]
fn vertical_datum_named_as_a_datum_ensemble_finds_its_crs_as_projinfo_does() {
    let Some(directory) = installed_proj_data(&["dk_sdfi_dvr90_2023.tif"]) else {
        return;
    };
    let source = create_coordinate_reference_system(4937).unwrap();
    let target = Crs::from_wkt(
        r#"VERTCRS["DVR90 without id",VDATUM["Dansk Vertikal Reference 1990 ensemble"],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["metre",1]]]"#,
    )
    .unwrap();
    assert_eq!(
        candidate_names(&source, &target),
        PROJINFO_4937_TO_DVR90_WITHOUT_ID
    );
    assert_close(
        first_listed_operation_with_grids(directory, &source, &target)
            .convert([56.0, 10.0, 100.0])
            .unwrap(),
        CCT_4937_DVR90,
    );
}

fn candidate_names(source: &Crs, target: &Crs) -> Vec<String> {
    operations_with_known_grids(source, target)
        .iter()
        .map(|operation| operation.name().to_string())
        .collect()
}

#[test]
fn towgs84_geoidgrids_compound_to_and_from_its_hub_compound_goes_through_the_hub_in_3d_as_cs2cs() {
    let Some(directory) = proj_data_directory(&["mx_inegi_ggm10.tif", "us_nga_egm96_15.tif"])
    else {
        return;
    };
    // projinfo -q -o PROJJSON --single-line "+proj=longlat +ellps=intl +towgs84=-87,-98,-121 +geoidgrids=mx_inegi_ggm10.tif +type=crs"
    let bound = Crs::from_projjson(include_str!(
        "data/vertical_operations/intl_towgs84_ggm10_geoidgrids.json"
    ))
    .unwrap();
    let hub = compound(4326, 5773);
    register_grids_between(&directory, &bound, &hub);
    assert_eq!(
        candidate_names(&bound, &hub),
        PROJINFO_INTL_GGM10_TO_4326_5773
    );
    assert_eq!(
        candidate_names(&hub, &bound),
        PROJINFO_4326_5773_TO_INTL_GGM10
    );
    assert_close(
        CandidateOperations::new(&bound, &hub)
            .unwrap()
            .convert([-99.13, 19.43, 100.0])
            .unwrap(),
        CS2CS_INTL_GGM10_TO_4326_5773,
    );
    assert_close(
        CandidateOperations::new(&hub, &bound)
            .unwrap()
            .convert([19.43, -99.13, 100.0])
            .unwrap(),
        CS2CS_4326_5773_TO_INTL_GGM10,
    );
}

#[test]
fn towgs84_compound_pair_with_one_hub_interpolates_the_vertical_offset_in_the_hub_as_cs2cs() {
    let source = Crs::from_projjson(include_str!(
        "data/vertical_operations/intl_towgs84_auckland_1946_height_compd_cs.json"
    ))
    .unwrap();
    let target = Crs::from_projjson(include_str!(
        "data/vertical_operations/grs80_towgs84_nzvd2009_height_compd_cs.json"
    ))
    .unwrap();
    assert_eq!(
        candidate_names(&source, &target),
        PROJINFO_AUCKLAND_1946_TO_NZVD2009_COMPD_CS
    );
    assert_close(
        CandidateOperations::new(&source, &target)
            .unwrap()
            .convert([174.76, -36.85, 100.0])
            .unwrap(),
        CS2CS_AUCKLAND_1946_TO_NZVD2009_COMPD_CS,
    );
}

#[test]
fn towgs84_compound_to_its_hub_compound_interpolates_the_vertical_offset_in_the_target_geographic_crs_as_cs2cs()
 {
    // createOperationsCompoundToCompound takes the target's geographic CRS as interpolation CRS of EPSG:7653, which has none, when the source horizontal CRS is a BoundCRS to it
    let source = Crs::from_projjson(include_str!(
        "data/vertical_operations/intl_towgs84_egm96_height_compd_cs.json"
    ))
    .unwrap();
    let target = compound(4326, 7651);
    assert_eq!(
        candidate_names(&source, &target),
        PROJINFO_INTL_TOWGS84_EGM96_COMPD_CS_TO_4326_7651
    );
    assert_close(
        CandidateOperations::new(&source, &target)
            .unwrap()
            .convert([143.5, -6.5, 100.0])
            .unwrap(),
        CS2CS_INTL_TOWGS84_EGM96_COMPD_CS_TO_4326_7651,
    );
}

#[test]
fn geographic_3d_to_kumul_34_height_answers_where_proj_stops_on_mismatched_units() {
    let Some(directory) = installed_proj_data(&["us_nga_egm96_15.tif"]) else {
        return;
    };
    let operations = epsg_candidates_with_listed_grids(directory, 4979, 7651);
    assert_close(
        operations.convert([-6.5, 143.5, 100.0]).unwrap(),
        CCT_4979_7651,
    );
}

#[test]
fn nadcon5_2d_operation_as_general_shift_gtiff_runs_as_cct() {
    let Some(directory) = installed_proj_data(&["us_noaa_nadcon5_nad83_1986_nad83_harn_conus.tif"])
    else {
        return;
    };
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(8556)).unwrap();
    register_grids_of(directory, &[&operation]);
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
    let Some(directory) = installed_proj_data(&["us_noaa_nadcon5_nad83_harn_nad83_fbn_conus.tif"])
    else {
        return;
    };
    // projinfo writes gridshift +no_z_transform for EPSG:8861, whose source CRS is 2D
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(8861)).unwrap();
    register_grids_of(directory, &[&operation]);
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
    let Some(directory) = installed_proj_data(&[file_name]) else {
        return;
    };
    horizontal_shift_grid::register_from_directory(directory, file_name).unwrap();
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

fn register_proj_data_grids(grid_names: &[&str]) -> bool {
    let Some(directory) = proj_data_directory(grid_names) else {
        return false;
    };
    for grid_name in grid_names {
        horizontal_shift_grid::register_from_directory(&directory, grid_name).unwrap();
    }
    true
}

fn transform_point(transform: &Transform, [x, y, z]: [f64; 3]) -> [f64; 3] {
    let converted = transform.convert(Coord3d::new(x, y, z)).unwrap();
    [converted.x, converted.y, converted.z]
}

#[test]
fn transform_runs_wgs84_3d_to_the_dutch_compound_and_back_as_cs2cs() {
    if !register_proj_data_grids(&["nl_nsgi_rdtrans2018.tif", "nl_nsgi_nlgeo2018.tif"]) {
        return;
    }
    let to_rd_nap = Transform::new("EPSG:4979", "EPSG:7415").unwrap();
    let rd_nap = transform_point(&to_rd_nap, [5.387, 52.155, 50.0]);
    assert!(
        rd_nap
            .iter()
            .zip(CS2CS_4979_7415)
            .all(|(got, want)| (got - want).abs() < METRE_TOLERANCE),
        "{rd_nap:?} is not {CS2CS_4979_7415:?}"
    );
    let to_wgs84 = Transform::new("EPSG:7415", "EPSG:4979").unwrap();
    let [latitude, longitude, height] = CS2CS_7415_4979;
    assert_close(
        transform_point(&to_wgs84, CS2CS_4979_7415),
        [longitude, latitude, height],
    );
}

#[test]
fn transform_to_egm96_height_keeps_longitude_first_as_proj_normalizes_it() {
    if !register_proj_data_grids(&["us_nga_egm96_15.tif"]) {
        return;
    }
    let t = Transform::new("EPSG:4979", "EPSG:5773").unwrap();
    // CoordinateOperation::normalizeForVisualization of PROJ 9.9.1 swaps a vertical CRS's pass-through axes with those of EPSG:4979
    let [latitude, longitude, height] = CS2CS_4979_5773;
    assert_close(
        transform_point(&t, [2.35, 48.85, 100.0]),
        [longitude, latitude, height],
    );
}

#[test]
fn transform_from_egm96_height_takes_longitude_first_as_proj_normalizes_it() {
    if !register_proj_data_grids(&["us_nga_egm96_15.tif"]) {
        return;
    }
    let no_ballpark = CrsToCrsOptions {
        allow_ballpark: false,
        ..CrsToCrsOptions::default()
    };
    let t = Transform::with_options("EPSG:5773", "EPSG:4979", no_ballpark).unwrap();
    let [latitude, longitude, height] = CS2CS_4979_5773;
    let [expected_latitude, expected_longitude, expected_height] = CS2CS_5773_4979;
    assert_close(
        transform_point(&t, [longitude, latitude, height]),
        [expected_longitude, expected_latitude, expected_height],
    );
}

#[test]
fn grid_step_between_vertical_crss_reads_the_carried_geographic_position_where_proj_stops_on_mismatched_units()
 {
    let Some(directory) = installed_proj_data(&[
        "at_bev_GEOID_GRS80_Oesterreich.tif",
        "at_bev_GV_Hoehengrid_V1.tif",
    ]) else {
        return;
    };
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(11505)).unwrap();
    register_grids_of(directory, &[&operation]);
    // projinfo -k operation EPSG:11505 -o PROJ -q --single-line with the second vgridshift moved before the steps back to degrees, and cs2cs EPSG:4937 EPSG:5778, which picks EPSG:11505, prints "Mismatched units between step 4 and 5"
    let pipeline = "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids=at_bev_GEOID_GRS80_Oesterreich.tif +multiplier=1 +step +inv +proj=vgridshift +grids=at_bev_GV_Hoehengrid_V1.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1";
    assert_eq!(proj_string_text(operation.operation()).unwrap(), pipeline);
    // cct -d 9 on that pipeline at 47.5 14 500 and 48.2 16.37 300
    assert_close(
        operation.convert([47.5, 14.0, 500.0]).unwrap(),
        [47.5, 14.0, 452.238_948_524],
    );
    assert_close(
        operation.convert([48.2, 16.37, 300.0]).unwrap(),
        [48.2, 16.37, 255.812_526_654],
    );
}

#[test]
fn geographic_3d_to_depth_gtx_runs_as_the_negated_geoid_height_where_projinfo_refuses_it() {
    let Some(directory) = installed_proj_data(&["nl_nsgi_nllat2018.tif"]) else {
        return;
    };
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(12217)).unwrap();
    register_grids_of(directory, &[&operation]);
    // projinfo -k operation EPSG:12218 -o PROJ -q --single-line, for the Geog3D to Geog2D+Depth (gtx) operation on the same grid
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids=nl_nsgi_nllat2018.tif +multiplier=1 +step +proj=axisswap +order=1,2,-3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // projinfo -k operation EPSG:12217 -o PROJ fails with "Unimplemented", and echo 4 53 10 | cct -d 9 -I +proj=vgridshift +grids=nl_nsgi_nllat2018.tif +multiplier=1, the geoid height step, prints the height -31.180999756
    assert_close(
        operation.convert([53.0, 4.0, 10.0]).unwrap(),
        [53.0, 4.0, 31.180_999_756],
    );
}

#[test]
fn geographic_3d_to_depth_txt_runs_as_the_negated_geoid_height_where_projinfo_refuses_it() {
    let Some(directory) = installed_proj_data(&["nl_nsgi_nllat2018.tif"]) else {
        return;
    };
    // proj-data has no grid for EPSG:10680's BSCD2000.txt, so the Dutch LAT grid stands in for it
    horizontal_shift_grid::register_file("BSCD2000.txt", directory.join("nl_nsgi_nllat2018.tif"))
        .unwrap();
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(10680)).unwrap();
    // projinfo -k operation EPSG:10680 -o PROJ fails with "Unimplemented", and echo 4 53 10 | cct -d 9 -I +proj=vgridshift +grids=nl_nsgi_nllat2018.tif +multiplier=1 prints the height -31.180999756
    assert_close(
        operation.convert([53.0, 4.0, 10.0]).unwrap(),
        [53.0, 4.0, 31.180_999_756],
    );
}
