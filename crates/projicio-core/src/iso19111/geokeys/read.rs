// adapted from GDAL frmts/gtiff/gt_wkt_srs.cpp, gt_citation.cpp, libgeotiff/geo_normalize.c and libgeotiff/geo_extra.c (MIT), see LICENSES/GDAL-MIT.txt

use std::f64::consts::PI;
use std::sync::Arc;

use geotiff_reader::{
    GEODETIC_CRS_KEY, GT_MODEL_TYPE_KEY, GeoKeyDirectory, GeoKeyValue, MODEL_TYPE_GEOGRAPHIC,
    MODEL_TYPE_PROJECTED, PROJECTED_CRS_KEY,
};

use super::coordinate_transformation as transformation;
use super::{
    DEGREE_IN_RADIANS, ELLIPSOID_INVERSE_FLATTENING_KEY, ELLIPSOID_KEY,
    ELLIPSOID_SEMI_MAJOR_AXIS_KEY, ELLIPSOID_SEMI_MINOR_AXIS_KEY, GEODETIC_CITATION_KEY,
    GEODETIC_DATUM_KEY, GEOG_ANGULAR_UNIT_SIZE_KEY, GEOG_ANGULAR_UNITS_KEY, GEOG_LINEAR_UNITS_KEY,
    GEOG_TOWGS84_KEY, GEOGRAPHIC_NAD27, GEOGRAPHIC_NAD83, GEOGRAPHIC_WGS84, GT_CITATION_KEY,
    MODEL_TYPE_GEOCENTRIC, PRIME_MERIDIAN_KEY, PRIME_MERIDIAN_LONGITUDE_KEY,
    PROJ_AZIMUTH_ANGLE_KEY, PROJ_CENTER_EASTING_KEY, PROJ_CENTER_LATITUDE_KEY,
    PROJ_CENTER_LONGITUDE_KEY, PROJ_CENTER_NORTHING_KEY, PROJ_FALSE_EASTING_KEY,
    PROJ_FALSE_NORTHING_KEY, PROJ_FALSE_ORIGIN_EASTING_KEY, PROJ_FALSE_ORIGIN_LATITUDE_KEY,
    PROJ_FALSE_ORIGIN_LONGITUDE_KEY, PROJ_FALSE_ORIGIN_NORTHING_KEY, PROJ_LINEAR_UNIT_SIZE_KEY,
    PROJ_LINEAR_UNITS_KEY, PROJ_METHOD_KEY, PROJ_NATURAL_ORIGIN_LATITUDE_KEY,
    PROJ_NATURAL_ORIGIN_LONGITUDE_KEY, PROJ_RECTIFIED_GRID_ANGLE_KEY, PROJ_SCALE_AT_CENTER_KEY,
    PROJ_SCALE_AT_NATURAL_ORIGIN_KEY, PROJ_STANDARD_PARALLEL_1_KEY, PROJ_STANDARD_PARALLEL_2_KEY,
    PROJ_STRAIGHT_VERTICAL_POLE_LONGITUDE_KEY, PROJECTED_CITATION_KEY, PROJECTION_KEY,
    VERTICAL_CITATION_KEY, VERTICAL_CRS_KEY, VERTICAL_DATUM_KEY, VERTICAL_UNITS_KEY,
    WGS84_INVERSE_FLATTENING, WGS84_SEMI_MAJOR_AXIS, as_short, axis_count, found, key,
    starts_with_ignoring_case,
};
use crate::Error;
use crate::iso19111::authority_factory::{
    create_conversion, create_coordinate_reference_system, create_ellipsoid, create_geodetic_datum,
    create_prime_meridian, create_unit_of_measure, create_vertical_datum,
};
use crate::iso19111::common::{Measure, UnitOfMeasure, UnitType, epsg_code};
use crate::iso19111::coordinate_system::{
    AxisDirection, CartesianCs, CoordinateSystem, EllipsoidalCs, GeodeticCs, VerticalCs,
};
use crate::iso19111::crs::{
    CompoundCrs, Criterion, Crs, EngineeringCrs, GeodeticBaseCrs, GeodeticCrs, GeographicCrs,
    ProjectedCrs, VerticalCrs,
};
use crate::iso19111::datum::{
    EARTH, Ellipsoid, EllipsoidShape, EngineeringDatum, GeodeticDatum, GeodeticReferenceFrame,
    PrimeMeridian, UNKNOWN_ENGINEERING_DATUM, VerticalDatum, VerticalReferenceFrame,
    guess_body_name,
};
use crate::iso19111::identify::{EPSG_NAME_SEARCH, NameSearch, NameTable, objects_named};
use crate::iso19111::metadata::{EPSG, Identifier, is_equivalent_name};
use crate::iso19111::operation::{
    Conversion, OperationMethod, OperationParameter, OperationParameterValue, ParameterValue,
};
use crate::iso19111::wkt::{
    MethodMapping, WktDialect, WktLayout, WktNode, axis, bound_crs_from_towgs84, easting_northing,
    epsg_identifier, geocentric, mapping_by_code, mapping_by_wkt2_name,
    north_pole_easting_south_northing_south, south_pole_easting_north_northing_north, strip_quotes,
};
use crate::operation_factory::OperationAuthority;

// geovalues.h KvUserDefined, held in libgeotiff's signed shorts
const USER_DEFINED: i32 = 32767;
const MODEL_PROJECTED: i32 = MODEL_TYPE_PROJECTED as i32;
const MODEL_GEOGRAPHIC: i32 = MODEL_TYPE_GEOGRAPHIC as i32;
const MODEL_GEOCENTRIC: i32 = MODEL_TYPE_GEOCENTRIC as i32;
const UTM_NORTH_FIRST_PROJECTION: i32 = 16000;
const UTM_SOUTH_FIRST_PROJECTION: i32 = 16100;
const METHOD_TRANSVERSE_MERCATOR: i32 = 9807;
const PARAMETER_ANGLE_RECTIFIED_TO_SKEWED_GRID: i32 = 8814;
const PARAMETER_PROJECTION_CENTRE_EASTING: i32 = 8816;
const PARAMETER_PROJECTION_CENTRE_NORTHING: i32 = 8817;
const PARAMETER_FALSE_EASTING: i32 = 8806;
const PARAMETER_FALSE_NORTHING: i32 = 8807;
const PARAMETER_LATITUDE_OF_NATURAL_ORIGIN: i32 = 8801;
const PARAMETER_LONGITUDE_OF_NATURAL_ORIGIN: i32 = 8802;
const PARAMETER_LATITUDE_OF_STANDARD_PARALLEL: i32 = 8832;
const PARAMETER_LONGITUDE_OF_ORIGIN: i32 = 8833;
const SCALE_PARAMETERS: [i32; 3] = [8805, 8815, 8819];
const LINEAR_PARAMETERS: [i32; 6] = [8806, 8807, 8816, 8817, 8826, 8827];

fn short_key(keys: &GeoKeyDirectory, id: u16) -> Option<i32> {
    // GTIFKeyGetSSHORT copies the unsigned key value into a signed short
    keys.short(id)
        .map(|value| i32::from(i16::from_ne_bytes(value.to_ne_bytes())))
}

fn double_key(keys: &GeoKeyDirectory, id: u16) -> Option<f64> {
    match key(keys, id)? {
        GeoKeyValue::Doubles(values) => values.first().copied(),
        _ => None,
    }
}

fn first_double_key(keys: &GeoKeyDirectory, ids: &[u16]) -> Option<f64> {
    ids.iter().find_map(|id| double_key(keys, *id))
}

fn ascii_key(keys: &GeoKeyDirectory, id: u16) -> Option<&str> {
    match key(keys, id)? {
        GeoKeyValue::Ascii(text) => Some(text),
        _ => None,
    }
}

fn registry_crs(code: i32) -> Result<Option<Crs>, Error> {
    let Ok(code) = u32::try_from(code) else {
        return Ok(None);
    };
    found(create_coordinate_reference_system(code))
}

fn code_of(identifiers: &[Identifier]) -> i32 {
    as_short(epsg_code(identifiers))
}

fn unit_code(unit: &UnitOfMeasure) -> i32 {
    as_short(unit.code.parse().unwrap_or(0))
}

fn epsg_unit(name: &str, conversion_to_si: f64, unit_type: UnitType, code: i32) -> UnitOfMeasure {
    UnitOfMeasure {
        name: name.to_string(),
        conversion_to_si,
        unit_type,
        code_space: EPSG.to_string(),
        code: code.to_string(),
    }
}

fn unit_without_code(name: &str, conversion_to_si: f64, unit_type: UnitType) -> UnitOfMeasure {
    UnitOfMeasure {
        name: name.to_string(),
        conversion_to_si,
        unit_type,
        code_space: String::new(),
        code: String::new(),
    }
}

struct UtmMapSystem {
    north: bool,
    geographic_crs: i32,
    zone: i32,
}

fn utm_map_system(projected_crs: i32) -> Option<UtmMapSystem> {
    // the UTM part of GTIFPCSToMapSys
    let utm = |north, geographic_crs, zone| {
        Some(UtmMapSystem {
            north,
            geographic_crs,
            zone,
        })
    };
    match projected_crs {
        26703..=26722 => utm(true, GEOGRAPHIC_NAD27, projected_crs - 26703 + 3),
        26903..=26923 => utm(true, GEOGRAPHIC_NAD83, projected_crs - 26903 + 3),
        32201..=32260 => utm(true, 4322, projected_crs - 32201 + 1),
        32301..=32360 => utm(false, 4322, projected_crs - 32301 + 1),
        32401..=32460 => utm(true, 4324, projected_crs - 32401 + 1),
        32501..=32560 => utm(false, 4324, projected_crs - 32501 + 1),
        32601..=32660 => utm(true, GEOGRAPHIC_WGS84, projected_crs - 32601 + 1),
        32701..=32760 => utm(false, GEOGRAPHIC_WGS84, projected_crs - 32701 + 1),
        29118..=29122 => utm(true, USER_DEFINED, projected_crs - 29118 + 18),
        29177..=29185 => utm(false, USER_DEFINED, projected_crs - 29177 + 17),
        _ => None,
    }
}

fn utm_projection_code(north: bool, zone: i32) -> i32 {
    if north {
        UTM_NORTH_FIRST_PROJECTION + zone
    } else {
        UTM_SOUTH_FIRST_PROJECTION + zone
    }
}

struct ProjectedCrsInfo {
    name: String,
    projection_code: i32,
    length_unit: i32,
    geographic_crs: i32,
}

fn projected_crs_info(code: i32) -> Result<Option<ProjectedCrsInfo>, Error> {
    // GTIFGetPCSInfoEx
    if let Some(utm) = utm_map_system(code) {
        let datum_name = match utm.geographic_crs {
            GEOGRAPHIC_NAD27 => Some("NAD27"),
            GEOGRAPHIC_NAD83 => Some("NAD83"),
            4322 => Some("WGS 72"),
            4324 => Some("WGS 72BE"),
            GEOGRAPHIC_WGS84 => Some("WGS 84"),
            _ => None,
        };
        if let Some(datum_name) = datum_name {
            let hemisphere = if utm.north { 'N' } else { 'S' };
            return Ok(Some(ProjectedCrsInfo {
                name: format!("{datum_name} / UTM zone {}{hemisphere}", utm.zone),
                projection_code: utm_projection_code(utm.north, utm.zone),
                length_unit: 9001,
                geographic_crs: utm.geographic_crs,
            }));
        }
    }
    if code == USER_DEFINED {
        return Ok(None);
    }
    let Some(Crs::Projected(crs)) = registry_crs(code)? else {
        return Ok(None);
    };
    Ok(Some(ProjectedCrsInfo {
        projection_code: code_of(&crs.conversion.identifiers),
        length_unit: unit_code(&crs.coordinate_system.axes[0].unit),
        geographic_crs: code_of(crs.base_crs.identifiers()),
        name: crs.name,
    }))
}

struct ProjectionTransformation {
    method: i32,
    parameters: [f64; 7],
}

fn epsg_method_to_coordinate_transformation(method: i32, extended: bool) -> i32 {
    // EPSGProjMethodToCTProjMethod
    match method {
        9801 => transformation::LAMBERT_CONFORMAL_CONIC_1SP,
        9802 | 9803 => transformation::LAMBERT_CONFORMAL_CONIC_2SP,
        9804 | 9841 | 1024 => transformation::MERCATOR,
        9805 if extended => transformation::EXTENDED_MERCATOR_2SP,
        9805 => transformation::MERCATOR,
        9806 => transformation::CASSINI_SOLDNER,
        9807 => transformation::TRANSVERSE_MERCATOR,
        9808 => transformation::TRANSVERSE_MERCATOR_SOUTH_ORIENTED,
        9809 => transformation::OBLIQUE_STEREOGRAPHIC,
        9810 | 9829 => transformation::POLAR_STEREOGRAPHIC,
        9811 => transformation::NEW_ZEALAND_MAP_GRID,
        9812 => transformation::OBLIQUE_MERCATOR,
        9813 => transformation::OBLIQUE_MERCATOR_LABORDE,
        9814 => transformation::OBLIQUE_MERCATOR_ROSENMUND,
        9815 => transformation::HOTINE_OBLIQUE_MERCATOR_AZIMUTH_CENTER,
        9816 => USER_DEFINED,
        9818 => transformation::POLYCONIC,
        9820 | 1027 => transformation::LAMBERT_AZIMUTHAL_EQUAL_AREA,
        9822 => transformation::ALBERS_EQUAL_AREA,
        9834 => transformation::CYLINDRICAL_EQUAL_AREA,
        1028 | 1029 | 9823 | 9842 => transformation::EQUIRECTANGULAR,
        other => other,
    }
}

struct ParameterIds {
    keys: [u16; 7],
    epsg_codes: [i32; 7],
}

