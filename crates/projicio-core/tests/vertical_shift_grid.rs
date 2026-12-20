#![cfg(feature = "registry")]

use std::env::VarError;
use std::path::Path;

use projicio_core::horizontal_shift_grid::{
    self, VerticalGridShift, is_vertical_grid_method, vertical_grid_transformation_from_epsg_method,
};
use projicio_core::iso19111::method_and_parameter_codes::{
    PARAMETER_GEOID_CORRECTION_FILE, PARAMETER_GEOID_MODEL_DIFFERENCE_FILE,
    PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE, PARAMETER_VERTICAL_OFFSET_FILE,
};
use projicio_core::{Ellipsoid, Error, grid_transformation_from_epsg_method};

struct VerticalMethod {
    code: i32,
    name: &'static str,
}

// method codes and names as proj.db's grid_transformation table gives them
const GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT_EGM: VerticalMethod = VerticalMethod {
    code: 9661,
    name: "Geographic3D to GravityRelatedHeight (EGM)",
};
const GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT_GTX: VerticalMethod = VerticalMethod {
    code: 9665,
    name: "Geographic3D to GravityRelatedHeight (gtx)",
};
const GEOGRAPHIC3D_TO_DEPTH_GTX: VerticalMethod = VerticalMethod {
    code: 1121,
    name: "Geographic3D to Depth (gtx)",
};
const GEOGRAPHIC3D_TO_DEPTH_TXT: VerticalMethod = VerticalMethod {
    code: 1116,
    name: "Geographic3D to Depth (txt)",
};
const VERTCON: VerticalMethod = VerticalMethod {
    code: 9658,
    name: "Vertical Offset by Grid Interpolation (VERTCON)",
};
const VERTICAL_OFFSET_BY_GRID_INTERPOLATION_GTX: VerticalMethod = VerticalMethod {
    code: 1084,
    name: "Vertical Offset by Grid Interpolation (gtx)",
};
const VERTICAL_CHANGE_BY_GEOID_GRID_DIFFERENCE_NRCAN: VerticalMethod = VerticalMethod {
    code: 1126,
    name: "Vertical change by geoid grid difference (NRCan)",
};
const NTV2: VerticalMethod = VerticalMethod {
    code: 9615,
    name: "NTv2",
};

fn vertical_shift(
    method: &VerticalMethod,
    grid_files: &[(i32, &str)],
) -> Result<VerticalGridShift, Error> {
    vertical_grid_transformation_from_epsg_method(method.code, method.name, grid_files)
}

fn ntv2_shift_error(grid_name: &str) -> String {
    // grid_transformation_from_epsg_method's codes are u32: method 9615 is NTv2, parameter 8656 the latitude and longitude difference file
    grid_transformation_from_epsg_method(
        9615,
        &[(8656, grid_name)],
        &Ellipsoid::GRS80,
        &Ellipsoid::GRS80,
        None,
    )
    .err()
    .unwrap()
    .to_string()
}

const PROJ_DATA: &str = "/usr/share/proj";
// names the directory holding the grids, and turns a missing grid into a failure
const GRID_DIRECTORY_VARIABLE: &str = "PROJICIO_PROJ_DATA_DIR";
// cct -d 9 rounds heights to a nanometre
const CCT_TOLERANCE_METRES: f64 = 1e-8;

