// adapted from GDAL ogr/ogr_srs_cf1.cpp and ogr/ogr_srs_cf1.h (MIT), see LICENSES/GDAL-MIT.txt

use std::collections::BTreeMap;
use std::sync::Arc;

use super::common::{Measure, UnitOfMeasure, UnitType};
use super::coordinate_system::EllipsoidalCs;
use super::crs::{
    Crs, DerivedGeodeticBaseCrs, DerivedGeographicCrs, GeodeticBaseCrs, GeographicCrs, ProjectedCrs,
};
use super::datum::{
    EARTH, Ellipsoid, EllipsoidShape, GeodeticDatum, GeodeticReferenceFrame, PrimeMeridian,
};
use super::metadata::{EPSG, is_equivalent_name};
use super::operation::{Conversion, OperationParameter, OperationParameterValue, ParameterValue};
use super::wkt::{
    METHOD_ALBERS_EQUAL_AREA, METHOD_AZIMUTHAL_EQUIDISTANT, METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA,
    METHOD_LAMBERT_CONIC_CONFORMAL_1SP, METHOD_LAMBERT_CONIC_CONFORMAL_2SP,
    METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA, METHOD_MERCATOR_VARIANT_A, METHOD_MERCATOR_VARIANT_B,
    METHOD_ORTHOGRAPHIC, METHOD_POLAR_STEREOGRAPHIC_VARIANT_A,
    METHOD_POLAR_STEREOGRAPHIC_VARIANT_B, METHOD_POLE_ROTATION_NETCDF, METHOD_TRANSVERSE_MERCATOR,
    WktNode, as_double, conversion_from_method_code, conversion_from_method_name, easting_northing,
    geodetic_datums_named, north_pole_easting_south_northing_south,
    south_pole_easting_north_northing_north, strip_quotes, wgs84_geographic_crs,
};
use super::{WktDialect, WktLayout};
use crate::Error;

const GRID_MAPPING_NAME: &str = "grid_mapping_name";
const LATITUDE_LONGITUDE: &str = "latitude_longitude";
const STANDARD_PARALLEL: &str = "standard_parallel";
const STANDARD_PARALLEL_1: &str = "standard_parallel_1";
const STANDARD_PARALLEL_2: &str = "standard_parallel_2";
const LONGITUDE_OF_CENTRAL_MERIDIAN: &str = "longitude_of_central_meridian";
const LONGITUDE_OF_PROJECTION_ORIGIN: &str = "longitude_of_projection_origin";
const LATITUDE_OF_PROJECTION_ORIGIN: &str = "latitude_of_projection_origin";
const SCALE_FACTOR_AT_CENTRAL_MERIDIAN: &str = "scale_factor_at_central_meridian";
const SCALE_FACTOR_AT_PROJECTION_ORIGIN: &str = "scale_factor_at_projection_origin";
const STRAIGHT_VERTICAL_LONGITUDE_FROM_POLE: &str = "straight_vertical_longitude_from_pole";
const FALSE_EASTING: &str = "false_easting";
const FALSE_NORTHING: &str = "false_northing";
const PERSPECTIVE_POINT_HEIGHT: &str = "perspective_point_height";
const SWEEP_ANGLE_AXIS: &str = "sweep_angle_axis";
const LONGITUDE_OF_PRIME_MERIDIAN: &str = "longitude_of_prime_meridian";
const SEMI_MAJOR_AXIS: &str = "semi_major_axis";
const INVERSE_FLATTENING: &str = "inverse_flattening";
const CRS_WKT: &str = "crs_wkt";
const GEOSTATIONARY_SWEEP_X: &str = "Geostationary Satellite (Sweep X)";
const GEOSTATIONARY_SWEEP_Y: &str = "Geostationary Satellite (Sweep Y)";
const US_SURVEY_FOOT_IN_METRES: f64 = 0.3048006096012192;

