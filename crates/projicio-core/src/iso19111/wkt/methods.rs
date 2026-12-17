// adapted from PROJ src/iso19111/operation/parammappings.cpp, esriparammappings.cpp, oputils.cpp, singleoperation.cpp and conversion.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::mappings::{
    ESRI_METHOD_MAPPINGS, EsriMethodMapping, METHOD_NAME_CODES, MethodMapping,
    OTHER_METHOD_MAPPINGS, PARAM_NAME_CODES, PROJECTION_METHOD_MAPPINGS, ParamMapping,
};
use super::reader::{UtmZone, utm_zone};
use crate::Error;
use crate::iso19111::common::{Measure, UnitOfMeasure, UnitType, epsg_code};
use crate::iso19111::coordinate_system::AxisDirection;
use crate::iso19111::crs::ProjectedCrs;
use crate::iso19111::metadata::is_equivalent_name;
pub(super) use crate::iso19111::method_and_parameter_codes::METHOD_POSITION_VECTOR_GEOCENTRIC;
use crate::iso19111::method_and_parameter_codes::{
    METHOD_AXIS_ORDER_REVERSAL_2D, METHOD_AXIS_ORDER_REVERSAL_3D,
    METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR, METHOD_GEOGRAPHIC_GEOCENTRIC,
    METHOD_HEIGHT_DEPTH_REVERSAL,
};
use crate::iso19111::operation::{
    Conversion, OperationMethod, OperationParameter, OperationParameterValue, ParameterValue,
};
use crate::iso19111::proj_string_number;

pub(in crate::iso19111) const METHOD_TRANSVERSE_MERCATOR: i32 = 9807;
pub(in crate::iso19111) const METHOD_TRANSVERSE_MERCATOR_SOUTH_ORIENTATED: i32 = 9808;
pub(in crate::iso19111) const METHOD_LAMBERT_CONIC_CONFORMAL_1SP: i32 = 9801;
pub(in crate::iso19111) const METHOD_LAMBERT_CONIC_CONFORMAL_2SP: i32 = 9802;
pub(super) const METHOD_LAMBERT_CONIC_CONFORMAL_2SP_MICHIGAN: i32 = 1051;
pub(in crate::iso19111) const METHOD_MERCATOR_VARIANT_A: i32 = 9804;
pub(in crate::iso19111) const METHOD_MERCATOR_VARIANT_B: i32 = 9805;
pub(super) const METHOD_MERCATOR_SPHERICAL: i32 = 1026;
pub(in crate::iso19111) const METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR: i32 = 1024;
pub(in crate::iso19111) const METHOD_POLAR_STEREOGRAPHIC_VARIANT_A: i32 = 9810;
pub(in crate::iso19111) const METHOD_POLAR_STEREOGRAPHIC_VARIANT_B: i32 = 9829;
pub(super) const METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_A: i32 = 9812;
pub(super) const METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_B: i32 = 9815;
pub(super) const METHOD_KROVAK: i32 = 9819;
pub(super) const METHOD_KROVAK_NORTH_ORIENTED: i32 = 1041;
pub(in crate::iso19111) const METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA: i32 = 9820;
pub(super) const METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA_SPHERICAL: i32 = 1027;
pub(in crate::iso19111) const METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA: i32 = 9835;
pub(super) const METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA_SPHERICAL: i32 = 9834;
pub(super) const METHOD_EQUIDISTANT_CYLINDRICAL: i32 = 1028;
pub(super) const METHOD_EQUIDISTANT_CYLINDRICAL_SPHERICAL: i32 = 1029;
pub(super) const METHOD_VERTICAL_PERSPECTIVE: i32 = 9838;
pub(in crate::iso19111) const METHOD_ALBERS_EQUAL_AREA: i32 = 9822;
pub(in crate::iso19111) const METHOD_AZIMUTHAL_EQUIDISTANT: i32 = 1125;
pub(in crate::iso19111) const METHOD_ORTHOGRAPHIC: i32 = 9840;
pub(super) const METHOD_POSITION_VECTOR_GEOGRAPHIC_2D: i32 = 9606;
pub(super) const METHOD_POSITION_VECTOR_GEOGRAPHIC_3D: i32 = 1037;

