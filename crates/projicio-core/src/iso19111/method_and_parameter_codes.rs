// adapted from PROJ src/proj_constants.h and src/iso19111/operation/singleoperation.cpp (Transformation::isGeographic3DToGravityRelatedHeight, isRegularVerticalGridMethod) (MIT), see LICENSES/PROJ-MIT.txt

pub const METHOD_LONGITUDE_ROTATION: i32 = 9601;
pub const METHOD_GEOGRAPHIC_GEOCENTRIC: i32 = 9602;
pub const METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC: i32 = 1031;
pub const METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D: i32 = 9603;
pub const METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D: i32 = 1035;
pub const METHOD_GEOGRAPHIC_2D_OFFSETS: i32 = 9619;
pub const METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS: i32 = 9618;
pub const METHOD_GEOGRAPHIC_3D_OFFSETS: i32 = 9660;
pub const METHOD_CARTESIAN_GRID_OFFSETS: i32 = 9656;
pub const METHOD_AXIS_ORDER_REVERSAL_2D: i32 = 9843;
pub const METHOD_AXIS_ORDER_REVERSAL_3D: i32 = 9844;
pub const METHOD_VERTICAL_OFFSET: i32 = 9616;
pub const METHOD_VERTICAL_OFFSET_AND_SLOPE: i32 = 1046;
pub const METHOD_CHANGE_VERTICAL_UNIT: i32 = 1069;
pub const METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR: i32 = 1104;
pub const METHOD_HEIGHT_DEPTH_REVERSAL: i32 = 1068;
pub const METHOD_NADCON: i32 = 9613;
pub const METHOD_NTV1: i32 = 9614;
pub const METHOD_NTV2: i32 = 9615;
pub const METHOD_NADCON5_2D: i32 = 1074;
pub const METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN: i32 = 1087;
pub const METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON: i32 = 1137;
pub const METHOD_CARTESIAN_GRID_OFFSETS_BY_TIN_INTERPOLATION_JSON: i32 = 1138;
pub const METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON: i32 = 1145;
pub const METHOD_VERTCON: i32 = 9658;

pub const PARAMETER_LATITUDE_OFFSET: i32 = 8601;
pub const PARAMETER_LONGITUDE_OFFSET: i32 = 8602;
pub const PARAMETER_VERTICAL_OFFSET: i32 = 8603;
pub const PARAMETER_GEOID_HEIGHT: i32 = 8604;
pub const PARAMETER_ORDINATE_1_EVAL_POINT: i32 = 8617;
pub const PARAMETER_ORDINATE_2_EVAL_POINT: i32 = 8618;
pub const PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE: i32 = 8656;
pub const PARAMETER_GEOID_CORRECTION_FILE: i32 = 8666;
pub const PARAMETER_EASTING_OFFSET: i32 = 8728;
pub const PARAMETER_NORTHING_OFFSET: i32 = 8729;
pub const PARAMETER_VERTICAL_OFFSET_FILE: i32 = 8732;
pub const PARAMETER_GEOID_MODEL_DIFFERENCE_FILE: i32 = 1063;
pub const PARAMETER_UNIT_CONVERSION_SCALAR: i32 = 1051;

// proj_constants.h names of methods PROJ gives grid transformations in place of EPSG's
pub const HORIZONTAL_SHIFT_GTIFF: &str = "HORIZONTAL_SHIFT_GTIFF";
pub const GENERAL_SHIFT_GTIFF: &str = "GENERAL_SHIFT_GTIFF";
pub const CTABLE2: &str = "CTABLE2";
// proj_constants.h PROJ_WKT2_NAME_METHOD_HEIGHT_TO_GEOG3D, the method of a BoundCRS from a vertical CRS
pub const HEIGHT_TO_GEOGRAPHIC_3D: &str = "GravityRelatedHeight to Geographic3D";
// proj_constants.h PROJ_WKT2_PARAMETER_LATITUDE_LONGITUDE_ELLIPOISDAL_HEIGHT_DIFFERENCE_FILE
pub const LATITUDE_LONGITUDE_ELLIPSOIDAL_HEIGHT_DIFFERENCE_FILE: &str =
    "Latitude, longitude and ellipsoidal height difference file";

const GEOGRAPHIC_3D_TO_GRAVITY_RELATED_HEIGHT_METHODS: [i32; 42] = [
    1025, 1030, 1045, 1047, 1048, 1050, 1059, 1088, 1060, 1072, 1073, 1081, 1083, 1089, 1090, 1091,
    1092, 1093, 1094, 1095, 1096, 1097, 1098, 1100, 1103, 1105, 1109, 1110, 1115, 1118, 1122, 1124,
    1126, 1127, 1128, 1135, 9661, 9662, 9663, 9664, 9665, 9635,
];

pub fn is_geographic_3d_to_gravity_related_height(method_code: i32, method_name: &str) -> bool {
    // proj's Transformation::isGeographic3DToGravityRelatedHeight on an EPSG method, compared without case
    method_name
        .to_ascii_lowercase()
        .starts_with("geographic3d to gravityrelatedheight")
        || GEOGRAPHIC_3D_TO_GRAVITY_RELATED_HEIGHT_METHODS.contains(&method_code)
}

pub fn regular_vertical_grid_offset_sign(method_code: i32) -> Option<f64> {
    // proj's isRegularVerticalGridMethod, where NRCan grids hold the value to subtract
    match method_code {
        1112 | 1126 => Some(-1.0),
        1071 | 1080 | 1084 | 1085 | 1129 | 1101 => Some(1.0),
        _ => None,
    }
}
