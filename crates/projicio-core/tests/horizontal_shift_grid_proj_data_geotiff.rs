#![cfg(feature = "registry")]

mod cct_fixtures;
mod proj_data;

use cct_fixtures::{EpsgCase, check_against_cct};
use proj_data::proj_data_directory;
use projicio_core::GeodeticCoord;

// a millimetre of latitude, and less than one of longitude
const ONE_MILLIMETRE_IN_DEGREES: f64 = 1e-3 / 111_320.0;

fn check_proj_data_grid(code: u32, grid_name: &str, outside: GeodeticCoord) {
    let Some(directory) = proj_data_directory(&[grid_name]) else {
        return;
    };
    let grid_path = directory.join(grid_name);
    let transformation = check_against_cct(EpsgCase {
        code,
        grid_name,
        grid_path: grid_path.to_str().unwrap(),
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
