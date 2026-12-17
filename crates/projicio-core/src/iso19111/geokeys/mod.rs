// adapted from GDAL frmts/gtiff/libgeotiff/geokeys.inc, geo_ctrans.inc and geovalues.h (MIT), see LICENSES/GDAL-MIT.txt

mod read;
mod write;

use geotiff_reader::{GeoKeyDirectory, GeoKeyValue};

use crate::Error;
use crate::iso19111::crs::Crs;

const GT_CITATION_KEY: u16 = 1026;
const GEODETIC_CITATION_KEY: u16 = 2049;
const GEODETIC_DATUM_KEY: u16 = 2050;
const PRIME_MERIDIAN_KEY: u16 = 2051;
const GEOG_LINEAR_UNITS_KEY: u16 = 2052;
const GEOG_LINEAR_UNIT_SIZE_KEY: u16 = 2053;
const GEOG_ANGULAR_UNITS_KEY: u16 = 2054;
const GEOG_ANGULAR_UNIT_SIZE_KEY: u16 = 2055;
const ELLIPSOID_KEY: u16 = 2056;
const ELLIPSOID_SEMI_MAJOR_AXIS_KEY: u16 = 2057;
const ELLIPSOID_SEMI_MINOR_AXIS_KEY: u16 = 2058;
const ELLIPSOID_INVERSE_FLATTENING_KEY: u16 = 2059;
const PRIME_MERIDIAN_LONGITUDE_KEY: u16 = 2061;
const GEOG_TOWGS84_KEY: u16 = 2062;
const PROJECTED_CITATION_KEY: u16 = 3073;
const PROJECTION_KEY: u16 = 3074;
const PROJ_METHOD_KEY: u16 = 3075;
const PROJ_LINEAR_UNITS_KEY: u16 = 3076;
const PROJ_LINEAR_UNIT_SIZE_KEY: u16 = 3077;
const PROJ_STANDARD_PARALLEL_1_KEY: u16 = 3078;
const PROJ_STANDARD_PARALLEL_2_KEY: u16 = 3079;
const PROJ_NATURAL_ORIGIN_LONGITUDE_KEY: u16 = 3080;
const PROJ_NATURAL_ORIGIN_LATITUDE_KEY: u16 = 3081;
const PROJ_FALSE_EASTING_KEY: u16 = 3082;
const PROJ_FALSE_NORTHING_KEY: u16 = 3083;
const PROJ_FALSE_ORIGIN_LONGITUDE_KEY: u16 = 3084;
const PROJ_FALSE_ORIGIN_LATITUDE_KEY: u16 = 3085;
const PROJ_FALSE_ORIGIN_EASTING_KEY: u16 = 3086;
const PROJ_FALSE_ORIGIN_NORTHING_KEY: u16 = 3087;
const PROJ_CENTER_LONGITUDE_KEY: u16 = 3088;
const PROJ_CENTER_LATITUDE_KEY: u16 = 3089;
const PROJ_CENTER_EASTING_KEY: u16 = 3090;
const PROJ_CENTER_NORTHING_KEY: u16 = 3091;
const PROJ_SCALE_AT_NATURAL_ORIGIN_KEY: u16 = 3092;
const PROJ_SCALE_AT_CENTER_KEY: u16 = 3093;
const PROJ_AZIMUTH_ANGLE_KEY: u16 = 3094;
const PROJ_STRAIGHT_VERTICAL_POLE_LONGITUDE_KEY: u16 = 3095;
const PROJ_RECTIFIED_GRID_ANGLE_KEY: u16 = 3096;
const VERTICAL_CRS_KEY: u16 = 4096;
const VERTICAL_CITATION_KEY: u16 = 4097;
const VERTICAL_DATUM_KEY: u16 = 4098;
const VERTICAL_UNITS_KEY: u16 = 4099;
// gt_wkt_srs.cpp ProjLinearUnitsInterpCorrectGeoKey, a GDAL private key
const PROJ_LINEAR_UNITS_INTERPRETATION_CORRECT_KEY: u16 = 3059;

const MODEL_TYPE_GEOCENTRIC: u16 = 3;

const ANGULAR_RADIAN: u16 = 9101;
const ANGULAR_DEGREE: u16 = 9102;
const ANGULAR_ARC_MINUTE: u16 = 9103;
const ANGULAR_ARC_SECOND: u16 = 9104;
const ANGULAR_GRAD: u16 = 9105;
const ANGULAR_GON: u16 = 9106;

const LINEAR_METRE: u16 = 9001;
const LINEAR_FOOT: u16 = 9002;
const LINEAR_US_SURVEY_FOOT: u16 = 9003;

const DATUM_NORTH_AMERICAN_1927: i32 = 6267;
const DATUM_NORTH_AMERICAN_1983: i32 = 6269;
const DATUM_WGS84: i32 = 6326;

const GEOGRAPHIC_NAD27: i32 = 4267;
const GEOGRAPHIC_NAD83: i32 = 4269;
const GEOGRAPHIC_WGS84: i32 = 4326;