// cct rows: longitude and latitude in degrees, the height, then the heights after EPSG's forward and inverse directions
const EGM96_CCT: [[f64; 5]; 5] = [
    [
        2.350000000,
        48.850000000,
        100.000000000,
        55.433092041,
        144.566907959,
    ],
    [
        -122.418300000,
        37.775000000,
        50.000000000,
        82.241033815,
        17.758966185,
    ],
    [
        139.691700000,
        35.689500000,
        0.000000000,
        -36.792476051,
        36.792476051,
    ],
    [
        -45.125000000,
        -12.375000000,
        -20.000000000,
        -5.493301153,
        -34.506698847,
    ],
    [
        179.900000000,
        -80.100000000,
        1000.000000000,
        1052.312272491,
        947.687727509,
    ],
];
const VERTCON_WEST_CCT: [[f64; 5]; 4] = [
    [
        -122.418300000,
        37.775000000,
        10.000000000,
        10.835168168,
        9.164831832,
    ],
    [
        -111.891000000,
        40.760800000,
        1300.000000000,
        1300.942983745,
        1299.057016255,
    ],
    [
        -104.990300000,
        39.739200000,
        1600.000000000,
        1600.917623351,
        1599.082376649,
    ],
    [
        -118.243700000,
        34.052200000,
        0.000000000,
        0.782224355,
        -0.782224355,
    ],
];
const HT2_1997_TO_CGG2013A_CCT: [[f64; 5]; 3] = [
    [
        -75.697200000,
        45.421500000,
        100.000000000,
        99.680188361,
        100.319811639,
    ],
    [
        -123.120700000,
        49.282700000,
        20.000000000,
        20.128809993,
        19.871190007,
    ],
    [
        -114.071900000,
        51.044700000,
        1045.000000000,
        1045.159468461,
        1044.840531539,
    ],
];

fn register_proj_data_grid(grid_name: &str) -> bool {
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
            "{grid_path} is absent, and {GRID_DIRECTORY_VARIABLE} is set"
        );
        println!("skipped: {grid_path} is absent, proj-data is not installed");
        return false;
    }
    horizontal_shift_grid::register_file(grid_name, &grid_path).unwrap();
    true
}

fn assert_matches_cct(context: &str, shift: &VerticalGridShift, rows: &[[f64; 5]]) {
    for row in rows {
        let [longitude, latitude, height, forward, inverse] = *row;
        let longitude = longitude.to_radians();
        let latitude = latitude.to_radians();
        let got_forward = shift.forward(longitude, latitude, height).unwrap();
        let got_inverse = shift.inverse(longitude, latitude, height).unwrap();
        assert!(
            (got_forward - forward).abs() < CCT_TOLERANCE_METRES
                && (got_inverse - inverse).abs() < CCT_TOLERANCE_METRES,
            "{context} at {row:?}: forward {got_forward}, inverse {got_inverse}"
        );
    }
}

#[test]
fn egm96_geoid_model_subtracts_the_undulation_going_forward_as_cct_does() {
    if !register_proj_data_grid("us_nga_egm96_15.tif") {
        return;
    }
    // proj.db gives us_nga_egm96_15.tif as the alternative to epsg's WW15MGH.GRD
    let shift = vertical_shift(
        &GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT_EGM,
        &[(PARAMETER_GEOID_CORRECTION_FILE, "WW15MGH.GRD")],
    )
    .unwrap();
    assert_matches_cct("EGM96", &shift, &EGM96_CCT);
}

#[test]
fn vertcon_west_adds_its_offsets_in_metres_from_the_geotiff_as_cct_does() {
    let grid_name = "us_noaa_vertconw.tif";
    if !register_proj_data_grid(grid_name) {
        return;
    }
    let shift =
        vertical_shift(&VERTCON, &[(PARAMETER_VERTICAL_OFFSET_FILE, "vertconw.94")]).unwrap();
    assert_matches_cct("VERTCON west", &shift, &VERTCON_WEST_CCT);

    let (longitude, latitude) = (10.0_f64.to_radians(), 45.0_f64.to_radians());
    for result in [
        shift.forward(longitude, latitude, 0.0),
        shift.inverse(longitude, latitude, 0.0),
    ] {
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains(grid_name) && error.contains("outside"),
            "{error}"
        );
    }

    // us_noaa_vertconw.tif has one band, and horizontal shift grids need two
    let error = ntv2_shift_error(grid_name);
    assert!(
        error.contains(grid_name) && error.contains("At least 2 samples per pixel needed"),
        "{error}"
    );
}

#[test]
fn nrcan_geoid_difference_grid_subtracts_its_values_as_cct_does() {
    if !register_proj_data_grid("ca_nrc_HT2_1997_CGG2013a.tif") {
        return;
    }
    let shift = vertical_shift(
        &VERTICAL_CHANGE_BY_GEOID_GRID_DIFFERENCE_NRCAN,
        &[(
            PARAMETER_GEOID_MODEL_DIFFERENCE_FILE,
            "HT2_1997_CGG2013a.byn",
        )],
    )
    .unwrap();
    assert_matches_cct("HT2_1997 to CGG2013a", &shift, &HT2_1997_TO_CGG2013A_CCT);
}