pub(super) const PARAMETER_LATITUDE_OF_NATURAL_ORIGIN: i32 = 8801;
pub(super) const PARAMETER_LONGITUDE_OF_NATURAL_ORIGIN: i32 = 8802;
pub(super) const PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN: i32 = 8805;
pub(in crate::iso19111) const PARAMETER_FALSE_EASTING: i32 = 8806;
pub(super) const PARAMETER_FALSE_NORTHING: i32 = 8807;
pub(super) const PARAMETER_AZIMUTH_PROJECTION_CENTRE: i32 = 8813;
pub(super) const PARAMETER_ANGLE_RECTIFIED_TO_SKEW_GRID: i32 = 8814;
pub(super) const PARAMETER_LATITUDE_1ST_STD_PARALLEL: i32 = 8823;
pub(super) const PARAMETER_LATITUDE_STD_PARALLEL: i32 = 8832;
pub(super) const PARAMETER_LATITUDE_DIFFERENCE_FILE: i32 = 8657;
pub(super) const PARAMETER_X_AXIS_TRANSLATION: i32 = 8605;
pub(super) const PARAMETER_Y_AXIS_TRANSLATION: i32 = 8606;
pub(super) const PARAMETER_Z_AXIS_TRANSLATION: i32 = 8607;
pub(super) const PARAMETER_X_AXIS_ROTATION: i32 = 8608;
pub(super) const PARAMETER_Y_AXIS_ROTATION: i32 = 8609;
pub(super) const PARAMETER_Z_AXIS_ROTATION: i32 = 8610;
pub(super) const PARAMETER_SCALE_DIFFERENCE: i32 = 8611;

pub(crate) fn method_epsg_code(method: &OperationMethod) -> i32 {
    // OperationMethod::getEPSGCode
    let code = epsg_code(&method.identifiers);
    if code != 0 {
        return code;
    }
    let name = method.name.strip_suffix(" (3D)").unwrap_or(&method.name);
    METHOD_NAME_CODES
        .iter()
        .find(|(method_name, _)| is_equivalent_name(name, method_name))
        .map_or(0, |(_, code)| *code)
}

pub(super) fn method_name_of_code(code: i32) -> &'static str {
    METHOD_NAME_CODES
        .iter()
        .find(|(_, method_code)| *method_code == code)
        .map(|(name, _)| *name)
        .expect("the method code is one of PROJ's method name codes")
}

pub(super) fn parameter_name_of_code(code: i32) -> &'static str {
    PARAM_NAME_CODES
        .iter()
        .find(|(_, parameter_code)| *parameter_code == code)
        .map(|(name, _)| *name)
        .expect("the parameter code is one of PROJ's parameter name codes")
}

pub(in crate::iso19111) fn mapping_by_code(code: i32) -> Option<&'static MethodMapping> {
    // getMapping(int epsg_code)
    PROJECTION_METHOD_MAPPINGS
        .iter()
        .find(|mapping| mapping.epsg_code == code)
}

pub(crate) fn mapping_for_method(method: &OperationMethod) -> Option<&'static MethodMapping> {
    // getMapping(const OperationMethod *)
    let code = method_epsg_code(method);
    PROJECTION_METHOD_MAPPINGS.iter().find(|mapping| {
        (code != 0 && mapping.epsg_code == code)
            || is_equivalent_name(mapping.wkt2_name, &method.name)
    })
}

pub(crate) enum ProjectionByName {
    Mapped {
        method_code: i32,
        parameters: Vec<(i32, f64)>,
    },
    WebMercatorOnWgs84,
    // conversion.cpp writes +proj=ortho +f=0, which ortho.cpp runs as Orthographic on a sphere of the same semi-major axis
    OrthographicOnSphere {
        parameters: Vec<(i32, f64)>,
    },
}