#[derive(Debug, Clone, PartialEq)]
pub enum CfAttributeValue {
    Text(String),
    Numbers(Vec<f64>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CfGridMapping {
    pub variable_name: String,
    pub attributes: BTreeMap<String, CfAttributeValue>,
    pub projection_coordinate_units: Option<String>,
}

fn invalid(reason: impl Into<String>) -> Error {
    Error::InvalidCfGridMapping(reason.into())
}

fn unsupported(reason: impl Into<String>) -> Error {
    Error::UnsupportedCfGridMapping(reason.into())
}

fn is_equal(value: f64, other: f64) -> bool {
    // GDAL's CPLIsEqual
    (value - other).abs() < 1e-13
}

struct Attributes<'a>(&'a BTreeMap<String, CfAttributeValue>);

impl Attributes<'_> {
    fn get(&self, name: &str) -> Option<&CfAttributeValue> {
        // GDAL's CSLFetchNameValue matches attribute names without case
        self.0
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    fn text(&self, name: &str) -> Result<Option<&str>, Error> {
        match self.get(name) {
            None => Ok(None),
            Some(CfAttributeValue::Text(text)) => Ok(Some(text)),
            Some(CfAttributeValue::Numbers(_)) => Err(invalid(format!("{name} is not text"))),
        }
    }

    fn number(&self, name: &str) -> Result<Option<f64>, Error> {
        match self.get(name) {
            None => Ok(None),
            Some(CfAttributeValue::Numbers(numbers)) => match numbers.as_slice() {
                [number] => Ok(Some(*number)),
                _ => Err(invalid(format!(
                    "{name} holds {} numbers, not one",
                    numbers.len()
                ))),
            },
            Some(CfAttributeValue::Text(text)) => parse_number(name, text).map(Some),
        }
    }

    fn number_or(&self, name: &str, default: f64) -> Result<f64, Error> {
        Ok(self.number(name)?.unwrap_or(default))
    }

    fn positive_number(&self, name: &str) -> Result<Option<f64>, Error> {
        match self.number(name)? {
            Some(number) if number <= 0.0 => Err(invalid(format!("{name} is {number}"))),
            number => Ok(number),
        }
    }

    fn standard_parallels(&self) -> Result<Vec<f64>, Error> {
        // FetchStandardParallels, which falls back on GDAL's standard_parallel_1 and standard_parallel_2
        match self.get(STANDARD_PARALLEL) {
            Some(CfAttributeValue::Numbers(numbers)) => Ok(numbers.clone()),
            // GDAL reads "{25,60}", "25,60" and "25 60" alike
            Some(CfAttributeValue::Text(text)) => {
                let trimmed = text.trim();
                let list = trimmed
                    .strip_prefix('{')
                    .and_then(|rest| rest.strip_suffix('}'))
                    .unwrap_or(trimmed);
                list.split([',', ' '])
                    .filter(|token| !token.trim().is_empty())
                    .map(|token| parse_number(STANDARD_PARALLEL, token))
                    .collect()
            }
            None => [STANDARD_PARALLEL_1, STANDARD_PARALLEL_2]
                .into_iter()
                .filter_map(|name| self.number(name).transpose())
                .collect(),
        }
    }
}

fn parse_number(name: &str, text: &str) -> Result<f64, Error> {
    text.trim()
        .parse()
        .map_err(|_| invalid(format!("{name} is not a number: {text}")))
}

fn degrees(value: f64) -> Measure {
    Measure::new(value, UnitOfMeasure::degree())
}

fn metres(value: f64) -> Measure {
    Measure::new(value, UnitOfMeasure::metre())
}

fn unity(value: f64) -> Measure {
    Measure::new(value, UnitOfMeasure::scale_unity())
}

fn datum_name(name: Option<&str>) -> String {
    // createGeodeticReferenceFrame of PROJ's C API, which looks a WKT1 style name up in proj.db
    let Some(name) = name else {
        return "unnamed".to_string();
    };
    if name == "WGS_1984" {
        return "World Geodetic System 1984".to_string();
    }
    if !name.contains('_') {
        return name.to_string();
    }
    match geodetic_datums_named(name, 1).into_iter().next() {
        Some(datum) if datum.has_equivalent_name(name) => datum.name.to_string(),
        _ => name.to_string(),
    }
}

fn inverse_flattening_from_axes(semi_major_axis: f64, semi_minor_axis: f64) -> Result<f64, Error> {
    // OSRCalcInvFlattening
    if (semi_major_axis - semi_minor_axis).abs() < 1e-1 {
        return Ok(0.0);
    }
    if semi_minor_axis > semi_major_axis {
        return Err(invalid(format!(
            "semi_minor_axis {semi_minor_axis} exceeds semi_major_axis {semi_major_axis}"
        )));
    }
    Ok(semi_major_axis / (semi_major_axis - semi_minor_axis))
}

fn geographic_crs(attributes: &Attributes) -> Result<Option<GeographicCrs>, Error> {
    let semi_major_axis = attributes.positive_number(SEMI_MAJOR_AXIS)?;
    let semi_minor_axis = attributes.positive_number("semi_minor_axis")?;
    let inverse_flattening = attributes.number(INVERSE_FLATTENING)?;
    if let Some(inverse_flattening) = inverse_flattening.filter(|value| *value < 0.0) {
        return Err(invalid(format!(
            "{INVERSE_FLATTENING} is {inverse_flattening}"
        )));
    }
    // importFromCF1 takes the radius from earth_radius, then semi_major_axis, then spherical_earth_radius_meters
    let radius = attributes
        .positive_number("earth_radius")?
        .or(semi_major_axis)
        .or(attributes.positive_number("spherical_earth_radius_meters")?);
    let Some(radius) = radius else {
        return Ok(None);
    };
    // Ellipsoid::guessBodyName: within 0.7 % of the Earth's mean radius is the Earth
    let earth_mean_radius = 6375000.0;
    if (radius - earth_mean_radius).abs() >= 0.007 * earth_mean_radius {
        return Err(Error::UnsupportedCrs(
            "ellipsoid of a body other than the Earth".to_string(),
        ));
    }
    let (default_ellipsoid_name, inverse_flattening) = match (inverse_flattening, semi_minor_axis) {
        (Some(inverse_flattening), _) => ("Spheroid", inverse_flattening),
        (None, Some(semi_minor_axis)) => (
            "Spheroid",
            inverse_flattening_from_axes(semi_major_axis.unwrap_or(radius), semi_minor_axis)?,
        ),
        (None, None) => ("Sphere", 0.0),
    };
    let shape = if inverse_flattening == 0.0 {
        EllipsoidShape::Sphere
    } else {
        EllipsoidShape::InverseFlattening(inverse_flattening)
    };
    let prime_meridian_longitude = attributes.number_or(LONGITUDE_OF_PRIME_MERIDIAN, 0.0)?;
    // GDAL names a prime meridian away from Greenwich unknown, and PROJ names the one at 0 Greenwich
    let prime_meridian_name = match attributes.text("prime_meridian_name")? {
        Some(name) => name,
        None if prime_meridian_longitude == 0.0 => "Greenwich",
        None => "unknown",
    };
    let frame = GeodeticReferenceFrame {
        name: datum_name(attributes.text("horizontal_datum_name")?),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        anchor: None,
        anchor_epoch: None,
        ellipsoid: Ellipsoid {
            name: attributes
                .text("reference_ellipsoid_name")?
                .unwrap_or(default_ellipsoid_name)
                .to_string(),
            identifiers: Vec::new(),
            semi_major_axis: metres(radius),
            shape,
            celestial_body: EARTH.to_string(),
        },
        prime_meridian: PrimeMeridian {
            name: prime_meridian_name.to_string(),
            identifiers: Vec::new(),
            longitude: degrees(prime_meridian_longitude),
        },
        dynamic: None,
    };
    Ok(Some(GeographicCrs {
        name: attributes
            .text("geographic_crs_name")?
            .unwrap_or("unknown")
            .to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: GeodeticDatum::ReferenceFrame(Arc::new(frame)),
        coordinate_system: EllipsoidalCs::latitude_longitude(&UnitOfMeasure::degree()),
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }))
}

enum ProjectedAxes {
    EastingNorthing,
    NorthPoleEastingSouthNorthingSouth,
    SouthPoleEastingNorthNorthingNorth,
}

fn projection_coordinate_unit(units: &str) -> Result<UnitOfMeasure, Error> {
    let linear = |name: &str, conversion_to_si: f64, code: &str| UnitOfMeasure {
        name: name.to_string(),
        conversion_to_si,
        unit_type: UnitType::Linear,
        code_space: EPSG.to_string(),
        code: code.to_string(),
    };
    match units.to_ascii_lowercase().as_str() {
        "m" | "metre" | "meter" => Ok(UnitOfMeasure::metre()),
        "km" => Ok(linear("kilometre", 1000.0, "9036")),
        "us_survey_foot" | "us_survey_feet" => {
            Ok(linear("US survey foot", US_SURVEY_FOOT_IN_METRES, "9003"))
        }
        _ => Err(invalid(format!(
            "projection coordinate unit {units} is none of m, km and US_survey_foot"
        ))),
    }
}

fn lambert_conformal_conic(
    attributes: &Attributes,
    false_easting: f64,
    false_northing: f64,
) -> Result<Conversion, Error> {
    let latitude = attributes.number_or(LATITUDE_OF_PROJECTION_ORIGIN, 0.0)?;
    let longitude = attributes.number_or(LONGITUDE_OF_CENTRAL_MERIDIAN, 0.0)?;
    let parallels = attributes.standard_parallels()?;
    if let [first, second] = parallels[..] {
        return Ok(conversion_from_method_code(
            METHOD_LAMBERT_CONIC_CONFORMAL_2SP,
            vec![
                degrees(latitude),
                degrees(longitude),
                degrees(first),
                degrees(second),
                metres(false_easting),
                metres(false_northing),
            ],
        ));
    }
    if let Some(scale) = attributes.number(SCALE_FACTOR_AT_PROJECTION_ORIGIN)? {
        return Ok(conversion_from_method_code(
            METHOD_LAMBERT_CONIC_CONFORMAL_1SP,
            vec![
                degrees(latitude),
                degrees(longitude),
                unity(scale),
                metres(false_easting),
                metres(false_northing),
            ],
        ));
    }
    let parallel = match parallels[..] {
        [parallel] => parallel,
        [] => latitude,
        _ => {
            return Err(invalid(format!(
                "lambert_conformal_conic has {} standard parallels",
                parallels.len()
            )));
        }
    };
    if !is_equal(parallel, latitude) {
        // GDAL computes the scale factor of this case with degrees passed as radians
        return Err(invalid(
            "lambert_conformal_conic with one standard_parallel away from latitude_of_projection_origin and no scale factor",
        ));
    }
    let mut conversion = conversion_from_method_code(
        METHOD_LAMBERT_CONIC_CONFORMAL_1SP,
        vec![
            degrees(latitude),
            degrees(longitude),
            unity(1.0),
            metres(false_easting),
            metres(false_northing),
        ],
    );
    // GDAL's SetNormProjParm adds standard_parallel_1 to the WKT1 PROJCS, which PROJ reads back as a parameter without identifier
    conversion.parameter_values.push(OperationParameterValue {
        parameter: OperationParameter {
            name: STANDARD_PARALLEL_1.to_string(),
            identifiers: Vec::new(),
        },
        value: ParameterValue::Measure(degrees(parallel)),
    });
    Ok(conversion)
}

fn polar_stereographic(
    attributes: &Attributes,
    false_easting: f64,
    false_northing: f64,
    read_back_through_wkt1: bool,
) -> Result<(Conversion, ProjectedAxes), Error> {
    let longitude = attributes.number_or(STRAIGHT_VERTICAL_LONGITUDE_FROM_POLE, 0.0)?;
    let (latitude, scale) = match attributes.standard_parallels()?.first() {
        Some(&parallel) => (parallel, 1.0),
        None => {
            let latitude = attributes.number_or(LATITUDE_OF_PROJECTION_ORIGIN, 0.0)?;
            if !is_equal(latitude, 90.0) && !is_equal(latitude, -90.0) {
                return Err(invalid(format!(
                    "polar_stereographic without standard_parallel has {LATITUDE_OF_PROJECTION_ORIGIN} {latitude}, not +90 or -90"
                )));
            }
            (
                latitude,
                attributes.number_or(SCALE_FACTOR_AT_PROJECTION_ORIGIN, 1.0)?,
            )
        }
    };
    let at_pole = (latitude.abs() - 90.0).abs() <= 1e-8;
    // PROJ reads a WKT1 Polar_Stereographic of scale factor 1 back as variant B
    let variant_b = scale == 1.0 && (!at_pole || read_back_through_wkt1);
    let conversion = if variant_b {
        conversion_from_method_code(
            METHOD_POLAR_STEREOGRAPHIC_VARIANT_B,
            vec![
                degrees(latitude),
                degrees(longitude),
                metres(false_easting),
                metres(false_northing),
            ],
        )
    } else {
        conversion_from_method_code(
            METHOD_POLAR_STEREOGRAPHIC_VARIANT_A,
            vec![
                degrees(latitude),
                degrees(longitude),
                unity(scale),
                metres(false_easting),
                metres(false_northing),
            ],
        )
    };
    let axes = if latitude > 0.0 {
        ProjectedAxes::NorthPoleEastingSouthNorthingSouth
    } else {
        ProjectedAxes::SouthPoleEastingNorthNorthingNorth
    };
    Ok((conversion, axes))
}

fn mercator(
    attributes: &Attributes,
    false_easting: f64,
    false_northing: f64,
) -> Result<Conversion, Error> {
    let longitude = attributes.number_or(LONGITUDE_OF_PROJECTION_ORIGIN, 0.0)?;
    let variant_b = |parallel: f64| {
        conversion_from_method_code(
            METHOD_MERCATOR_VARIANT_B,
            vec![
                degrees(parallel),
                degrees(longitude),
                metres(false_easting),
                metres(false_northing),
            ],
        )
    };
    if let Some(&parallel) = attributes.standard_parallels()?.first() {
        return Ok(variant_b(parallel));
    }
    let latitude = attributes.number_or(LATITUDE_OF_PROJECTION_ORIGIN, 0.0)?;
    let scale = attributes.number_or(SCALE_FACTOR_AT_PROJECTION_ORIGIN, 1.0)?;
    if latitude == 0.0 {
        return Ok(conversion_from_method_code(
            METHOD_MERCATOR_VARIANT_A,
            vec![
                degrees(0.0),
                degrees(longitude),
                unity(scale),
                metres(false_easting),
                metres(false_northing),
            ],
        ));
    }
    // GDAL's SetMercator takes a latitude of origin with scale factor 1 as the standard parallel of variant B
    if scale == 1.0 {
        return Ok(variant_b(latitude));
    }
    Err(invalid(format!(
        "mercator with {LATITUDE_OF_PROJECTION_ORIGIN} {latitude} and scale factor {scale}"
    )))
}

fn rotated_pole(
    attributes: &Attributes,
    base: GeographicCrs,
) -> Result<DerivedGeographicCrs, Error> {
    // GDAL's SetDerivedGeogCRSWithPoleRotationNetCDFCFConvention, on the coordinate system of its base CRS
    let conversion = conversion_from_method_name(
        METHOD_POLE_ROTATION_NETCDF,
        vec![
            degrees(attributes.number_or("grid_north_pole_latitude", 0.0)?),
            degrees(attributes.number_or("grid_north_pole_longitude", 0.0)?),
            degrees(attributes.number_or("north_pole_grid_longitude", 0.0)?),
        ],
    );
    Ok(DerivedGeographicCrs {
        name: "Rotated_pole".to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        coordinate_system: base.coordinate_system.clone(),
        base_crs: Box::new(DerivedGeodeticBaseCrs::Geographic(base)),
        deriving_conversion: conversion,
    })
}

impl Crs {
    pub fn from_cf_grid_mapping(
        attributes: &BTreeMap<String, CfAttributeValue>,
        projection_coordinate_units: Option<&str>,
    ) -> Result<Self, Error> {
        let attributes = Attributes(attributes);
        // importFromCF1 reads spatial_ref, then crs_wkt, before the CF attributes
        for wkt_attribute in ["spatial_ref", CRS_WKT] {
            if let Some(wkt) = attributes.text(wkt_attribute)? {
                return Self::from_wkt(wkt);
            }
        }
        let grid_mapping_name = match attributes.text(GRID_MAPPING_NAME)? {
            Some(name) => name.to_ascii_lowercase(),
            // GDAL reads files with grid_north_pole_longitude and no grid_mapping_name as rotated poles
            None if attributes.get("grid_north_pole_longitude").is_some() => {
                "rotated_latitude_longitude".to_string()
            }
            None => return Err(invalid(format!("no {GRID_MAPPING_NAME}"))),
        };
        let base = geographic_crs(&attributes)?.unwrap_or_else(wgs84_geographic_crs);
        if grid_mapping_name == "rotated_latitude_longitude" {
            return Ok(Self::DerivedGeographic(rotated_pole(&attributes, base)?));
        }
        if grid_mapping_name == LATITUDE_LONGITUDE {
            return Ok(Self::Geographic(base));
        }

        let units = projection_coordinate_units.filter(|units| !units.is_empty());
        let unit = units
            .map(projection_coordinate_unit)
            .transpose()?
            .unwrap_or_else(UnitOfMeasure::metre);
        // GDAL's SetAuthority on the unit rewrites the CRS through WKT1
        let read_back_through_wkt1 = units.is_some();
        let false_easting = attributes.number_or(FALSE_EASTING, 0.0)?;
        let false_northing = attributes.number_or(FALSE_NORTHING, 0.0)?;
        let latitude_of_origin = attributes.number_or(LATITUDE_OF_PROJECTION_ORIGIN, 0.0)?;
        let longitude_of_origin = attributes.number_or(LONGITUDE_OF_PROJECTION_ORIGIN, 0.0)?;
        let origin_and_offsets = || {
            vec![
                degrees(latitude_of_origin),
                degrees(longitude_of_origin),
                metres(false_easting),
                metres(false_northing),
            ]
        };

        let (mut conversion, axes) = match grid_mapping_name.as_str() {
            "transverse_mercator" => (
                conversion_from_method_code(
                    METHOD_TRANSVERSE_MERCATOR,
                    vec![
                        degrees(latitude_of_origin),
                        degrees(attributes.number_or(LONGITUDE_OF_CENTRAL_MERIDIAN, 0.0)?),
                        unity(attributes.number_or(SCALE_FACTOR_AT_CENTRAL_MERIDIAN, 1.0)?),
                        metres(false_easting),
                        metres(false_northing),
                    ],
                ),
                ProjectedAxes::EastingNorthing,
            ),
            "albers_conical_equal_area" => {
                let (first, second) = match attributes.standard_parallels()?[..] {
                    // GDAL gives an Albers of one standard parallel two identical ones
                    [parallel] => (parallel, parallel),
                    [first, second] => (first, second),
                    ref parallels => {
                        return Err(invalid(format!(
                            "albers_conical_equal_area has {} standard parallels",
                            parallels.len()
                        )));
                    }
                };
                (
                    conversion_from_method_code(
                        METHOD_ALBERS_EQUAL_AREA,
                        vec![
                            degrees(latitude_of_origin),
                            degrees(attributes.number_or(LONGITUDE_OF_CENTRAL_MERIDIAN, 0.0)?),
                            degrees(first),
                            degrees(second),
                            metres(false_easting),
                            metres(false_northing),
                        ],
                    ),
                    ProjectedAxes::EastingNorthing,
                )
            }
            "cylindrical_equal_area" | "lambert_cylindrical_equal_area" => {
                let Some(&parallel) = attributes.standard_parallels()?.first() else {
                    return Err(invalid(format!(
                        "{grid_mapping_name} without standard_parallel, GDAL does not read the scale_factor_at_projection_origin form"
                    )));
                };
                (
                    conversion_from_method_code(
                        METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA,
                        vec![
                            degrees(parallel),
                            degrees(attributes.number_or(LONGITUDE_OF_CENTRAL_MERIDIAN, 0.0)?),
                            metres(false_easting),
                            metres(false_northing),
                        ],
                    ),
                    ProjectedAxes::EastingNorthing,
                )
            }
            "lambert_azimuthal_equal_area" => {
                // GDAL's SetLAEA gives a CRS centred on a pole at longitude 0 the polar axes
                let on_meridian_zero = longitude_of_origin == 0.0;
                let axes = if (latitude_of_origin - 90.0).abs() < 1e-10 && on_meridian_zero {
                    ProjectedAxes::NorthPoleEastingSouthNorthingSouth
                } else if (latitude_of_origin + 90.0).abs() < 1e-10 && on_meridian_zero {
                    ProjectedAxes::SouthPoleEastingNorthNorthingNorth
                } else {
                    ProjectedAxes::EastingNorthing
                };
                (
                    conversion_from_method_code(
                        METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA,
                        origin_and_offsets(),
                    ),
                    axes,
                )
            }
            "azimuthal_equidistant" => (
                conversion_from_method_code(METHOD_AZIMUTHAL_EQUIDISTANT, origin_and_offsets()),
                ProjectedAxes::EastingNorthing,
            ),
            "lambert_conformal_conic" => (
                lambert_conformal_conic(&attributes, false_easting, false_northing)?,
                ProjectedAxes::EastingNorthing,
            ),
            "mercator" => (
                mercator(&attributes, false_easting, false_northing)?,
                ProjectedAxes::EastingNorthing,
            ),
            "orthographic" => (
                conversion_from_method_code(METHOD_ORTHOGRAPHIC, origin_and_offsets()),
                ProjectedAxes::EastingNorthing,
            ),
            "polar_stereographic" => polar_stereographic(
                &attributes,
                false_easting,
                false_northing,
                read_back_through_wkt1,
            )?,
            "stereographic" => (
                conversion_from_method_name(
                    "Stereographic",
                    vec![
                        degrees(latitude_of_origin),
                        degrees(longitude_of_origin),
                        unity(attributes.number_or(SCALE_FACTOR_AT_PROJECTION_ORIGIN, 1.0)?),
                        metres(false_easting),
                        metres(false_northing),
                    ],
                ),
                ProjectedAxes::EastingNorthing,
            ),
            "geostationary" => {
                let sweep_x = attributes
                    .text(SWEEP_ANGLE_AXIS)?
                    .is_some_and(|axis| axis.eq_ignore_ascii_case("x"));
                (
                    conversion_from_method_name(
                        if sweep_x {
                            GEOSTATIONARY_SWEEP_X
                        } else {
                            GEOSTATIONARY_SWEEP_Y
                        },
                        vec![
                            degrees(longitude_of_origin),
                            metres(attributes.number_or(PERSPECTIVE_POINT_HEIGHT, 35785831.0)?),
                            metres(false_easting),
                            metres(false_northing),
                        ],
                    ),
                    ProjectedAxes::EastingNorthing,
                )
            }
            other => {
                return Err(invalid(format!(
                    "{GRID_MAPPING_NAME} {other} is not one GDAL reads"
                )));
            }
        };

        // GDAL's SetLinearUnits keeps the values of the linear parameters and changes their unit
        for parameter_value in &mut conversion.parameter_values {
            if let ParameterValue::Measure(measure) = &mut parameter_value.value {
                if measure.unit.unit_type == UnitType::Linear {
                    measure.unit = unit.clone();
                }
            }
        }
        let coordinate_system = match axes {
            ProjectedAxes::EastingNorthing => easting_northing(&unit),
            ProjectedAxes::NorthPoleEastingSouthNorthingSouth => {
                north_pole_easting_south_northing_south(&unit)
            }
            ProjectedAxes::SouthPoleEastingNorthNorthingNorth => {
                south_pole_easting_north_northing_north(&unit)
            }
        };
        Ok(Self::Projected(ProjectedCrs {
            name: attributes
                .text("projected_crs_name")?
                .unwrap_or("unnamed")
                .to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            deprecated: false,
            base_crs: Box::new(GeodeticBaseCrs::Geographic(base)),
            conversion,
            coordinate_system,
            coordinate_system_is_implicit: false,
            wkt1_compound_form: None,
        }))
    }

