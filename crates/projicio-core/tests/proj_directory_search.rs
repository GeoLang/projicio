#![cfg(feature = "registry")]

mod proj_data;

use proj_data::proj_data_directory;
use projicio_core::{Coord3d, Transform, horizontal_shift_grid};

// cs2cs -d 12 EPSG:4979 EPSG:5773 at 48.85 2.35 100, with proj.db and us_nga_egm96_15.tif alone in PROJ_DATA and PROJ_NETWORK=OFF
const CS2CS_4979_5773_HEIGHT: f64 = 55.433_092_041_016;

#[test]
fn grids_in_proj_data_are_found_and_read_when_an_operation_uses_them() {
    let Some(directory) = proj_data_directory(&["us_nga_egm96_15.tif"]) else {
        return;
    };
    // rust 2024 makes set_var unsafe because another thread can read the environment at the same time, and this file holds one test
    unsafe {
        std::env::set_var("PROJ_DATA", &directory);
        std::env::set_var("PROJ_SKIP_READ_USER_WRITABLE_DIRECTORY", "YES");
    }
    assert!(!horizontal_shift_grid::is_available("us_nga_egm96_15.tif"));
    horizontal_shift_grid::search_proj_directories();
    assert!(horizontal_shift_grid::is_available("us_nga_egm96_15.tif"));
    assert!(!horizontal_shift_grid::is_registered("us_nga_egm96_15.tif"));
    let transform = Transform::new("EPSG:4979", "EPSG:5773").unwrap();
    let height = transform
        .convert(Coord3d::new(2.35, 48.85, 100.0))
        .unwrap()
        .z;
    assert!((height - CS2CS_4979_5773_HEIGHT).abs() < 1e-6, "{height}");
    assert!(horizontal_shift_grid::is_registered("us_nga_egm96_15.tif"));
}