pub(crate) fn projection_by_name(conversion: &Conversion) -> Option<ProjectionByName> {
    // Conversion::_exportToPROJString for a method whose EPSG code getMapping(int) does not know
    let code = method_epsg_code(&conversion.method);
    if code != 0 && mapping_by_code(code).is_some() {
        return None;
    }
    let Some(mapping) = mapping_for_method(&conversion.method) else {
        // conversion.cpp writes webmerc for a conversion of this name
        return conversion
            .name
            .eq_ignore_ascii_case("Popular Visualisation Mercator")
            .then_some(ProjectionByName::WebMercatorOnWgs84);
    };
    let values = &conversion.parameter_values;
    let parameters = mapping
        .params
        .iter()
        .map(|param| {
            let value =
                match parameter_value_by_name_or_code(values, param.wkt2_name, param.epsg_code) {
                    Some(ParameterValue::Measure(measure)) => measure.si_value(),
                    // conversion.cpp writes a missing scale factor as 1 and any other missing parameter as 0
                    _ if param.epsg_code == PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN => 1.0,
                    _ => 0.0,
                };
            (param.epsg_code, value)
        })
        .collect();
    if mapping.wkt2_name == "Orthographic (Spherical)" {
        return Some(ProjectionByName::OrthographicOnSphere { parameters });
    }
    Some(ProjectionByName::Mapped {
        method_code: mapping.epsg_code,
        parameters,
    })
}

const METHOD_KROVAK_MODIFIED: i32 = 1042;
const METHOD_KROVAK_MODIFIED_NORTH_ORIENTED: i32 = 1043;
const PARAMETER_LATITUDE_PROJECTION_CENTRE: i32 = 8811;
const PARAMETER_LONGITUDE_PROJECTION_CENTRE: i32 = 8812;
const PARAMETER_SCALE_FACTOR_PROJECTION_CENTRE: i32 = 8815;
const PARAMETER_EASTING_PROJECTION_CENTRE: i32 = 8816;
const PARAMETER_NORTHING_PROJECTION_CENTRE: i32 = 8817;
const PARAMETER_COLATITUDE_CONE_AXIS: i32 = 1036;
const PARAMETER_LATITUDE_PSEUDO_STANDARD_PARALLEL: i32 = 8818;

fn somerc_text(
    values: &[OperationParameterValue],
    false_easting: i32,
    false_northing: i32,
) -> String {
    let degrees = |code: i32| parameter_value_in_unit(values, code, &UnitOfMeasure::degree());
    format!(
        "+proj=somerc +lat_0={} +lon_0={} +k_0={} +x_0={} +y_0={}",
        proj_string_number(degrees(PARAMETER_LATITUDE_PROJECTION_CENTRE)),
        proj_string_number(degrees(PARAMETER_LONGITUDE_PROJECTION_CENTRE)),
        proj_string_number(parameter_si_value(
            values,
            PARAMETER_SCALE_FACTOR_PROJECTION_CENTRE
        )),
        proj_string_number(parameter_si_value(values, false_easting)),
        proj_string_number(parameter_si_value(values, false_northing)),
    )
}

fn custom_proj_method_text(custom: &str, conversion: &Conversion) -> String {
    // conversion.cpp createPROJExtensionFromCustomProj writes the words of the method name, then each parameter by its name in degrees or SI units
    let mut words = custom.split(' ');
    let mut text = format!("+proj={}", words.next().unwrap_or_default());
    for word in words {
        text.push_str(&format!(" +{word}"));
    }
    for parameter_value in &conversion.parameter_values {
        let ParameterValue::Measure(measure) = &parameter_value.value else {
            continue;
        };
        let value = match measure.unit.unit_type {
            UnitType::Linear => measure.si_value(),
            UnitType::Angular => measure.convert_to_unit(&UnitOfMeasure::degree()),
            _ => measure.value,
        };
        text.push_str(&format!(
            " +{}={}",
            parameter_value.parameter.name,
            proj_string_number(value)
        ));
    }
    text
}

