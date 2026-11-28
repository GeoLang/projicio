#![cfg(feature = "registry")]

mod cct_fixtures;

use std::env::VarError;
use std::path::Path;

use cct_fixtures::{EpsgCase, check_against_cct};
use projicio_core::GeodeticCoord;

const PROJ_DATA: &str = "/usr/share/proj";
// names the directory holding the grids, and turns a missing grid into a failure
const GRID_DIRECTORY_VARIABLE: &str = "PROJICIO_PROJ_DATA_DIR";
// a millimetre of latitude, and less than one of longitude
const ONE_MILLIMETRE_IN_DEGREES: f64 = 1e-3 / 111_320.0;

fn check_proj_data_grid(code: u32, grid_name: &str, outside: GeodeticCoord) {
    let required_directory = match std::env::var(GRID_DIRECTORY_VARIABLE) {
        Ok(directory) => Some(directory),
        Err(VarError::NotPresent) => None,
        Err(error) => panic!("{GRID_DIRECTORY_VARIABLE}: {error}"),
    };
    let directory = required_directory.as_deref().unwrap_or(PROJ_DATA);
    let grid_path = format!("{directory}/{grid_name}");
    if !Path::new(&grid_path).is_file() {
        assert!(
            required_directory.is_none(),
            "EPSG:{code}: {grid_path} is absent, and {GRID_DIRECTORY_VARIABLE} is set"
        );
        println!("skipped EPSG:{code}: {grid_path} is absent, proj-data is not installed");
        return;
    }
    let transformation = check_against_cct(EpsgCase {
        code,
        grid_name,
        grid_path: &grid_path,
        tolerance_degrees: ONE_MILLIMETRE_IN_DEGREES,
    });
    for result in [
        transformation.forward(outside, None),
        transformation.inverse(outside, None),
    ] {
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains(grid_name) && error.contains("outside"),
            "EPSG:{code}: {error}"
        );
    }
}

fn degrees(longitude: f64, latitude: f64) -> GeodeticCoord {
    GeodeticCoord {
        longitude: longitude.to_radians(),
        latitude: latitude.to_radians(),
        height: 0.0,
    }
}

#[test]
fn ntv2_nad27_to_nad83_canada_reads_its_subgrids_from_geotiff_ifds() {
    check_proj_data_grid(1313, "ca_nrc_ntv2_0.tif", degrees(10.0, 45.0));
}

#[test]
fn ntv2_rgf93_to_ntf_runs_the_geotiff_in_reverse() {
    check_proj_data_grid(15958, "fr_ign_ntf_r93.tif", degrees(-100.0, 45.0));
}

#[test]
fn nadcon_nad27_to_nad83_conus_from_geotiff() {
    check_proj_data_grid(1241, "us_noaa_conus.tif", degrees(10.0, 45.0));
}

#[test]
fn ntv1_nad27_to_nad83_canada_from_geotiff() {
    check_proj_data_grid(1312, "ca_nrc_ntv1_can.tif", degrees(10.0, 45.0));
}

#[test]
fn nadcon5_nad27_to_nad83_conus_interpolates_biquadratically() {
    check_proj_data_grid(
        8555,
        "us_noaa_nadcon5_nad27_nad83_1986_conus.tif",
        degrees(10.0, 45.0),
    );
}

#[test]
fn ign_geocentric_grid_ntf_to_rgf93() {
    check_proj_data_grid(9327, "fr_ign_gr3df97a.tif", degrees(-100.0, 45.0));
}
