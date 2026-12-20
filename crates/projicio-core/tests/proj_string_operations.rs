#![cfg(feature = "registry")]

mod proj_data;

use proj_data::proj_data_directory;
use projicio_core::horizontal_shift_grid;
use projicio_core::iso19111::CoordinateOperation;
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::operation_factory::{CandidateOperation, CandidateOperations};
use projicio_core::registry::OperationCode;

const DEGREE_TOLERANCE: f64 = 1e-9;
const METRE_TOLERANCE: f64 = 1e-3;
const TABLE_GRID: &str = "cz_cuzk_table_-y-x_3_v1710.tif";
const GEOID_GRID: &str = "cz_cuzk_CR-2005.tif";
// cs2cs -d 10 EPSG:4156 EPSG:5228 at these latitudes and longitudes, through PROJ:S_JTSK_GEOG_TO_S_JTSK05_GEOG
const CS2CS_4156_TO_5228: [([f64; 2], [f64; 2]); 5] = [
    ([50.08, 14.4], [50.0800001216, 14.3999991971]),
    ([49.2, 16.6], [49.1999999840, 16.6000028191]),
    ([49.7, 13.4], [49.7000016142, 13.3999995997]),
    ([49.6, 17.3], [49.6000016291, 17.3000015175]),
    ([49.0, 15.5], [49.0000001799, 15.4999990941]),
];

const NKGRF17_GRID: &str = "eur_nkg_nkgrf17vel.tif";
const NKGRF03_GRID: &str = "eur_nkg_nkgrf03vel_realigned.tif";
// printf '58.995 10.955 100 2025\n' | cs2cs -d 9 EPSG:4979 EPSG:7923, through NKG:NO_2020_INTRAPLATE inverted
const CS2CS_4979_TO_7923_AT_2025: [f64; 3] = [58.994999974, 10.954999928, 100.021088704];
const NKG_ETRF14_TO_ETRF93_GRID: &str = "no_kv_NKGETRF14_EPSG7922_2000.tif";
// printf '3233601.0 625912.6 5443734.6 2025\n' | cs2cs -d 9 EPSG:7789 EPSG:4936, through EPSG:8880 ITRF2014 to ETRF2014 (2)
const CS2CS_7789_TO_4936_AT_2025: ([f64; 3], [f64; 3]) = (
    [3_233_601.0, 625_912.6, 5_443_734.6],
    [3_233_601.588625515, 625_912.084675794, 5_443_734.309605214],
);
const GEOCENTRIC_TOLERANCE: f64 = 1e-6;

struct PipelineCase {
    code: &'static str,
    geographic_source: bool,
}

const PIPELINE_CASES: [PipelineCase; 8] = [
    PipelineCase {
        code: "S_JTSK_TO_S_JTSK05",
        geographic_source: false,
    },
    PipelineCase {
        code: "S_JTSK_TO_S_JTSK05_E_N",
        geographic_source: false,
    },
    PipelineCase {
        code: "S_JTSK_E_N_TO_S_JTSK05",
        geographic_source: false,
    },
    PipelineCase {
        code: "S_JTSK_E_N_TO_S_JTSK05_E_N",
        geographic_source: false,
    },
    PipelineCase {
        code: "ETRS89_3D_TO_S_JTSK05_BALTIC_HEIGHT",
        geographic_source: true,
    },
    PipelineCase {
        code: "ETRS89_3D_TO_S_JTSK05_E_N_BALTIC_HEIGHT",
        geographic_source: true,
    },
    PipelineCase {
        code: "ETRS89_3D_TO_S_JTSK_BALTIC_HEIGHT",
        geographic_source: true,
    },
    PipelineCase {
        code: "ETRS89_3D_TO_S_JTSK_E_N_BALTIC_HEIGHT",
        geographic_source: true,
    },
];