#[derive(Clone, Copy)]
pub(crate) struct ProjectionStepCrs<'a> {
    // conversion.cpp reads the axes only of a projected target CRS
    pub(crate) projected: Option<&'a ProjectedCrs>,
    // conversion.cpp leaves out f=0 and R_A only for a geographic source CRS on a sphere
    pub(crate) source_ellipsoid: Option<&'a crate::Ellipsoid>,
    pub(crate) target_datum_parameters: &'a str,
}

pub(crate) const METHOD_POLE_ROTATION_GRIB: &str = "Pole rotation (GRIB convention)";
pub(crate) const METHOD_POLE_ROTATION_NETCDF: &str = "Pole rotation (netCDF CF convention)";

fn named_parameter_degrees(values: &[OperationParameterValue], name: &str) -> f64 {
    // SingleOperation::parameterValueNumeric(name, unit), zero when the parameter is missing
    match parameter_value_by_name_or_code(values, name, 0) {
        Some(ParameterValue::Measure(measure)) => measure.convert_to_unit(&UnitOfMeasure::degree()),
        _ => 0.0,
    }
}

fn pole_rotation_text(conversion: &Conversion) -> Option<String> {
    // conversion.cpp writes both pole rotations as ob_tran on longlat
    let degrees = |name: &str| named_parameter_degrees(&conversion.parameter_values, name);
    let method = &conversion.method.name;
    let [o_lon_p, o_lat_p, lon_0] = if method.eq_ignore_ascii_case(METHOD_POLE_ROTATION_GRIB) {
        [
            -degrees("Axis rotation (GRIB convention)"),
            -degrees("Latitude of the southern pole (GRIB convention)"),
            degrees("Longitude of the southern pole (GRIB convention)"),
        ]
    } else if method.eq_ignore_ascii_case(METHOD_POLE_ROTATION_NETCDF) {
        [
            degrees("North pole grid longitude (netCDF CF convention)"),
            degrees("Grid north pole latitude (netCDF CF convention)"),
            180.0 + degrees("Grid north pole longitude (netCDF CF convention)"),
        ]
    } else {
        return None;
    };
    Some(format!(
        "+proj=ob_tran +o_proj=longlat +o_lon_p={} +o_lat_p={} +lon_0={}",
        proj_string_number(o_lon_p),
        proj_string_number(o_lat_p),
        proj_string_number(lon_0)
    ))
}