const GTX_SOUTH_DEGREES: f64 = 50.0;
const GTX_WEST_DEGREES: f64 = 10.0;
const GTX_LATITUDE_STEP_DEGREES: f64 = 0.5;
const GTX_LONGITUDE_STEP_DEGREES: f64 = 0.25;

// heights row by row from the south, column plus ten times row, with gtx's nodata value in the north east corner
const GTX_HEIGHTS: [[f32; 4]; 3] = [
    [0.0, 1.0, 2.0, 3.0],
    [10.0, 11.0, 12.0, 13.0],
    [20.0, 21.0, 22.0, -88.8888],
];

fn gtx(heights: &[[f32; 4]; 3]) -> Vec<u8> {
    // gtx starts with south latitude, west longitude, latitude step and longitude step in degrees, then the row and column counts, all big-endian
    let mut bytes = Vec::new();
    for value in [
        GTX_SOUTH_DEGREES,
        GTX_WEST_DEGREES,
        GTX_LATITUDE_STEP_DEGREES,
        GTX_LONGITUDE_STEP_DEGREES,
    ] {
        bytes.extend(value.to_be_bytes());
    }
    for count in [heights.len(), heights[0].len()] {
        bytes.extend((count as i32).to_be_bytes());
    }
    for height in heights.iter().flatten() {
        bytes.extend(height.to_be_bytes());
    }
    bytes
}

// cct rows on data/vertical_shift_grid/projicio-test-offsets.gtx, which gtx(&GTX_HEIGHTS) writes: longitude and latitude in degrees, the height, then the heights after vgridshift's forward and inverse directions
const GTX_VGRIDSHIFT_CCT: [[f64; 5]; 5] = [
    [10.25, 50.5, 100.0, 111.000000000, 89.000000000],
    [10.125, 50.25, 100.0, 105.500000000, 94.500000000],
    [10.0625, 50.375, 100.0, 107.750000000, 92.250000000],
    [10.6, 50.1, 100.0, 104.400000000, 95.600000000],
    [10.625, 50.75, 0.0, 15.666666667, -15.666666667],
];

fn gtx_shift(method: &VerticalMethod, parameter_code: i32, name: &str) -> VerticalGridShift {
    vertical_shift(method, &[(parameter_code, name)])
        .unwrap_or_else(|error| panic!("EPSG method {} on {name}: {error}", method.code))
}

#[test]
fn gtx_offsets_and_geoid_models_run_as_cct_runs_vgridshift() {
    let name = "projicio-test-offsets.gtx";
    let bytes = include_bytes!("data/vertical_shift_grid/projicio-test-offsets.gtx");
    assert_eq!(gtx(&GTX_HEIGHTS), bytes);
    horizontal_shift_grid::register_bytes(name, bytes).unwrap();
    let offset = gtx_shift(
        &VERTICAL_OFFSET_BY_GRID_INTERPOLATION_GTX,
        PARAMETER_VERTICAL_OFFSET_FILE,
        name,
    );
    // the last row lies in a cell with gtx's nodata value in one corner
    assert_matches_cct("GTX vertical offset", &offset, &GTX_VGRIDSHIFT_CCT);
    // singleoperation.cpp runs a geoid model forward as vgridshift's inverse
    let geoid_rows = GTX_VGRIDSHIFT_CCT.map(|[longitude, latitude, height, forward, inverse]| {
        [longitude, latitude, height, inverse, forward]
    });
    for method in [
        &GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT_GTX,
        &GEOGRAPHIC3D_TO_DEPTH_GTX,
        &GEOGRAPHIC3D_TO_DEPTH_TXT,
    ] {
        let geoid = gtx_shift(method, PARAMETER_GEOID_CORRECTION_FILE, name);
        assert_matches_cct(method.name, &geoid, &geoid_rows);
    }
}