// gt_wkt_srs.cpp SRS_UA_DEGREE_CONV, the radians in a degree as OGR writes it
pub(super) const DEGREE_IN_RADIANS: f64 = 0.0174532925199433;
const WGS84_SEMI_MAJOR_AXIS: f64 = 6378137.0;
const WGS84_INVERSE_FLATTENING: f64 = 298.257223563;

mod coordinate_transformation {
    pub(super) const TRANSVERSE_MERCATOR: i32 = 1;
    pub(super) const OBLIQUE_MERCATOR: i32 = 3;
    pub(super) const OBLIQUE_MERCATOR_LABORDE: i32 = 4;
    pub(super) const OBLIQUE_MERCATOR_ROSENMUND: i32 = 5;
    pub(super) const MERCATOR: i32 = 7;
    pub(super) const LAMBERT_CONFORMAL_CONIC_2SP: i32 = 8;
    pub(super) const LAMBERT_CONFORMAL_CONIC_1SP: i32 = 9;
    pub(super) const LAMBERT_AZIMUTHAL_EQUAL_AREA: i32 = 10;
    pub(super) const ALBERS_EQUAL_AREA: i32 = 11;
    pub(super) const AZIMUTHAL_EQUIDISTANT: i32 = 12;
    pub(super) const EQUIDISTANT_CONIC: i32 = 13;
    pub(super) const STEREOGRAPHIC: i32 = 14;
    pub(super) const POLAR_STEREOGRAPHIC: i32 = 15;
    pub(super) const OBLIQUE_STEREOGRAPHIC: i32 = 16;
    pub(super) const EQUIRECTANGULAR: i32 = 17;
    pub(super) const CASSINI_SOLDNER: i32 = 18;
    pub(super) const GNOMONIC: i32 = 19;
    pub(super) const MILLER_CYLINDRICAL: i32 = 20;
    pub(super) const ORTHOGRAPHIC: i32 = 21;
    pub(super) const POLYCONIC: i32 = 22;
    pub(super) const ROBINSON: i32 = 23;
    pub(super) const SINUSOIDAL: i32 = 24;
    pub(super) const VAN_DER_GRINTEN: i32 = 25;
    pub(super) const NEW_ZEALAND_MAP_GRID: i32 = 26;
    pub(super) const TRANSVERSE_MERCATOR_SOUTH_ORIENTED: i32 = 27;
    pub(super) const CYLINDRICAL_EQUAL_AREA: i32 = 28;
    pub(super) const HOTINE_OBLIQUE_MERCATOR_AZIMUTH_CENTER: i32 = 9815;
    // geo_normalize.c CT_Ext_Mercator_2SP, libgeotiff's own code for EPSG method 9805
    pub(super) const EXTENDED_MERCATOR_2SP: i32 = -MERCATOR;
}

fn key(keys: &GeoKeyDirectory, id: u16) -> Option<&GeoKeyValue> {
    keys.keys
        .iter()
        .find(|key| key.id == id)
        .map(|key| &key.value)
}

fn as_short(value: i32) -> i32 {
    // libgeotiff and gt_wkt_srs.cpp keep codes in C shorts, which keep the low sixteen bits
    i32::from(value as i16)
}

fn found<T>(result: Result<T, Error>) -> Result<Option<T>, Error> {
    // proj_create_from_database returns null for a code proj.db does not hold
    match result {
        Ok(value) => Ok(Some(value)),
        Err(Error::NoSuchAuthorityCode { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn axis_count(crs: &Crs) -> usize {
    // OGRSpatialReference::GetAxesCount
    match crs {
        Crs::Geographic(crs) => crs.coordinate_system.axes.len(),
        Crs::Geodetic(crs) => crs.coordinate_system.axes().len(),
        Crs::Projected(crs) => crs.coordinate_system.axes.len(),
        Crs::Vertical(crs) => crs.coordinate_system.axes.len(),
        Crs::Engineering(crs) => crs.coordinate_system.axes().len(),
        Crs::DerivedProjected(crs) => crs.coordinate_system.axes().len(),
        Crs::DerivedGeographic(crs) => crs.coordinate_system.axes.len(),
        Crs::DerivedGeodetic(crs) => crs.coordinate_system.axes().len(),
        Crs::DerivedVertical(crs) => crs.coordinate_system.axes.len(),
        Crs::Temporal(crs) => crs.coordinate_system.axes.len(),
        Crs::Parametric(crs) => crs.coordinate_system.axes.len(),
        Crs::DerivedEngineering(crs) => crs.coordinate_system.axes().len(),
        Crs::DerivedTemporal(crs) => crs.coordinate_system.axes.len(),
        Crs::DerivedParametric(crs) => crs.coordinate_system.axes.len(),
        Crs::Bound(crs) => axis_count(&crs.source_crs),
        Crs::Compound(crs) => crs.components.iter().map(axis_count).sum(),
    }
}