pub(crate) fn projection_step_text(
    conversion: &Conversion,
    crs: Option<ProjectionStepCrs>,
) -> Result<String, Error> {
    // conversion.cpp Conversion::_exportToPROJString outside a CRS export, from the projection step to the target ellipsoid and prime meridian
    let with_target_datum = |projection: String| match crs {
        Some(crs) => format!("{projection} {}", crs.target_datum_parameters),
        None => projection,
    };
    if let Some(custom) = conversion.method.name.strip_prefix("PROJ ") {
        return Ok(with_target_datum(custom_proj_method_text(
            custom, conversion,
        )));
    }
    if let Some(pole_rotation) = pole_rotation_text(conversion) {
        return Ok(with_target_datum(pole_rotation));
    }
    let values = &conversion.parameter_values;
    let degrees = |code: i32| parameter_value_in_unit(values, code, &UnitOfMeasure::degree());
    let unsupported_value =
        |name: &str| Error::UnsupportedProjString(format!("Unsupported value for {name}"));
    let directions = crs.and_then(|crs| crs.projected).map(|projected| {
        let axes = &projected.coordinate_system.axes;
        [axes[0].direction, axes[1].direction]
    });
    let method_code = method_epsg_code(&conversion.method);
    let mut west_south_axis = false;
    match method_code {
        METHOD_TRANSVERSE_MERCATOR => {
            if let Some(UtmZone { zone, north }) = utm_zone(conversion) {
                let hemisphere = if north { "" } else { " +south" };
                let approximate = if conversion.method.approximate_transverse_mercator {
                    " +approx"
                } else {
                    ""
                };
                return Ok(with_target_datum(format!(
                    "+proj=utm{approximate} +zone={zone}{hemisphere}"
                )));
            }
            // conversion.cpp reads ESRI:102470's negative scale factor as westing and southing axes
            west_south_axis = parameter_value_in_unit(
                values,
                PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN,
                &UnitOfMeasure::scale_unity(),
            ) < 0.0
                && parameter_si_value(values, PARAMETER_FALSE_EASTING) == 0.0
                && parameter_si_value(values, PARAMETER_FALSE_NORTHING) == 0.0
                && directions == Some([AxisDirection::East, AxisDirection::North]);
        }
        METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_A | METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_B => {
            let swiss = (degrees(PARAMETER_AZIMUTH_PROJECTION_CENTRE) - 90.0).abs() < 1e-4
                && (degrees(PARAMETER_ANGLE_RECTIFIED_TO_SKEW_GRID) - 90.0).abs() < 1e-4;
            let (false_easting, false_northing) =
                if method_code == METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_A {
                    (PARAMETER_FALSE_EASTING, PARAMETER_FALSE_NORTHING)
                } else {
                    (
                        PARAMETER_EASTING_PROJECTION_CENTRE,
                        PARAMETER_NORTHING_PROJECTION_CENTRE,
                    )
                };
            if swiss {
                return Ok(with_target_datum(somerc_text(
                    values,
                    false_easting,
                    false_northing,
                )));
            }
        }
        METHOD_KROVAK_NORTH_ORIENTED | METHOD_KROVAK_MODIFIED_NORTH_ORIENTED => {
            if (degrees(PARAMETER_COLATITUDE_CONE_AXIS) - 30.2881397).abs() > 1e-7 {
                return Err(unsupported_value("Co-latitude of cone axis"));
            }
            if (degrees(PARAMETER_LATITUDE_PSEUDO_STANDARD_PARALLEL) - 78.5).abs() > 1e-8 {
                return Err(unsupported_value("Latitude of pseudo standard parallel"));
            }
        }
        METHOD_MERCATOR_VARIANT_A => {
            if degrees(PARAMETER_LATITUDE_OF_NATURAL_ORIGIN) != 0.0 {
                return Err(unsupported_value("Latitude of natural origin"));
            }
        }
        METHOD_MERCATOR_VARIANT_B => {
            let scale_factor = match parameter_value_by_name_or_code(values, "scale_factor", 0) {
                Some(ParameterValue::Measure(measure)) => Some(measure.si_value()),
                _ => None,
            };
            if scale_factor.is_some_and(|scale_factor| (scale_factor - 1.0).abs() > 1e-10) {
                return Err(Error::UnsupportedProjString(
                    "Unexpected presence of scale factor in Mercator (variant B)".to_string(),
                ));
            }
            if degrees(PARAMETER_LATITUDE_OF_NATURAL_ORIGIN) != 0.0 {
                return Err(unsupported_value("Latitude of natural origin"));
            }
        }
        METHOD_TRANSVERSE_MERCATOR_SOUTH_ORIENTATED => {
            if parameter_si_value(values, PARAMETER_FALSE_EASTING) != 0.0 {
                return Err(unsupported_value("False easting"));
            }
            if parameter_si_value(values, PARAMETER_FALSE_NORTHING) != 0.0 {
                return Err(unsupported_value("False northing"));
            }
        }
        _ if conversion
            .name
            .eq_ignore_ascii_case("Popular Visualisation Mercator") =>
        {
            // conversion.cpp writes the WGS84 ellipsoid only when the conversion has a source CRS
            let text = if crs.is_some() {
                "+proj=webmerc +ellps=WGS84"
            } else {
                "+proj=webmerc"
            };
            return Ok(text.to_string());
        }
        _ => {}
    }
    let (mapping, proj_name_main) = mapping_for_method(&conversion.method)
        .and_then(|mapping| Some((mapping, mapping.proj_name_main?)))
        .ok_or_else(|| {
            Error::UnsupportedProjString(format!(
                "Unsupported conversion method: {}",
                conversion.method.name
            ))
        })?;
    let mut words = vec![format!("+proj={proj_name_main}")];
    // conversion.cpp writes +approx for the method io.cpp read as tmerc approx
    if conversion.method.approximate_transverse_mercator {
        words.push("+approx".to_string());
    }
    if let Some(auxiliary) = mapping.proj_name_aux {
        let czech_axes = matches!(mapping.epsg_code, METHOD_KROVAK | METHOD_KROVAK_MODIFIED)
            && auxiliary.starts_with("axis=")
            && directions == Some([AxisDirection::West, AxisDirection::South]);
        // conversion.cpp writes no f=0 or R_A for a sphere
        let sphere_parameter = matches!(auxiliary, "f=0" | "R_A")
            && crs
                .and_then(|crs| crs.source_ellipsoid)
                .is_some_and(|ellipsoid| ellipsoid.f == 0.0);
        if czech_axes {
            words.push("+czech".to_string());
        } else if !sphere_parameter {
            words.push(format!("+{auxiliary}"));
        }
    }
    if west_south_axis {
        words.push("+axis=wsu".to_string());
    }
    if mapping.epsg_code == METHOD_POLAR_STEREOGRAPHIC_VARIANT_B {
        let north = degrees(PARAMETER_LATITUDE_STD_PARALLEL) >= 0.0;
        words.push(if north { "+lat_0=90" } else { "+lat_0=-90" }.to_string());
    }
    let oblique_mercator = matches!(
        mapping.epsg_code,
        METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_A | METHOD_HOTINE_OBLIQUE_MERCATOR_VARIANT_B
    );
    for param in mapping.params {
        let Some(proj_name) = param.proj_name else {
            continue;
        };
        let value = match parameter_value_by_name_or_code(values, param.wkt2_name, param.epsg_code)
        {
            Some(ParameterValue::Measure(measure)) if param.unit_type == UnitType::Angular => {
                measure.convert_to_unit(&UnitOfMeasure::degree())
            }
            Some(ParameterValue::Measure(measure)) => measure.si_value(),
            // conversion.cpp writes a missing scale factor as 1, no gamma for a missing oblique mercator angle, and 0 for any other missing parameter
            _ if param.epsg_code == PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN => 1.0,
            _ if oblique_mercator && param.epsg_code == PARAMETER_ANGLE_RECTIFIED_TO_SKEW_GRID => {
                continue;
            }
            _ => 0.0,
        };
        let written_value =
            if west_south_axis && param.epsg_code == PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN {
                -value
            } else {
                value
            };
        words.push(format!(
            "+{proj_name}={}",
            proj_string_number(written_value)
        ));
        if mapping.epsg_code == METHOD_LAMBERT_CONIC_CONFORMAL_1SP && proj_name == "lat_1" {
            words.push(format!("+lat_0={}", proj_string_number(value)));
        }
    }
    Ok(with_target_datum(words.join(" ")))
}