    pub fn to_cf_grid_mapping(&self) -> Result<CfGridMapping, Error> {
        let horizontal = horizontal_crs(self);
        let (variable_name, mut attributes, base, projection_coordinate_units) = match horizontal {
            Crs::Geographic(geographic) => (
                "crs".to_string(),
                BTreeMap::from([(
                    GRID_MAPPING_NAME.to_string(),
                    CfAttributeValue::Text(LATITUDE_LONGITUDE.to_string()),
                )]),
                geographic,
                None,
            ),
            Crs::Projected(projected) => {
                let base = projected.base_crs.as_geographic().ok_or_else(|| {
                    unsupported(format!(
                        "the base CRS of {} is not geographic",
                        projected.name
                    ))
                })?;
                let (grid_mapping_name, attributes) = projection_attributes(horizontal, projected)?;
                let unit = &projected.coordinate_system.axes[0].unit;
                (
                    grid_mapping_name.to_string(),
                    attributes,
                    base,
                    Some(projection_coordinate_units_name(unit)?.to_string()),
                )
            }
            other => {
                return Err(unsupported(format!(
                    "{} is neither a geographic nor a projected CRS",
                    other.name()
                )));
            }
        };
        let frame = base.datum.as_reference_frame();
        let numbers = |value: f64| CfAttributeValue::Numbers(vec![value]);
        attributes.extend([
            (
                "long_name".to_string(),
                CfAttributeValue::Text("CRS definition".to_string()),
            ),
            (
                LONGITUDE_OF_PRIME_MERIDIAN.to_string(),
                numbers(
                    frame
                        .prime_meridian
                        .longitude
                        .convert_to_unit(&UnitOfMeasure::degree()),
                ),
            ),
            (
                SEMI_MAJOR_AXIS.to_string(),
                numbers(frame.ellipsoid.semi_major_axis.si_value()),
            ),
            (
                INVERSE_FLATTENING.to_string(),
                numbers(frame.ellipsoid.computed_inverse_flattening()),
            ),
            (CRS_WKT.to_string(), CfAttributeValue::Text(crs_wkt(self)?)),
        ]);
        Ok(CfGridMapping {
            variable_name,
            attributes,
            projection_coordinate_units,
        })
    }
}

fn horizontal_crs(crs: &Crs) -> &Crs {
    // GDAL's IsProjected and IsGeographic look through a BoundCRS and at the first component of a compound CRS
    match crs {
        Crs::Bound(bound) => horizontal_crs(&bound.source_crs),
        Crs::Compound(compound) => horizontal_crs(&compound.components[0]),
        other => other,
    }
}

fn crs_wkt(crs: &Crs) -> Result<String, Error> {
    // GDAL's exportToWkt writes WKT1 GDAL, and WKT2 2019 for a CRS WKT1 cannot hold
    match crs.to_wkt_with_axes(WktDialect::Wkt1Gdal, WktLayout::SingleLine) {
        Err(Error::UnsupportedWkt(_)) => {
            crs.to_wkt_with_axes(WktDialect::Wkt2_2019, WktLayout::SingleLine)
        }
        written => written,
    }
}

fn projection_coordinate_units_name(unit: &UnitOfMeasure) -> Result<&'static str, Error> {
    // exportToCF1 writes no units for any other unit, and CF readers then take the coordinates as metres
    let named = |names: &[&str]| {
        names
            .iter()
            .any(|name| unit.name.eq_ignore_ascii_case(name))
    };
    let factor = unit.conversion_to_si;
    if (factor - 1.0).abs() < 1e-15 || named(&["m", "metre"]) {
        return Ok("m");
    }
    if (factor - 1000.0).abs() < 1e-15 {
        return Ok("km");
    }
    if (factor - US_SURVEY_FOOT_IN_METRES).abs() < 1e-15 || named(&["Foot_US", "US survey foot"]) {
        return Ok("US_survey_foot");
    }
    Err(unsupported(format!(
        "CF names no unit {} of {factor} metres",
        unit.name
    )))
}

