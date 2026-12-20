#![cfg(feature = "registry")]

mod cct_fixtures;

use cct_fixtures::{EpsgCase, check_against_cct};

const DEGREE_TOLERANCE: f64 = 1e-9;

fn check(code: u32, grid_name: &str) {
    check_against_cct(EpsgCase {
        code,
        grid_name,
        grid_path: &format!(
            "{}/tests/data/proj-gie/tests/{grid_name}",
            env!("CARGO_MANIFEST_DIR")
        ),
        tolerance_degrees: DEGREE_TOLERANCE,
    });
}

#[test]
fn ntv2_rgf93_to_ntf_runs_proj_file_in_reverse() {
    check(15958, "ntf_r93.gsb");
}

#[test]
fn nadcon_nad27_to_nad83_conus() {
    check(1241, "conus");
}

#[test]
fn ntv1_nad27_to_nad83_canada() {
    check(1312, "ntv1_can.dat");
}