const METHOD_GEOGRAPHIC_TOPOCENTRIC: i32 = 9837;

impl Conversion {
    pub fn to_proj_string(&self) -> Result<String, Error> {
        // conversion.cpp Conversion::_exportToPROJString and singleoperation.cpp exportToPROJStringGeneric for a conversion with no source or target CRS
        let needs_crs = |reason: &str| Err(Error::UnsupportedProjString(reason.to_string()));
        match method_epsg_code(&self.method) {
            METHOD_GEOGRAPHIC_GEOCENTRIC => needs_crs(
                "Invalid nature of source and/or targetCRS for Geographic/Geocentric conversion",
            ),
            METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR => needs_crs(
                "Export of EPSG_CODE_METHOD_CHANGE_VERTICAL_UNIT_NO_CONV_FACTOR conversion to a PROJ string requires an input and output vertical CRS",
            ),
            METHOD_GEOGRAPHIC_TOPOCENTRIC => needs_crs(
                "Export of Geographic/Topocentric conversion to a PROJ string requires an input geographic CRS",
            ),
            METHOD_AXIS_ORDER_REVERSAL_2D | METHOD_AXIS_ORDER_REVERSAL_3D => {
                Ok("+proj=axisswap +order=2,1".to_string())
            }
            METHOD_HEIGHT_DEPTH_REVERSAL => Ok("+proj=axisswap +order=1,2,-3".to_string()),
            _ => projection_step_text(self, None),
        }
    }
}