fn parameter_ids(coordinate_transformation: i32, method: i32) -> Option<ParameterIds> {
    // SetGTParamIds
    use transformation as t;
    let (keys, epsg_codes): ([u16; 7], [i32; 7]) = match coordinate_transformation {
        t::CASSINI_SOLDNER | t::NEW_ZEALAND_MAP_GRID | t::POLYCONIC => (
            [
                PROJ_NATURAL_ORIGIN_LATITUDE_KEY,
                PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
                0,
                0,
                0,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [8801, 8802, 0, 0, 0, 8806, 8807],
        ),
        t::OBLIQUE_MERCATOR | t::HOTINE_OBLIQUE_MERCATOR_AZIMUTH_CENTER => (
            [
                PROJ_CENTER_LATITUDE_KEY,
                PROJ_CENTER_LONGITUDE_KEY,
                PROJ_AZIMUTH_ANGLE_KEY,
                PROJ_RECTIFIED_GRID_ANGLE_KEY,
                PROJ_SCALE_AT_CENTER_KEY,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [8811, 8812, 8813, 8814, 8815, 8816, 8817],
        ),
        t::OBLIQUE_MERCATOR_LABORDE => (
            [
                PROJ_CENTER_LATITUDE_KEY,
                PROJ_CENTER_LONGITUDE_KEY,
                PROJ_AZIMUTH_ANGLE_KEY,
                0,
                PROJ_SCALE_AT_CENTER_KEY,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [8811, 8812, 8813, 0, 8815, 8806, 8807],
        ),
        t::LAMBERT_CONFORMAL_CONIC_1SP
        | t::MERCATOR
        | t::OBLIQUE_STEREOGRAPHIC
        | t::POLAR_STEREOGRAPHIC
        | t::TRANSVERSE_MERCATOR
        | t::TRANSVERSE_MERCATOR_SOUTH_ORIENTED => {
            let longitude_key = if coordinate_transformation == t::POLAR_STEREOGRAPHIC {
                PROJ_STRAIGHT_VERTICAL_POLE_LONGITUDE_KEY
            } else {
                PROJ_NATURAL_ORIGIN_LONGITUDE_KEY
            };
            let mercator_2sp = method == 9805;
            (
                [
                    PROJ_NATURAL_ORIGIN_LATITUDE_KEY,
                    longitude_key,
                    if mercator_2sp {
                        PROJ_STANDARD_PARALLEL_1_KEY
                    } else {
                        0
                    },
                    0,
                    PROJ_SCALE_AT_NATURAL_ORIGIN_KEY,
                    PROJ_FALSE_EASTING_KEY,
                    PROJ_FALSE_NORTHING_KEY,
                ],
                [
                    8801,
                    8802,
                    if mercator_2sp { 8823 } else { 0 },
                    0,
                    8805,
                    8806,
                    8807,
                ],
            )
        }
        t::LAMBERT_CONFORMAL_CONIC_2SP => (
            [
                PROJ_FALSE_ORIGIN_LATITUDE_KEY,
                PROJ_FALSE_ORIGIN_LONGITUDE_KEY,
                PROJ_STANDARD_PARALLEL_1_KEY,
                PROJ_STANDARD_PARALLEL_2_KEY,
                0,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [8821, 8822, 8823, 8824, 0, 8826, 8827],
        ),
        t::ALBERS_EQUAL_AREA => (
            [
                PROJ_STANDARD_PARALLEL_1_KEY,
                PROJ_STANDARD_PARALLEL_2_KEY,
                PROJ_NATURAL_ORIGIN_LATITUDE_KEY,
                PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
                0,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [8823, 8824, 8821, 8822, 0, 8826, 8827],
        ),
        t::OBLIQUE_MERCATOR_ROSENMUND => (
            [
                PROJ_CENTER_LATITUDE_KEY,
                PROJ_CENTER_LONGITUDE_KEY,
                0,
                0,
                0,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [0; 7],
        ),
        t::LAMBERT_AZIMUTHAL_EQUAL_AREA => (
            [
                PROJ_CENTER_LATITUDE_KEY,
                PROJ_CENTER_LONGITUDE_KEY,
                0,
                0,
                0,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [8801, 8802, 0, 0, 0, 8806, 8807],
        ),
        t::CYLINDRICAL_EQUAL_AREA => (
            [
                PROJ_STANDARD_PARALLEL_1_KEY,
                PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
                0,
                0,
                0,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [8823, 8822, 0, 0, 0, 8826, 8827],
        ),
        t::EQUIRECTANGULAR => (
            [
                PROJ_CENTER_LATITUDE_KEY,
                PROJ_CENTER_LONGITUDE_KEY,
                PROJ_STANDARD_PARALLEL_1_KEY,
                0,
                0,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [8801, 8802, 8823, 0, 0, 8806, 8807],
        ),
        t::EXTENDED_MERCATOR_2SP => (
            [
                PROJ_NATURAL_ORIGIN_LATITUDE_KEY,
                PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
                PROJ_STANDARD_PARALLEL_1_KEY,
                0,
                0,
                PROJ_FALSE_EASTING_KEY,
                PROJ_FALSE_NORTHING_KEY,
            ],
            [8801, 8802, 8823, 0, 0, 8806, 8807],
        ),
        _ => return None,
    };
    Some(ParameterIds { keys, epsg_codes })
}

fn parameter_value_in_degrees_and_metres(conversion: &Conversion, code: i32) -> Option<f64> {
    let value = conversion
        .parameter_values
        .iter()
        .find(|value| value.parameter.epsg_code() == code)?;
    let ParameterValue::Measure(measure) = &value.value else {
        return None;
    };
    let si_value = measure.si_value();
    Some(if measure.unit.unit_type == UnitType::Angular {
        si_value * 180.0 / PI
    } else {
        si_value
    })
}

fn projection_transformation_info(code: i32) -> Result<Option<ProjectionTransformation>, Error> {
    // GTIFGetProjTRFInfoEx
    let utm = match code {
        16001..=16060 => Some((true, code - UTM_NORTH_FIRST_PROJECTION)),
        16101..=16160 => Some((false, code - UTM_SOUTH_FIRST_PROJECTION)),
        _ => None,
    };
    if let Some((north, zone)) = utm {
        let false_northing = if north { 0.0 } else { 10000000.0 };
        return Ok(Some(ProjectionTransformation {
            method: METHOD_TRANSVERSE_MERCATOR,
            parameters: [
                0.0,
                -183.0 + 6.0 * f64::from(zone),
                0.0,
                0.0,
                0.9996,
                500000.0,
                false_northing,
            ],
        }));
    }
    let Ok(registry_code) = u32::try_from(code) else {
        return Ok(None);
    };
    if code == USER_DEFINED {
        return Ok(None);
    }
    let Some(conversion) = found(create_conversion(registry_code))? else {
        return Ok(None);
    };
    let method = epsg_code(&conversion.method.identifiers);
    let coordinate_transformation = epsg_method_to_coordinate_transformation(method, true);
    let epsg_codes =
        parameter_ids(coordinate_transformation, method).map_or([0; 7], |ids| ids.epsg_codes);
    let mut parameters = [0.0; 7];
    for (parameter, &epsg_code) in parameters.iter_mut().zip(&epsg_codes) {
        *parameter = if epsg_code == PARAMETER_ANGLE_RECTIFIED_TO_SKEWED_GRID {
            90.0
        } else if SCALE_PARAMETERS.contains(&epsg_code) {
            1.0
        } else {
            0.0
        };
        if epsg_code == 0 {
            continue;
        }
        let alternative = match (coordinate_transformation, epsg_code) {
            (transformation::OBLIQUE_MERCATOR, PARAMETER_PROJECTION_CENTRE_EASTING) => {
                Some(PARAMETER_FALSE_EASTING)
            }
            (transformation::OBLIQUE_MERCATOR, PARAMETER_PROJECTION_CENTRE_NORTHING) => {
                Some(PARAMETER_FALSE_NORTHING)
            }
            (transformation::POLAR_STEREOGRAPHIC, PARAMETER_LATITUDE_OF_NATURAL_ORIGIN) => {
                Some(PARAMETER_LATITUDE_OF_STANDARD_PARALLEL)
            }
            (transformation::POLAR_STEREOGRAPHIC, PARAMETER_LONGITUDE_OF_NATURAL_ORIGIN) => {
                Some(PARAMETER_LONGITUDE_OF_ORIGIN)
            }
            _ => None,
        };
        let value = parameter_value_in_degrees_and_metres(&conversion, epsg_code).or_else(|| {
            alternative.and_then(|code| parameter_value_in_degrees_and_metres(&conversion, code))
        });
        if let Some(value) = value {
            *parameter = value;
        }
    }
    Ok(Some(ProjectionTransformation {
        method: as_short(method),
        parameters,
    }))
}

struct GeographicCrsInfo {
    name: String,
    datum: i32,
    prime_meridian: i32,
    angular_unit: i32,
}

fn geographic_crs_info(code: i32) -> Result<Option<GeographicCrsInfo>, Error> {
    // GTIFGetGCSInfoEx, which gives the well known ones a degree, minute and second hemisphere unit
    let well_known = match code {
        GEOGRAPHIC_NAD27 => Some((6267, "NAD27")),
        GEOGRAPHIC_NAD83 => Some((6269, "NAD83")),
        GEOGRAPHIC_WGS84 => Some((6326, "WGS 84")),
        4322 => Some((6322, "WGS 72")),
        _ => None,
    };
    if let Some((datum, name)) = well_known {
        return Ok(Some(GeographicCrsInfo {
            name: name.to_string(),
            datum,
            prime_meridian: 8901,
            angular_unit: 9108,
        }));
    }
    if code == USER_DEFINED {
        return Ok(None);
    }
    let (name, datum, unit) = match registry_crs(code)? {
        Some(Crs::Geographic(crs)) => (
            crs.name,
            crs.datum,
            crs.coordinate_system.axes[0].unit.clone(),
        ),
        Some(Crs::Geodetic(crs)) => (
            crs.name,
            crs.datum,
            crs.coordinate_system.axes()[0].unit.clone(),
        ),
        _ => return Ok(None),
    };
    let datum_code = match &datum {
        GeodeticDatum::ReferenceFrame(frame) => code_of(&frame.identifiers),
        GeodeticDatum::Ensemble(ensemble) => code_of(&ensemble.identifiers),
    };
    Ok(Some(GeographicCrsInfo {
        name,
        datum: datum_code,
        prime_meridian: code_of(&datum.as_reference_frame().prime_meridian.identifiers),
        angular_unit: unit_code(&unit),
    }))
}

struct EllipsoidInfo {
    name: String,
    semi_major: f64,
    semi_minor: f64,
}

fn ellipsoid_info(code: i32) -> Result<Option<EllipsoidInfo>, Error> {
    // GTIFGetEllipsoidInfoEx
    let well_known = match code {
        7008 => Some(("Clarke 1866", 6378206.4, 6356583.8, 0.0)),
        7019 => Some(("GRS 1980", 6378137.0, 0.0, 298.257222101)),
        7030 => Some(("WGS 84", 6378137.0, 0.0, 298.257223563)),
        7043 => Some(("WGS 72", 6378135.0, 0.0, 298.26)),
        _ => None,
    };
    if let Some((name, semi_major, semi_minor, inverse_flattening)) = well_known {
        let semi_minor = if semi_minor == 0.0 {
            semi_major * (1.0 - 1.0 / inverse_flattening)
        } else {
            semi_minor
        };
        return Ok(Some(EllipsoidInfo {
            name: name.to_string(),
            semi_major,
            semi_minor,
        }));
    }
    let Ok(registry_code) = u32::try_from(code) else {
        return Ok(None);
    };
    if code == USER_DEFINED {
        return Ok(None);
    }
    let Some(ellipsoid) = found(create_ellipsoid(registry_code))? else {
        return Ok(None);
    };
    Ok(Some(EllipsoidInfo {
        semi_major: ellipsoid.semi_major_axis.si_value(),
        semi_minor: ellipsoid.compute_semi_minor_axis().si_value(),
        name: ellipsoid.name,
    }))
}

fn prime_meridian_info(code: i32) -> Result<Option<(String, f64)>, Error> {
    // GTIFGetPMInfoEx, the offset in degrees
    if code == 8901 {
        return Ok(Some(("Greenwich".to_string(), 0.0)));
    }
    let Ok(registry_code) = u32::try_from(code) else {
        return Ok(None);
    };
    if code == USER_DEFINED {
        return Ok(None);
    }
    let Some(prime_meridian) = found(create_prime_meridian(registry_code))? else {
        return Ok(None);
    };
    let degrees = prime_meridian.longitude.si_value() * 180.0 / PI;
    Ok(Some((prime_meridian.name, degrees)))
}

fn datum_info(code: i32) -> Result<Option<(String, i32)>, Error> {
    // GTIFGetDatumInfoEx, the datum name and its ellipsoid code
    let well_known = match code {
        6267 => Some(("North American Datum 1927", 7008)),
        6269 => Some(("North American Datum 1983", 7019)),
        6326 => Some(("World Geodetic System 1984", 7030)),
        6322 => Some(("World Geodetic System 1972", 7043)),
        _ => None,
    };
    if let Some((name, ellipsoid)) = well_known {
        return Ok(Some((name.to_string(), ellipsoid)));
    }
    let Ok(registry_code) = u32::try_from(code) else {
        return Ok(None);
    };
    if code == USER_DEFINED {
        return Ok(None);
    }
    let Some(datum) = found(create_geodetic_datum(registry_code))? else {
        return Ok(None);
    };
    let ellipsoid = code_of(&datum.ellipsoid.identifiers);
    Ok(Some((datum.name, ellipsoid)))
}

fn length_unit_info(code: i32) -> Result<Option<(String, f64)>, Error> {
    // GTIFGetUOMLengthInfoEx
    match code {
        9001 => return Ok(Some(("metre".to_string(), 1.0))),
        9002 => return Ok(Some(("foot".to_string(), 0.3048))),
        9003 => return Ok(Some(("US survey foot".to_string(), 12.0 / 39.37))),
        USER_DEFINED => return Ok(None),
        _ => {}
    }
    let Ok(registry_code) = u32::try_from(code) else {
        return Ok(None);
    };
    Ok(
        found(create_unit_of_measure(registry_code))?
            .map(|unit| (unit.name, unit.conversion_to_si)),
    )
}

fn angular_unit_info(code: i32) -> Result<Option<(String, f64)>, Error> {
    // GTIFGetUOMAngleInfoEx, the unit name and its size in degrees
    let known = match code {
        9101 => Some(("radian", 180.0 / PI)),
        9102 | 9107 | 9108 | 9110 | 9122 => Some(("degree", 1.0)),
        9103 => Some(("arc-minute", 1.0 / 60.0)),
        9104 => Some(("arc-second", 1.0 / 3600.0)),
        9105 => Some(("grad", 180.0 / 200.0)),
        9106 => Some(("gon", 180.0 / 200.0)),
        9109 => Some(("microradian", 180.0 / (PI * 1000000.0))),
        _ => None,
    };
    if let Some((name, degrees)) = known {
        return Ok(Some((name.to_string(), degrees)));
    }
    let Ok(registry_code) = u32::try_from(code) else {
        return Ok(None);
    };
    if code == USER_DEFINED {
        return Ok(None);
    }
    Ok(found(create_unit_of_measure(registry_code))?
        .map(|unit| (unit.name, unit.conversion_to_si * 180.0 / PI)))
}

struct Definition {
    model: i32,
    projected_crs: i32,
    geographic_crs: i32,
    length_unit: i32,
    length_unit_in_metres: f64,
    angular_unit: i32,
    angular_unit_in_degrees: f64,
    datum: i32,
    ellipsoid: i32,
    semi_major: f64,
    semi_minor: f64,
    prime_meridian: i32,
    prime_meridian_longitude: f64,
    towgs84: Vec<f64>,
    projection_code: i32,
    projection_method: i32,
    coordinate_transformation: i32,
    parameters: [f64; 10],
    parameter_keys: [u16; 10],
    parameter_count: usize,
}

impl Definition {
    fn read(keys: &GeoKeyDirectory) -> Result<Self, Error> {
        // GTIFGetDefn
        if keys.keys.is_empty() {
            return Err(Error::UnsupportedCrs(
                "the GeoKeyDirectory has no keys".to_string(),
            ));
        }
        let mut definition = Self {
            model: short_key(keys, GT_MODEL_TYPE_KEY).unwrap_or(USER_DEFINED),
            projected_crs: USER_DEFINED,
            geographic_crs: USER_DEFINED,
            length_unit: short_key(keys, GEOG_LINEAR_UNITS_KEY).unwrap_or(USER_DEFINED),
            length_unit_in_metres: 1.0,
            angular_unit: USER_DEFINED,
            angular_unit_in_degrees: 1.0,
            datum: USER_DEFINED,
            ellipsoid: USER_DEFINED,
            semi_major: 0.0,
            semi_minor: 0.0,
            prime_meridian: USER_DEFINED,
            prime_meridian_longitude: 0.0,
            towgs84: Vec::new(),
            projection_code: USER_DEFINED,
            projection_method: USER_DEFINED,
            coordinate_transformation: USER_DEFINED,
            parameters: [0.0; 10],
            parameter_keys: [0; 10],
            parameter_count: 0,
        };
        if let Some(projected_crs) = short_key(keys, PROJECTED_CRS_KEY) {
            definition.projected_crs = projected_crs;
            if projected_crs != USER_DEFINED
                && let Some(info) = projected_crs_info(projected_crs)?
            {
                definition.projection_code = info.projection_code;
                definition.length_unit = info.length_unit;
                definition.geographic_crs = info.geographic_crs;
            }
        }
        if definition.projected_crs != USER_DEFINED
            && definition.projection_code == USER_DEFINED
            && let Some(utm) = utm_map_system(definition.projected_crs)
        {
            definition.projection_code = utm_projection_code(utm.north, utm.zone);
            definition.geographic_crs = utm.geographic_crs;
        }
        if definition.projection_code == USER_DEFINED
            && let Some(projection_code) = short_key(keys, PROJECTION_KEY)
        {
            definition.projection_code = projection_code;
        }
        if definition.projection_code != USER_DEFINED {
            if let Some(info) = projection_transformation_info(definition.projection_code)? {
                definition.projection_method = info.method;
                definition.parameters[..7].copy_from_slice(&info.parameters);
            }
            definition.coordinate_transformation = as_short(
                epsg_method_to_coordinate_transformation(definition.projection_method, false),
            );
            if let Some(ids) = parameter_ids(
                epsg_method_to_coordinate_transformation(definition.projection_method, true),
                definition.projection_method,
            ) {
                definition.parameter_keys[..7].copy_from_slice(&ids.keys);
            }
            definition.parameter_count = 7;
        }
        if let Some(geographic_crs) = short_key(keys, GEODETIC_CRS_KEY) {
            definition.geographic_crs = geographic_crs;
        }
        if definition.geographic_crs < 1 || definition.geographic_crs >= USER_DEFINED {
            definition.geographic_crs = USER_DEFINED;
        }
        if definition.geographic_crs != USER_DEFINED
            && let Some(info) = geographic_crs_info(definition.geographic_crs)?
        {
            definition.datum = info.datum;
            definition.prime_meridian = info.prime_meridian;
            definition.angular_unit = info.angular_unit;
        }
        if let Some(angular_unit) = short_key(keys, GEOG_ANGULAR_UNITS_KEY) {
            definition.angular_unit = angular_unit;
        }
        if definition.angular_unit != USER_DEFINED
            && let Some((_, degrees)) = angular_unit_info(definition.angular_unit)?
        {
            definition.angular_unit_in_degrees = degrees;
        }
        if let Some(datum) = short_key(keys, GEODETIC_DATUM_KEY) {
            definition.datum = datum;
        }
        if definition.datum != USER_DEFINED
            && let Some((_, ellipsoid)) = datum_info(definition.datum)?
        {
            definition.ellipsoid = ellipsoid;
        }
        if let Some(ellipsoid) = short_key(keys, ELLIPSOID_KEY) {
            definition.ellipsoid = ellipsoid;
        }
        if definition.ellipsoid != USER_DEFINED
            && let Some(info) = ellipsoid_info(definition.ellipsoid)?
        {
            definition.semi_major = info.semi_major;
            definition.semi_minor = info.semi_minor;
        }
        if let Some(semi_major) = double_key(keys, ELLIPSOID_SEMI_MAJOR_AXIS_KEY) {
            definition.semi_major = semi_major;
        }
        if let Some(semi_minor) = double_key(keys, ELLIPSOID_SEMI_MINOR_AXIS_KEY) {
            definition.semi_minor = semi_minor;
        }
        if let Some(inverse_flattening) = double_key(keys, ELLIPSOID_INVERSE_FLATTENING_KEY) {
            definition.semi_minor = if inverse_flattening != 0.0 {
                definition.semi_major * (1.0 - 1.0 / inverse_flattening)
            } else {
                definition.semi_major
            };
        }
        if let Some(prime_meridian) = short_key(keys, PRIME_MERIDIAN_KEY) {
            definition.prime_meridian = prime_meridian;
        }
        if definition.prime_meridian != USER_DEFINED {
            if let Some((_, degrees)) = prime_meridian_info(definition.prime_meridian)? {
                definition.prime_meridian_longitude = degrees;
            }
        } else {
            let longitude = double_key(keys, PRIME_MERIDIAN_LONGITUDE_KEY).unwrap_or(0.0);
            definition.prime_meridian_longitude =
                angle_to_degrees(longitude, definition.angular_unit)?;
        }
        if let Some(GeoKeyValue::Doubles(values)) = key(keys, GEOG_TOWGS84_KEY) {
            definition.towgs84 = values.iter().take(7).copied().collect();
        }
        if let Some(length_unit) = short_key(keys, PROJ_LINEAR_UNITS_KEY) {
            definition.length_unit = length_unit;
        }
        if definition.length_unit != USER_DEFINED {
            if let Some((_, metres)) = length_unit_info(definition.length_unit)? {
                definition.length_unit_in_metres = metres;
            }
        } else if let Some(metres) = double_key(keys, PROJ_LINEAR_UNIT_SIZE_KEY) {
            definition.length_unit_in_metres = metres;
        }
        if let Some(coordinate_transformation) = short_key(keys, PROJ_METHOD_KEY) {
            definition.coordinate_transformation = coordinate_transformation;
            definition.fetch_projection_parameters(keys);
        }
        let utm = match definition.projection_code {
            16001..=16060 => Some((
                true,
                definition.projection_code - UTM_NORTH_FIRST_PROJECTION,
            )),
            16101..=16160 => Some((
                false,
                definition.projection_code - UTM_SOUTH_FIRST_PROJECTION,
            )),
            _ => None,
        };
        if let Some((north, zone)) = utm
            && definition.coordinate_transformation == USER_DEFINED
        {
            definition.coordinate_transformation = transformation::TRANSVERSE_MERCATOR;
            definition.parameter_count = 7;
            let false_northing = if north { 0.0 } else { 10000000.0 };
            definition.set_parameter(0, PROJ_NATURAL_ORIGIN_LATITUDE_KEY, 0.0);
            definition.set_parameter(
                1,
                PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
                f64::from(zone) * 6.0 - 183.0,
            );
            definition.set_parameter(4, PROJ_SCALE_AT_NATURAL_ORIGIN_KEY, 0.9996);
            definition.set_parameter(5, PROJ_FALSE_EASTING_KEY, 500000.0);
            definition.set_parameter(6, PROJ_FALSE_NORTHING_KEY, false_northing);
        }
        Ok(definition)
    }

    fn set_parameter(&mut self, index: usize, key: u16, value: f64) {
        self.parameters[index] = value;
        self.parameter_keys[index] = key;
    }

    fn fetch_projection_parameters(&mut self, keys: &GeoKeyDirectory) {
        // GTIFFetchProjParms
        use transformation as t;
        let false_easting = first_double_key(
            keys,
            &[
                PROJ_FALSE_EASTING_KEY,
                PROJ_CENTER_EASTING_KEY,
                PROJ_FALSE_ORIGIN_EASTING_KEY,
            ],
        )
        .unwrap_or(0.0);
        let false_northing = first_double_key(
            keys,
            &[
                PROJ_FALSE_NORTHING_KEY,
                PROJ_CENTER_NORTHING_KEY,
                PROJ_FALSE_ORIGIN_NORTHING_KEY,
            ],
        )
        .unwrap_or(0.0);
        let longitude = |first: &[u16]| {
            let mut ids = first.to_vec();
            ids.extend([
                PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
                PROJ_FALSE_ORIGIN_LONGITUDE_KEY,
                PROJ_CENTER_LONGITUDE_KEY,
            ]);
            first_double_key(keys, &ids).unwrap_or(0.0)
        };
        let latitude = || {
            first_double_key(
                keys,
                &[
                    PROJ_NATURAL_ORIGIN_LATITUDE_KEY,
                    PROJ_FALSE_ORIGIN_LATITUDE_KEY,
                    PROJ_CENTER_LATITUDE_KEY,
                ],
            )
            .unwrap_or(0.0)
        };
        let scale_with_center = || {
            first_double_key(
                keys,
                &[PROJ_SCALE_AT_NATURAL_ORIGIN_KEY, PROJ_SCALE_AT_CENTER_KEY],
            )
            .unwrap_or(1.0)
        };
        let easting_and_northing = |definition: &mut Self| {
            definition.set_parameter(5, PROJ_FALSE_EASTING_KEY, false_easting);
            definition.set_parameter(6, PROJ_FALSE_NORTHING_KEY, false_northing);
            definition.parameter_count = 7;
        };
        match self.coordinate_transformation {
            t::STEREOGRAPHIC => {
                let scale = double_key(keys, PROJ_SCALE_AT_NATURAL_ORIGIN_KEY).unwrap_or(1.0);
                self.set_parameter(0, PROJ_CENTER_LATITUDE_KEY, latitude());
                self.set_parameter(1, PROJ_CENTER_LONGITUDE_KEY, longitude(&[]));
                self.set_parameter(4, PROJ_SCALE_AT_NATURAL_ORIGIN_KEY, scale);
                easting_and_northing(self);
            }
            t::MERCATOR => {
                let standard_parallel = double_key(keys, PROJ_STANDARD_PARALLEL_1_KEY);
                let mut scale = double_key(keys, PROJ_SCALE_AT_NATURAL_ORIGIN_KEY);
                if scale.is_none() && standard_parallel.is_none() {
                    scale = Some(1.0);
                }
                self.set_parameter(0, PROJ_NATURAL_ORIGIN_LATITUDE_KEY, latitude());
                self.set_parameter(1, PROJ_NATURAL_ORIGIN_LONGITUDE_KEY, longitude(&[]));
                if let Some(standard_parallel) = standard_parallel {
                    self.set_parameter(2, PROJ_STANDARD_PARALLEL_1_KEY, standard_parallel);
                }
                if let Some(scale) = scale {
                    self.set_parameter(4, PROJ_SCALE_AT_NATURAL_ORIGIN_KEY, scale);
                }
                easting_and_northing(self);
            }
            t::LAMBERT_CONFORMAL_CONIC_1SP
            | t::OBLIQUE_STEREOGRAPHIC
            | t::TRANSVERSE_MERCATOR
            | t::TRANSVERSE_MERCATOR_SOUTH_ORIENTED
            | t::CASSINI_SOLDNER
            | t::POLYCONIC => {
                self.set_parameter(0, PROJ_NATURAL_ORIGIN_LATITUDE_KEY, latitude());
                self.set_parameter(1, PROJ_NATURAL_ORIGIN_LONGITUDE_KEY, longitude(&[]));
                self.set_parameter(4, PROJ_SCALE_AT_NATURAL_ORIGIN_KEY, scale_with_center());
                easting_and_northing(self);
            }
            t::OBLIQUE_MERCATOR | t::HOTINE_OBLIQUE_MERCATOR_AZIMUTH_CENTER => {
                let azimuth = double_key(keys, PROJ_AZIMUTH_ANGLE_KEY).unwrap_or(0.0);
                let rectified_grid_angle =
                    double_key(keys, PROJ_RECTIFIED_GRID_ANGLE_KEY).unwrap_or(90.0);
                self.set_parameter(0, PROJ_CENTER_LATITUDE_KEY, latitude());
                self.set_parameter(1, PROJ_CENTER_LONGITUDE_KEY, longitude(&[]));
                self.set_parameter(2, PROJ_AZIMUTH_ANGLE_KEY, azimuth);
                self.set_parameter(3, PROJ_RECTIFIED_GRID_ANGLE_KEY, rectified_grid_angle);
                self.set_parameter(4, PROJ_SCALE_AT_CENTER_KEY, scale_with_center());
                easting_and_northing(self);
            }
            t::OBLIQUE_MERCATOR_LABORDE => {
                let azimuth = double_key(keys, PROJ_AZIMUTH_ANGLE_KEY).unwrap_or(0.0);
                self.set_parameter(0, PROJ_CENTER_LATITUDE_KEY, latitude());
                self.set_parameter(1, PROJ_CENTER_LONGITUDE_KEY, longitude(&[]));
                self.set_parameter(2, PROJ_AZIMUTH_ANGLE_KEY, azimuth);
                self.set_parameter(4, PROJ_SCALE_AT_CENTER_KEY, scale_with_center());
                easting_and_northing(self);
            }
            t::AZIMUTHAL_EQUIDISTANT
            | t::MILLER_CYLINDRICAL
            | t::GNOMONIC
            | t::LAMBERT_AZIMUTHAL_EQUAL_AREA
            | t::ORTHOGRAPHIC
            | t::NEW_ZEALAND_MAP_GRID => {
                self.set_parameter(0, PROJ_CENTER_LATITUDE_KEY, latitude());
                self.set_parameter(1, PROJ_CENTER_LONGITUDE_KEY, longitude(&[]));
                easting_and_northing(self);
            }
            t::EQUIRECTANGULAR => {
                let standard_parallel =
                    double_key(keys, PROJ_STANDARD_PARALLEL_1_KEY).unwrap_or(0.0);
                self.set_parameter(0, PROJ_CENTER_LATITUDE_KEY, latitude());
                self.set_parameter(1, PROJ_CENTER_LONGITUDE_KEY, longitude(&[]));
                self.set_parameter(2, PROJ_STANDARD_PARALLEL_1_KEY, standard_parallel);
                easting_and_northing(self);
            }
            t::ROBINSON | t::SINUSOIDAL | t::VAN_DER_GRINTEN => {
                self.set_parameter(1, PROJ_CENTER_LONGITUDE_KEY, longitude(&[]));
                easting_and_northing(self);
            }
            t::POLAR_STEREOGRAPHIC => {
                self.set_parameter(0, PROJ_NATURAL_ORIGIN_LATITUDE_KEY, latitude());
                self.set_parameter(
                    1,
                    PROJ_STRAIGHT_VERTICAL_POLE_LONGITUDE_KEY,
                    longitude(&[PROJ_STRAIGHT_VERTICAL_POLE_LONGITUDE_KEY]),
                );
                self.set_parameter(4, PROJ_SCALE_AT_NATURAL_ORIGIN_KEY, scale_with_center());
                easting_and_northing(self);
            }
            t::LAMBERT_CONFORMAL_CONIC_2SP => {
                let mut standard_parallel_1 =
                    double_key(keys, PROJ_STANDARD_PARALLEL_1_KEY).unwrap_or(0.0);
                let standard_parallel_2 = double_key(keys, PROJ_STANDARD_PARALLEL_2_KEY);
                // geo_normalize.c zeroes the first standard parallel when the second is missing
                if standard_parallel_2.is_none() {
                    standard_parallel_1 = 0.0;
                }
                self.set_parameter(0, PROJ_FALSE_ORIGIN_LATITUDE_KEY, latitude());
                self.set_parameter(1, PROJ_FALSE_ORIGIN_LONGITUDE_KEY, longitude(&[]));
                self.set_parameter(2, PROJ_STANDARD_PARALLEL_1_KEY, standard_parallel_1);
                self.set_parameter(
                    3,
                    PROJ_STANDARD_PARALLEL_2_KEY,
                    standard_parallel_2.unwrap_or(0.0),
                );
                easting_and_northing(self);
            }
            t::ALBERS_EQUAL_AREA | t::EQUIDISTANT_CONIC => {
                let standard_parallel_1 =
                    double_key(keys, PROJ_STANDARD_PARALLEL_1_KEY).unwrap_or(0.0);
                let standard_parallel_2 =
                    double_key(keys, PROJ_STANDARD_PARALLEL_2_KEY).unwrap_or(0.0);
                self.set_parameter(0, PROJ_STANDARD_PARALLEL_1_KEY, standard_parallel_1);
                self.set_parameter(1, PROJ_STANDARD_PARALLEL_2_KEY, standard_parallel_2);
                self.set_parameter(2, PROJ_NATURAL_ORIGIN_LATITUDE_KEY, latitude());
                self.set_parameter(3, PROJ_NATURAL_ORIGIN_LONGITUDE_KEY, longitude(&[]));
                easting_and_northing(self);
            }
            t::CYLINDRICAL_EQUAL_AREA => {
                let standard_parallel =
                    double_key(keys, PROJ_STANDARD_PARALLEL_1_KEY).unwrap_or(0.0);
                self.set_parameter(0, PROJ_STANDARD_PARALLEL_1_KEY, standard_parallel);
                self.set_parameter(1, PROJ_NATURAL_ORIGIN_LONGITUDE_KEY, longitude(&[]));
                easting_and_northing(self);
            }
            _ => {}
        }
        for index in 0..self.parameter_count {
            let parameter = &mut self.parameters[index];
            match self.parameter_keys[index] {
                PROJ_FALSE_EASTING_KEY
                | PROJ_FALSE_NORTHING_KEY
                | PROJ_FALSE_ORIGIN_EASTING_KEY
                | PROJ_FALSE_ORIGIN_NORTHING_KEY
                | PROJ_CENTER_EASTING_KEY
                | PROJ_CENTER_NORTHING_KEY
                    if self.length_unit_in_metres != 0.0 && self.length_unit_in_metres != 1.0 =>
                {
                    *parameter *= self.length_unit_in_metres;
                }
                PROJ_STANDARD_PARALLEL_1_KEY
                | PROJ_STANDARD_PARALLEL_2_KEY
                | PROJ_NATURAL_ORIGIN_LONGITUDE_KEY
                | PROJ_NATURAL_ORIGIN_LATITUDE_KEY
                | PROJ_FALSE_ORIGIN_LONGITUDE_KEY
                | PROJ_FALSE_ORIGIN_LATITUDE_KEY
                | PROJ_CENTER_LONGITUDE_KEY
                | PROJ_CENTER_LATITUDE_KEY
                | PROJ_STRAIGHT_VERTICAL_POLE_LONGITUDE_KEY
                | PROJ_RECTIFIED_GRID_ANGLE_KEY
                    if self.angular_unit_in_degrees != 0.0
                        && self.angular_unit_in_degrees != 1.0 =>
                {
                    *parameter *= self.angular_unit_in_degrees;
                }
                _ => {}
            }
        }
    }
}

fn angle_to_degrees(angle: f64, angular_unit: i32) -> Result<f64, Error> {
    // GTIFAngleToDD
    if angular_unit == 9110 {
        if angle > -999.9 && angle < 999.9 {
            return Ok(sexagesimal_to_degrees(&format!("{angle:12.7}")));
        }
        return Ok(angle);
    }
    if angular_unit == USER_DEFINED {
        return Ok(angle);
    }
    let degrees = angular_unit_info(angular_unit)?.map_or(1.0, |(_, degrees)| degrees);
    Ok(angle * degrees)
}

fn sexagesimal_to_degrees(padded: &str) -> f64 {
    // GTIFAngleStringToDD for a DDD.MMSSsss value, which reads the sign from the padded text's first character
    let text = padded.trim();
    let leading = |part: &str| -> f64 {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().unwrap_or(0.0)
    };
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let mut degrees = leading(whole.trim_start_matches('-')).abs();
    let fraction = fraction.as_bytes();
    if !fraction.is_empty() {
        let second_minute_digit = fraction.get(1).filter(|digit| digit.is_ascii_digit());
        let minutes = [fraction[0], *second_minute_digit.unwrap_or(&b'0')];
        degrees += leading(std::str::from_utf8(&minutes).unwrap_or("0")) / 60.0;
        if fraction.len() > 2 {
            let seconds = if fraction.get(3).is_some_and(u8::is_ascii_digit) {
                format!(
                    "{}{}.{}",
                    char::from(fraction[2]),
                    char::from(fraction[3]),
                    String::from_utf8_lossy(&fraction[4..])
                )
            } else {
                format!("{}0", char::from(fraction[2]))
            };
            degrees += seconds.parse::<f64>().unwrap_or(0.0) / 3600.0;
        }
    }
    if padded.starts_with('-') {
        -degrees
    } else {
        degrees
    }
}

#[derive(Default)]
struct CitationNames {
    projected_crs: Option<String>,
    projection: Option<String>,
    linear_unit: Option<String>,
    geographic_crs: Option<String>,
    datum: Option<String>,
    ellipsoid: Option<String>,
    prime_meridian: Option<String>,
    angular_unit: Option<String>,
}

fn citation_names(citation: &str, key_id: u16) -> Option<CitationNames> {
    // CitationStringParse, which reads a last part only when it has two characters or more
    let mut names = CitationNames::default();
    let mut name_found = false;
    let mut last_name = None;
    let mut position = 0;
    while position + 1 < citation.len() {
        let rest = &citation[position..];
        let name = match rest.find('|') {
            Some(pipe) => {
                position += pipe + 1;
                &rest[..pipe]
            }
            None => {
                position = citation.len();
                rest
            }
        };
        last_name = Some(name);
        let fields = [
            ("PCS Name = ", &mut names.projected_crs),
            ("PRJ Name = ", &mut names.projection),
            ("LUnits = ", &mut names.linear_unit),
            ("GCS Name = ", &mut names.geographic_crs),
            ("Datum = ", &mut names.datum),
            ("Ellipsoid = ", &mut names.ellipsoid),
            ("Primem = ", &mut names.prime_meridian),
            ("AUnits = ", &mut names.angular_unit),
        ];
        for (label, field) in fields {
            if field.is_none()
                && let Some(start) = name.find(label)
            {
                *field = Some(name[start + label.len()..].to_string());
                name_found = true;
            }
        }
    }
    if !name_found && key_id == GEODETIC_CITATION_KEY {
        names.geographic_crs = Some(last_name?.to_string());
        name_found = true;
    }
    name_found.then_some(names)
}

fn cleaned_imagine_name(citation: &str) -> String {
    // GTIFCleanupImagineNames drops the ERDAS copyright text up to the last '$'
    if !citation.contains("IMAGINE GeoTIFF") {
        return citation.to_string();
    }
    let after_dollar = citation
        .rfind('$')
        .map_or(citation, |dollar| &citation[dollar + 1..]);
    let after_dollar = after_dollar.strip_prefix('\n').unwrap_or(after_dollar);
    after_dollar.replace('\n', " ")
}

fn refuse_imagine_citation(citation: &str) -> Result<(), Error> {
    if citation
        .get(..23)
        .is_some_and(|start| start.eq_ignore_ascii_case("IMAGINE GeoTIFF Support"))
    {
        return Err(Error::UnsupportedCrs(
            "GDAL rewrites ERDAS IMAGINE citations through ImagineCitationTranslation, which projicio does not port".to_string(),
        ));
    }
    Ok(())
}

// gt_citation.cpp apszUnitMap
const CITATION_UNIT_SIZES: [(&str, f64); 41] = [
    ("meters", 1.0),
    ("meter", 1.0),
    ("m", 1.0),
    ("centimeters", 0.01),
    ("centimeter", 0.01),
    ("cm", 0.01),
    ("millimeters", 0.001),
    ("millimeter", 0.001),
    ("mm", 0.001),
    ("kilometers", 1000.0),
    ("kilometer", 1000.0),
    ("km", 1000.0),
    ("us_survey_feet", 0.3048006096012192),
    ("us_survey_foot", 0.3048006096012192),
    ("feet", 0.3048006096012192),
    ("foot", 0.3048006096012192),
    ("ft", 0.3048006096012192),
    ("international_feet", 0.3048),
    ("international_foot", 0.3048),
    ("inches", 0.0254000508001),
    ("inch", 0.0254000508001),
    ("in", 0.0254000508001),
    ("yards", 0.9144),
    ("yard", 0.9144),
    ("yd", 0.9144),
    ("miles", 1304.544),
    ("mile", 1304.544),
    ("mi", 1304.544),
    ("modified_american_feet", 0.3048122530),
    ("modified_american_foot", 0.3048122530),
    ("clarke_feet", 0.3047972651),
    ("clarke_foot", 0.3047972651),
    ("indian_feet", 0.3047995142),
    ("indian_foot", 0.3047995142),
    ("Yard_Indian", 0.9143985307444408),
    ("Foot_Clarke", 0.30479726540),
    ("Foot_Gold_Coast", 0.3047997101815088),
    ("Link_Clarke", 0.2011661951640),
    ("Yard_Sears", 0.9143984146160287),
    ("50_Kilometers", 50000.0),
    ("150_Kilometers", 150000.0),
];

fn citation_unit_size(name: &str) -> f64 {
    // SetCitationToSRS compares one character less than the name with EQUALN
    let compared = name.len().saturating_sub(1);
    CITATION_UNIT_SIZES
        .iter()
        .find(|(unit, _)| {
            let unit = unit.as_bytes();
            let name = name.as_bytes();
            (0..compared).all(|index| match (unit.get(index), name.get(index)) {
                (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
                _ => false,
            })
        })
        .map_or(0.0, |(_, size)| *size)
}

struct ProjectedState {
    name: String,
    linear_unit: UnitOfMeasure,
    conversion: Option<Conversion>,
    coordinate_system: CartesianCs,
    identifiers: Vec<Identifier>,
}

impl ProjectedState {
    fn new(name: &str) -> Self {
        // OGRSpatialReference::SetProjCS on an empty SRS, with easting and northing in metres
        Self {
            name: name.to_string(),
            linear_unit: UnitOfMeasure::metre(),
            conversion: None,
            coordinate_system: easting_northing(&UnitOfMeasure::metre()),
            identifiers: Vec::new(),
        }
    }

    fn set_linear_unit(&mut self, unit: UnitOfMeasure) {
        for axis in &mut self.coordinate_system.axes {
            axis.unit = unit.clone();
        }
        self.linear_unit = unit;
    }
}

fn set_projected_name(projected: &mut Option<ProjectedState>, name: &str) {
    // OGRSpatialReference::SetNode("PROJCS", name), which is SetProjCS on an empty SRS
    match projected {
        Some(state) => state.name = name.to_string(),
        None => *projected = Some(ProjectedState::new(name)),
    }
}

fn set_citation_to_projected(
    keys: &GeoKeyDirectory,
    citation: &str,
    key_id: u16,
    projected: &mut Option<ProjectedState>,
    linear_unit_is_set: &mut bool,
) -> Result<bool, Error> {
    // SetCitationToSRS
    let unit_name = projected
        .as_ref()
        .map_or("", |state| state.linear_unit.name.as_str());
    *linear_unit_is_set = !unit_name.is_empty() && !unit_name.eq_ignore_ascii_case("unknown");
    refuse_imagine_citation(citation)?;
    let mut set = false;
    if let Some(names) = citation_names(citation, key_id) {
        if projected.is_none() {
            set_projected_name(projected, "unnamed");
        }
        if let Some(name) = &names.projected_crs {
            set_projected_name(projected, name);
            set = true;
        }
        if let Some(projection) = &names.projection {
            return Err(Error::UnsupportedCrs(format!(
                "the citation names projection {projection} with \"PRJ Name = \", which GDAL sets as a bare WKT1 PROJECTION without parameters"
            )));
        }
        if let Some(unit_name) = &names.linear_unit {
            let mut size = citation_unit_size(unit_name);
            if size == 0.0 {
                size = double_key(keys, PROJ_LINEAR_UNIT_SIZE_KEY).unwrap_or(0.0);
            }
            if size > 0.0
                && let Some(state) = projected.as_mut()
            {
                state.set_linear_unit(unit_without_code(unit_name, size, UnitType::Linear));
            }
            *linear_unit_is_set = true;
        }
    }
    if key_id == GT_CITATION_KEY && !citation.is_empty() && !citation.contains("PCS Name = ") {
        let projected_name = projected.as_ref().map_or("", |state| state.name.as_str());
        if (projected_name.is_empty() && !citation.contains("Projected Coordinates"))
            || projected_name.contains("unnamed")
        {
            set_projected_name(projected, citation);
        }
        set = true;
    }
    Ok(set)
}

fn refuse_esri_state_plane_citations(
    keys: &GeoKeyDirectory,
    definition: &mut Definition,
    projected: &mut Option<ProjectedState>,
    linear_unit_is_set: &mut bool,
) -> Result<(), Error> {
    // CheckCitationKeyForStatePlaneUTM, whose ESRI state plane lookups projicio does not hold
    if definition.projected_crs != USER_DEFINED {
        return Ok(());
    }
    let state_plane = || {
        Error::UnsupportedCrs(
            "the citation names an ESRI state plane zone, which GDAL resolves through ImportFromESRIStatePlaneWKT".to_string(),
        )
    };
    if let Some(citation) = ascii_key(keys, GT_CITATION_KEY)
        && citation.contains("Projection Name = ")
        && citation.contains("_StatePlane_")
    {
        return Err(state_plane());
    }
    if let Some(citation) = ascii_key(keys, PROJECTED_CITATION_KEY) {
        set_citation_to_projected(
            keys,
            citation,
            PROJECTED_CITATION_KEY,
            projected,
            linear_unit_is_set,
        )?;
        let projected_name = projected.as_ref().map_or("", |state| state.name.as_str());
        if projected_name.contains("State Plane Zone ") || citation.contains("State Plane Zone ") {
            return Err(state_plane());
        }
        if projected_name.contains("UTM Zone ") {
            check_psad56_utm(definition, citation)?;
        }
    }
    Ok(())
}

fn check_psad56_utm(definition: &mut Definition, citation: &str) -> Result<(), Error> {
    // CheckUTM
    let field = |label: &str| {
        citation.find(label).map(|start| {
            let rest = &citation[start + label.len()..];
            rest.split('|').next().unwrap_or(rest).to_string()
        })
    };
    let datum = field("Datum = ").unwrap_or_default();
    let Some(zone) = field("UTM Zone ") else {
        return Ok(());
    };
    const PSAD56_ZONES: [(&str, i32); 11] = [
        ("17N", 16017),
        ("18N", 16018),
        ("19N", 16019),
        ("20N", 16020),
        ("21N", 16021),
        ("17S", 16117),
        ("18S", 16118),
        ("19S", 16119),
        ("20S", 16120),
        ("21S", 16121),
        ("22S", 16122),
    ];
    let matching = PSAD56_ZONES
        .iter()
        .find(|(name, _)| zone.starts_with(name) && datum.eq_ignore_ascii_case("PSAD56"));
    if let Some((_, projection_code)) = matching
        && definition.projection_code != *projection_code
    {
        definition.projection_code = *projection_code;
        if let Some(info) = projection_transformation_info(*projection_code)? {
            definition.projection_method = info.method;
            definition.parameters[..7].copy_from_slice(&info.parameters);
        }
    }
    Ok(())
}

struct GeographicParameters {
    name: String,
    datum_name: Option<String>,
    ellipsoid_name: Option<String>,
    semi_major: f64,
    inverse_flattening: f64,
    prime_meridian_name: Option<String>,
    prime_meridian_offset: f64,
    angular_unit_name: String,
    angular_unit_to_radians: f64,
}

fn official_name(table: NameTable, name: &str) -> Option<i32> {
    // GTIFGetOfficialCRS and GTIFGetEPSGOfficialName, an exact EPSG name search keeping one result
    objects_named(table, name, EPSG_NAME_SEARCH)
        .first()
        .map(|row| i32::try_from(row.epsg_code()).unwrap_or(USER_DEFINED))
}

fn geographic_parameters(
    keys: &GeoKeyDirectory,
    definition: &mut Definition,
) -> Result<GeographicParameters, Error> {
    let mut name = None;
    let mut datum_name = None;
    let mut prime_meridian_name = None;
    let mut ellipsoid_name = None;
    let mut angular_unit_name = None;
    let geographic_info = geographic_crs_info(definition.geographic_crs)?;
    match (geographic_info, ascii_key(keys, GEODETIC_CITATION_KEY)) {
        (None, Some(citation)) => {
            refuse_imagine_citation(citation)?;
            if let Some(names) = citation_names(citation, GEODETIC_CITATION_KEY) {
                name = names.geographic_crs;
                datum_name = names.datum;
                ellipsoid_name = names.ellipsoid;
                prime_meridian_name = names.prime_meridian;
                angular_unit_name = names.angular_unit;
            }
        }
        (info, _) => name = info.map(|info| info.name),
    }
    if let Some(geographic_name) = &name
        && geographic_name.starts_with("GCS_")
        && let Some(code) = official_name(NameTable::Geographic2dCrs, geographic_name)
        && let Some(crs) = registry_crs(code)?
    {
        name = Some(crs.name().to_string());
    }
    if let Some(datum) = &datum_name
        && datum.contains('_')
        && let Some(code) = official_name(NameTable::GeodeticReferenceFrame, datum)
        && let Some((official, _)) = datum_info(code)?
    {
        datum_name = Some(official);
    }
    if datum_name.is_none() {
        datum_name = datum_info(definition.datum)?.map(|(name, _)| name);
    }
    let mut inverse_flattening = 0.0;
    if ellipsoid_name.is_none() {
        ellipsoid_name = ellipsoid_info(definition.ellipsoid)?.map(|info| info.name);
    } else {
        if let Some(semi_major) = double_key(keys, ELLIPSOID_SEMI_MAJOR_AXIS_KEY) {
            definition.semi_major = semi_major;
        }
        if let Some(value) = double_key(keys, ELLIPSOID_INVERSE_FLATTENING_KEY) {
            // PROJ issue 2317: an infinite inverse flattening is a sphere
            inverse_flattening = if value.is_infinite() { 0.0 } else { value };
        }
    }
    if prime_meridian_name.is_none() {
        prime_meridian_name = prime_meridian_info(definition.prime_meridian)?.map(|(name, _)| name);
    } else if let Some(longitude) = double_key(keys, PRIME_MERIDIAN_LONGITUDE_KEY) {
        definition.prime_meridian_longitude = longitude;
    }
    let angular_unit_name = match angular_unit_name {
        Some(unit_name) => {
            if let Some(radians) = double_key(keys, GEOG_ANGULAR_UNIT_SIZE_KEY) {
                definition.angular_unit_in_degrees = radians / DEGREE_IN_RADIANS;
            }
            unit_name
        }
        None => match angular_unit_info(definition.angular_unit)? {
            Some((unit_name, degrees)) => {
                definition.angular_unit_in_degrees = degrees;
                unit_name
            }
            None => "unknown".to_string(),
        },
    };
    if definition.angular_unit_in_degrees == 0.0 {
        definition.angular_unit_in_degrees = 1.0;
    }
    let mut semi_major = definition.semi_major;
    if semi_major == 0.0 {
        ellipsoid_name = Some("unretrievable - using WGS84".to_string());
        semi_major = WGS84_SEMI_MAJOR_AXIS;
        inverse_flattening = WGS84_INVERSE_FLATTENING;
    } else if inverse_flattening == 0.0 && definition.semi_minor / definition.semi_major != 1.0 {
        inverse_flattening = inverse_flattening_of(definition.semi_major, definition.semi_minor);
        if (semi_major - WGS84_SEMI_MAJOR_AXIS).abs() < 1e-10
            && (inverse_flattening - WGS84_INVERSE_FLATTENING).abs() < 1e-10
        {
            inverse_flattening = WGS84_INVERSE_FLATTENING;
        }
    }
    let name = match name {
        Some(name) if !name.is_empty() => name,
        _ => datum_name.clone().unwrap_or_else(|| "unknown".to_string()),
    };
    Ok(GeographicParameters {
        name,
        datum_name,
        ellipsoid_name,
        semi_major,
        inverse_flattening,
        prime_meridian_name,
        prime_meridian_offset: definition.prime_meridian_longitude,
        angular_unit_name,
        angular_unit_to_radians: definition.angular_unit_in_degrees * DEGREE_IN_RADIANS,
    })
}

fn inverse_flattening_of(semi_major: f64, semi_minor: f64) -> f64 {
    // OSRCalcInvFlattening
    if (semi_major - semi_minor).abs() < 1e-1
        || semi_major <= 0.0
        || semi_minor <= 0.0
        || semi_minor > semi_major
    {
        return 0.0;
    }
    semi_major / (semi_major - semi_minor)
}

fn angular_unit(name: &str, to_radians: f64) -> UnitOfMeasure {
    // c_api.cpp createAngularUnit
    if name.eq_ignore_ascii_case("degree") {
        return UnitOfMeasure::degree();
    }
    if name.eq_ignore_ascii_case("grad") {
        return crate::iso19111::wkt::grad();
    }
    unit_without_code(name, to_radians, UnitType::Angular)
}

fn datum_name_from_wkt1(name: &str) -> Result<String, Error> {
    // c_api.cpp createGeodeticReferenceFrame, which looks up a WKT1 style datum name among all reference frames
    if name == "WGS_1984" {
        return Ok("World Geodetic System 1984".to_string());
    }
    if !name.contains('_') {
        return Ok(name.to_string());
    }
    let search = NameSearch {
        approximate: true,
        ..EPSG_NAME_SEARCH
    };
    let Some(row) = objects_named(NameTable::GeodeticReferenceFrame, name, search)
        .into_iter()
        .next()
    else {
        return Ok(name.to_string());
    };
    let Some(reference) = found(create_geodetic_datum(row.epsg_code()))? else {
        return Ok(name.to_string());
    };
    if is_equivalent_name(name, &reference.name)
        || crate::iso19111::wkt::geodetic_datum_aliases_of_code(&epsg_identifier(
            row.epsg_code() as i32
        ))
        .iter()
        .any(|alias| is_equivalent_name(name, alias))
    {
        return Ok(reference.name);
    }
    Ok(name.to_string())
}

fn geographic_crs(parameters: &GeographicParameters) -> Result<GeographicCrs, Error> {
    // proj_create_geographic_crs with a latitude, longitude coordinate system, as OGRSpatialReference::SetGeogCS calls it
    let ellipsoid_name = parameters
        .ellipsoid_name
        .clone()
        .unwrap_or_else(|| "unnamed".to_string());
    let shape = if parameters.inverse_flattening != 0.0 {
        EllipsoidShape::InverseFlattening(parameters.inverse_flattening)
    } else {
        EllipsoidShape::Sphere
    };
    // c_api.cpp createGeodeticReferenceFrame, which gdal's OGRSpatialReference::SetGeogCS reaches
    let celestial_body = guess_body_name(parameters.semi_major, "")?;
    let prime_meridian_name = match &parameters.prime_meridian_name {
        Some(name) => name.clone(),
        None if parameters.prime_meridian_offset != 0.0 => "unnamed".to_string(),
        None if celestial_body == EARTH => "Greenwich".to_string(),
        None => "Reference meridian".to_string(),
    };
    let datum_name = datum_name_from_wkt1(parameters.datum_name.as_deref().unwrap_or("unnamed"))?;
    let datum = GeodeticReferenceFrame {
        name: datum_name,
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        anchor: None,
        anchor_epoch: None,
        ellipsoid: Ellipsoid {
            name: ellipsoid_name,
            identifiers: Vec::new(),
            semi_major_axis: Measure::new(parameters.semi_major, UnitOfMeasure::metre()),
            shape,
            celestial_body,
        },
        prime_meridian: PrimeMeridian {
            name: prime_meridian_name,
            identifiers: Vec::new(),
            longitude: Measure::new(parameters.prime_meridian_offset, UnitOfMeasure::degree()),
        },
        dynamic: None,
    };
    let unit = angular_unit(
        &parameters.angular_unit_name,
        parameters.angular_unit_to_radians,
    );
    Ok(GeographicCrs {
        name: parameters.name.clone(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: GeodeticDatum::ReferenceFrame(Arc::new(datum)),
        coordinate_system: EllipsoidalCs::latitude_longitude(&unit),
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    })
}

fn is_dynamic(crs: &Crs) -> bool {
    // OGRSpatialReference::IsDynamic, which also counts EPSG datum 6326 as dynamic
    let datum = match crs {
        Crs::Geographic(crs) => &crs.datum,
        Crs::Geodetic(crs) => &crs.datum,
        Crs::Projected(crs) => crs.base_crs.datum(),
        _ => return false,
    };
    match datum {
        GeodeticDatum::ReferenceFrame(frame) => {
            frame.dynamic.is_some() || epsg_code(&frame.identifiers) == 6326
        }
        GeodeticDatum::Ensemble(ensemble) => ensemble.members[0].dynamic.is_some(),
    }
}

fn datum_code_of_geographic(crs: &GeographicCrs) -> i32 {
    match &crs.datum {
        GeodeticDatum::ReferenceFrame(frame) => epsg_code(&frame.identifiers),
        GeodeticDatum::Ensemble(ensemble) => epsg_code(&ensemble.identifiers),
    }
}

fn with_datum_and_ellipsoid_codes(crs: &mut GeographicCrs, datum: i32, ellipsoid: i32) {
    // OGRSpatialReference::SetAuthority on the DATUM and SPHEROID nodes
    let GeodeticDatum::ReferenceFrame(frame) = &mut crs.datum else {
        return;
    };
    let frame = Arc::make_mut(frame);
    if datum != USER_DEFINED {
        frame.identifiers = vec![epsg_identifier(datum)];
    }
    if ellipsoid != USER_DEFINED {
        frame.ellipsoid.identifiers = vec![epsg_identifier(ellipsoid)];
    }
}

fn wkt_text(node: &WktNode) -> String {
    // OGR_SRSNode::exportToWkt
    let value = if node.value.len() >= 2 && node.value.starts_with('"') && node.value.ends_with('"')
    {
        wkt1_quoted(strip_quotes(&node.value))
    } else {
        node.value.clone()
    };
    if node.children.is_empty() {
        return value;
    }
    let children: Vec<String> = node.children.iter().map(wkt_text).collect();
    format!("{value}[{}]", children.join(","))
}

fn set_epsg_authority(node: &mut WktNode, code: i32) {
    // OGRSpatialReference::SetAuthority, which replaces the node's AUTHORITY child
    node.children
        .retain(|child| !child.value.eq_ignore_ascii_case("AUTHORITY"));
    let leaf = |value: String| WktNode {
        value,
        children: Vec::new(),
    };
    node.children.push(WktNode {
        value: "AUTHORITY".to_string(),
        children: vec![
            leaf(wkt1_quoted(EPSG)),
            leaf(wkt1_quoted(&code.to_string())),
        ],
    });
}

fn geographic_crs_from_node_tree_with_datum_codes(
    node_tree: &str,
    datum: i32,
    ellipsoid: i32,
) -> Result<GeographicCrs, Error> {
    // OGRSpatialReference::SetAuthority("DATUM") and ("SPHEROID") edit the WKT1 node tree, which PROJ then imports back
    let mut root = WktNode::parse(node_tree)?;
    let missing = |keyword: &str| Error::InvalidWkt(format!("WKT1 GEOGCS has no {keyword} node"));
    let datum_node = root
        .children
        .iter_mut()
        .find(|child| child.value.eq_ignore_ascii_case("DATUM"))
        .ok_or_else(|| missing("DATUM"))?;
    if datum != USER_DEFINED {
        set_epsg_authority(datum_node, datum);
    }
    if ellipsoid != USER_DEFINED {
        let ellipsoid_node = datum_node
            .children
            .iter_mut()
            .find(|child| child.value.eq_ignore_ascii_case("SPHEROID"))
            .ok_or_else(|| missing("SPHEROID"))?;
        set_epsg_authority(ellipsoid_node, ellipsoid);
    }
    match Crs::from_wkt_keeping_identifiers(&wkt_text(&root))? {
        Crs::Geographic(geographic) => Ok(geographic),
        other => Err(Error::InvalidWkt(format!(
            "WKT1 GEOGCS read back as {}",
            other.name()
        ))),
    }
}

fn conversion_from_mapping(
    mapping: &MethodMapping,
    values: &[(i32, f64)],
) -> Result<Conversion, Error> {
    // the Conversion::create* PROJ functions OGR's Set* methods call, with angles in degrees and lengths in metres
    let parameter_values = mapping
        .params
        .iter()
        .map(|parameter| {
            let (_, value) = values
                .iter()
                .find(|(code, _)| *code == parameter.epsg_code)
                .ok_or_else(|| {
                    Error::UnsupportedCrs(format!(
                        "no value for parameter {} of {}",
                        parameter.wkt2_name, mapping.wkt2_name
                    ))
                })?;
            let unit = if SCALE_PARAMETERS.contains(&parameter.epsg_code) {
                UnitOfMeasure::scale_unity()
            } else if LINEAR_PARAMETERS.contains(&parameter.epsg_code) {
                UnitOfMeasure::metre()
            } else {
                UnitOfMeasure::degree()
            };
            let identifiers = if parameter.epsg_code == 0 {
                Vec::new()
            } else {
                vec![epsg_identifier(parameter.epsg_code)]
            };
            Ok(OperationParameterValue {
                parameter: OperationParameter {
                    name: parameter.wkt2_name.to_string(),
                    identifiers,
                },
                value: ParameterValue::Measure(Measure::new(*value, unit)),
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let method_identifiers = if mapping.epsg_code == 0 {
        Vec::new()
    } else {
        vec![epsg_identifier(mapping.epsg_code)]
    };
    Ok(Conversion {
        name: mapping.wkt2_name.to_string(),
        interpolation_crs: None,
        identifiers: Vec::new(),
        method: OperationMethod {
            name: mapping.wkt2_name.to_string(),
            approximate_transverse_mercator: false,
            identifiers: method_identifiers,
        },
        parameter_values,
    })
}

fn epsg_conversion(method: i32, values: &[(i32, f64)]) -> Result<Conversion, Error> {
    let mapping = mapping_by_code(method).ok_or_else(|| {
        Error::UnsupportedCrs(format!("PROJ has no mapping for EPSG method {method}"))
    })?;
    conversion_from_mapping(mapping, values)
}

fn proj_conversion(method_name: &str, values: &[(i32, f64)]) -> Result<Conversion, Error> {
    let mapping = mapping_by_wkt2_name(method_name).ok_or_else(|| {
        Error::UnsupportedCrs(format!("PROJ has no mapping for method {method_name}"))
    })?;
    conversion_from_mapping(mapping, values)
}

enum AxesKind {
    EastingNorthing,
    WestingSouthing,
    NorthPole,
    SouthPole,
}

enum Projection {
    Conversion(Conversion, AxesKind),
    // OGR's SetProjection and SetNormProjParm, which edit the WKT1 PROJCS node
    Wkt1(&'static str, Vec<(&'static str, f64)>),
    Unknown,
}

fn projection(definition: &Definition) -> Result<Projection, Error> {
    // the coordinate transformation switch of GTIFGetOGISDefnAsOSR and OGR's Set* methods
    use transformation as t;
    let mut parameter = [0.0; 10];
    let count = definition.parameter_count.min(10);
    parameter[..count].copy_from_slice(&definition.parameters[..count]);
    let [p0, p1, p2, p3, p4, p5, p6, ..] = parameter;
    let plain = |conversion: Result<Conversion, Error>| {
        conversion.map(|conversion| Projection::Conversion(conversion, AxesKind::EastingNorthing))
    };
    let natural_origin = [(8801, p0), (8802, p1), (8806, p5), (8807, p6)];
    let natural_origin_scale = [(8801, p0), (8802, p1), (8805, p4), (8806, p5), (8807, p6)];
    match definition.coordinate_transformation {
        t::TRANSVERSE_MERCATOR => plain(epsg_conversion(9807, &natural_origin_scale)),
        t::TRANSVERSE_MERCATOR_SOUTH_ORIENTED => Ok(Projection::Conversion(
            epsg_conversion(9808, &natural_origin_scale)?,
            AxesKind::WestingSouthing,
        )),
        t::MERCATOR => {
            let pseudo_mercator =
                definition.projection_method == 1024 || definition.projection_method == 9841;
            if pseudo_mercator {
                return plain(epsg_conversion(
                    1024,
                    &[(8801, 0.0), (8802, p1), (8806, p5), (8807, p6)],
                ));
            }
            if definition.parameter_keys[2] == PROJ_STANDARD_PARALLEL_1_KEY {
                return mercator_2sp(p2, p0, p1, p5, p6);
            }
            if p0 != 0.0 && p4 == 1.0 {
                return mercator_2sp(p0, 0.0, p1, p5, p6);
            }
            plain(epsg_conversion(9804, &natural_origin_scale))
        }
        t::OBLIQUE_STEREOGRAPHIC => plain(epsg_conversion(9809, &natural_origin_scale)),
        t::STEREOGRAPHIC => plain(proj_conversion("Stereographic", &natural_origin_scale)),
        t::OBLIQUE_MERCATOR => plain(epsg_conversion(
            9812,
            &[
                (8811, p0),
                (8812, p1),
                (8813, p2),
                (8814, p3),
                (8815, p4),
                (8806, p5),
                (8807, p6),
            ],
        )),
        t::HOTINE_OBLIQUE_MERCATOR_AZIMUTH_CENTER => plain(epsg_conversion(
            9815,
            &[
                (8811, p0),
                (8812, p1),
                (8813, p2),
                (8814, p3),
                (8815, p4),
                (8816, p5),
                (8817, p6),
            ],
        )),
        t::OBLIQUE_MERCATOR_LABORDE => plain(epsg_conversion(
            9813,
            &[
                (8811, p0),
                (8812, p1),
                (8813, p2),
                (8815, p4),
                (8806, p5),
                (8807, p6),
            ],
        )),
        t::EQUIDISTANT_CONIC => plain(epsg_conversion(
            1119,
            &[
                (8821, p2),
                (8822, p3),
                (8823, p0),
                (8824, p1),
                (8826, p5),
                (8827, p6),
            ],
        )),
        t::CASSINI_SOLDNER => plain(epsg_conversion(9806, &natural_origin)),
        t::POLYCONIC => plain(epsg_conversion(9818, &natural_origin)),
        t::AZIMUTHAL_EQUIDISTANT => plain(epsg_conversion(1125, &natural_origin)),
        t::MILLER_CYLINDRICAL => plain(proj_conversion(
            "Miller Cylindrical",
            &[(8802, p1), (8806, p5), (8807, p6)],
        )),
        t::EQUIRECTANGULAR => {
            if p0 == 0.0 {
                return plain(epsg_conversion(
                    1028,
                    &[(8823, p2), (8802, p1), (8806, p5), (8807, p6)],
                ));
            }
            Ok(Projection::Wkt1(
                "Equirectangular",
                vec![
                    ("latitude_of_origin", p0),
                    ("central_meridian", p1),
                    ("standard_parallel_1", p2),
                    ("false_easting", p5),
                    ("false_northing", p6),
                ],
            ))
        }
        t::GNOMONIC => plain(proj_conversion("Gnomonic", &natural_origin)),
        t::LAMBERT_AZIMUTHAL_EQUAL_AREA => {
            let axes = if (p0 - 90.0).abs() < 1e-10 && p1 == 0.0 {
                AxesKind::NorthPole
            } else if (p0 + 90.0).abs() < 1e-10 && p1 == 0.0 {
                AxesKind::SouthPole
            } else {
                AxesKind::EastingNorthing
            };
            Ok(Projection::Conversion(
                epsg_conversion(9820, &natural_origin)?,
                axes,
            ))
        }
        t::ORTHOGRAPHIC => plain(epsg_conversion(9840, &natural_origin)),
        t::ROBINSON => plain(proj_conversion(
            "Robinson",
            &[(8802, p1), (8806, p5), (8807, p6)],
        )),
        t::SINUSOIDAL => plain(proj_conversion(
            "Sinusoidal",
            &[(8802, p1), (8806, p5), (8807, p6)],
        )),
        t::VAN_DER_GRINTEN => plain(proj_conversion(
            "Van Der Grinten",
            &[(8802, p1), (8806, p5), (8807, p6)],
        )),
        t::POLAR_STEREOGRAPHIC => {
            let conversion = if p4 == 1.0 && (p0.abs() - 90.0).abs() > 1e-8 {
                epsg_conversion(9829, &[(8832, p0), (8833, p1), (8806, p5), (8807, p6)])?
            } else {
                epsg_conversion(9810, &natural_origin_scale)?
            };
            let axes = if p0 > 0.0 {
                AxesKind::NorthPole
            } else {
                AxesKind::SouthPole
            };
            Ok(Projection::Conversion(conversion, axes))
        }
        t::LAMBERT_CONFORMAL_CONIC_2SP => plain(epsg_conversion(
            9802,
            &[
                (8821, p0),
                (8822, p1),
                (8823, p2),
                (8824, p3),
                (8826, p5),
                (8827, p6),
            ],
        )),
        t::LAMBERT_CONFORMAL_CONIC_1SP => plain(epsg_conversion(9801, &natural_origin_scale)),
        t::ALBERS_EQUAL_AREA => plain(epsg_conversion(
            9822,
            &[
                (8821, p2),
                (8822, p3),
                (8823, p0),
                (8824, p1),
                (8826, p5),
                (8827, p6),
            ],
        )),
        t::NEW_ZEALAND_MAP_GRID => plain(epsg_conversion(9811, &natural_origin)),
        t::CYLINDRICAL_EQUAL_AREA => plain(epsg_conversion(
            9835,
            &[(8823, p0), (8802, p1), (8806, p5), (8807, p6)],
        )),
        _ => Ok(Projection::Unknown),
    }
}

fn mercator_2sp(
    standard_parallel: f64,
    latitude: f64,
    longitude: f64,
    false_easting: f64,
    false_northing: f64,
) -> Result<Projection, Error> {
    // OGRSpatialReference::SetMercator2SP
    if latitude == 0.0 {
        return Ok(Projection::Conversion(
            epsg_conversion(
                9805,
                &[
                    (8823, standard_parallel),
                    (8802, longitude),
                    (8806, false_easting),
                    (8807, false_northing),
                ],
            )?,
            AxesKind::EastingNorthing,
        ));
    }
    Ok(Projection::Wkt1(
        "Mercator_2SP",
        vec![
            ("standard_parallel_1", standard_parallel),
            ("latitude_of_origin", latitude),
            ("central_meridian", longitude),
            ("false_easting", false_easting),
            ("false_northing", false_northing),
        ],
    ))
}

fn cartesian_axes(kind: &AxesKind, unit: &UnitOfMeasure) -> CartesianCs {
    match kind {
        AxesKind::EastingNorthing => easting_northing(unit),
        AxesKind::WestingSouthing => CartesianCs {
            identifiers: Vec::new(),
            axes: vec![
                axis("Easting", "Y", AxisDirection::West, unit),
                axis("Northing", "X", AxisDirection::South, unit),
            ],
        },
        AxesKind::NorthPole => north_pole_easting_south_northing_south(unit),
        AxesKind::SouthPole => south_pole_easting_north_northing_north(unit),
    }
}

fn wkt1_quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn projected_from_wkt1_projection(
    state: &ProjectedState,
    base: &GeographicCrs,
    projection_name: &str,
    parameters: &[(&str, f64)],
) -> Result<Crs, Error> {
    // OGR edits the WKT1 PROJCS node and PROJ imports it back
    let base_wkt =
        Crs::Geographic(base.clone()).to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)?;
    let parameters: String = parameters
        .iter()
        .map(|(name, value)| format!(",PARAMETER[{},{value}]", wkt1_quoted(name)))
        .collect();
    let wkt = format!(
        "PROJCS[{},{base_wkt},PROJECTION[{}]{parameters},UNIT[{},{}]]",
        wkt1_quoted(&state.name),
        wkt1_quoted(projection_name),
        wkt1_quoted(&state.linear_unit.name),
        state.linear_unit.conversion_to_si
    );
    Crs::from_wkt(&wkt)
}

struct VerticalKeys {
    crs: i32,
    datum: i32,
    units: i32,
}

impl VerticalKeys {
    fn read(keys: &GeoKeyDirectory) -> Self {
        let read = |id| keys.short(id).map_or(0, i32::from);
        let mut vertical = Self {
            crs: read(VERTICAL_CRS_KEY),
            datum: read(VERTICAL_DATUM_KEY),
            units: read(VERTICAL_UNITS_KEY),
        };
        // gt_wkt_srs.cpp: codes 5001 to 5033 were ellipsoidal height systems named after a geodetic datum
        if (5001..=5033).contains(&vertical.crs) && vertical.datum == 0 {
            vertical.datum = vertical.crs + 1000;
            vertical.crs = 0;
        }
        vertical
    }

    fn any(&self) -> bool {
        self.crs != 0 || self.datum != 0 || self.units != 0
    }

    fn clear(&mut self) {
        self.crs = 0;
        self.datum = 0;
        self.units = 0;
    }
}

fn vertical_crs_name_citation(keys: &GeoKeyDirectory) -> Option<String> {
    // a "VCS Name = " citation is cut at its first pipe
    let citation = ascii_key(keys, VERTICAL_CITATION_KEY)?;
    let rest = citation.get("VCS Name = ".len()..)?;
    starts_with_ignoring_case(citation, "VCS Name = ")
        .then(|| rest.split('|').next().unwrap_or(rest).to_string())
}

fn vertical_citation(keys: &GeoKeyDirectory) -> Option<String> {
    vertical_crs_name_citation(keys)
        .or_else(|| ascii_key(keys, VERTICAL_CITATION_KEY).map(str::to_string))
}

fn manual_vertical_crs(name: &str, vertical: &VerticalKeys) -> Result<VerticalCrs, Error> {
    // FillCompoundCRSWithManualVertCS
    let mut datum_name = "unknown".to_string();
    let mut datum_code = None;
    if vertical.datum > 0 && vertical.datum != USER_DEFINED {
        datum_code = Some(vertical.datum);
        let code = vertical.datum.unsigned_abs();
        if let Some(datum) = found(create_geodetic_datum(code))? {
            datum_name = datum.name;
        } else if let Some(datum) = found(create_vertical_datum(code))? {
            datum_name = datum.name;
        }
    } else if vertical.datum == USER_DEFINED {
        let mut first: Option<(String, i32)> = None;
        for row in objects_named(NameTable::VerticalCrs, name, EPSG_NAME_SEARCH) {
            let Some(Crs::Vertical(crs)) = registry_crs(row.epsg_code() as i32)? else {
                continue;
            };
            let frame = crs.datum.as_reference_frame();
            let code = epsg_code(&frame.identifiers);
            if code == 0 {
                continue;
            }
            match &first {
                None => first = Some((frame.name.clone(), code)),
                Some((_, first_code)) if *first_code != code => {
                    first = None;
                    break;
                }
                Some(_) => {}
            }
        }
        if let Some((name, code)) = first {
            datum_name = name;
            datum_code = Some(code);
        }
    }
    let unit = if vertical.units > 0 && vertical.units != USER_DEFINED && vertical.units != 9001 {
        match found(create_unit_of_measure(vertical.units.unsigned_abs()))? {
            Some(unit) => epsg_unit(
                &unit.name,
                unit.conversion_to_si,
                UnitType::Linear,
                vertical.units,
            ),
            None => epsg_unit("unknown", 1.0, UnitType::Linear, vertical.units),
        }
    } else {
        UnitOfMeasure::metre()
    };
    Ok(VerticalCrs {
        name: name.to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        datum: VerticalDatum::ReferenceFrame(VerticalReferenceFrame {
            name: datum_name,
            identifiers: datum_code.map(epsg_identifier).into_iter().collect(),
            remarks: String::new(),
            domains: Vec::new(),
            anchor: None,
            anchor_epoch: None,
            dynamic: None,
            wkt1_datum_type: crate::iso19111::datum::WKT1_GEOID_MODEL_DERIVED.to_string(),
        }),
        coordinate_system: VerticalCs::gravity_related_height(&unit),
        geoid_models: Vec::new(),
    })
}

fn compound_name(keys: &GeoKeyDirectory, horizontal_name: &str, vertical_name: &str) -> String {
    match ascii_key(keys, GT_CITATION_KEY) {
        Some(citation) if !citation.contains(" = ") => citation.to_string(),
        _ => format!("{horizontal_name} + {vertical_name}"),
    }
}

fn compound(name: String, horizontal: Crs, vertical: VerticalCrs) -> Crs {
    Crs::Compound(CompoundCrs {
        name,
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components: vec![horizontal, Crs::Vertical(vertical)],
    })
}

fn local_crs(
    keys: &GeoKeyDirectory,
    definition: &Definition,
    vertical: &VerticalKeys,
) -> Result<Crs, Error> {
    // the LOCAL_CS branch of GTIFGetOGISDefnAsOSR
    if let Some(citation) = ascii_key(keys, PROJECTED_CITATION_KEY)
        && let Some(start) = citation.find("ESRI PE String = ")
    {
        return Crs::from_wkt(&citation[start + "ESRI PE String = ".len()..]);
    }
    let citation = ascii_key(keys, GT_CITATION_KEY)
        .or_else(|| ascii_key(keys, GEODETIC_CITATION_KEY))
        .unwrap_or("unnamed");
    let name = cleaned_imagine_name(citation);
    let unit = match length_unit_info(definition.length_unit)? {
        Some((unit_name, metres)) if definition.length_unit != USER_DEFINED => {
            epsg_unit(&unit_name, metres, UnitType::Linear, definition.length_unit)
        }
        _ => unit_without_code(
            "unknown",
            definition.length_unit_in_metres,
            UnitType::Linear,
        ),
    };
    let horizontal = Crs::Engineering(EngineeringCrs {
        name: name.clone(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        datum: EngineeringDatum {
            name: UNKNOWN_ENGINEERING_DATUM.to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            anchor: None,
        },
        coordinate_system: CoordinateSystem::Cartesian(easting_northing(&unit)),
    });
    if vertical.units == 0 {
        return Ok(horizontal);
    }
    let vertical_name = vertical_citation(keys).unwrap_or_else(|| "unknown".to_string());
    let vertical_crs = manual_vertical_crs(&vertical_name, vertical)?;
    Ok(compound(
        compound_name(keys, &name, &vertical_name),
        horizontal,
        vertical_crs,
    ))
}

fn named_epsg_crs(crs: &Crs, table: NameTable) -> Result<Option<Crs>, Error> {
    // the name search of GTIFGetOGISDefnAsOSR for a CRS with no identifier, kept when equivalent to the EPSG definition
    let Some(code) = official_name(table, crs.name()) else {
        return Ok(None);
    };
    let Some(reference) = registry_crs(code)? else {
        return Ok(None);
    };
    if crs.is_equivalent_to(&reference, Criterion::EquivalentExceptAxisOrderGeogcrs) {
        return Ok(Some(reference));
    }
    let wkt1 = reference.to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)?;
    let reference_from_wkt1 = Crs::from_wkt(&wkt1)?;
    if crs.is_equivalent_to(
        &reference_from_wkt1,
        Criterion::EquivalentExceptAxisOrderGeogcrs,
    ) {
        return Ok(Some(reference));
    }
    Ok(None)
}

fn best_compound_match(compound: Crs) -> Result<Crs, Error> {
    // OGRSpatialReference::FindBestMatch(100), which prefers a single EPSG match
    let full_matches: Vec<_> = compound
        .identify_in(OperationAuthority::Epsg)?
        .into_iter()
        .filter(|identified| identified.confidence >= 100)
        .collect();
    if let [single] = full_matches.as_slice() {
        return Ok(single.crs.clone());
    }
    Ok(compound)
}

fn without_known_towgs84(horizontal: Crs, towgs84: Option<[f64; 7]>) -> Result<Crs, Error> {
    // OGRSpatialReference::StripTOWGS84IfKnownDatum, as OSR_STRIP_TOWGS84 defaults to YES
    let Some(parameters) = towgs84 else {
        return Ok(horizontal);
    };
    let datum = match &horizontal {
        Crs::Geographic(crs) => Some(crs.datum.as_reference_frame()),
        Crs::Projected(crs) => Some(crs.base_crs.datum().as_reference_frame()),
        Crs::Geodetic(crs) => Some(crs.datum.as_reference_frame()),
        _ => None,
    };
    let known = !horizontal.identifiers().is_empty()
        || datum.as_ref().is_some_and(|datum| {
            !datum.identifiers.is_empty()
                || (datum.name != "unknown"
                    && !objects_named(
                        NameTable::GeodeticReferenceFrame,
                        &datum.name,
                        EPSG_NAME_SEARCH,
                    )
                    .is_empty())
        });
    if known {
        return Ok(horizontal);
    }
    Ok(Crs::Bound(bound_crs_from_towgs84(horizontal, &parameters)?))
}

impl Crs {
    pub fn from_geokeys(keys: &GeoKeyDirectory) -> Result<Self, Error> {
        // GTIFGetDefn then GTIFGetOGISDefnAsOSR
        let mut definition = Definition::read(keys)?;
        if definition.model == USER_DEFINED && definition.projected_crs != USER_DEFINED {
            definition.model = MODEL_PROJECTED;
        }
        let mut vertical = VerticalKeys::read(keys);
        let model = definition.model;
        if model != MODEL_PROJECTED && model != MODEL_GEOGRAPHIC && model != MODEL_GEOCENTRIC {
            return local_crs(keys, &definition, &vertical);
        }

        let geocentric_state = (model == MODEL_GEOCENTRIC)
            .then(|| -> Result<(String, UnitOfMeasure), Error> {
                let name = ascii_key(keys, GT_CITATION_KEY)
                    .or_else(|| ascii_key(keys, GEODETIC_CITATION_KEY))
                    .unwrap_or("unnamed")
                    .to_string();
                let unit = match length_unit_info(definition.length_unit)? {
                    Some((unit_name, metres)) if definition.length_unit != USER_DEFINED => {
                        epsg_unit(&unit_name, metres, UnitType::Linear, definition.length_unit)
                    }
                    _ => unit_without_code(
                        "unknown",
                        definition.length_unit_in_metres,
                        UnitType::Linear,
                    ),
                };
                Ok((name, unit))
            })
            .transpose()?;

        let mut projected: Option<ProjectedState> = None;
        let mut linear_unit_is_set = false;
        if model == MODEL_PROJECTED {
            let unknown_unit = || unit_without_code("unknown", 1.0, UnitType::Linear);
            if definition.projected_crs != USER_DEFINED {
                let name = projected_crs_info(definition.projected_crs)?
                    .map_or_else(|| "unnamed".to_string(), |info| info.name);
                let mut state = ProjectedState::new(&name);
                state.set_linear_unit(unknown_unit());
                projected = Some(state);
            } else {
                let mut try_gt_citation = true;
                if let Some(citation) = ascii_key(keys, PROJECTED_CITATION_KEY) {
                    try_gt_citation = false;
                    if !set_citation_to_projected(
                        keys,
                        citation,
                        PROJECTED_CITATION_KEY,
                        &mut projected,
                        &mut linear_unit_is_set,
                    )? {
                        if !starts_with_ignoring_case(citation, "LUnits = ") {
                            set_projected_name(&mut projected, citation);
                            if let Some(state) = projected.as_mut() {
                                state.set_linear_unit(unknown_unit());
                            }
                        } else {
                            try_gt_citation = true;
                        }
                    }
                }
                if try_gt_citation {
                    let citation = ascii_key(keys, GT_CITATION_KEY);
                    let set = match citation {
                        Some(citation) => set_citation_to_projected(
                            keys,
                            citation,
                            GT_CITATION_KEY,
                            &mut projected,
                            &mut linear_unit_is_set,
                        )?,
                        None => true,
                    };
                    let name = match citation {
                        Some(citation) if !set => citation,
                        _ => "unnamed",
                    };
                    set_projected_name(&mut projected, name);
                    if let Some(state) = projected.as_mut() {
                        state.set_linear_unit(unknown_unit());
                    }
                }
            }
            refuse_esri_state_plane_citations(
                keys,
                &mut definition,
                &mut projected,
                &mut linear_unit_is_set,
            )?;
            if let Some(citation) = ascii_key(keys, GT_CITATION_KEY) {
                set_citation_to_projected(
                    keys,
                    citation,
                    GT_CITATION_KEY,
                    &mut projected,
                    &mut linear_unit_is_set,
                )?;
            }
        }

        let geographic_parameters = geographic_parameters(keys, &mut definition)?;
        let mut geographic = geographic_crs(&geographic_parameters)?;
        let mut replacement: Option<Crs> = None;
        let mut geographic_3d = false;
        let mut set_datum_and_ellipsoid_codes = true;
        let geographic_code = definition.geographic_crs;
        if geographic_code != USER_DEFINED && geographic_code > 0 && model != MODEL_GEOCENTRIC {
            let epsg_geographic = registry_crs(geographic_code)?;
            match &epsg_geographic {
                Some(crs) if is_dynamic(crs) && model == MODEL_GEOGRAPHIC => {
                    replacement = Some(crs.clone());
                    set_datum_and_ellipsoid_codes = false;
                }
                Some(_) => geographic.identifiers = vec![epsg_identifier(geographic_code)],
                None => set_datum_and_ellipsoid_codes = false,
            }
            let mut vertical_code = vertical.crs;
            if vertical.datum == 6030 && geographic_code == GEOGRAPHIC_WGS84 {
                vertical_code = 4979;
            }
            if vertical_code > 0
                && vertical_code != USER_DEFINED
                && let Some(Crs::Geographic(epsg_2d)) = &epsg_geographic
                && epsg_2d.coordinate_system.axes.len() == 2
                && let Some(Crs::Geographic(epsg_3d)) = registry_crs(vertical_code)?
                && epsg_3d.coordinate_system.axes.len() == 3
                && datum_code_of_geographic(epsg_2d) == datum_code_of_geographic(&epsg_3d)
            {
                vertical.clear();
                if replacement.is_some() {
                    replacement = Some(Crs::Geographic(epsg_3d.clone()));
                }
                geographic = epsg_3d;
                set_datum_and_ellipsoid_codes = false;
                geographic_3d = true;
            }
        }
        let has_datum_or_ellipsoid_code =
            definition.datum != USER_DEFINED || definition.ellipsoid != USER_DEFINED;
        if set_datum_and_ellipsoid_codes && model == MODEL_GEOCENTRIC {
            with_datum_and_ellipsoid_codes(&mut geographic, definition.datum, definition.ellipsoid);
        } else if set_datum_and_ellipsoid_codes && has_datum_or_ellipsoid_code {
            let crs = Crs::Geographic(geographic);
            // gdal's node tree of a projected model is a PROJCS, whose GEOGCS PROJ writes without AXIS and reads back in longitude, latitude order
            let node_tree = if model == MODEL_PROJECTED {
                crs.to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)?
            } else {
                crs.to_non_strict_wkt_with_axes(WktDialect::Wkt1Gdal)?
            };
            geographic = geographic_crs_from_node_tree_with_datum_codes(
                &node_tree,
                definition.datum,
                definition.ellipsoid,
            )?;
        }

        if let Some(state) = projected.as_mut()
            && !linear_unit_is_set
        {
            let unit = match length_unit_info(definition.length_unit)? {
                Some((unit_name, metres)) if definition.length_unit != USER_DEFINED => {
                    epsg_unit(&unit_name, metres, UnitType::Linear, definition.length_unit)
                }
                _ => unit_without_code(
                    "unknown",
                    definition.length_unit_in_metres,
                    UnitType::Linear,
                ),
            };
            state.set_linear_unit(unit);
        }

        let only_projected_crs_key = [
            PROJECTION_KEY,
            PROJ_METHOD_KEY,
            GEODETIC_CRS_KEY,
            GEODETIC_DATUM_KEY,
            ELLIPSOID_KEY,
        ]
        .iter()
        .all(|id| keys.short(*id).is_none());
        let mut from_epsg = None;
        if let Some(state) = &projected
            && definition.projected_crs != USER_DEFINED
            && only_projected_crs_key
            && let Some(Crs::Projected(mut epsg_projected)) =
                registry_crs(definition.projected_crs)?
        {
            let epsg_unit = &epsg_projected.coordinate_system.axes[0].unit;
            let metres = state.linear_unit.conversion_to_si;
            if (metres - epsg_unit.conversion_to_si).abs() > 1e-15 * metres {
                for axis in &mut epsg_projected.coordinate_system.axes {
                    axis.unit = state.linear_unit.clone();
                }
                epsg_projected.coordinate_system.identifiers.clear();
            }
            if geographic_3d {
                let height_unit = geographic.coordinate_system.axes[2].unit.clone();
                epsg_projected.base_crs = Box::new(GeodeticBaseCrs::Geographic(geographic.clone()));
                epsg_projected.coordinate_system.identifiers.clear();
                epsg_projected.coordinate_system.axes.push(
                    crate::iso19111::coordinate_system::CoordinateSystemAxis::ellipsoidal_height_up(
                        &height_unit,
                    ),
                );
            }
            from_epsg = Some(Crs::Projected(epsg_projected));
        }

        let mut towgs84 = None;
        if !definition.towgs84.is_empty() && from_epsg.is_none() {
            let mut parameters = [0.0; 7];
            for (parameter, value) in parameters.iter_mut().zip(&definition.towgs84) {
                *parameter = *value;
            }
            towgs84 = Some(parameters);
        }

        let mut horizontal = match (from_epsg, replacement, projected, geocentric_state) {
            (Some(crs), ..) => crs,
            (None, Some(crs), ..) => crs,
            (None, None, Some(mut state), _) => match projection(&definition)? {
                Projection::Conversion(conversion, axes_kind) => {
                    state.coordinate_system = cartesian_axes(&axes_kind, &state.linear_unit);
                    state.conversion = Some(conversion);
                    if definition.projected_crs != USER_DEFINED
                        && registry_crs(definition.projected_crs)?.is_some()
                    {
                        state.identifiers = vec![epsg_identifier(definition.projected_crs)];
                    }
                    projected_crs(state, geographic)?
                }
                Projection::Wkt1(projection_name, parameters) => {
                    let mut crs = projected_from_wkt1_projection(
                        &state,
                        &geographic,
                        projection_name,
                        &parameters,
                    )?;
                    if definition.projected_crs != USER_DEFINED
                        && registry_crs(definition.projected_crs)?.is_some()
                        && let Crs::Projected(projected) = &mut crs
                    {
                        projected.identifiers = vec![epsg_identifier(definition.projected_crs)];
                    }
                    crs
                }
                Projection::Unknown => {
                    towgs84 = None;
                    local_crs_named(&state.name)
                }
            },
            (None, None, None, Some((name, unit))) => Crs::Geodetic(GeodeticCrs {
                name,
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                deprecated: false,
                datum: geographic.datum,
                coordinate_system: GeodeticCs::Cartesian(geocentric(&unit)),
            }),
            (None, None, None, None) => Crs::Geographic(geographic),
        };

        if let Crs::Projected(projected) = &mut horizontal
            && projected.coordinate_system.axes.len() == 2
        {
            let name = projected.name.clone();
            if name.eq_ignore_ascii_case("WGS_1984_Web_Mercator")
                || name.eq_ignore_ascii_case("Google Maps Global Mercator")
            {
                return Err(Error::UnsupportedCrs(format!(
                    "GDAL reads a projected CRS named {name} as ESRI:102113 or EPSG:900913, which the EPSG registry does not hold"
                )));
            }
            if name.contains('_')
                && let Some(code) = official_name(NameTable::ProjectedCrs, &name)
                && let Some(crs) = registry_crs(code)?
            {
                projected.name = crs.name().to_string();
            }
        }

        let is_2d_projected =
            matches!(&horizontal, Crs::Projected(crs) if crs.coordinate_system.axes.len() == 2);
        let is_geographic = matches!(horizontal, Crs::Geographic(_));
        if (is_2d_projected || is_geographic)
            && towgs84.is_none()
            && horizontal.identifiers().is_empty()
            && definition.angular_unit_in_degrees == 1.0
        {
            let table = if is_2d_projected {
                NameTable::ProjectedCrs
            } else if axis_count(&horizontal) == 2 {
                NameTable::Geographic2dCrs
            } else {
                NameTable::Geographic3dCrs
            };
            if let Some(reference) = named_epsg_crs(&horizontal, table)? {
                horizontal = reference;
            }
        }

        if vertical.crs > USER_DEFINED
            || vertical.datum > USER_DEFINED
            || vertical.units > USER_DEFINED
        {
            vertical.clear();
        }
        let mut crs = if vertical.any() {
            let horizontal_name = horizontal.name().to_string();
            let horizontal_has_code = !horizontal.identifiers().is_empty();
            let mut vertical_name =
                vertical_crs_name_citation(keys).filter(|citation| !citation.is_empty());
            let mut epsg_vertical = None;
            let mut can_build_compound = true;
            if vertical.crs != USER_DEFINED && vertical.crs > 0 {
                match registry_crs(vertical.crs)? {
                    Some(Crs::Vertical(crs)) => {
                        vertical_name = Some(crs.name.clone());
                        epsg_vertical = Some(crs);
                    }
                    _ => can_build_compound = false,
                }
            }
            let vertical_name = vertical_name.unwrap_or_else(|| "unknown".to_string());
            if can_build_compound {
                let name = compound_name(keys, &horizontal_name, &vertical_name);
                let horizontal = without_known_towgs84(horizontal, towgs84)?;
                match epsg_vertical {
                    Some(vertical_crs) => {
                        let compound = compound(name, horizontal, vertical_crs);
                        if horizontal_has_code {
                            best_compound_match(compound)?
                        } else {
                            compound
                        }
                    }
                    None => {
                        let citation = vertical_citation(keys).unwrap_or_default();
                        compound(name, horizontal, manual_vertical_crs(&citation, &vertical)?)
                    }
                }
            } else {
                without_known_towgs84(horizontal, towgs84)?
            }
        } else {
            without_known_towgs84(horizontal, towgs84)?
        };

        if definition.angular_unit_in_degrees != 1.0 {
            // gt_wkt_srs.cpp exports a CRS whose angular unit is not the degree to WKT1, with its axes, and imports it back
            crs = Crs::from_wkt_keeping_identifiers(
                &crs.to_wkt_with_axes(WktDialect::Wkt1Gdal, WktLayout::SingleLine)?,
            )?;
        }
        Ok(crs)
    }
}

fn local_crs_named(name: &str) -> Crs {
    // OGRSpatialReference::Clear then SetLocalCS, for a projection GDAL does not map
    Crs::Engineering(EngineeringCrs {
        name: name.to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        datum: EngineeringDatum {
            name: UNKNOWN_ENGINEERING_DATUM.to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            anchor: None,
        },
        coordinate_system: CoordinateSystem::Cartesian(easting_northing(&UnitOfMeasure::metre())),
    })
}

fn projected_crs(state: ProjectedState, base: GeographicCrs) -> Result<Crs, Error> {
    let conversion = state.conversion.ok_or_else(|| {
        Error::UnsupportedCrs("the projected CRS has no projection method".to_string())
    })?;
    Ok(Crs::Projected(ProjectedCrs {
        name: state.name,
        identifiers: state.identifiers,
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        base_crs: Box::new(GeodeticBaseCrs::Geographic(base)),
        conversion,
        coordinate_system: state.coordinate_system,
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }))
}