fn fixture(file_name: &str) -> String {
    let path = format!(
        "{}/tests/data/proj_string_operations/{file_name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn rows(file_name: &str) -> Vec<[f64; 3]> {
    fixture(file_name)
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

fn assert_close(code: &str, actual: [f64; 3], expected: [f64; 3], geographic: bool) {
    let horizontal_tolerance = if geographic {
        DEGREE_TOLERANCE
    } else {
        METRE_TOLERANCE
    };
    assert!(
        (actual[0] - expected[0]).abs() < horizontal_tolerance
            && (actual[1] - expected[1]).abs() < horizontal_tolerance
            && (actual[2] - expected[2]).abs() < METRE_TOLERANCE,
        "PROJ:{code}: {actual:?} is not {expected:?}"
    );
}

fn registered_grids(grids: &[&str]) -> bool {
    let Some(directory) = proj_data_directory(grids) else {
        return false;
    };
    for grid in grids {
        horizontal_shift_grid::register_from_directory(&directory, grid).unwrap();
    }
    true
}

#[test]
fn each_proj_string_operation_runs_forward_and_inverse_as_cct() {
    if !registered_grids(&[TABLE_GRID, GEOID_GRID]) {
        return;
    }
    for case in PIPELINE_CASES {
        let operation = CandidateOperation::from_registry(OperationCode::Proj(case.code)).unwrap();
        let inverse = operation.inverse().unwrap();
        let file = |kind: &str| format!("proj_{}.{kind}.txt", case.code.to_ascii_lowercase());
        let input = rows(&file("input"));
        let cct_forward = rows(&file("cct_forward"));
        let cct_inverse = rows(&file("cct_inverse"));
        assert!(
            !input.is_empty()
                && input.len() == cct_forward.len()
                && input.len() == cct_inverse.len()
        );
        for (given, expected) in input.iter().zip(&cct_forward) {
            assert_close(
                case.code,
                operation.convert(*given).unwrap(),
                *expected,
                false,
            );
        }
        for (given, expected) in cct_forward.iter().zip(&cct_inverse) {
            assert_close(
                case.code,
                inverse.convert(*given).unwrap(),
                *expected,
                case.geographic_source,
            );
        }
    }
}

fn assert_inverses_take_the_names_and_proj_strings_projinfo_writes(
    fixture_file: &str,
    authority: &str,
    operation_count: usize,
) {
    let expected = fixture(fixture_file);
    let lines: Vec<&str> = expected.lines().collect();
    assert_eq!(lines.len(), operation_count);
    for line in lines {
        let [code, name, proj_string] = line.split('\t').collect::<Vec<_>>()[..] else {
            panic!("{line}");
        };
        let code = format!("{authority}:{code}");
        let inverse = CandidateOperation::from_registry(OperationCode::parse(&code).unwrap())
            .unwrap()
            .inverse()
            .unwrap();
        let CoordinateOperation::ProjString(operation) = inverse.operation() else {
            panic!("{code} is not a PROJ string operation");
        };
        assert_eq!(operation.name, name, "{code}");
        assert_eq!(operation.proj_string, proj_string, "{code}");
    }
}

#[test]
fn inverses_take_the_names_and_proj_strings_projinfo_writes() {
    // the inverse of each operation in projinfo -s target -t source -o PROJJSON
    assert_inverses_take_the_names_and_proj_strings_projinfo_writes(
        "inverses.projinfo.tsv",
        "PROJ",
        PIPELINE_CASES.len(),
    );
}

#[test]
fn nkg_inverses_take_the_names_and_proj_strings_projinfo_writes() {
    // the inverse of each operation in projinfo -s target -t source -o PROJ --single-line --spatial-test intersects --grid-check none
    assert_inverses_take_the_names_and_proj_strings_projinfo_writes(
        "nkg_inverses.projinfo.tsv",
        "NKG",
        16,
    );
}

#[test]
fn s_jtsk_to_s_jtsk05_runs_through_the_grid_as_cs2cs() {
    if !registered_grids(&[TABLE_GRID, GEOID_GRID]) {
        return;
    }
    let candidates = CandidateOperations::new(
        &create_coordinate_reference_system(4156).unwrap(),
        &create_coordinate_reference_system(5228).unwrap(),
    )
    .unwrap();
    for ([latitude, longitude], expected) in CS2CS_4156_TO_5228 {
        let [actual_latitude, actual_longitude, _] =
            candidates.convert([latitude, longitude, 0.0]).unwrap();
        assert!(
            (actual_latitude - expected[0]).abs() < 1e-9
                && (actual_longitude - expected[1]).abs() < 1e-9,
            "{latitude} {longitude}: {actual_latitude} {actual_longitude} is not {expected:?}"
        );
    }
}

#[test]
fn nkg_velocity_operation_runs_forward_and_inverse_as_cct() {
    if !registered_grids(&[NKGRF17_GRID]) {
        return;
    }
    let operation =
        CandidateOperation::from_registry(OperationCode::Nkg("NO_2020_INTRAPLATE")).unwrap();
    let inverse = operation.inverse().unwrap();
    let input = rows("nkg_no_2020_intraplate.input.txt");
    let cct_forward = rows("nkg_no_2020_intraplate.cct_forward.txt");
    let cct_inverse = rows("nkg_no_2020_intraplate.cct_inverse.txt");
    assert!(
        !input.is_empty() && input.len() == cct_forward.len() && input.len() == cct_inverse.len()
    );
    for (given, expected) in input.iter().zip(&cct_forward) {
        assert_close(
            "NO_2020_INTRAPLATE",
            operation.convert(*given).unwrap(),
            *expected,
            false,
        );
    }
    for (given, expected) in cct_forward.iter().zip(&cct_inverse) {
        assert_close(
            "NO_2020_INTRAPLATE",
            inverse.convert(*given).unwrap(),
            *expected,
            false,
        );
    }
}

#[test]
fn wgs84_3d_to_etrf93_at_an_epoch_runs_the_nkg_velocity_chain_as_cs2cs() {
    if !registered_grids(&[NKGRF17_GRID, NKGRF03_GRID]) {
        return;
    }
    let candidates = CandidateOperations::at_epoch(
        &create_coordinate_reference_system(4979).unwrap(),
        &create_coordinate_reference_system(7923).unwrap(),
        2025.0,
    )
    .unwrap();
    let actual = candidates.convert([58.995, 10.955, 100.0]).unwrap();
    let expected = CS2CS_4979_TO_7923_AT_2025;
    assert!(
        (actual[0] - expected[0]).abs() < 1e-9
            && (actual[1] - expected[1]).abs() < 1e-9
            && (actual[2] - expected[2]).abs() < 1e-6,
        "{actual:?} is not {expected:?}"
    );
}

fn assert_nkg_operation_runs_forward_and_inverse_as_cct(code: &str, epoch: Option<f64>) {
    // cct -d 12 NKG:<code> < <name>.input.txt > <name>.cct_forward.txt, then cct -I -d 12 NKG:<code> on that output
    let operation = CandidateOperation::from_registry(OperationCode::Nkg(code)).unwrap();
    let inverse = operation.inverse().unwrap();
    let (operation, inverse) = match epoch {
        Some(epoch) => (operation.at_epoch(epoch), inverse.at_epoch(epoch)),
        None => (operation, inverse),
    };
    let file = |kind: &str| format!("nkg_{}.{kind}.txt", code.to_ascii_lowercase());
    let input = rows(&file("input"));
    let cct_forward = rows(&file("cct_forward"));
    let cct_inverse = rows(&file("cct_inverse"));
    assert!(
        !input.is_empty() && input.len() == cct_forward.len() && input.len() == cct_inverse.len()
    );
    let close = |actual: [f64; 3], expected: [f64; 3]| {
        assert!(
            actual
                .iter()
                .zip(expected)
                .all(|(value, expected)| (value - expected).abs() < GEOCENTRIC_TOLERANCE),
            "NKG:{code}: {actual:?} is not {expected:?}"
        );
    };
    for (given, expected) in input.iter().zip(&cct_forward) {
        close(operation.convert(*given).unwrap(), *expected);
    }
    for (given, expected) in cct_forward.iter().zip(&cct_inverse) {
        close(inverse.convert(*given).unwrap(), *expected);
    }
}

#[test]
fn nkg_helmert_from_an_nkg_crs_runs_forward_and_inverse_as_cct() {
    assert_nkg_operation_runs_forward_and_inverse_as_cct("P1_2008_NO", None);
}

#[test]
fn nkg_xyz_grid_shift_runs_forward_and_inverse_as_cct() {
    if !registered_grids(&[NKG_ETRF14_TO_ETRF93_GRID]) {
        return;
    }
    assert_nkg_operation_runs_forward_and_inverse_as_cct("NKG_ETRF14_ETRF93_2000", None);
}

#[test]
fn nkg_concatenated_operation_through_an_nkg_crs_runs_forward_and_inverse_as_cct() {
    if !registered_grids(&[NKG_ETRF14_TO_ETRF93_GRID, NKGRF17_GRID]) {
        return;
    }
    assert_nkg_operation_runs_forward_and_inverse_as_cct("ITRF2014_TO_NO", Some(2025.0));
}

#[test]
fn itrf2014_to_etrs89_in_norway_at_an_epoch_runs_through_nkg_etrf14_as_cs2cs() {
    if !registered_grids(&[NKG_ETRF14_TO_ETRF93_GRID, NKGRF17_GRID]) {
        return;
    }
    let candidates = CandidateOperations::at_epoch(
        &create_coordinate_reference_system(7789).unwrap(),
        &create_coordinate_reference_system(4936).unwrap(),
        2025.0,
    )
    .unwrap();
    let (input, expected) = CS2CS_7789_TO_4936_AT_2025;
    let actual = candidates.convert(input).unwrap();
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(value, expected)| (value - expected).abs() < GEOCENTRIC_TOLERANCE),
        "{actual:?} is not {expected:?}"
    );
}