pub(super) fn mapping_from_wkt1(wkt1_name: &str) -> Option<&'static MethodMapping> {
    // getMappingFromWKT1(const std::string &)
    // OGC 12-063r5 C.4.2 names a projection "UTM zone"
    let utm_prefix = "UTM zone";
    if wkt1_name
        .get(..utm_prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(utm_prefix))
    {
        return mapping_by_code(METHOD_TRANSVERSE_MERCATOR);
    }
    PROJECTION_METHOD_MAPPINGS.iter().find(|mapping| {
        mapping
            .wkt1_name
            .is_some_and(|name| is_equivalent_name(name, wkt1_name))
    })
}

pub(in crate::iso19111) fn mapping_by_wkt2_name(wkt2_name: &str) -> Option<&'static MethodMapping> {
    // getMapping(const char *wkt2_name)
    PROJECTION_METHOD_MAPPINGS
        .iter()
        .chain(OTHER_METHOD_MAPPINGS.iter())
        .find(|mapping| is_equivalent_name(mapping.wkt2_name, wkt2_name))
}

pub(super) fn parameter_mapping(
    mapping: &'static MethodMapping,
    parameter: &OperationParameter,
) -> Option<&'static ParamMapping> {
    // getMapping(const MethodMapping *, const OperationParameterNNPtr &)
    let code = parameter.epsg_code();
    let params = || mapping.params.iter().copied();
    if code != 0 {
        if let Some(found) = params().find(|param| param.epsg_code == code) {
            return Some(found);
        }
    }
    if let Some(found) = params().find(|param| is_equivalent_name(param.wkt2_name, &parameter.name))
    {
        return Some(found);
    }
    params().find(|param| are_equivalent_parameters(param.wkt2_name, &parameter.name))
}

pub(super) fn parameter_mapping_from_wkt1(
    mapping: &'static MethodMapping,
    wkt1_name: &str,
) -> Option<&'static ParamMapping> {
    // getMappingFromWKT1(const MethodMapping *, const std::string &)
    mapping.params.iter().copied().find(|param| {
        param.wkt1_name.is_some_and(|name| {
            is_equivalent_name(name, wkt1_name) || are_equivalent_parameters(name, wkt1_name)
        })
    })
}

// buildSetEquivalentParameters in oputils.cpp
const EQUIVALENT_PARAMETER_NAMES: [&[&str]; 12] = [
    &["latitude_of_point_1", "Latitude_Of_1st_Point"],
    &["longitude_of_point_1", "Longitude_Of_1st_Point"],
    &["latitude_of_point_2", "Latitude_Of_2nd_Point"],
    &["longitude_of_point_2", "Longitude_Of_2nd_Point"],
    &["satellite_height", "height"],
    &[
        "False easting",
        "Easting at false origin",
        "Easting at projection centre",
    ],
    &[
        "False northing",
        "Northing at false origin",
        "Northing at projection centre",
    ],
    &[
        "Scale factor at natural origin",
        "scale_factor",
        "Scale factor on initial line",
        "Scale factor at projection centre",
        "Scale factor on pseudo standard parallel",
    ],
    &[
        "latitude_of_origin",
        "latitude_of_center",
        "Latitude of natural origin",
        "Latitude of false origin",
        "Latitude of projection centre",
        "Central_Parallel",
    ],
    &[
        "central_meridian",
        "longitude_of_center",
        "Longitude of natural origin",
        "Longitude of false origin",
        "Longitude of projection centre",
        "Longitude of origin",
    ],
    &["Azimuth of initial line", "Azimuth at projection centre"],
    &["pseudo_standard_parallel_1", "standard_parallel_1"],
];