struct CfProjection {
    wkt1_name: &'static str,
    grid_mapping_name: &'static str,
    wkt1_and_cf_parameter_names: &'static [(&'static str, &'static str)],
}

// poNetcdfSRS_PT and the oNetcdfSRS_PP tables of the projections CF defines
const CF_PROJECTIONS: [CfProjection; 13] = [
    CfProjection {
        wkt1_name: "Albers_Conic_Equal_Area",
        grid_mapping_name: "albers_conical_equal_area",
        wkt1_and_cf_parameter_names: &[
            ("standard_parallel_1", STANDARD_PARALLEL_1),
            ("standard_parallel_2", STANDARD_PARALLEL_2),
            ("latitude_of_center", LATITUDE_OF_PROJECTION_ORIGIN),
            ("longitude_of_center", LONGITUDE_OF_CENTRAL_MERIDIAN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Azimuthal_Equidistant",
        grid_mapping_name: "azimuthal_equidistant",
        wkt1_and_cf_parameter_names: &[
            ("latitude_of_center", LATITUDE_OF_PROJECTION_ORIGIN),
            ("longitude_of_center", LONGITUDE_OF_PROJECTION_ORIGIN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Cylindrical_Equal_Area",
        grid_mapping_name: "lambert_cylindrical_equal_area",
        wkt1_and_cf_parameter_names: &[
            ("standard_parallel_1", STANDARD_PARALLEL_1),
            ("central_meridian", LONGITUDE_OF_CENTRAL_MERIDIAN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Geostationary_Satellite",
        grid_mapping_name: "geostationary",
        wkt1_and_cf_parameter_names: &[
            ("central_meridian", LONGITUDE_OF_PROJECTION_ORIGIN),
            ("satellite_height", PERSPECTIVE_POINT_HEIGHT),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Lambert_Conformal_Conic_1SP",
        grid_mapping_name: "lambert_conformal_conic",
        wkt1_and_cf_parameter_names: &[
            ("standard_parallel_1", STANDARD_PARALLEL_1),
            ("latitude_of_origin", LATITUDE_OF_PROJECTION_ORIGIN),
            ("central_meridian", LONGITUDE_OF_CENTRAL_MERIDIAN),
            ("scale_factor", SCALE_FACTOR_AT_PROJECTION_ORIGIN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Lambert_Conformal_Conic_2SP",
        grid_mapping_name: "lambert_conformal_conic",
        wkt1_and_cf_parameter_names: &[
            ("standard_parallel_1", STANDARD_PARALLEL_1),
            ("standard_parallel_2", STANDARD_PARALLEL_2),
            ("latitude_of_origin", LATITUDE_OF_PROJECTION_ORIGIN),
            ("central_meridian", LONGITUDE_OF_CENTRAL_MERIDIAN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Lambert_Azimuthal_Equal_Area",
        grid_mapping_name: "lambert_azimuthal_equal_area",
        wkt1_and_cf_parameter_names: &[
            ("latitude_of_center", LATITUDE_OF_PROJECTION_ORIGIN),
            ("longitude_of_center", LONGITUDE_OF_PROJECTION_ORIGIN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Mercator_1SP",
        grid_mapping_name: "mercator",
        wkt1_and_cf_parameter_names: &[
            ("central_meridian", LONGITUDE_OF_PROJECTION_ORIGIN),
            ("scale_factor", SCALE_FACTOR_AT_PROJECTION_ORIGIN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Mercator_2SP",
        grid_mapping_name: "mercator",
        wkt1_and_cf_parameter_names: &[
            ("central_meridian", LONGITUDE_OF_PROJECTION_ORIGIN),
            ("standard_parallel_1", STANDARD_PARALLEL_1),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Orthographic",
        grid_mapping_name: "orthographic",
        wkt1_and_cf_parameter_names: &[
            ("latitude_of_origin", LATITUDE_OF_PROJECTION_ORIGIN),
            ("central_meridian", LONGITUDE_OF_PROJECTION_ORIGIN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Polar_Stereographic",
        grid_mapping_name: "polar_stereographic",
        wkt1_and_cf_parameter_names: &[
            ("central_meridian", STRAIGHT_VERTICAL_LONGITUDE_FROM_POLE),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Stereographic",
        grid_mapping_name: "stereographic",
        wkt1_and_cf_parameter_names: &[
            ("latitude_of_origin", LATITUDE_OF_PROJECTION_ORIGIN),
            ("central_meridian", LONGITUDE_OF_PROJECTION_ORIGIN),
            ("scale_factor", SCALE_FACTOR_AT_PROJECTION_ORIGIN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
    CfProjection {
        wkt1_name: "Transverse_Mercator",
        grid_mapping_name: "transverse_mercator",
        wkt1_and_cf_parameter_names: &[
            ("scale_factor", SCALE_FACTOR_AT_CENTRAL_MERIDIAN),
            ("central_meridian", LONGITUDE_OF_CENTRAL_MERIDIAN),
            ("latitude_of_origin", LATITUDE_OF_PROJECTION_ORIGIN),
            ("false_easting", FALSE_EASTING),
            ("false_northing", FALSE_NORTHING),
        ],
    },
];

fn projection_attributes(
    horizontal: &Crs,
    projected: &ProjectedCrs,
) -> Result<(&'static str, BTreeMap<String, CfAttributeValue>), Error> {
    // the projected branch of exportToCF1 and NCDFGetProjAttribs, which read the WKT1 PROJCS GDAL keeps
    let root = WktNode::parse(&horizontal.to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)?)?;
    let projection_name = root
        .look_for_child(&["PROJECTION"])
        .and_then(|projection| projection.children.first())
        .map(|name| strip_quotes(&name.value))
        .ok_or_else(|| unsupported(format!("{} has no WKT1 PROJECTION", projected.name)))?;
    let projection = CF_PROJECTIONS
        .iter()
        .find(|projection| projection.wkt1_name.eq_ignore_ascii_case(projection_name))
        .ok_or_else(|| unsupported(format!("CF has no grid mapping for {projection_name}")))?;
    let wkt1_values = root
        .children
        .iter()
        .filter(|child| child.value.eq_ignore_ascii_case("PARAMETER") && child.children.len() == 2)
        .map(|parameter| {
            Ok((
                strip_quotes(&parameter.children[0].value),
                as_double(&parameter.children[1].value)?,
            ))
        })
        .collect::<Result<BTreeMap<&str, f64>, Error>>()?;

    let mut values: Vec<(&str, f64)> = Vec::new();
    if projection.wkt1_name == "Polar_Stereographic" {
        let latitude = wkt1_values
            .get("latitude_of_origin")
            .copied()
            .unwrap_or(0.0);
        match wkt1_values.get("scale_factor") {
            Some(&scale) => {
                values.push((LATITUDE_OF_PROJECTION_ORIGIN, latitude));
                values.push((SCALE_FACTOR_AT_PROJECTION_ORIGIN, scale));
            }
            None => {
                values.push((
                    LATITUDE_OF_PROJECTION_ORIGIN,
                    if latitude > 0.0 { 90.0 } else { -90.0 },
                ));
                values.push((STANDARD_PARALLEL, latitude));
            }
        }
    }
    for &(wkt1_name, cf_name) in projection.wkt1_and_cf_parameter_names {
        let Some(&value) = wkt1_values.get(wkt1_name) else {
            continue;
        };
        let lambert_conformal_conic_1sp_scale =
            wkt1_name == "scale_factor" && projection.wkt1_name == "Lambert_Conformal_Conic_1SP";
        if !lambert_conformal_conic_1sp_scale {
            values.push((cf_name, value));
            continue;
        }
        // CF gives LCC 1SP a standard parallel and no scale factor, GDAL still writes a scale factor other than 1
        if wkt1_values.contains_key(STANDARD_PARALLEL_1) {
            continue;
        }
        if !is_equal(value, 1.0) {
            values.push((cf_name, value));
            continue;
        }
        let latitude = wkt1_values
            .get("latitude_of_origin")
            .ok_or_else(|| unsupported("Lambert_Conformal_Conic_1SP without latitude_of_origin"))?;
        values.push((STANDARD_PARALLEL_1, *latitude));
    }

    let mut attributes = BTreeMap::from([(
        GRID_MAPPING_NAME.to_string(),
        CfAttributeValue::Text(projection.grid_mapping_name.to_string()),
    )]);
    let mut standard_parallels = [None, None];
    for (name, value) in values {
        match name {
            STANDARD_PARALLEL_1 => standard_parallels[0] = Some(value),
            STANDARD_PARALLEL_2 => standard_parallels[1] = Some(value),
            _ => {
                attributes.insert(name.to_string(), CfAttributeValue::Numbers(vec![value]));
            }
        }
    }
    let parallels = match standard_parallels {
        [Some(first), None] => vec![first],
        [Some(first), Some(second)] => vec![first, second],
        [None, _] => Vec::new(),
    };
    if !parallels.is_empty() {
        attributes.insert(
            STANDARD_PARALLEL.to_string(),
            CfAttributeValue::Numbers(parallels),
        );
    }
    if projection.wkt1_name == "Geostationary_Satellite" {
        let sweep_x = is_equivalent_name(&projected.conversion.method.name, GEOSTATIONARY_SWEEP_X);
        attributes.insert(
            SWEEP_ANGLE_AXIS.to_string(),
            CfAttributeValue::Text(if sweep_x { "x" } else { "y" }.to_string()),
        );
    }
    Ok((projection.grid_mapping_name, attributes))
}

#[cfg(all(test, feature = "registry"))]
mod tests {
    use super::*;
    use crate::iso19111::Criterion;
    use crate::iso19111::authority_factory::create_coordinate_reference_system;
    use crate::{Coord3d, Transform};

    fn numbers(values: &[f64]) -> CfAttributeValue {
        CfAttributeValue::Numbers(values.to_vec())
    }

    fn text(value: &str) -> CfAttributeValue {
        CfAttributeValue::Text(value.to_string())
    }

    fn attributes<const N: usize>(
        entries: [(&str, CfAttributeValue); N],
    ) -> BTreeMap<String, CfAttributeValue> {
        entries
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect()
    }

    fn daymet() -> BTreeMap<String, CfAttributeValue> {
        attributes([
            (GRID_MAPPING_NAME, text("lambert_conformal_conic")),
            (LONGITUDE_OF_CENTRAL_MERIDIAN, numbers(&[-100.0])),
            (LATITUDE_OF_PROJECTION_ORIGIN, numbers(&[42.5])),
            (FALSE_EASTING, numbers(&[0.0])),
            (FALSE_NORTHING, numbers(&[0.0])),
            (STANDARD_PARALLEL, numbers(&[25.0, 60.0])),
            (SEMI_MAJOR_AXIS, numbers(&[6378137.0])),
            (INVERSE_FLATTENING, numbers(&[298.257223563])),
        ])
    }

    fn conversion_measure(crs: &Crs, parameter_name: &str) -> Measure {
        let Crs::Projected(projected) = crs else {
            panic!("{crs:?} is not projected");
        };
        projected
            .conversion
            .parameter_values
            .iter()
            .find(|value| value.parameter.name == parameter_name)
            .and_then(|value| match &value.value {
                ParameterValue::Measure(measure) => Some(measure.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {parameter_name} in {crs:?}"))
    }

    #[test]
    fn daymet_grid_mapping_reads_as_lambert_conic_conformal_2sp_on_an_unnamed_datum() {
        let expected = Crs::from_wkt(
            r#"PROJCRS["unnamed",BASEGEOGCRS["unknown",DATUM["unnamed",ELLIPSOID["Spheroid",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]]],CONVERSION["unnamed",METHOD["Lambert Conic Conformal (2SP)",ID["EPSG",9802]],PARAMETER["Latitude of false origin",42.5,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8821]],PARAMETER["Longitude of false origin",-100,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8822]],PARAMETER["Latitude of 1st standard parallel",25,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8823]],PARAMETER["Latitude of 2nd standard parallel",60,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8824]],PARAMETER["Easting at false origin",0,LENGTHUNIT["metre",1],ID["EPSG",8826]],PARAMETER["Northing at false origin",0,LENGTHUNIT["metre",1],ID["EPSG",8827]]],CS[Cartesian,2],AXIS["easting",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["northing",north,ORDER[2],LENGTHUNIT["metre",1]]]"#,
        )
        .unwrap();
        let crs = Crs::from_cf_grid_mapping(&daymet(), Some("m")).unwrap();
        assert!(crs.is_equivalent_to(&expected, Criterion::Equivalent));

        let mut wgs84_daymet = daymet();
        wgs84_daymet.insert("horizontal_datum_name".to_string(), text("WGS_1984"));
        let crs = Crs::from_cf_grid_mapping(&wgs84_daymet, Some("m")).unwrap();
        assert_eq!(
            crs.extract_geographic_crs()
                .unwrap()
                .datum()
                .as_reference_frame()
                .name,
            "World Geodetic System 1984"
        );
        assert!(!crs.is_equivalent_to(&expected, Criterion::Equivalent));
    }

    #[test]
    fn projection_coordinate_units_relabel_the_linear_parameters() {
        let mut daymet_in_kilometres = daymet();
        daymet_in_kilometres.insert(FALSE_EASTING.to_string(), numbers(&[500.0]));
        let crs = Crs::from_cf_grid_mapping(&daymet_in_kilometres, Some("km")).unwrap();
        assert_eq!(
            conversion_measure(&crs, "Easting at false origin").si_value(),
            500000.0
        );
        let Crs::Projected(projected) = &crs else {
            panic!("{crs:?} is not projected");
        };
        assert_eq!(
            projected.coordinate_system.axes[0].unit.conversion_to_si,
            1000.0
        );
        assert!(matches!(
            Crs::from_cf_grid_mapping(&daymet(), Some("furlong")),
            Err(Error::InvalidCfGridMapping(_))
        ));
    }

    #[test]
    fn polar_stereographic_at_the_pole_reads_as_gdal_reads_it() {
        let north_pole = attributes([
            (GRID_MAPPING_NAME, text("polar_stereographic")),
            (STANDARD_PARALLEL, numbers(&[90.0])),
            (STRAIGHT_VERTICAL_LONGITUDE_FROM_POLE, numbers(&[-45.0])),
        ]);
        let method_of = |units: Option<&str>| {
            let crs = Crs::from_cf_grid_mapping(&north_pole, units).unwrap();
            let Crs::Projected(projected) = crs else {
                panic!("{crs:?} is not projected");
            };
            projected.conversion.method.name
        };
        assert_eq!(method_of(Some("m")), "Polar Stereographic (variant B)");
        assert_eq!(method_of(None), "Polar Stereographic (variant A)");
    }

    #[test]
    fn lambert_conformal_conic_of_one_parallel_keeps_it_and_transforms() {
        let one_parallel = attributes([
            (GRID_MAPPING_NAME, text("lambert_conformal_conic")),
            (STANDARD_PARALLEL, text("25.0")),
            (LATITUDE_OF_PROJECTION_ORIGIN, numbers(&[25.0])),
            (LONGITUDE_OF_CENTRAL_MERIDIAN, numbers(&[-95.0])),
        ]);
        let crs = Crs::from_cf_grid_mapping(&one_parallel, Some("m")).unwrap();
        assert_eq!(conversion_measure(&crs, STANDARD_PARALLEL_1).value, 25.0);
        let transform = Transform::new(&crs.to_projjson(), "EPSG:4326").unwrap();
        let origin = transform.convert(Coord3d::new(0.0, 0.0, 0.0)).unwrap();
        assert!((origin.x + 95.0).abs() < 1e-9 && (origin.y - 25.0).abs() < 1e-9);

        let mut away_from_origin = one_parallel.clone();
        away_from_origin.insert(STANDARD_PARALLEL.to_string(), numbers(&[30.0]));
        assert!(matches!(
            Crs::from_cf_grid_mapping(&away_from_origin, Some("m")),
            Err(Error::InvalidCfGridMapping(_))
        ));
    }

    #[test]
    fn rotated_pole_reads_as_the_derived_geographic_crs_gdal_reads() {
        // the grid mapping of GDAL's autotest/gdrivers/data/netcdf/rotated_pole.nc, which has no grid_mapping_name
        let rotated_pole = attributes([
            ("grid_north_pole_longitude", numbers(&[-162.0])),
            ("grid_north_pole_latitude", numbers(&[39.25])),
            ("north_pole_grid_longitude", numbers(&[0.0])),
            (FALSE_EASTING, numbers(&[0.0])),
            (FALSE_NORTHING, numbers(&[0.0])),
            (SEMI_MAJOR_AXIS, numbers(&[6367470.0])),
            ("semi_minor_axis", numbers(&[6356756.0])),
        ]);
        let crs = Crs::from_cf_grid_mapping(&rotated_pole, Some("degrees")).unwrap();
        // gdalsrsinfo -o wkt2 rotated_pole.nc, as GDAL's netcdf.py test_netcdf_81 expects, which projinfo 9.9.0 -o WKT2_2019 writes back unchanged
        assert_eq!(
            crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::MultiLine)
                .unwrap(),
            r#"GEOGCRS["Rotated_pole",
    BASEGEOGCRS["unknown",
        DATUM["unnamed",
            ELLIPSOID["Spheroid",6367470,594.313048347956,
                LENGTHUNIT["metre",1,
                    ID["EPSG",9001]]]],
        PRIMEM["Greenwich",0,
            ANGLEUNIT["degree",0.0174532925199433,
                ID["EPSG",9122]]]],
    DERIVINGCONVERSION["Pole rotation (netCDF CF convention)",
        METHOD["Pole rotation (netCDF CF convention)"],
        PARAMETER["Grid north pole latitude (netCDF CF convention)",39.25,
            ANGLEUNIT["degree",0.0174532925199433,
                ID["EPSG",9122]]],
        PARAMETER["Grid north pole longitude (netCDF CF convention)",-162,
            ANGLEUNIT["degree",0.0174532925199433,
                ID["EPSG",9122]]],
        PARAMETER["North pole grid longitude (netCDF CF convention)",0,
            ANGLEUNIT["degree",0.0174532925199433,
                ID["EPSG",9122]]]],
    CS[ellipsoidal,2],
        AXIS["latitude",north,
            ORDER[1],
            ANGLEUNIT["degree",0.0174532925199433,
                ID["EPSG",9122]]],
        AXIS["longitude",east,
            ORDER[2],
            ANGLEUNIT["degree",0.0174532925199433,
                ID["EPSG",9122]]]]"#
        );
        // echo 10 20 | cs2cs 9.9.0 -f %.9f "$(gdalsrsinfo -o wkt2 rotated_pole.nc)" EPSG:4326 prints 55.741263062 54.751097929
        let transform = Transform::new(&crs.to_projjson(), "EPSG:4326").unwrap();
        let point = transform.convert(Coord3d::new(20.0, 10.0, 0.0)).unwrap();
        assert!(
            (point.x - 54.751_097_929).abs() < 1e-8 && (point.y - 55.741_263_062).abs() < 1e-8,
            "{point:?}"
        );
    }

    #[test]
    fn grid_mappings_gdal_does_not_read_are_refused() {
        let sinusoidal = attributes([(GRID_MAPPING_NAME, text("sinusoidal"))]);
        assert!(matches!(
            Crs::from_cf_grid_mapping(&sinusoidal, None),
            Err(Error::InvalidCfGridMapping(_))
        ));
    }

    #[test]
    fn crs_wkt_is_read_before_the_grid_mapping_attributes() {
        let mut with_wkt = daymet();
        with_wkt.insert(
            CRS_WKT.to_string(),
            text(
                &create_coordinate_reference_system(4326)
                    .unwrap()
                    .to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
                    .unwrap(),
            ),
        );
        let crs = Crs::from_cf_grid_mapping(&with_wkt, Some("m")).unwrap();
        assert!(matches!(crs, Crs::Geographic(_)));
    }

    #[test]
    fn export_writes_the_attributes_gdal_writes() {
        // gdal_translate -of netCDF -a_srs EPSG:2263 with GDAL 3.12.4
        let crs = create_coordinate_reference_system(2263).unwrap();
        let grid_mapping = crs.to_cf_grid_mapping().unwrap();
        assert_eq!(grid_mapping.variable_name, "lambert_conformal_conic");
        assert_eq!(
            grid_mapping.projection_coordinate_units.as_deref(),
            Some("US_survey_foot")
        );
        let mut written = grid_mapping.attributes;
        let crs_wkt = written.remove(CRS_WKT);
        let Some(CfAttributeValue::Text(crs_wkt)) = crs_wkt else {
            panic!("no crs_wkt");
        };
        assert!(
            Crs::from_wkt(&crs_wkt)
                .unwrap()
                .is_equivalent_to(&crs, Criterion::Equivalent)
        );
        assert_eq!(
            written,
            attributes([
                (GRID_MAPPING_NAME, text("lambert_conformal_conic")),
                (LONGITUDE_OF_CENTRAL_MERIDIAN, numbers(&[-74.0])),
                (FALSE_EASTING, numbers(&[984250.0])),
                (FALSE_NORTHING, numbers(&[0.0])),
                (LATITUDE_OF_PROJECTION_ORIGIN, numbers(&[40.1666666666667])),
                (
                    STANDARD_PARALLEL,
                    numbers(&[41.0333333333333, 40.6666666666667])
                ),
                ("long_name", text("CRS definition")),
                (LONGITUDE_OF_PRIME_MERIDIAN, numbers(&[0.0])),
                (SEMI_MAJOR_AXIS, numbers(&[6378137.0])),
                (INVERSE_FLATTENING, numbers(&[298.257222101])),
            ])
        );
        let read_back = Crs::from_cf_grid_mapping(&written, Some("US_survey_foot")).unwrap();
        let false_easting = conversion_measure(&read_back, "Easting at false origin").si_value();
        let registry_false_easting = conversion_measure(&crs, "Easting at false origin").si_value();
        assert!((false_easting - registry_false_easting).abs() < 1e-6);
    }
}