#[test]
fn gtx_points_outside_the_grid_or_in_cells_without_data_raise_naming_the_grid() {
    let name = "projicio-test-outside.gtx";
    horizontal_shift_grid::register_bytes(name, &gtx(&GTX_HEIGHTS)).unwrap();
    let offset = gtx_shift(
        &VERTICAL_OFFSET_BY_GRID_INTERPOLATION_GTX,
        PARAMETER_VERTICAL_OFFSET_FILE,
        name,
    );
    for (longitude, latitude) in [(9.0, 50.5), (11.0, 50.5), (10.5, 49.0), (10.5, 51.5)] {
        let (lambda, phi) = (f64::to_radians(longitude), f64::to_radians(latitude));
        for result in [
            offset.forward(lambda, phi, 0.0),
            offset.inverse(lambda, phi, 0.0),
        ] {
            let error = result.unwrap_err().to_string();
            assert!(error.contains(name) && error.contains("outside"), "{error}");
        }
    }

    let no_data_name = "projicio-test-no-data.gtx";
    // gtx heights past 1000 metres count as nodata
    horizontal_shift_grid::register_bytes(no_data_name, &gtx(&[[5000.0; 4]; 3])).unwrap();
    let no_data = gtx_shift(
        &VERTICAL_OFFSET_BY_GRID_INTERPOLATION_GTX,
        PARAMETER_VERTICAL_OFFSET_FILE,
        no_data_name,
    );
    let error = no_data
        .forward(10.3_f64.to_radians(), 50.3_f64.to_radians(), 0.0)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(no_data_name) && error.contains("no data"),
        "{error}"
    );
}

#[test]
fn gtx_registration_refuses_a_truncated_file_and_serves_no_horizontal_method() {
    let truncated_name = "projicio-test-truncated.gtx";
    let bytes = gtx(&GTX_HEIGHTS);
    let error = horizontal_shift_grid::register_bytes(truncated_name, &bytes[..bytes.len() - 4])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(truncated_name) && error.contains("file ends"),
        "{error}"
    );
    assert!(!horizontal_shift_grid::is_registered(truncated_name));

    let name = "projicio-test-heights.gtx";
    horizontal_shift_grid::register_bytes(name, &bytes).unwrap();
    let error = ntv2_shift_error(name);
    assert!(error.contains(name) && error.contains("GTX"), "{error}");
}

#[test]
fn missing_grid_raises_naming_every_name_that_satisfies_it() {
    let error = vertical_shift(&VERTCON, &[(PARAMETER_VERTICAL_OFFSET_FILE, "vertconc.94")])
        .err()
        .unwrap()
        .to_string();
    for name in ["us_noaa_vertconc.tif", "vertconc.gtx", "vertconc.94"] {
        assert!(error.contains(name), "{error}");
    }
}

fn vertical_grid_error(method: &VerticalMethod, grid_files: &[(i32, &str)]) -> String {
    vertical_shift(method, grid_files)
        .err()
        .unwrap()
        .to_string()
}

#[test]
fn vertical_grid_methods_are_recognised_and_other_methods_raise_naming_the_method() {
    for method in [
        &GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT_EGM,
        &VERTCON,
        &VERTICAL_OFFSET_BY_GRID_INTERPOLATION_GTX,
        &VERTICAL_CHANGE_BY_GEOID_GRID_DIFFERENCE_NRCAN,
        &GEOGRAPHIC3D_TO_DEPTH_GTX,
        &GEOGRAPHIC3D_TO_DEPTH_TXT,
    ] {
        assert!(
            is_vertical_grid_method(method.code, method.name),
            "{}",
            method.code
        );
    }
    assert!(!is_vertical_grid_method(NTV2.code, NTV2.name));
    // isGeographic3DToGravityRelatedHeight takes any method whose name starts this way, coded or not
    assert!(is_vertical_grid_method(
        1082,
        "Geographic3D to GravityRelatedHeight (txt)"
    ));

    let error = vertical_grid_error(
        &NTV2,
        &[(PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE, "ntv2_0.gsb")],
    );
    assert!(
        error.contains("9615") && error.contains("not a vertical grid method"),
        "{error}"
    );
    let error = vertical_grid_error(&GEOGRAPHIC3D_TO_GRAVITY_RELATED_HEIGHT_EGM, &[]);
    assert!(error.contains("9661") && error.contains("8666"), "{error}");
}