pub(super) fn are_equivalent_parameters(a: &str, b: &str) -> bool {
    // areEquivalentParameters, which pairs two different names of one group after canonicalizing them
    EQUIVALENT_PARAMETER_NAMES.iter().any(|group| {
        group.iter().enumerate().any(|(index, name)| {
            group.iter().enumerate().any(|(other_index, other_name)| {
                index != other_index
                    && is_equivalent_name(a, name)
                    && is_equivalent_name(b, other_name)
            })
        })
    })
}

pub(super) fn esri_mapping(wkt2_name: &str, code: i32) -> Option<&'static EsriMethodMapping> {
    // getESRIMapping(wkt2_name, epsg_code) in conversion.cpp
    ESRI_METHOD_MAPPINGS.iter().find(|mapping| {
        (code != 0 && mapping.epsg_code == code)
            || mapping.wkt2_name.eq_ignore_ascii_case(wkt2_name)
    })
}

pub(super) fn esri_mappings_from_esri_name(esri_name: &str) -> Vec<&'static EsriMethodMapping> {
    // getMappingsFromESRI
    ESRI_METHOD_MAPPINGS
        .iter()
        .filter(|mapping| mapping.esri_name.eq_ignore_ascii_case(esri_name))
        .collect()
}

pub(super) fn parameter_value_by_code(
    values: &[OperationParameterValue],
    code: i32,
) -> Option<&ParameterValue> {
    // SingleOperation::parameterValue(epsg_code)
    values
        .iter()
        .find(|value| value.parameter.epsg_code() == code)
        .map(|value| &value.value)
}

pub(in crate::iso19111) fn parameter_measure(
    values: &[OperationParameterValue],
    code: i32,
) -> Option<&Measure> {
    // SingleOperation::parameterValueMeasure(epsg_code)
    match parameter_value_by_code(values, code)? {
        ParameterValue::Measure(measure) => Some(measure),
        ParameterValue::Integer(_) | ParameterValue::Filename(_) | ParameterValue::Text(_) => None,
    }
}

pub(crate) fn parameter_si_value(values: &[OperationParameterValue], code: i32) -> f64 {
    // SingleOperation::parameterValueNumericAsSI(epsg_code), zero when the parameter is missing
    parameter_measure(values, code).map_or(0.0, Measure::si_value)
}

pub(crate) fn parameter_value_in_unit(
    values: &[OperationParameterValue],
    code: i32,
    unit: &UnitOfMeasure,
) -> f64 {
    // SingleOperation::parameterValueNumeric(epsg_code, unit), zero when the parameter is missing
    parameter_measure(values, code).map_or(0.0, |measure| measure.convert_to_unit(unit))
}

pub(in crate::iso19111) fn parameter_value_by_name_or_code<'a>(
    values: &'a [OperationParameterValue],
    name: &str,
    code: i32,
) -> Option<&'a ParameterValue> {
    // SingleOperation::parameterValue(name, epsg_code)
    if code != 0 {
        if let Some(value) = parameter_value_by_code(values, code) {
            return Some(value);
        }
    }
    values
        .iter()
        .find(|value| is_equivalent_name(name, &value.parameter.name))
        .or_else(|| {
            values
                .iter()
                .find(|value| are_equivalent_parameters(name, &value.parameter.name))
        })
        .map(|value| &value.value)
}
