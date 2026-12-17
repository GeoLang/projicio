// adapted from PROJ src/iso19111/factory.cpp, operation/concatenatedoperation.cpp, operation/singleoperation.cpp and operation/conversion.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::sync::{Arc, Mutex};

use super::common::{Measure, ObjectDomain, UnitOfMeasure, UnitType, epsg_code, leading_integer};
use super::coordinate_operation::{
    ConcatenatedOperation, CoordinateOperation, PARAMETER_GEOCENTRIC_TRANSLATION_FILE,
    PARAMETER_LATITUDE_DIFFERENCE_FILE, PARAMETER_LONGITUDE_DIFFERENCE_FILE,
    PARAMETER_ORDINATE_3_EVAL_POINT, PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
    PARAMETER_POINT_MOTION_VELOCITY_NORTH_GRID_FILE, PARAMETER_RATE_SCALE_DIFFERENCE,
    PARAMETER_RATE_X_AXIS_ROTATION, PARAMETER_RATE_X_AXIS_TRANSLATION,
    PARAMETER_RATE_Y_AXIS_ROTATION, PARAMETER_RATE_Y_AXIS_TRANSLATION,
    PARAMETER_RATE_Z_AXIS_ROTATION, PARAMETER_RATE_Z_AXIS_TRANSLATION, PARAMETER_REFERENCE_EPOCH,
    PARAMETER_SCALE_DIFFERENCE, PARAMETER_TIN_OFFSET_FILE,
    PARAMETER_TRANSFORMATION_REFERENCE_EPOCH, PARAMETER_X_AXIS_ROTATION,
    PARAMETER_X_AXIS_TRANSLATION, PARAMETER_Y_AXIS_ROTATION, PARAMETER_Y_AXIS_TRANSLATION,
    PARAMETER_Z_AXIS_ROTATION, PARAMETER_Z_AXIS_TRANSLATION, PointMotionOperation,
    ProjStringOperation, build_operation_name, epsg_parameter, inverse_transformation_name,
    modified_identifiers,
};
use super::coordinate_system::{
    AxisDirection, CartesianCs, CoordinateSystem, CoordinateSystemAxis, EllipsoidalCs, GeodeticCs,
    Meridian, SphericalCs, TemporalCs, TemporalCsType, VerticalCs,
};
use super::crs::{
    CompoundCrs, Criterion, Crs, DerivedGeodeticBaseCrs, DerivedGeodeticCrs, DerivedGeographicCrs,
    DerivedProjectedCrs, DerivedVerticalCrs, EngineeringCrs, GeodeticBaseCrs, GeodeticCrs,
    GeographicCrs, ProjectedCrs, TemporalCrs, VerticalCrs,
};
use super::datum::{
    DatumEnsemble, DynamicFrame, Ellipsoid, EllipsoidShape, EngineeringDatum, GeodeticDatum,
    GeodeticReferenceFrame, PROLEPTIC_GREGORIAN_CALENDAR, PrimeMeridian, TemporalDatum,
    VerticalDatum, VerticalReferenceFrame, WKT1_GEOID_MODEL_DERIVED,
    ensemble_name_to_non_ensemble_name,
};
use super::metadata::{EPSG, Extent, GeographicBoundingBox, Identifier};
use super::method_and_parameter_codes::{
    CTABLE2, GENERAL_SHIFT_GTIFF, HORIZONTAL_SHIFT_GTIFF,
    LATITUDE_LONGITUDE_ELLIPSOIDAL_HEIGHT_DIFFERENCE_FILE, METHOD_AXIS_ORDER_REVERSAL_2D,
    METHOD_AXIS_ORDER_REVERSAL_3D, METHOD_CARTESIAN_GRID_OFFSETS_BY_TIN_INTERPOLATION_JSON,
    METHOD_CHANGE_VERTICAL_UNIT, METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR,
    METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_GTG_AND_NEU_VELOCITIES_GTG,
    METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN,
    METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG, METHOD_GEOGRAPHIC_GEOCENTRIC,
    METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON,
    METHOD_GEOGRAPHIC3D_OFFSET_BY_VELOCITY_GRID_NTV2_VEL, METHOD_HEIGHT_DEPTH_REVERSAL,
    METHOD_NADCON, METHOD_NADCON5_2D, METHOD_NEW_ZEALAND_DEFORMATION_MODEL, METHOD_NTV1,
    METHOD_NTV2, METHOD_POINT_MOTION_BY_GRID_CANADA_NTV2_VEL,
    METHOD_POINT_MOTION_GEOCEN_DOMAIN_USING_NEU_VELOCITY_GRID_GRAVSOFT,
    METHOD_POINT_MOTION_GEOG3D_DOMAIN_USING_NEU_VELOCITY_GRID_NTV2_VEL,
    METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG, METHOD_VERTCON,
    METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON,
    METHOD_VERTICAL_OFFSET_USING_NEU_VELOCITY_GRID_NTV2_VEL, PARAMETER_GEOID_CORRECTION_FILE,
    PARAMETER_GEOID_MODEL_DIFFERENCE_FILE, PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE,
    PARAMETER_ORDINATE_1_EVAL_POINT, PARAMETER_ORDINATE_2_EVAL_POINT,
    PARAMETER_VERTICAL_OFFSET_FILE, is_geographic_3d_to_gravity_related_height,
    regular_vertical_grid_offset_sign,
};
use super::operation::{
    Conversion, OperationMethod, OperationParameter, OperationParameterValue, ParameterValue,
    Transformation,
};
use super::proj_pipeline::parse_pipeline;
use super::projjson::proj_to_string;
use super::utm_zone_conversion;
use super::wkt::{
    conversion_from_method_code, conversion_from_method_name,
    create_compound_crs_named_by_components, easting_northing, method_epsg_code,
    wgs84_geographic_crs,
};
use crate::operation_factory::{CandidateOperation, concatenate};
use crate::registry::{
    self, Authority, AuthorityCode, AuthorityCrsKind, CoordinateSystemKind, CrsCode,
    CrsDefinitionKind, DatumRecord, ExtentCode, GeodeticCrsType, HelmertParameters, ObjectCode,
    OperationCode, OperationKind, OperationRecord, OperationStep, StepDirection, StepReference,
    TransformationParameters, UnitKind, Usage, VerticalDatumRecord,
};
use crate::{Error, ProjErrorCode};

fn epsg_identifiers(code: u32) -> Vec<Identifier> {
    vec![Identifier::new(EPSG, &code.to_string())]
}

fn not_found(kind: &'static str, code: impl std::fmt::Display) -> Error {
    Error::NoSuchAuthorityCode {
        kind,
        code: format!("EPSG:{code}"),
    }
}

fn cannot_build(kind: &'static str, code: impl std::fmt::Display, reason: String) -> Error {
    Error::Factory {
        kind,
        code: code.to_string(),
        reason,
    }
}

const UNIT_DEGREE: u32 = 9102;
const UNIT_SEXAGESIMAL_DMS: u32 = 9110;
// proj gives these units the degree's factor rather than proj.db's, whatever their authority
const UNITS_WITH_DEGREE_FACTOR: [&str; 2] = ["9107", "9108"];
const DEGREE_IN_RADIANS: f64 = PI / 180.0;
const ARC_SECOND_IN_RADIANS: f64 = PI / 180.0 / 3600.0;

fn unit_of_measure_from(
    code: ObjectCode<'_>,
    name: &str,
    kind: UnitKind,
    to_si_factor: Option<f64>,
) -> Result<UnitOfMeasure, Error> {
    // factory.cpp createUnitOfMeasure
    let name = match name {
        "degree (supplier to define representation)" => "degree",
        name => name,
    };
    let code_text = code.code_text();
    let mut conversion_to_si = if UNITS_WITH_DEGREE_FACTOR.contains(&code_text.as_str()) {
        DEGREE_IN_RADIANS
    } else {
        to_si_factor.ok_or_else(|| {
            cannot_build(
                "unit of measure",
                code,
                "proj.db gives it no conversion factor".to_string(),
            )
        })?
    };
    for exact in [DEGREE_IN_RADIANS, ARC_SECOND_IN_RADIANS] {
        if (conversion_to_si - exact).abs() < 1e-10 * exact {
            conversion_to_si = exact;
        }
    }
    let unit_type = match kind {
        UnitKind::Length => UnitType::Linear,
        UnitKind::Angle => UnitType::Angular,
        UnitKind::Scale => UnitType::Scale,
        UnitKind::Time => UnitType::Time,
    };
    Ok(UnitOfMeasure {
        name: name.to_string(),
        conversion_to_si,
        unit_type,
        code_space: code.authority().to_string(),
        code: code_text,
    })
}

pub fn create_unit_of_measure(code: u32) -> Result<UnitOfMeasure, Error> {
    let record =
        registry::unit_of_measure(code).ok_or_else(|| not_found("unit of measure", code))?;
    unit_of_measure_from(
        ObjectCode::Epsg(code),
        record.name,
        record.kind,
        record.to_si_factor,
    )
}

fn authority_not_found(kind: &'static str, code: impl std::fmt::Display) -> Error {
    Error::NoSuchAuthorityCode {
        kind,
        code: code.to_string(),
    }
}

pub fn create_unit_of_measure_of(code: ObjectCode<'_>) -> Result<UnitOfMeasure, Error> {
    let ObjectCode::Epsg(epsg_code) = code else {
        let record = registry::authority_unit_of_measure(code)
            .ok_or_else(|| authority_not_found("unit of measure", code))?;
        return unit_of_measure_from(code, record.name, record.kind, record.to_si_factor);
    };
    create_unit_of_measure(epsg_code)
}

const DMS_FRACTION_DIGITS: usize = 12;
// DDD.MMSSsssssss: the ten digits after the minutes are seconds times 10^8
const DMS_SECONDS_SCALE: f64 = 1e8;

fn normalize_measure(unit_code: u32, value: f64) -> (f64, u32) {
    // proj's normalizeMeasure: a sexagesimal DMS value becomes decimal degrees
    if unit_code != UNIT_SEXAGESIMAL_DMS {
        return (value, unit_code);
    }
    let formatted = format!("{value:.DMS_FRACTION_DIGITS$}");
    let (_, fraction) = formatted
        .split_once('.')
        .expect("fixed formatting with twelve decimals has a point");
    let minutes: f64 = fraction[..2].parse().expect("two minute digits");
    let seconds: f64 = fraction[2..].parse().expect("ten second digits");
    let sign = if value < 0.0 { -1.0 } else { 1.0 };
    let degrees =
        sign * (value.abs().floor() + minutes / 60.0 + (seconds / DMS_SECONDS_SCALE) / 3600.0);
    (degrees, UNIT_DEGREE)
}

fn measure_in_unit(value: f64, unit_code: u32) -> Result<Measure, Error> {
    let (value, unit_code) = normalize_measure(unit_code, value);
    Ok(Measure::new(value, create_unit_of_measure(unit_code)?))
}

fn object_identifiers(code: ObjectCode<'_>) -> Vec<Identifier> {
    vec![Identifier::new(code.authority(), &code.code_text())]
}

fn ellipsoid_from(
    code: ObjectCode<'_>,
    name: &str,
    semi_major_axis: f64,
    unit: UnitOfMeasure,
    shape: registry::EllipsoidShape,
    celestial_body: &str,
) -> Ellipsoid {
    let shape = match shape {
        // Ellipsoid::createFlattenedSphere builds a sphere for an inverse flattening of 0
        registry::EllipsoidShape::InverseFlattening(0.0) => EllipsoidShape::Sphere,
        registry::EllipsoidShape::InverseFlattening(inverse_flattening) => {
            EllipsoidShape::InverseFlattening(inverse_flattening)
        }
        registry::EllipsoidShape::SemiMinorAxis(semi_minor_axis)
            if semi_minor_axis == semi_major_axis =>
        {
            EllipsoidShape::Sphere
        }
        registry::EllipsoidShape::SemiMinorAxis(semi_minor_axis) => {
            EllipsoidShape::SemiMinorAxis(Measure::new(semi_minor_axis, unit.clone()))
        }
    };
    Ellipsoid {
        name: name.to_string(),
        identifiers: object_identifiers(code),
        semi_major_axis: Measure::new(semi_major_axis, unit),
        shape,
        celestial_body: celestial_body.to_string(),
    }
}

pub fn create_ellipsoid(code: u32) -> Result<Ellipsoid, Error> {
    let record = registry::ellipsoid(code).ok_or_else(|| not_found("ellipsoid", code))?;
    Ok(ellipsoid_from(
        ObjectCode::Epsg(code),
        record.name,
        record.semi_major_axis,
        create_unit_of_measure(record.unit_code)?,
        record.shape,
        record.celestial_body,
    ))
}

pub(crate) fn create_ellipsoid_of(code: ObjectCode<'_>) -> Result<Ellipsoid, Error> {
    let ObjectCode::Epsg(epsg_code) = code else {
        let record = registry::authority_ellipsoid(code)
            .ok_or_else(|| authority_not_found("ellipsoid", code))?;
        return Ok(ellipsoid_from(
            code,
            record.name,
            record.semi_major_axis,
            create_unit_of_measure_of(record.unit_code)?,
            record.shape,
            record.celestial_body,
        ));
    };
    create_ellipsoid(epsg_code)
}

pub fn create_prime_meridian(code: u32) -> Result<PrimeMeridian, Error> {
    let record = registry::prime_meridian(code).ok_or_else(|| not_found("prime meridian", code))?;
    Ok(PrimeMeridian {
        name: record.name.to_string(),
        identifiers: epsg_identifiers(code),
        longitude: measure_in_unit(record.longitude, record.unit_code)?,
    })
}

fn create_prime_meridian_of(code: ObjectCode<'_>) -> Result<PrimeMeridian, Error> {
    let ObjectCode::Epsg(epsg_code) = code else {
        let record = registry::authority_prime_meridian(code)
            .ok_or_else(|| authority_not_found("prime meridian", code))?;
        // factory.cpp normalizeMeasure converts the sexagesimal unit 9110, a code only EPSG units have
        let longitude = match record.unit_code {
            ObjectCode::Epsg(unit_code) => measure_in_unit(record.longitude, unit_code)?,
            unit_code => Measure::new(record.longitude, create_unit_of_measure_of(unit_code)?),
        };
        return Ok(PrimeMeridian {
            name: record.name.to_string(),
            identifiers: object_identifiers(code),
            longitude,
        });
    };
    create_prime_meridian(epsg_code)
}

fn reference_frame(record: &DatumRecord<'_>, name: &str) -> Result<GeodeticReferenceFrame, Error> {
    Ok(GeodeticReferenceFrame {
        name: name.to_string(),
        identifiers: epsg_identifiers(record.code),
        remarks: String::new(),
        domains: usage_domains(&record.usages)?,
        anchor: None,
        anchor_epoch: record.anchor_epoch,
        ellipsoid: create_ellipsoid(record.ellipsoid_code)?,
        prime_meridian: create_prime_meridian(record.prime_meridian_code)?,
        dynamic: record
            .frame_reference_epoch
            .map(|frame_reference_epoch| DynamicFrame {
                frame_reference_epoch,
                deformation_model_name: None,
            }),
    })
}

pub fn create_geodetic_datum(code: u32) -> Result<GeodeticReferenceFrame, Error> {
    // proj's createGeodeticDatum, which turns an ensemble into the datum it stands for
    let record = registry::geodetic_datum(code).ok_or_else(|| not_found("geodetic datum", code))?;
    let name = ensemble_name_to_non_ensemble_name(record.name).unwrap_or(record.name);
    reference_frame(record, name)
}

pub fn create_datum_ensemble(code: u32) -> Result<DatumEnsemble, Error> {
    let record = registry::geodetic_datum(code).ok_or_else(|| not_found("datum ensemble", code))?;
    let ensemble = record
        .ensemble
        .as_ref()
        .ok_or_else(|| not_found("datum ensemble", code))?;
    let members = ensemble
        .member_codes
        .iter()
        .map(|member_code| create_geodetic_datum(*member_code))
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(DatumEnsemble {
        name: record.name.to_string(),
        identifiers: epsg_identifiers(code),
        members,
        accuracy: sqlite_real_text(ensemble.accuracy),
    })
}

fn create_geodetic_datum_or_ensemble(code: u32) -> Result<GeodeticDatum, Error> {
    let record = registry::geodetic_datum(code).ok_or_else(|| not_found("geodetic datum", code))?;
    if record.ensemble.is_some() {
        return Ok(GeodeticDatum::Ensemble(Arc::new(create_datum_ensemble(
            code,
        )?)));
    }
    Ok(GeodeticDatum::ReferenceFrame(Arc::new(reference_frame(
        record,
        record.name,
    )?)))
}

fn authority_reference_frame(code: ObjectCode<'_>) -> Result<GeodeticReferenceFrame, Error> {
    // factory.cpp createGeodeticDatumOrEnsemble, where no datum of these authorities is an ensemble
    let record = registry::authority_geodetic_datum(code)
        .ok_or_else(|| authority_not_found("geodetic datum", code))?;
    Ok(GeodeticReferenceFrame {
        name: record.name.to_string(),
        identifiers: object_identifiers(code),
        remarks: String::new(),
        domains: usage_domains(&record.usages)?,
        anchor: record.anchor.map(str::to_string),
        anchor_epoch: record.anchor_epoch,
        ellipsoid: create_ellipsoid_of(record.ellipsoid_code)?,
        prime_meridian: create_prime_meridian_of(record.prime_meridian_code)?,
        dynamic: record
            .frame_reference_epoch
            .map(|frame_reference_epoch| DynamicFrame {
                frame_reference_epoch,
                deformation_model_name: None,
            }),
    })
}

pub fn create_geodetic_datum_of(code: ObjectCode<'_>) -> Result<GeodeticReferenceFrame, Error> {
    match code {
        ObjectCode::Epsg(code) => create_geodetic_datum(code),
        code => authority_reference_frame(code),
    }
}

fn create_geodetic_datum_or_ensemble_of(code: ObjectCode<'_>) -> Result<GeodeticDatum, Error> {
    match code {
        ObjectCode::Epsg(code) => create_geodetic_datum_or_ensemble(code),
        code => Ok(GeodeticDatum::ReferenceFrame(Arc::new(
            authority_reference_frame(code)?,
        ))),
    }
}

fn vertical_reference_frame(
    record: &VerticalDatumRecord<'_>,
) -> Result<VerticalReferenceFrame, Error> {
    Ok(VerticalReferenceFrame {
        name: record.name.to_string(),
        identifiers: epsg_identifiers(record.code),
        remarks: String::new(),
        domains: usage_domains(&record.usages)?,
        anchor: None,
        anchor_epoch: record.anchor_epoch,
        dynamic: record
            .frame_reference_epoch
            .map(|frame_reference_epoch| DynamicFrame {
                frame_reference_epoch,
                deformation_model_name: None,
            }),
        wkt1_datum_type: WKT1_GEOID_MODEL_DERIVED.to_string(),
    })
}

pub fn create_vertical_datum(code: u32) -> Result<VerticalReferenceFrame, Error> {
    // proj's createVerticalDatum, which turns an ensemble into a datum of the ensemble's name
    let record = registry::vertical_datum(code).ok_or_else(|| not_found("vertical datum", code))?;
    vertical_reference_frame(record)
}

pub fn create_vertical_datum_ensemble(
    code: u32,
) -> Result<DatumEnsemble<VerticalReferenceFrame>, Error> {
    // proj's createDatumEnsemble(code, "vertical_datum")
    let record = registry::vertical_datum(code).ok_or_else(|| not_found("datum ensemble", code))?;
    let ensemble = record
        .ensemble
        .as_ref()
        .ok_or_else(|| not_found("datum ensemble", code))?;
    let members = ensemble
        .member_codes
        .iter()
        .map(|member_code| create_vertical_datum(*member_code))
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(DatumEnsemble {
        name: record.name.to_string(),
        identifiers: epsg_identifiers(code),
        members,
        accuracy: sqlite_real_text(ensemble.accuracy),
    })
}

fn create_vertical_datum_or_ensemble(code: u32) -> Result<VerticalDatum, Error> {
    let record = registry::vertical_datum(code).ok_or_else(|| not_found("vertical datum", code))?;
    if record.ensemble.is_some() {
        return Ok(VerticalDatum::Ensemble(create_vertical_datum_ensemble(
            code,
        )?));
    }
    Ok(VerticalDatum::ReferenceFrame(vertical_reference_frame(
        record,
    )?))
}

pub fn create_vertical_datum_of(code: ObjectCode<'_>) -> Result<VerticalReferenceFrame, Error> {
    // factory.cpp createVerticalDatumOrEnsemble, where no datum of these authorities is an ensemble
    let ObjectCode::Epsg(epsg_code) = code else {
        let record = registry::authority_vertical_datum(code)
            .ok_or_else(|| authority_not_found("vertical datum", code))?;
        return Ok(VerticalReferenceFrame {
            name: record.name.to_string(),
            identifiers: object_identifiers(code),
            remarks: String::new(),
            domains: usage_domains(&record.usages)?,
            anchor: None,
            anchor_epoch: record.anchor_epoch,
            dynamic: record
                .frame_reference_epoch
                .map(|frame_reference_epoch| DynamicFrame {
                    frame_reference_epoch,
                    deformation_model_name: None,
                }),
            wkt1_datum_type: WKT1_GEOID_MODEL_DERIVED.to_string(),
        });
    };
    create_vertical_datum(epsg_code)
}

fn create_vertical_datum_or_ensemble_of(code: ObjectCode<'_>) -> Result<VerticalDatum, Error> {
    match code {
        ObjectCode::Epsg(code) => create_vertical_datum_or_ensemble(code),
        code => Ok(VerticalDatum::ReferenceFrame(create_vertical_datum_of(
            code,
        )?)),
    }
}

pub fn create_engineering_datum(code: u32) -> Result<EngineeringDatum, Error> {
    let record =
        registry::engineering_datum(code).ok_or_else(|| not_found("engineering datum", code))?;
    Ok(EngineeringDatum {
        name: record.name.to_string(),
        identifiers: epsg_identifiers(code),
        remarks: String::new(),
        domains: usage_domains(&record.usages)?,
        anchor: None,
    })
}

fn meridian(text: &str) -> Option<Meridian> {
    // proj's createMeridian reads "<degrees>°E" or "<degrees>°W"
    let (degrees, sign) = match (text.strip_suffix("°E"), text.strip_suffix("°W")) {
        (Some(degrees), _) => (degrees, 1.0),
        (None, Some(degrees)) => (degrees, -1.0),
        (None, None) => return None,
    };
    let degrees: f64 = degrees.parse().ok()?;
    Some(Meridian {
        longitude: Measure::new(sign * degrees, UnitOfMeasure::degree()),
    })
}

fn axis_direction(orientation: &str) -> Option<(AxisDirection, Option<Meridian>)> {
    if let Some(direction) = AxisDirection::from_name(orientation) {
        return Some((direction, None));
    }
    let geocentric = match orientation {
        "Geocentre > equator/0°E" => Some(AxisDirection::GeocentricX),
        "Geocentre > equator/90°E" => Some(AxisDirection::GeocentricY),
        "Geocentre > north pole" => Some(AxisDirection::GeocentricZ),
        _ => None,
    };
    if let Some(direction) = geocentric {
        return Some((direction, None));
    }
    if let Some(rest) = orientation.strip_prefix("North along ") {
        return Some((AxisDirection::North, meridian(rest)));
    }
    if let Some(rest) = orientation.strip_prefix("South along ") {
        return Some((AxisDirection::South, meridian(rest)));
    }
    None
}

struct AxisFields<'a> {
    name: &'a str,
    abbreviation: &'a str,
    orientation: &'a str,
    unit: ObjectCode<'a>,
}

fn coordinate_system_from(
    code: ObjectCode<'_>,
    kind: CoordinateSystemKind,
    axes: impl IntoIterator<Item = AxisFields<'static>>,
) -> Result<CoordinateSystem, Error> {
    // factory.cpp createCoordinateSystem
    let axes = axes
        .into_iter()
        .map(|axis| {
            let (direction, meridian) = axis_direction(axis.orientation).ok_or_else(|| {
                cannot_build(
                    "coordinate system",
                    code,
                    format!("unknown axis direction: {}", axis.orientation),
                )
            })?;
            Ok(CoordinateSystemAxis {
                name: axis.name.to_string(),
                identifiers: Vec::new(),
                abbreviation: axis.abbreviation.to_string(),
                direction,
                unit: create_unit_of_measure_of(axis.unit)?,
                minimum_value: None,
                maximum_value: None,
                range_meaning: None,
                meridian,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let invalid_axis_count = |kind_name: &str| {
        Err(cannot_build(
            "coordinate system",
            code,
            format!("invalid number of axis for {kind_name}"),
        ))
    };
    let horizontal_axis_count = matches!(axes.len(), 2 | 3);
    let identifiers = object_identifiers(code);
    match kind {
        CoordinateSystemKind::Ellipsoidal if horizontal_axis_count => {
            Ok(CoordinateSystem::Ellipsoidal(EllipsoidalCs {
                identifiers,
                axes,
            }))
        }
        CoordinateSystemKind::Cartesian if horizontal_axis_count => {
            Ok(CoordinateSystem::Cartesian(CartesianCs {
                identifiers,
                axes,
            }))
        }
        CoordinateSystemKind::Spherical if horizontal_axis_count => {
            Ok(CoordinateSystem::Spherical(SphericalCs {
                identifiers,
                axes,
            }))
        }
        CoordinateSystemKind::Vertical if axes.len() == 1 => {
            Ok(CoordinateSystem::Vertical(VerticalCs { identifiers, axes }))
        }
        CoordinateSystemKind::Ellipsoidal => invalid_axis_count("EllipsoidalCS"),
        CoordinateSystemKind::Cartesian => invalid_axis_count("CartesianCS"),
        CoordinateSystemKind::Spherical => invalid_axis_count("SphericalCS"),
        CoordinateSystemKind::Vertical => invalid_axis_count("VerticalCS"),
    }
}

pub fn create_coordinate_system(code: u32) -> Result<CoordinateSystem, Error> {
    let record =
        registry::coordinate_system(code).ok_or_else(|| not_found("coordinate system", code))?;
    coordinate_system_from(
        ObjectCode::Epsg(code),
        record.kind,
        record.axes.iter().map(|axis| AxisFields {
            name: axis.name,
            abbreviation: axis.abbreviation,
            orientation: axis.orientation,
            unit: ObjectCode::Epsg(axis.unit_code),
        }),
    )
}

fn create_coordinate_system_of(code: ObjectCode<'_>) -> Result<CoordinateSystem, Error> {
    let ObjectCode::Epsg(epsg_code) = code else {
        let record = registry::authority_coordinate_system(code)
            .ok_or_else(|| authority_not_found("coordinate system", code))?;
        return coordinate_system_from(
            code,
            record.kind,
            record.axes.iter().map(|axis| AxisFields {
                name: axis.name,
                abbreviation: axis.abbreviation,
                orientation: axis.orientation,
                unit: axis.unit_code,
            }),
        );
    };
    create_coordinate_system(epsg_code)
}

// proj pins EPSG:4326 to the usage EPSG gave it before v10.077, extent 1262
const WGS84_CRS: u32 = 4326;
const WGS84_PINNED_EXTENT: u32 = 1262;

fn usage_domains(usages: &[Usage<'_>]) -> Result<Vec<ObjectDomain>, Error> {
    let mut domains = Vec::new();
    for usage in usages {
        let extent =
            registry::extent(usage.extent_code).ok_or_else(|| Error::NoSuchAuthorityCode {
                kind: "extent",
                code: usage.extent_code.to_string(),
            })?;
        let bounding_box = extent
            .bounds
            .map(|bounds| {
                GeographicBoundingBox::new(bounds.west, bounds.south, bounds.east, bounds.north)
            })
            .transpose()?;
        domains.push(ObjectDomain {
            scope: Some(usage.scope.to_string()),
            domain_of_validity: Some(Extent {
                description: Some(extent.description.to_string()),
                geographic_bounding_box: bounding_box,
                vertical_extent: None,
                temporal_extent: None,
            }),
        });
    }
    Ok(domains)
}

pub fn create_coordinate_reference_system(code: u32) -> Result<Crs, Error> {
    let definition = registry::crs_definition(code).ok_or_else(|| not_found("CRS", code))?;
    let mut usages = definition.usages.clone();
    if code == WGS84_CRS {
        for usage in &mut usages {
            usage.extent_code = ExtentCode::Epsg(WGS84_PINNED_EXTENT);
        }
    }
    let metadata = registry::metadata(code).ok_or_else(|| not_found("CRS", code))?;
    let name = metadata.name.to_string();
    let identifiers = epsg_identifiers(code);
    let remarks = definition.remarks.unwrap_or_default().to_string();
    let domains = usage_domains(&usages)?;
    let unsupported =
        |reason: &str| cannot_build("CRS", format!("EPSG:{code}"), reason.to_string());
    let coordinate_system_code = match definition.kind {
        CrsDefinitionKind::Compound {
            horizontal_crs_code,
            vertical_crs_code,
        } => {
            // proj's createCompoundCRS
            let horizontal = create_coordinate_reference_system(horizontal_crs_code)?;
            let vertical = create_coordinate_reference_system(vertical_crs_code)?;
            if !matches!(vertical, Crs::Vertical(_)) {
                return Err(unsupported("its vertical component is not a vertical CRS"));
            }
            let components = vec![horizontal, vertical];
            CompoundCrs::check_components(&components)?;
            return Ok(Crs::Compound(CompoundCrs {
                name,
                identifiers,
                remarks,
                domains,
                components,
            }));
        }
        CrsDefinitionKind::Geodetic {
            coordinate_system_code,
            ..
        }
        | CrsDefinitionKind::Projected {
            coordinate_system_code,
            ..
        }
        | CrsDefinitionKind::Vertical {
            coordinate_system_code,
            ..
        }
        | CrsDefinitionKind::Engineering {
            coordinate_system_code,
            ..
        } => coordinate_system_code,
    };
    let coordinate_system = create_coordinate_system(coordinate_system_code)?;
    match (definition.kind, coordinate_system) {
        (
            CrsDefinitionKind::Geodetic {
                geodetic_type: GeodeticCrsType::Geographic2D | GeodeticCrsType::Geographic3D,
                datum_code,
                ..
            },
            CoordinateSystem::Ellipsoidal(coordinate_system),
        ) => Ok(Crs::Geographic(GeographicCrs {
            name,
            identifiers,
            remarks,
            domains,
            deprecated: metadata.deprecated,
            datum: create_geodetic_datum_or_ensemble(datum_code)?,
            coordinate_system,
            coordinate_system_is_implicit: false,
            wkt1_compound_form: None,
        })),
        (
            CrsDefinitionKind::Geodetic {
                geodetic_type: GeodeticCrsType::Geocentric,
                datum_code,
                ..
            },
            CoordinateSystem::Cartesian(coordinate_system),
        ) => Ok(Crs::Geodetic(GeodeticCrs {
            name,
            identifiers,
            remarks,
            domains,
            deprecated: metadata.deprecated,
            datum: create_geodetic_datum_or_ensemble(datum_code)?,
            coordinate_system: GeodeticCs::Cartesian(coordinate_system),
        })),
        (
            CrsDefinitionKind::Projected {
                base_crs_code,
                conversion_code,
                ..
            },
            CoordinateSystem::Cartesian(coordinate_system),
        ) => {
            let base_crs =
                GeodeticBaseCrs::from_crs(create_coordinate_reference_system(base_crs_code)?)
                    .ok_or_else(|| unsupported("its base CRS is not geodetic"))?;
            Ok(Crs::Projected(ProjectedCrs {
                name,
                identifiers,
                remarks,
                domains,
                deprecated: metadata.deprecated,
                base_crs: Box::new(base_crs),
                conversion: create_conversion(conversion_code)?,
                coordinate_system,
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            }))
        }
        (
            CrsDefinitionKind::Vertical { datum_code, .. },
            CoordinateSystem::Vertical(coordinate_system),
        ) => {
            // proj's createVerticalCRS
            Ok(Crs::Vertical(VerticalCrs {
                name,
                identifiers,
                remarks,
                domains,
                datum: create_vertical_datum_or_ensemble(datum_code)?,
                coordinate_system,
                geoid_models: Vec::new(),
            }))
        }
        (CrsDefinitionKind::Engineering { datum_code, .. }, coordinate_system) => {
            // proj's createEngineeringCRS, which takes a coordinate system of any type
            Ok(Crs::Engineering(EngineeringCrs {
                name,
                identifiers,
                remarks,
                domains,
                datum: create_engineering_datum(datum_code)?,
                coordinate_system,
            }))
        }
        _ => Err(unsupported(
            "its CRS type and coordinate system type do not match",
        )),
    }
}

fn create_proj_compound_crs(code: &str) -> Result<Crs, Error> {
    // factory.cpp AuthorityFactory::createCompoundCRS for the PROJ authority
    let definition = registry::proj_compound_crs(code)
        .ok_or_else(|| not_found("compound CRS", format!("PROJ:{code}")))?;
    let horizontal = create_coordinate_reference_system(definition.horizontal_crs_code)?;
    let vertical = create_coordinate_reference_system(definition.vertical_crs_code)?;
    if !matches!(vertical, Crs::Vertical(_)) {
        return Err(cannot_build(
            "CRS",
            format!("PROJ:{code}"),
            "its vertical component is not a vertical CRS".to_string(),
        ));
    }
    let components = vec![horizontal, vertical];
    CompoundCrs::check_components(&components)?;
    Ok(Crs::Compound(CompoundCrs {
        name: definition.name.to_string(),
        identifiers: vec![Identifier::new("PROJ", code)],
        remarks: String::new(),
        domains: usage_domains(&definition.usages)?,
        components,
    }))
}

fn create_nkg_geodetic_crs(code: &str) -> Result<Crs, Error> {
    // factory.cpp AuthorityFactory::createGeodeticCRS and createGeodeticDatum for the NKG authority
    let definition =
        registry::nkg_geodetic_crs(code).ok_or_else(|| Error::NoSuchAuthorityCode {
            kind: "CRS",
            code: format!("NKG:{code}"),
        })?;
    let datum = &definition.datum;
    let datum = GeodeticDatum::ReferenceFrame(Arc::new(GeodeticReferenceFrame {
        name: datum.name.to_string(),
        identifiers: vec![Identifier::new("NKG", datum.code)],
        remarks: String::new(),
        domains: usage_domains(&datum.usages)?,
        anchor: None,
        anchor_epoch: datum.anchor_epoch,
        ellipsoid: create_ellipsoid(datum.ellipsoid_code)?,
        prime_meridian: create_prime_meridian(datum.prime_meridian_code)?,
        dynamic: datum
            .frame_reference_epoch
            .map(|frame_reference_epoch| DynamicFrame {
                frame_reference_epoch,
                deformation_model_name: None,
            }),
    }));
    let name = definition.name.to_string();
    let identifiers = vec![Identifier::new("NKG", code)];
    let remarks = definition.remarks.unwrap_or_default().to_string();
    let domains = usage_domains(&definition.usages)?;
    match (
        definition.geodetic_type,
        create_coordinate_system(definition.coordinate_system_code)?,
    ) {
        (
            GeodeticCrsType::Geographic2D | GeodeticCrsType::Geographic3D,
            CoordinateSystem::Ellipsoidal(coordinate_system),
        ) => Ok(Crs::Geographic(GeographicCrs {
            name,
            identifiers,
            remarks,
            domains,
            deprecated: false,
            datum,
            coordinate_system,
            coordinate_system_is_implicit: false,
            wkt1_compound_form: None,
        })),
        (GeodeticCrsType::Geocentric, CoordinateSystem::Cartesian(coordinate_system)) => {
            Ok(Crs::Geodetic(GeodeticCrs {
                name,
                identifiers,
                remarks,
                domains,
                deprecated: false,
                datum,
                coordinate_system: GeodeticCs::Cartesian(coordinate_system),
            }))
        }
        _ => Err(cannot_build(
            "CRS",
            format!("NKG:{code}"),
            "its CRS type and coordinate system type do not match".to_string(),
        )),
    }
}

fn ogc_temporal_crs(code: &str) -> Option<Crs> {
    // factory.cpp AuthorityFactory::createCoordinateReferenceSystem builds these three without proj.db, and gives the day no length
    let day = || UnitOfMeasure {
        name: "day".to_string(),
        unit_type: UnitType::Time,
        conversion_to_si: 0.0,
        ..UnitOfMeasure::none()
    };
    let (name, datum_name, temporal_origin, unit) = match code {
        "AnsiDate" => (
            "Ansi Date",
            "Epoch time for the ANSI date (1-Jan-1601, 00h00 UTC) as day 1.",
            "1600-12-31T00:00:00Z",
            day(),
        ),
        "JulianDate" => (
            "Julian Date",
            "The beginning of the Julian period.",
            "-4714-11-24T12:00:00Z",
            day(),
        ),
        "UnixTime" => (
            "Unix Time",
            "Unix epoch",
            "1970-01-01T00:00:00Z",
            UnitOfMeasure::second(),
        ),
        _ => return None,
    };
    Some(Crs::Temporal(TemporalCrs {
        name: name.to_string(),
        identifiers: vec![Identifier::new("OGC", code)],
        remarks: String::new(),
        domains: Vec::new(),
        datum: TemporalDatum {
            name: datum_name.to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            calendar: PROLEPTIC_GREGORIAN_CALENDAR.to_string(),
            temporal_origin: Some(temporal_origin.to_string()),
        },
        coordinate_system: TemporalCs {
            identifiers: Vec::new(),
            axes: vec![CoordinateSystemAxis {
                name: "Time".to_string(),
                identifiers: Vec::new(),
                abbreviation: "T".to_string(),
                direction: AxisDirection::Future,
                unit,
                minimum_value: None,
                maximum_value: None,
                range_meaning: None,
                meridian: None,
            }],
            temporal_type: TemporalCsType::Count,
        },
    }))
}

fn create_authority_crs(code: AuthorityCode<'_>) -> Result<Crs, Error> {
    if code.authority == Authority::Ogc {
        if let Some(crs) = ogc_temporal_crs(code.code) {
            return Ok(crs);
        }
        if code.code == "84" {
            return create_authority_crs(AuthorityCode {
                code: "CRS84",
                ..code
            });
        }
    }
    // factory.cpp createGeodeticCRS, createProjectedCRS, createVerticalCRS and createCompoundCRS for the ESRI, IGNF, IAU_2015 and OGC authorities
    let record = registry::authority_crs(code).ok_or_else(|| authority_not_found("CRS", code))?;
    let name = record.name.to_string();
    let identifiers = vec![Identifier::new(code.authority.name(), code.code)];
    let domains = usage_domains(&record.usages)?;
    let unsupported = |reason: &str| cannot_build("CRS", code, reason.to_string());
    match record.kind {
        AuthorityCrsKind::Geodetic {
            geodetic_type,
            datum_code,
            coordinate_system_code,
        } => {
            let remarks = record.remarks.unwrap_or_default().to_string();
            let datum = create_geodetic_datum_or_ensemble_of(datum_code)?;
            let coordinate_system = match (
                geodetic_type,
                create_coordinate_system_of(coordinate_system_code)?,
            ) {
                (
                    GeodeticCrsType::Geographic2D | GeodeticCrsType::Geographic3D,
                    CoordinateSystem::Ellipsoidal(coordinate_system),
                ) => {
                    return Ok(Crs::Geographic(GeographicCrs {
                        name,
                        identifiers,
                        remarks,
                        domains,
                        deprecated: record.deprecated,
                        datum,
                        coordinate_system,
                        coordinate_system_is_implicit: false,
                        wkt1_compound_form: None,
                    }));
                }
                (GeodeticCrsType::Geocentric, CoordinateSystem::Cartesian(coordinate_system)) => {
                    GeodeticCs::Cartesian(coordinate_system)
                }
                (GeodeticCrsType::Other, CoordinateSystem::Spherical(coordinate_system)) => {
                    GeodeticCs::Spherical(coordinate_system)
                }
                _ => {
                    return Err(unsupported(
                        "its CRS type and coordinate system type do not match",
                    ));
                }
            };
            Ok(Crs::Geodetic(GeodeticCrs {
                name,
                identifiers,
                remarks,
                domains,
                deprecated: record.deprecated,
                datum,
                coordinate_system,
            }))
        }
        AuthorityCrsKind::Projected {
            base_crs_code,
            conversion_code,
            coordinate_system_code,
        } => {
            let CoordinateSystem::Cartesian(coordinate_system) =
                create_coordinate_system_of(coordinate_system_code)?
            else {
                return Err(unsupported("its coordinate system is not Cartesian"));
            };
            let base_crs =
                GeodeticBaseCrs::from_crs(create_coordinate_reference_system_of(base_crs_code)?)
                    .ok_or_else(|| unsupported("its base CRS is not geodetic"))?;
            let mut conversion = create_conversion_of(conversion_code)?;
            // factory.cpp createProjectedCRS names an unnamed conversion, as every ESRI one is, after the CRS
            if conversion.name == "unnamed" {
                conversion.name = name.clone();
            }
            Ok(Crs::Projected(ProjectedCrs {
                name,
                identifiers,
                remarks: String::new(),
                domains,
                deprecated: record.deprecated,
                base_crs: Box::new(base_crs),
                conversion,
                coordinate_system,
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            }))
        }
        AuthorityCrsKind::ProjectedWkt { text, .. } => {
            // factory.cpp createProjectedCRS keeps the base CRS, conversion and coordinate system that text_definition parses to
            let Crs::Projected(parsed) = Crs::from_wkt(text)? else {
                return Err(unsupported(
                    "text_definition does not define a ProjectedCRS",
                ));
            };
            let conversion = if parsed.conversion.name == "unnamed" {
                Conversion {
                    name: name.clone(),
                    identifiers: Vec::new(),
                    ..parsed.conversion
                }
            } else {
                parsed.conversion
            };
            Ok(Crs::Projected(ProjectedCrs {
                name,
                identifiers,
                remarks: String::new(),
                domains,
                deprecated: record.deprecated,
                base_crs: parsed.base_crs,
                conversion,
                coordinate_system: parsed.coordinate_system,
                coordinate_system_is_implicit: parsed.coordinate_system_is_implicit,
                wkt1_compound_form: None,
            }))
        }
        AuthorityCrsKind::Vertical {
            datum_code,
            coordinate_system_code,
        } => {
            let CoordinateSystem::Vertical(coordinate_system) =
                create_coordinate_system_of(coordinate_system_code)?
            else {
                return Err(unsupported("its coordinate system is not vertical"));
            };
            Ok(Crs::Vertical(VerticalCrs {
                name,
                identifiers,
                remarks: String::new(),
                domains,
                datum: create_vertical_datum_or_ensemble_of(datum_code)?,
                coordinate_system,
                geoid_models: Vec::new(),
            }))
        }
        AuthorityCrsKind::Compound {
            horizontal_crs_code,
            vertical_crs_code,
        } => {
            let horizontal = create_coordinate_reference_system_of(horizontal_crs_code)?;
            let vertical = create_coordinate_reference_system_of(vertical_crs_code)?;
            if !matches!(vertical, Crs::Vertical(_)) {
                return Err(unsupported("its vertical component is not a vertical CRS"));
            }
            let components = vec![horizontal, vertical];
            CompoundCrs::check_components(&components)?;
            Ok(Crs::Compound(CompoundCrs {
                name,
                identifiers,
                remarks: String::new(),
                domains,
                components,
            }))
        }
    }
}

pub fn create_coordinate_reference_system_of(code: CrsCode<'_>) -> Result<Crs, Error> {
    match code {
        CrsCode::Epsg(code) => create_coordinate_reference_system(code),
        CrsCode::Proj(code) => create_proj_compound_crs(code),
        CrsCode::Nkg(code) => create_nkg_geodetic_crs(code),
        CrsCode::Authority(code) => create_authority_crs(code),
    }
}

pub fn shared_coordinate_reference_system_of(code: CrsCode<'static>) -> Result<Arc<Crs>, Error> {
    // proj's DatabaseContext keeps each CRS it builds by code, getCRSFromCache
    static BUILT: Mutex<BTreeMap<CrsCode<'static>, Arc<Crs>>> = Mutex::new(BTreeMap::new());
    if let Some(crs) = BUILT.lock().unwrap().get(&code) {
        return Ok(Arc::clone(crs));
    }
    let crs = Arc::new(create_coordinate_reference_system_of(code)?);
    Ok(Arc::clone(BUILT.lock().unwrap().entry(code).or_insert(crs)))
}

fn parameter_value(
    code: u32,
    name: &str,
    value: f64,
    unit_code: u32,
) -> Result<OperationParameterValue, Error> {
    Ok(OperationParameterValue {
        parameter: OperationParameter {
            name: name.to_string(),
            identifiers: epsg_identifiers(code),
        },
        value: ParameterValue::Measure(measure_in_unit(value, unit_code)?),
    })
}

fn record_parameter_values(
    parameters: &[registry::ParameterValue<'_>],
) -> Result<Vec<OperationParameterValue>, Error> {
    parameters
        .iter()
        .map(|parameter| {
            parameter_value(
                parameter.code,
                parameter.name,
                parameter.value,
                parameter.unit_code,
            )
        })
        .collect()
}

fn epsg_method(method: &registry::OperationMethod<'_>) -> OperationMethod {
    OperationMethod {
        name: method.name.to_string(),
        approximate_transverse_mercator: false,
        identifiers: epsg_identifiers(method.code),
    }
}

pub fn create_conversion(code: u32) -> Result<Conversion, Error> {
    let record = registry::conversion(code).ok_or_else(|| not_found("conversion", code))?;
    Ok(Conversion {
        name: record.name.to_string(),
        interpolation_crs: None,
        identifiers: epsg_identifiers(code),
        method: epsg_method(&record.method),
        parameter_values: record_parameter_values(&record.parameters)?,
    })
}

fn create_conversion_of(code: ObjectCode<'_>) -> Result<Conversion, Error> {
    let ObjectCode::Epsg(epsg_code) = code else {
        let record = registry::authority_conversion(code)
            .ok_or_else(|| authority_not_found("conversion", code))?;
        return Ok(Conversion {
            name: record.name.to_string(),
            interpolation_crs: None,
            identifiers: object_identifiers(code),
            method: OperationMethod {
                name: record.method.name.to_string(),
                approximate_transverse_mercator: false,
                identifiers: object_identifiers(record.method.code),
            },
            parameter_values: record_parameter_values(&record.parameters)?,
        });
    };
    create_conversion(epsg_code)
}

fn sqlite_real_text(value: f64) -> String {
    // sqlite gives a REAL column as its shortest round-trip digits, with ".0" on a whole number
    let magnitude = value.abs();
    if value == 0.0 || (1e-4..1e15).contains(&magnitude) {
        return format!("{value:?}");
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("LowerExp output has an exponent");
    let exponent: i32 = exponent.parse().expect("LowerExp exponent is an integer");
    let point = if mantissa.contains('.') { "" } else { ".0" };
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}{point}e{sign}{:02}", exponent.abs())
}

// proj.db marks an unknown accuracy as 999
const UNKNOWN_ACCURACY: f64 = 999.0;

fn record_accuracies(accuracy: Option<f64>) -> Vec<String> {
    accuracy
        .filter(|accuracy| *accuracy != UNKNOWN_ACCURACY)
        .map(sqlite_real_text)
        .into_iter()
        .collect()
}

fn operation_identifiers(code: OperationCode<'_>) -> Vec<Identifier> {
    vec![Identifier::new(code.authority(), &code.code_text())]
}

struct OperationCommon {
    name: String,
    identifiers: Vec<Identifier>,
    remarks: String,
    domains: Vec<ObjectDomain>,
    source_crs: Arc<Crs>,
    target_crs: Arc<Crs>,
    accuracies: Vec<String>,
}

fn operation_common(record: &OperationRecord<'static>) -> Result<OperationCommon, Error> {
    Ok(OperationCommon {
        name: record.name.to_string(),
        identifiers: operation_identifiers(record.code),
        remarks: record.remarks.unwrap_or_default().to_string(),
        domains: usage_domains(&record.usages)?,
        source_crs: shared_coordinate_reference_system_of(record.source_crs_code)?,
        target_crs: shared_coordinate_reference_system_of(record.target_crs_code)?,
        accuracies: record_accuracies(record.accuracy),
    })
}

fn build_transformation(
    common: OperationCommon,
    interpolation_crs: Option<Arc<Crs>>,
    method: OperationMethod,
    parameter_values: Vec<OperationParameterValue>,
) -> Transformation {
    Transformation {
        name: common.name,
        identifiers: common.identifiers,
        remarks: common.remarks,
        domains: common.domains,
        source_crs: common.source_crs,
        target_crs: common.target_crs,
        interpolation_crs,
        method,
        parameter_values,
        accuracies: common.accuracies,
        is_inverse_transformation: false,
        operation_version: None,
    }
}

fn helmert_transformation(
    record: &OperationRecord<'static>,
    helmert: &HelmertParameters<'_>,
) -> Result<Transformation, Error> {
    let cannot = |reason: &str| cannot_build("transformation", record.code, reason.to_string());
    let measure = |code: i32,
                   value: f64,
                   unit_code: u32|
     -> Result<OperationParameterValue, Error> {
        Ok(OperationParameterValue {
            parameter: epsg_parameter(code),
            value: ParameterValue::Measure(Measure::new(value, create_unit_of_measure(unit_code)?)),
        })
    };
    let vector = |codes: [i32; 3], values: &registry::MeasuredVector| {
        codes
            .iter()
            .zip(values.values)
            .map(|(code, value)| measure(*code, value, values.unit_code))
            .collect::<Result<Vec<_>, Error>>()
    };
    let mut parameter_values = vector(
        [
            PARAMETER_X_AXIS_TRANSLATION,
            PARAMETER_Y_AXIS_TRANSLATION,
            PARAMETER_Z_AXIS_TRANSLATION,
        ],
        &helmert.translation,
    )?;
    if let Some(rotation) = &helmert.rotation {
        parameter_values.extend(vector(
            [
                PARAMETER_X_AXIS_ROTATION,
                PARAMETER_Y_AXIS_ROTATION,
                PARAMETER_Z_AXIS_ROTATION,
            ],
            rotation,
        )?);
        let scale_difference = helmert
            .scale_difference
            .ok_or_else(|| cannot("it has rotations and no scale difference"))?;
        parameter_values.push(measure(
            PARAMETER_SCALE_DIFFERENCE,
            scale_difference.value,
            scale_difference.unit_code,
        )?);
    }
    if let Some(rate_translation) = &helmert.rate_translation {
        let (Some(rate_rotation), Some(rate_scale_difference), Some(epoch)) = (
            &helmert.rate_rotation,
            helmert.rate_scale_difference,
            helmert.epoch,
        ) else {
            return Err(cannot(
                "it has translation rates without rotation and scale rates and an epoch",
            ));
        };
        parameter_values.extend(vector(
            [
                PARAMETER_RATE_X_AXIS_TRANSLATION,
                PARAMETER_RATE_Y_AXIS_TRANSLATION,
                PARAMETER_RATE_Z_AXIS_TRANSLATION,
            ],
            rate_translation,
        )?);
        parameter_values.extend(vector(
            [
                PARAMETER_RATE_X_AXIS_ROTATION,
                PARAMETER_RATE_Y_AXIS_ROTATION,
                PARAMETER_RATE_Z_AXIS_ROTATION,
            ],
            rate_rotation,
        )?);
        parameter_values.push(measure(
            PARAMETER_RATE_SCALE_DIFFERENCE,
            rate_scale_difference.value,
            rate_scale_difference.unit_code,
        )?);
        parameter_values.push(measure(
            PARAMETER_REFERENCE_EPOCH,
            epoch.value,
            epoch.unit_code,
        )?);
    } else if let Some(epoch) = helmert.epoch {
        parameter_values.push(measure(
            PARAMETER_TRANSFORMATION_REFERENCE_EPOCH,
            epoch.value,
            epoch.unit_code,
        )?);
    } else if let Some(pivot) = &helmert.pivot {
        parameter_values.extend(vector(
            [
                PARAMETER_ORDINATE_1_EVAL_POINT,
                PARAMETER_ORDINATE_2_EVAL_POINT,
                PARAMETER_ORDINATE_3_EVAL_POINT,
            ],
            pivot,
        )?);
    }
    Ok(build_transformation(
        operation_common(record)?,
        None,
        epsg_method(&helmert.method),
        parameter_values,
    ))
}

fn grid_parameter_values(
    parameters: &TransformationParameters<'_>,
) -> Vec<OperationParameterValue> {
    parameters
        .grids
        .iter()
        .map(|grid| OperationParameterValue {
            parameter: OperationParameter {
                name: grid.parameter_name.to_string(),
                identifiers: epsg_identifiers(grid.parameter_code),
            },
            value: ParameterValue::Filename(grid.file_name.to_string()),
        })
        .collect()
}

fn create_interpolation_crs(
    parameters: &TransformationParameters<'_>,
) -> Result<Option<Arc<Crs>>, Error> {
    parameters
        .interpolation_crs_code
        .map(|code| shared_coordinate_reference_system_of(CrsCode::Epsg(code)))
        .transpose()
}

fn grid_transformation(
    record: &OperationRecord<'static>,
    parameters: &TransformationParameters<'_>,
    grid_names: GridNames,
) -> Result<KnownInverse<CoordinateOperation>, Error> {
    let mut parameter_values = grid_parameter_values(parameters);
    parameter_values.extend(record_parameter_values(&parameters.parameters)?);
    let method = epsg_method(&parameters.method);
    let interpolation_crs = create_interpolation_crs(parameters)?;
    let common = operation_common(record)?;
    // proj tells a point motion operation by its method name
    if parameters.method.name.starts_with("Point motion") {
        if !common
            .source_crs
            .is_equivalent_to(&common.target_crs, Criterion::Strict)
        {
            return Err(cannot_build(
                "point motion operation",
                record.code,
                "source_crs and target_crs should be the same for a PointMotionOperation"
                    .to_string(),
            ));
        }
        let operation = PointMotionOperation {
            name: common.name,
            identifiers: common.identifiers,
            remarks: common.remarks,
            domains: common.domains,
            crs: common.source_crs,
            method,
            parameter_values,
            accuracies: common.accuracies,
            coordinate_epochs: None,
        };
        let operation = match grid_names {
            GridNames::ProjAlternatives => substitute_point_motion_grid_names(operation),
            GridNames::Official => operation,
        };
        return Ok(KnownInverse::alone(CoordinateOperation::PointMotion(
            operation,
        )));
    }
    let transformation = build_transformation(common, interpolation_crs, method, parameter_values);
    Ok(with_grid_names(transformation, grid_names)?.map(CoordinateOperation::Transformation))
}

fn with_grid_names(
    transformation: Transformation,
    grid_names: GridNames,
) -> Result<KnownInverse<Transformation>, Error> {
    match grid_names {
        GridNames::ProjAlternatives => substitute_proj_alternative_grid_names(transformation),
        GridNames::Official => Ok(KnownInverse::alone(transformation)),
    }
}

// methods proj turns into a Conversion even when proj.db files them as transformations
const CONVERSION_METHODS_FILED_AS_TRANSFORMATIONS: [i32; 5] = [
    METHOD_AXIS_ORDER_REVERSAL_2D,
    METHOD_AXIS_ORDER_REVERSAL_3D,
    METHOD_CHANGE_VERTICAL_UNIT,
    METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR,
    METHOD_HEIGHT_DEPTH_REVERSAL,
];

fn conversion_filed_as_transformation(
    record: &OperationRecord<'static>,
    parameters: &TransformationParameters<'_>,
) -> Result<CoordinateOperation, Error> {
    // factory.cpp createCoordinateOperation, whose Conversion keeps the usages that projicio's Conversion has no field for
    let common = operation_common(record)?;
    let mut parameter_values = record_parameter_values(&parameters.parameters)?;
    parameter_values.extend(grid_parameter_values(parameters));
    Ok(CoordinateOperation::Conversion {
        conversion: Conversion {
            name: common.name,
            interpolation_crs: None,
            identifiers: common.identifiers,
            method: epsg_method(&parameters.method),
            parameter_values,
        },
        source_crs: common.source_crs,
        target_crs: common.target_crs,
    })
}

fn other_transformation(
    record: &OperationRecord<'static>,
    parameters: &TransformationParameters<'_>,
    grid_names: GridNames,
) -> Result<KnownInverse<Transformation>, Error> {
    let mut parameter_values = record_parameter_values(&parameters.parameters)?;
    parameter_values.extend(grid_parameter_values(parameters));
    let transformation = build_transformation(
        operation_common(record)?,
        create_interpolation_crs(parameters)?,
        epsg_method(&parameters.method),
        parameter_values,
    );
    with_grid_names(transformation, grid_names)
}

struct KnownInverse<T> {
    operation: T,
    // proj's InverseTransformation keeps the transformation it inverts
    inverse: Option<Box<T>>,
}

impl<T> KnownInverse<T> {
    fn alone(operation: T) -> Self {
        Self {
            operation,
            inverse: None,
        }
    }

    fn map<U>(self, convert: impl Fn(T) -> U) -> KnownInverse<U> {
        KnownInverse {
            operation: convert(self.operation),
            inverse: self.inverse.map(|inverse| Box::new(convert(*inverse))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GridNames {
    // factory.cpp createCoordinateOperation with usePROJAlternativeGridNames names proj-data's copy of each grid
    ProjAlternatives,
    Official,
}

fn create_operation_with_known_inverse(
    code: OperationCode<'_>,
    grid_names: GridNames,
) -> Result<KnownInverse<CoordinateOperation>, Error> {
    let record = registry::operation_in_either_section(code)
        .or_else(|| registry::deprecated_operation(code))
        .ok_or_else(|| Error::NoSuchAuthorityCode {
            kind: "coordinate operation",
            code: code.to_string(),
        })?;
    match &record.kind {
        OperationKind::HelmertTransformation(helmert) => Ok(KnownInverse::alone(
            CoordinateOperation::Transformation(helmert_transformation(record, helmert)?),
        )),
        OperationKind::GridTransformation(parameters) => {
            grid_transformation(record, parameters, grid_names)
        }
        OperationKind::OtherTransformation(parameters)
            if CONVERSION_METHODS_FILED_AS_TRANSFORMATIONS
                .contains(&(parameters.method.code as i32)) =>
        {
            Ok(KnownInverse::alone(conversion_filed_as_transformation(
                record, parameters,
            )?))
        }
        OperationKind::OtherTransformation(parameters) => {
            Ok(other_transformation(record, parameters, grid_names)?
                .map(CoordinateOperation::Transformation))
        }
        OperationKind::ConcatenatedOperation(steps) => Ok(KnownInverse::alone(
            CoordinateOperation::Concatenated(concatenated_operation(record, steps, grid_names)?),
        )),
        OperationKind::ProjStringTransformation(proj_string) => {
            let common = operation_common(record)?;
            // factory.cpp createCoordinateOperation builds the PROJString method through SingleOperation::createPROJBased, which throws for a string it cannot parse
            parse_pipeline(proj_string)?;
            Ok(KnownInverse::alone(CoordinateOperation::ProjString(
                ProjStringOperation {
                    name: common.name,
                    identifiers: common.identifiers,
                    remarks: common.remarks,
                    domains: common.domains,
                    source_crs: common.source_crs,
                    target_crs: common.target_crs,
                    proj_string: proj_string.to_string(),
                    accuracies: common.accuracies,
                },
            )))
        }
    }
}

pub fn create_coordinate_operation(code: OperationCode<'_>) -> Result<CoordinateOperation, Error> {
    Ok(create_operation_with_known_inverse(code, GridNames::ProjAlternatives)?.operation)
}

pub(in crate::iso19111) struct OgcUrnPart<'a> {
    object_type: &'a str,
    authority: &'a str,
    code: &'a str,
}

pub(in crate::iso19111) fn ogc_urn_part<'a>(tokens: &[&'a str]) -> Option<OgcUrnPart<'a>> {
    // io.cpp createFromUserInput, whose createFromURNPart tries the authority without its version first, and proj.db has no versioned authority
    let (object_type, authority, code) = match tokens {
        [first, _, _, object_type, authority, _, code] if first.eq_ignore_ascii_case("urn") => {
            // createFromUserInput reads the object type CRS as crs in this form only
            let object_type = if *object_type == "CRS" {
                "crs"
            } else {
                *object_type
            };
            (object_type, *authority, *code)
        }
        ["urn", _, object_type, authority, _, code] if *object_type != "def" => {
            (*object_type, *authority, *code)
        }
        ["urn", _, "def", object_type, authority, code] => (*object_type, *authority, *code),
        _ => return None,
    };
    Some(OgcUrnPart {
        object_type,
        authority,
        code,
    })
}

pub(in crate::iso19111) fn wrong_syntax_error(text: &str, reason: String) -> Error {
    // c_api.cpp proj_create sets this error code for the ParsingException createFromUserInput throws
    Error::Proj {
        code: ProjErrorCode::InvalidOpWrongSyntax,
        reason: format!("{text}: {reason}"),
    }
}

fn combined_urn_objects<'a, T>(
    urn: &'a str,
    object_type: &str,
    create: impl Fn(&'a str, &'a str) -> Result<T, Error>,
) -> Result<Vec<T>, Error> {
    // io.cpp createFromUserInput reads each part after the first comma as type:authority:version:code, OGC 07-092r2 7.5.2 and 7.5.3
    urn.split(',')
        .skip(1)
        .map(|part| {
            let tokens: Vec<&'a str> = part.split(':').collect();
            let [part_type, authority, _, code] = tokens.as_slice() else {
                return Err(wrong_syntax_error(
                    urn,
                    format!("invalid {object_type} component: {part}"),
                ));
            };
            if *part_type != object_type {
                return Err(wrong_syntax_error(
                    urn,
                    format!("unexpected object type: {part_type}"),
                ));
            }
            create(authority, code)
        })
        .collect()
}

fn canonical_authority_name(authority: &str) -> &str {
    // factory.cpp AuthorityFactory::create takes these three in any case, and every other authority as it is
    ["EPSG", "ESRI", "PROJ"]
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(authority))
        .unwrap_or(authority)
}

fn operation_code<'a>(authority: &str, code: &'a str) -> Result<OperationCode<'a>, Error> {
    let not_found = || Error::NoSuchAuthorityCode {
        kind: "coordinate operation",
        code: format!("{authority}:{code}"),
    };
    match canonical_authority_name(authority) {
        "EPSG" => code
            .parse()
            .map(OperationCode::Epsg)
            .map_err(|_| not_found()),
        "PROJ" => Ok(OperationCode::Proj(code)),
        "NKG" => Ok(OperationCode::Nkg(code)),
        other => Ok(OperationCode::Authority(AuthorityCode {
            authority: Authority::from_name(other).ok_or_else(not_found)?,
            code,
        })),
    }
}

pub(crate) fn crs_code<'a>(authority: &str, code: &'a str) -> Result<CrsCode<'a>, Error> {
    let not_found = || Error::NoSuchAuthorityCode {
        kind: "CRS",
        code: format!("{authority}:{code}"),
    };
    match canonical_authority_name(authority) {
        "EPSG" => code.parse().map(CrsCode::Epsg).map_err(|_| not_found()),
        "PROJ" => Ok(CrsCode::Proj(code)),
        "NKG" => Ok(CrsCode::Nkg(code)),
        other => Ok(CrsCode::Authority(AuthorityCode {
            authority: Authority::from_name(other).ok_or_else(not_found)?,
            code,
        })),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum OperationOrConversion {
    Operation(CoordinateOperation),
    // proj's Conversion with no source or target CRS
    Conversion(Conversion),
}

pub(crate) fn operation_or_conversion(
    authority: &str,
    code: &str,
    grid_names: GridNames,
) -> Result<OperationOrConversion, Error> {
    match create_operation_with_known_inverse(operation_code(authority, code)?, grid_names) {
        Ok(built) => Ok(OperationOrConversion::Operation(built.operation)),
        // factory.cpp createCoordinateOperation builds the code of a conversion as a conversion with no CRS
        Err(not_found @ Error::NoSuchAuthorityCode { .. }) => {
            let conversion_code = object_code("coordinate operation", authority, code)?;
            let is_conversion = match conversion_code {
                ObjectCode::Epsg(code) => registry::conversion(code).is_some(),
                other => registry::authority_conversion(other).is_some(),
            };
            if !is_conversion {
                return Err(not_found);
            }
            Ok(OperationOrConversion::Conversion(create_conversion_of(
                conversion_code,
            )?))
        }
        Err(error) => Err(error),
    }
}

fn concatenated_operation_from_combined_urn(urn: &str) -> Result<OperationOrConversion, Error> {
    // io.cpp createFromUserInput builds each part with createCoordinateOperation(code, false), which keeps the EPSG grid file names, then ConcatenatedOperation::createComputeMetadata with checkExtent
    let invalid_operation =
        |reason: &str| cannot_build("concatenated operation", urn, reason.to_string());
    let mut components = combined_urn_objects(urn, "coordinateOperation", |authority, code| {
        operation_or_conversion(authority, code, GridNames::Official)
    })?;
    // ConcatenatedOperation::createComputeMetadata gives back a lone part as it is
    if components.len() == 1 {
        return Ok(components.remove(0));
    }
    let operations = components
        .into_iter()
        .map(|component| match component {
            OperationOrConversion::Operation(operation) => Ok(CandidateOperation::new(operation)),
            OperationOrConversion::Conversion(_) => Err(invalid_operation(
                "At least one of the operation lacks a source and/or target CRS",
            )),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let Some(concatenated) = concatenate(operations, true)? else {
        return Err(invalid_operation(
            "empty intersection of area of validity of concatenated operations",
        ));
    };
    let operation = concatenated.operation;
    // ConcatenatedOperation::create
    if let CoordinateOperation::Concatenated(concatenated) = &operation {
        let chained = concatenated
            .steps
            .windows(2)
            .all(|pair| crs_more_or_less_equivalent(pair[1].source_crs(), pair[0].target_crs()));
        if !chained {
            return Err(invalid_operation(
                "Inconsistent chaining of CRS in operations",
            ));
        }
    }
    Ok(OperationOrConversion::Operation(operation))
}

pub fn create_coordinate_operation_from_urn(text: &str) -> Result<OperationOrConversion, Error> {
    // io.cpp createFromUserInput and createFromURNPart for the URN of a coordinate operation
    let urn = text.trim_start_matches([' ', '\t', '\r', '\n']);
    if urn.starts_with("urn:ogc:def:coordinateOperation,") {
        return concatenated_operation_from_combined_urn(urn);
    }
    let invalid = |reason: String| cannot_build("coordinate operation", urn, reason);
    let Some(part) = ogc_urn_part(&urn.split(':').collect::<Vec<_>>()) else {
        return Err(invalid("it is not an OGC URN".to_string()));
    };
    if part.object_type != "coordinateOperation" {
        return Err(invalid(format!(
            "a {} URN names no coordinate operation",
            part.object_type
        )));
    }
    operation_or_conversion(part.authority, part.code, GridNames::ProjAlternatives)
}

pub(crate) fn object_code<'a>(
    kind: &'static str,
    authority: &str,
    code: &'a str,
) -> Result<ObjectCode<'a>, Error> {
    let not_found = || Error::NoSuchAuthorityCode {
        kind,
        code: format!("{authority}:{code}"),
    };
    match canonical_authority_name(authority) {
        "EPSG" => code.parse().map(ObjectCode::Epsg).map_err(|_| not_found()),
        "PROJ" => Ok(ObjectCode::Proj(code)),
        other => Ok(ObjectCode::Authority(AuthorityCode {
            authority: Authority::from_name(other).ok_or_else(not_found)?,
            code,
        })),
    }
}

fn derived_crs_part<'a>(urn: &str, part: &'a str, kind: &str) -> Result<(&'a str, &'a str), Error> {
    // io.cpp createFromUserInput splits each part of a derived CRS URN into type, authority, version and code
    let tokens: Vec<&'a str> = part.split(':').collect();
    let [_, authority, _, code] = tokens.as_slice() else {
        return Err(wrong_syntax_error(
            urn,
            format!("invalid {kind} component: {part}"),
        ));
    };
    Ok((authority, code))
}

fn derived_crs_from_combined_urn(
    urn: &str,
    crs_part: &str,
    cs_part: &str,
    operation_part: &str,
) -> Result<Crs, Error> {
    // io.cpp createFromUserInput, OGC 07-092r2 7.5.4
    let (authority, code) = derived_crs_part(urn, crs_part, "crs")?;
    let base = create_coordinate_reference_system_of(crs_code(authority, code)?)?;
    let (authority, code) = derived_crs_part(urn, cs_part, "cs")?;
    let coordinate_system =
        create_coordinate_system_of(object_code("coordinate system", authority, code)?)?;
    let (authority, code) = derived_crs_part(urn, operation_part, "coordinateOperation")?;
    let unsupported_combination = || {
        wrong_syntax_error(
            urn,
            "unsupported combination of baseCRS, CS and coordinateOperation for a DerivedCRS"
                .to_string(),
        )
    };
    let OperationOrConversion::Conversion(conversion) =
        operation_or_conversion(authority, code, GridNames::ProjAlternatives)?
    else {
        return Err(unsupported_combination());
    };
    let geographic_3d_without_3d_name = matches!(
        &base,
        Crs::Geographic(geographic)
            if geographic.coordinate_system.axes.len() == 3 && !geographic.name.contains("3D")
    );
    let name = if geographic_3d_without_3d_name {
        format!("{} (3D) / {}", base.name(), conversion.name)
    } else {
        format!("{} / {}", base.name(), conversion.name)
    };
    match (base, coordinate_system) {
        (Crs::Geographic(base), CoordinateSystem::Cartesian(coordinate_system)) => {
            Ok(Crs::Projected(ProjectedCrs {
                name,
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
        (Crs::Geographic(base), CoordinateSystem::Ellipsoidal(coordinate_system)) => {
            Ok(Crs::DerivedGeographic(DerivedGeographicCrs {
                name,
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                base_crs: Box::new(DerivedGeodeticBaseCrs::Geographic(base)),
                deriving_conversion: conversion,
                coordinate_system,
            }))
        }
        (Crs::Geodetic(base), CoordinateSystem::Cartesian(coordinate_system)) => {
            Ok(Crs::DerivedGeodetic(DerivedGeodeticCrs {
                name,
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                base_crs: Box::new(DerivedGeodeticBaseCrs::Geodetic(base)),
                deriving_conversion: conversion,
                coordinate_system: GeodeticCs::Cartesian(coordinate_system),
            }))
        }
        (Crs::Projected(base), coordinate_system) => {
            Ok(Crs::DerivedProjected(DerivedProjectedCrs {
                name,
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                base_crs: Box::new(base),
                deriving_conversion: conversion,
                coordinate_system,
            }))
        }
        (Crs::Vertical(base), CoordinateSystem::Vertical(coordinate_system)) => {
            let name = derived_vertical_crs_name(&base.name, &conversion, &coordinate_system)
                .unwrap_or(name);
            Ok(Crs::DerivedVertical(DerivedVerticalCrs {
                name,
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                base_crs: Box::new(base),
                deriving_conversion: conversion,
                coordinate_system,
            }))
        }
        _ => Err(unsupported_combination()),
    }
}

fn derived_vertical_crs_name(
    base_name: &str,
    conversion: &Conversion,
    coordinate_system: &VerticalCs,
) -> Option<String> {
    // io.cpp createFromUserInput renames a derived vertical CRS by unit or by height and depth, and keeps base / conversion otherwise
    let (stem, unit_suffix) = [" (ft)", " (ftUS)"]
        .into_iter()
        .find_map(|suffix| Some((base_name.strip_suffix(suffix)?, suffix)))
        .unwrap_or((base_name, ""));
    match method_epsg_code(&conversion.method) {
        METHOD_CHANGE_VERTICAL_UNIT | METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR => {
            match coordinate_system.axes[0].unit.name.as_str() {
                "metre" => Some(stem.to_string()),
                "foot" => Some(format!("{stem} (ft)")),
                "US survey foot" => Some(format!("{stem} (ftUS)")),
                _ => None,
            }
        }
        METHOD_HEIGHT_DEPTH_REVERSAL => {
            if let Some(stem) = stem.strip_suffix(" height") {
                return Some(format!("{stem} depth{unit_suffix}"));
            }
            let stem = stem.strip_suffix(" depth")?;
            Some(format!("{stem} height{unit_suffix}"))
        }
        _ => None,
    }
}

fn compound_crs_from_combined_urn(urn: &str) -> Result<Crs, Error> {
    // io.cpp createFromUserInput, OGC 07-092r2 7.5.2, then CompoundCRS::create
    if let [_, crs_part, cs_part, operation_part] = urn.split(',').collect::<Vec<_>>().as_slice() {
        let derived_crs_parts = crs_part.starts_with("crs:")
            && cs_part.starts_with("cs:")
            && operation_part.starts_with("coordinateOperation:");
        if derived_crs_parts {
            return derived_crs_from_combined_urn(urn, crs_part, cs_part, operation_part);
        }
    }
    let components = combined_urn_objects(urn, "crs", |authority, code| {
        create_coordinate_reference_system_of(crs_code(authority, code)?)
    })?;
    create_compound_crs_named_by_components(components)
}

const WMS_AUTO_MOLLWEIDE: i32 = 42005;

pub(in crate::iso19111) fn wms_auto_crs(definition: &str) -> Result<Crs, Error> {
    // io.cpp importFromWMSAUTO, over the text after "AUTO:", turning every failure into one ParsingException
    let invalid = || Error::Proj {
        code: ProjErrorCode::InvalidOpWrongSyntax,
        reason: format!("AUTO:{definition}: invalid WMS AUTO CRS definition"),
    };
    let integer = |text: &str| leading_integer(text).ok_or_else(invalid);
    let number = |text: &str| text.parse::<f64>().map_err(|_| invalid());
    let parts: Vec<&str> = definition.split(',').collect();
    let projection = integer(parts[0])?;
    let (units, longitude, latitude) = match parts.as_slice() {
        [_, units, longitude, latitude] => (integer(units)?, number(longitude)?, number(latitude)?),
        [_, units, longitude] if projection == WMS_AUTO_MOLLWEIDE => {
            (integer(units)?, number(longitude)?, 0.0)
        }
        [_, longitude, latitude] => (9001, number(longitude)?, number(latitude)?),
        [_, longitude] if projection == WMS_AUTO_MOLLWEIDE => (9001, number(longitude)?, 0.0),
        _ => return Err(invalid()),
    };
    let degree = |value: f64| Measure::new(value, UnitOfMeasure::degree());
    let metre = |value: f64| Measure::new(value, UnitOfMeasure::metre());
    let conversion = match projection {
        42001 => {
            if !(-180.0..180.0).contains(&longitude) {
                return Err(invalid());
            }
            let zone = ((longitude + 180.0) / 6.0).floor() as i32 + 1;
            utm_zone_conversion(zone, latitude >= 0.0)
        }
        42002 => {
            let false_northing = if latitude >= 0.0 { 0.0 } else { 10_000_000.0 };
            conversion_from_method_code(
                9807,
                vec![
                    degree(0.0),
                    degree(longitude),
                    Measure::new(0.9996, UnitOfMeasure::scale_unity()),
                    metre(500_000.0),
                    metre(false_northing),
                ],
            )
        }
        42003 => conversion_from_method_code(
            9840,
            vec![degree(latitude), degree(longitude), metre(0.0), metre(0.0)],
        ),
        // Conversion::createEquidistantCylindrical passes a latitude of natural origin of 0
        42004 => conversion_from_method_code(
            1028,
            vec![
                degree(latitude),
                degree(0.0),
                degree(longitude),
                metre(0.0),
                metre(0.0),
            ],
        ),
        WMS_AUTO_MOLLWEIDE => conversion_from_method_name(
            "Mollweide",
            vec![degree(longitude), metre(0.0), metre(0.0)],
        ),
        _ => return Err(invalid()),
    };
    if ![9001, 9002, 9003].contains(&units) {
        return Err(invalid());
    }
    let unit = create_unit_of_measure(units as u32)?;
    Ok(Crs::Projected(ProjectedCrs {
        name: "unknown".to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        base_crs: Box::new(GeodeticBaseCrs::Geographic(wgs84_geographic_crs())),
        conversion,
        coordinate_system: easting_northing(&unit),
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }))
}

pub(in crate::iso19111) fn is_wms_auto_urn(tokens: &[&str]) -> bool {
    // io.cpp createFromUserInput, urn:ogc:def:crs:OGC::AUTO42001:-117:33
    tokens.len() > 7
        && tokens[0] == "urn"
        && tokens[4] == "OGC"
        && tokens[6]
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("AUTO"))
}

pub fn create_coordinate_reference_system_from_urn(text: &str) -> Result<Crs, Error> {
    // io.cpp createFromUserInput and createFromURNPart for the URN of a CRS
    let urn = text.trim_start_matches([' ', '\t', '\r', '\n']);
    if urn.starts_with("urn:ogc:def:crs,") {
        return compound_crs_from_combined_urn(urn);
    }
    let tokens: Vec<&str> = urn.split(':').collect();
    if is_wms_auto_urn(&tokens) {
        let after_auto = &urn[urn.find(":AUTO").map_or(urn.len(), |start| start + 5)..];
        return wms_auto_crs(&after_auto.replace(':', ","));
    }
    let invalid = |reason: String| cannot_build("CRS", urn, reason);
    let Some(part) = ogc_urn_part(&tokens) else {
        return Err(invalid("it is not an OGC URN".to_string()));
    };
    if part.object_type != "crs" {
        return Err(invalid(format!("a {} URN names no CRS", part.object_type)));
    }
    create_coordinate_reference_system_of(crs_code(part.authority, part.code)?)
}

const METHOD_NADCON5_3D: i32 = 1075;

fn file_parameter(parameter_values: &[OperationParameterValue], code: i32) -> Option<&str> {
    parameter_values
        .iter()
        .find(|parameter_value| parameter_value.parameter.epsg_code() == code)
        .and_then(|parameter_value| match &parameter_value.value {
            ParameterValue::Filename(file_name) => Some(file_name.as_str()),
            ParameterValue::Measure(_) | ParameterValue::Integer(_) | ParameterValue::Text(_) => {
                None
            }
        })
}

struct GridAlternative {
    proj_file_name: &'static str,
    format: &'static str,
    inverse_direction: bool,
}

fn look_for_grid_alternative(official_name: &str) -> Option<GridAlternative> {
    // proj's DatabaseContext::lookForGridAlternative skips rows with no PROJ file name
    let record = registry::grid_alternative(official_name)?;
    Some(GridAlternative {
        proj_file_name: record.proj_grid_name?,
        format: record.format,
        inverse_direction: record.inverse_direction,
    })
}

fn filename_value(parameter: OperationParameter, file_name: &str) -> OperationParameterValue {
    OperationParameterValue {
        parameter,
        value: ParameterValue::Filename(file_name.to_string()),
    }
}

fn derived_transformation(
    forward: &Transformation,
    method: OperationMethod,
    parameter_values: Vec<OperationParameterValue>,
) -> Transformation {
    // proj's createSimilarPropertiesOperation and createSimilarPropertiesMethod
    Transformation {
        name: forward.name.clone(),
        identifiers: modified_identifiers(&forward.identifiers, false, true),
        remarks: forward.remarks.clone(),
        domains: forward.domains.clone(),
        source_crs: forward.source_crs.clone(),
        target_crs: forward.target_crs.clone(),
        interpolation_crs: forward.interpolation_crs.clone(),
        method,
        parameter_values,
        accuracies: forward.accuracies.clone(),
        is_inverse_transformation: false,
        operation_version: None,
    }
}

fn derived_reversed_file(
    forward: &Transformation,
    method: OperationMethod,
    parameter_values: Vec<OperationParameterValue>,
    interpolation_crs: Option<Arc<Crs>>,
) -> Result<KnownInverse<Transformation>, Error> {
    // proj builds a file proj.db marks as reversed into the inverse operation, then inverts it
    let reversed = Transformation {
        name: inverse_transformation_name(&forward.name, &forward.source_crs, &forward.target_crs),
        identifiers: modified_identifiers(&forward.identifiers, true, true),
        remarks: forward.remarks.clone(),
        domains: forward.domains.clone(),
        source_crs: forward.target_crs.clone(),
        target_crs: forward.source_crs.clone(),
        interpolation_crs,
        method,
        parameter_values,
        accuracies: forward.accuracies.clone(),
        is_inverse_transformation: false,
        operation_version: None,
    };
    Ok(KnownInverse {
        operation: reversed.inverse()?,
        inverse: Some(Box::new(reversed)),
    })
}

fn unsupported_inverse_grid(transformation: &Transformation, file_name: &str) -> Error {
    Error::Factory {
        kind: "transformation",
        code: transformation.name.clone(),
        reason: format!("Inverse direction for {file_name} not supported"),
    }
}

fn substitute_horizontal_grid(
    transformation: &Transformation,
    method_code: i32,
    grid_name: &str,
    alternative: &GridAlternative,
) -> Result<Option<KnownInverse<Transformation>>, Error> {
    if grid_name == alternative.proj_file_name {
        if alternative.inverse_direction {
            return Err(unsupported_inverse_grid(transformation, grid_name));
        }
        return Ok(Some(KnownInverse::alone(transformation.clone())));
    }
    let file_value = |parameter| vec![filename_value(parameter, alternative.proj_file_name)];
    let method_by_code = |code: i32, name: &str| OperationMethod {
        name: name.to_string(),
        approximate_transverse_mercator: false,
        identifiers: epsg_identifiers(code as u32),
    };
    let (method, parameter_values, interpolation_crs) = match alternative.format {
        "GTiff" => {
            let parameter = if method_code == METHOD_NADCON5_3D {
                OperationParameter {
                    name: LATITUDE_LONGITUDE_ELLIPSOIDAL_HEIGHT_DIFFERENCE_FILE.to_string(),
                    identifiers: Vec::new(),
                }
            } else {
                epsg_parameter(PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE)
            };
            let method_name =
                if method_code == METHOD_NADCON5_2D || method_code == METHOD_NADCON5_3D {
                    GENERAL_SHIFT_GTIFF
                } else {
                    HORIZONTAL_SHIFT_GTIFF
                };
            let method = OperationMethod {
                name: method_name.to_string(),
                approximate_transverse_mercator: false,
                identifiers: Vec::new(),
            };
            (
                method,
                file_value(parameter),
                transformation.interpolation_crs.clone(),
            )
        }
        // proj's createNTv1 and createNTv2 take no interpolation crs
        "NTv1" => (
            method_by_code(METHOD_NTV1, "NTv1"),
            file_value(epsg_parameter(PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE)),
            None,
        ),
        "NTv2" => (
            method_by_code(METHOD_NTV2, "NTv2"),
            file_value(epsg_parameter(PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE)),
            None,
        ),
        "CTable2" => (
            OperationMethod {
                name: CTABLE2.to_string(),
                approximate_transverse_mercator: false,
                identifiers: Vec::new(),
            },
            file_value(epsg_parameter(PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE)),
            transformation.interpolation_crs.clone(),
        ),
        _ => return Ok(None),
    };
    if alternative.inverse_direction {
        return derived_reversed_file(transformation, method, parameter_values, interpolation_crs)
            .map(Some);
    }
    let mut derived = derived_transformation(transformation, method, parameter_values);
    derived.interpolation_crs = interpolation_crs;
    Ok(Some(KnownInverse::alone(derived)))
}

fn single_file_parameter_substitution(
    transformation: &Transformation,
    parameter_code: i32,
    allow_inverse_direction: bool,
) -> Result<Option<KnownInverse<Transformation>>, Error> {
    let Some(file_value) = transformation
        .parameter_values
        .iter()
        .find(|parameter_value| parameter_value.parameter.epsg_code() == parameter_code)
    else {
        return Ok(None);
    };
    let ParameterValue::Filename(file_name) = &file_value.value else {
        return Ok(None);
    };
    let Some(alternative) = look_for_grid_alternative(file_name) else {
        return Ok(None);
    };
    if alternative.inverse_direction
        && (!allow_inverse_direction || file_name == alternative.proj_file_name)
    {
        return Err(unsupported_inverse_grid(transformation, file_name));
    }
    if file_name == alternative.proj_file_name {
        return Ok(Some(KnownInverse::alone(transformation.clone())));
    }
    let method = OperationMethod {
        name: transformation.method.name.clone(),
        approximate_transverse_mercator: false,
        identifiers: transformation.method.identifiers.clone(),
    };
    // proj.db names these file parameters as proj's createOpParamNameEPSGCode does
    let parameter_values = vec![filename_value(
        file_value.parameter.clone(),
        alternative.proj_file_name,
    )];
    if alternative.inverse_direction {
        return derived_reversed_file(
            transformation,
            method,
            parameter_values,
            transformation.interpolation_crs.clone(),
        )
        .map(Some);
    }
    Ok(Some(KnownInverse::alone(derived_transformation(
        transformation,
        method,
        parameter_values,
    ))))
}

fn replaced_file_parameters(
    transformation: &Transformation,
    replacements: &[(i32, &str)],
) -> Transformation {
    let parameter_values = transformation
        .parameter_values
        .iter()
        .map(|parameter_value| {
            let code = parameter_value.parameter.epsg_code();
            match replacements
                .iter()
                .find(|(replaced_code, _)| *replaced_code == code)
            {
                Some((_, file_name)) => {
                    filename_value(parameter_value.parameter.clone(), file_name)
                }
                None => parameter_value.clone(),
            }
        })
        .collect();
    derived_transformation(
        transformation,
        transformation.method.clone(),
        parameter_values,
    )
}

fn substitute_proj_alternative_grid_names(
    transformation: Transformation,
) -> Result<KnownInverse<Transformation>, Error> {
    let method_code = epsg_code(&transformation.method.identifiers);
    let parameter_values = &transformation.parameter_values;
    let horizontal_grid_name = match method_code {
        METHOD_NTV1 | METHOD_NTV2 => file_parameter(
            parameter_values,
            PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE,
        ),
        METHOD_NADCON | METHOD_NADCON5_2D | METHOD_NADCON5_3D => {
            file_parameter(parameter_values, PARAMETER_LONGITUDE_DIFFERENCE_FILE).and(
                file_parameter(parameter_values, PARAMETER_LATITUDE_DIFFERENCE_FILE),
            )
        }
        _ => None,
    };
    if let Some(grid_name) = horizontal_grid_name {
        if let Some(alternative) = look_for_grid_alternative(grid_name) {
            let substituted =
                substitute_horizontal_grid(&transformation, method_code, grid_name, &alternative)?;
            if let Some(substituted) = substituted {
                return Ok(substituted);
            }
        }
    }

    if is_geographic_3d_to_gravity_related_height(method_code, &transformation.method.name) {
        if let Some(substituted) = single_file_parameter_substitution(
            &transformation,
            PARAMETER_GEOID_CORRECTION_FILE,
            false,
        )? {
            return Ok(substituted);
        }
    }

    if method_code == METHOD_VERTCON || regular_vertical_grid_offset_sign(method_code).is_some() {
        let has_vertical_offset_file =
            transformation
                .parameter_values
                .iter()
                .any(|parameter_value| {
                    parameter_value.parameter.epsg_code() == PARAMETER_VERTICAL_OFFSET_FILE
                });
        let parameter_code = if has_vertical_offset_file {
            PARAMETER_VERTICAL_OFFSET_FILE
        } else {
            PARAMETER_GEOID_MODEL_DIFFERENCE_FILE
        };
        if let Some(substituted) =
            single_file_parameter_substitution(&transformation, parameter_code, true)?
        {
            return Ok(substituted);
        }
    }

    let single_file_cases = [
        (
            METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN,
            PARAMETER_GEOCENTRIC_TRANSLATION_FILE,
            false,
        ),
        (
            METHOD_GEOGRAPHIC3D_OFFSET_BY_VELOCITY_GRID_NTV2_VEL,
            PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
            false,
        ),
        (
            METHOD_VERTICAL_OFFSET_USING_NEU_VELOCITY_GRID_NTV2_VEL,
            PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
            false,
        ),
        (
            METHOD_NEW_ZEALAND_DEFORMATION_MODEL,
            PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
            true,
        ),
        (
            METHOD_CARTESIAN_GRID_OFFSETS_BY_TIN_INTERPOLATION_JSON,
            PARAMETER_TIN_OFFSET_FILE,
            true,
        ),
        (
            METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON,
            PARAMETER_TIN_OFFSET_FILE,
            true,
        ),
        (
            METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON,
            PARAMETER_TIN_OFFSET_FILE,
            true,
        ),
    ];
    if let Some((_, parameter_code, allow_inverse_direction)) = single_file_cases
        .iter()
        .find(|(case_method, _, _)| *case_method == method_code)
    {
        if let Some(substituted) = single_file_parameter_substitution(
            &transformation,
            *parameter_code,
            *allow_inverse_direction,
        )? {
            return Ok(substituted);
        }
    }

    if method_code == METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG
        || method_code == METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG
    {
        let velocity_file =
            file_parameter(parameter_values, PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE);
        if let Some((file_name, alternative)) = velocity_file
            .and_then(|file_name| Some((file_name, look_for_grid_alternative(file_name)?)))
        {
            if alternative.inverse_direction {
                return Err(unsupported_inverse_grid(&transformation, file_name));
            }
            if file_name == alternative.proj_file_name {
                return Ok(KnownInverse::alone(transformation));
            }
            return Ok(KnownInverse::alone(replaced_file_parameters(
                &transformation,
                &[(
                    PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
                    alternative.proj_file_name,
                )],
            )));
        }
    }

    if method_code == METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_GTG_AND_NEU_VELOCITIES_GTG {
        let translation_file =
            file_parameter(parameter_values, PARAMETER_GEOCENTRIC_TRANSLATION_FILE);
        let velocity_file =
            file_parameter(parameter_values, PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE);
        if let (Some(translation_file), Some(velocity_file)) = (translation_file, velocity_file) {
            if let (Some(translation_alternative), Some(velocity_alternative)) = (
                look_for_grid_alternative(translation_file),
                look_for_grid_alternative(velocity_file),
            ) {
                // proj checks the direction its second lookup left behind
                if velocity_alternative.inverse_direction {
                    return Err(unsupported_inverse_grid(&transformation, velocity_file));
                }
                if translation_file == translation_alternative.proj_file_name
                    && velocity_file == velocity_alternative.proj_file_name
                {
                    return Ok(KnownInverse::alone(transformation));
                }
                return Ok(KnownInverse::alone(replaced_file_parameters(
                    &transformation,
                    &[
                        (
                            PARAMETER_GEOCENTRIC_TRANSLATION_FILE,
                            translation_alternative.proj_file_name,
                        ),
                        (
                            PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
                            velocity_alternative.proj_file_name,
                        ),
                    ],
                )));
            }
        }
    }
    Ok(KnownInverse::alone(transformation))
}

fn substitute_point_motion_grid_names(operation: PointMotionOperation) -> PointMotionOperation {
    // proj's PointMotionOperation::substitutePROJAlternativeGridNames
    let method_code = epsg_code(&operation.method.identifiers);
    let parameter_code =
        if method_code == METHOD_POINT_MOTION_GEOCEN_DOMAIN_USING_NEU_VELOCITY_GRID_GRAVSOFT {
            PARAMETER_POINT_MOTION_VELOCITY_NORTH_GRID_FILE
        } else {
            PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE
        };
    let substitutes = matches!(
        method_code,
        METHOD_POINT_MOTION_BY_GRID_CANADA_NTV2_VEL
            | METHOD_POINT_MOTION_GEOG3D_DOMAIN_USING_NEU_VELOCITY_GRID_NTV2_VEL
            | METHOD_POINT_MOTION_GEOCEN_DOMAIN_USING_NEU_VELOCITY_GRID_GRAVSOFT
    );
    let file_name =
        file_parameter(&operation.parameter_values, parameter_code).filter(|_| substitutes);
    let Some((file_name, alternative)) =
        file_name.and_then(|file_name| Some((file_name, look_for_grid_alternative(file_name)?)))
    else {
        return operation;
    };
    if file_name == alternative.proj_file_name {
        return operation;
    }
    PointMotionOperation {
        name: operation.name.clone(),
        identifiers: modified_identifiers(&operation.identifiers, false, true),
        remarks: operation.remarks.clone(),
        domains: operation.domains.clone(),
        crs: operation.crs.clone(),
        method: operation.method.clone(),
        parameter_values: vec![filename_value(
            epsg_parameter(parameter_code),
            alternative.proj_file_name,
        )],
        accuracies: operation.accuracies.clone(),
        coordinate_epochs: operation.coordinate_epochs,
    }
}

enum ChainStep {
    Conversion {
        conversion: Conversion,
        crs: Option<(Arc<Crs>, Arc<Crs>)>,
    },
    Operation(KnownInverse<CoordinateOperation>),
}

impl ChainStep {
    fn source_crs(&self) -> Option<&Crs> {
        match self {
            ChainStep::Conversion { crs, .. } => crs.as_ref().map(|(source, _)| source.as_ref()),
            ChainStep::Operation(step) => Some(step.operation.source_crs()),
        }
    }

    fn target_crs(&self) -> Option<&Crs> {
        match self {
            ChainStep::Conversion { crs, .. } => crs.as_ref().map(|(_, target)| target.as_ref()),
            ChainStep::Operation(step) => Some(step.operation.target_crs()),
        }
    }

    fn inverse(self) -> Result<ChainStep, Error> {
        match self {
            ChainStep::Conversion { conversion, crs } => Ok(ChainStep::Conversion {
                conversion: conversion.inverse()?,
                crs: crs.map(|(source, target)| (target, source)),
            }),
            // proj's InverseTransformation::inverse gives back the transformation it inverts
            ChainStep::Operation(KnownInverse {
                operation,
                inverse: Some(inverse),
            }) => Ok(ChainStep::Operation(KnownInverse {
                operation: *inverse,
                inverse: Some(Box::new(operation)),
            })),
            ChainStep::Operation(KnownInverse {
                operation: CoordinateOperation::Transformation(transformation),
                inverse: None,
            }) => Ok(ChainStep::Operation(KnownInverse {
                operation: CoordinateOperation::Transformation(transformation.inverse()?),
                inverse: Some(Box::new(CoordinateOperation::Transformation(
                    transformation,
                ))),
            })),
            ChainStep::Operation(KnownInverse {
                operation: CoordinateOperation::ProjString(operation),
                inverse: None,
            }) => Ok(ChainStep::Operation(KnownInverse::alone(
                CoordinateOperation::ProjString(operation.inverse()?),
            ))),
            ChainStep::Operation(step) => Err(Error::Factory {
                kind: "concatenated operation step",
                code: step.operation.name().to_string(),
                reason: "only transformations and conversions are inverted".to_string(),
            }),
        }
    }
}

fn crs_more_or_less_equivalent(crs: &Crs, other: &Crs) -> bool {
    // proj's areCRSMoreOrLessEquivalent
    let identifiers = crs.identifiers();
    let other_identifiers = other.identifiers();
    if let ([identifier], [other_identifier]) = (identifiers, other_identifiers) {
        if identifier.code == other_identifier.code
            && identifier.code_space == other_identifier.code_space
        {
            return true;
        }
    }
    if crs.is_equivalent_without_aliases_to(other, Criterion::Equivalent) {
        return true;
    }
    // EPSG:10146 chains a compound CRS to a step whose CRS is only its vertical component
    match (crs, other) {
        (Crs::Compound(_), Crs::Compound(_)) => false,
        (Crs::Compound(compound), other) => {
            crs_more_or_less_equivalent(&compound.components[1], other)
        }
        (crs, Crs::Compound(compound)) => crs_more_or_less_equivalent(crs, &compound.components[1]),
        _ => false,
    }
}

fn geographic_and_geocentric(crs: &Crs, other: &Crs) -> bool {
    matches!(
        (crs, other),
        (Crs::Geographic(_), Crs::Geodetic(_)) | (Crs::Geodetic(_), Crs::Geographic(_))
    )
}

fn geographic_geocentric_conversion(source: &Crs, target: &Crs) -> ChainStep {
    ChainStep::Conversion {
        conversion: Conversion {
            name: build_operation_name("Conversion", source, target),
            interpolation_crs: None,
            identifiers: Vec::new(),
            method: OperationMethod {
                name: "Geographic/geocentric conversions".to_string(),
                approximate_transverse_mercator: false,
                identifiers: vec![Identifier::new(
                    EPSG,
                    &METHOD_GEOGRAPHIC_GEOCENTRIC.to_string(),
                )],
            },
            parameter_values: Vec::new(),
        },
        crs: Some((Arc::new(source.clone()), Arc::new(target.clone()))),
    }
}

fn chain_error(code: OperationCode<'_>, reason: &str) -> Error {
    cannot_build("concatenated operation", code, reason.to_string())
}

fn fix_first_and_last_direction(
    chain: &mut Vec<ChainStep>,
    source: &Crs,
    target: &Crs,
) -> Result<(), Error> {
    if chain.len() < 2 {
        return Ok(());
    }
    let reverse_first = matches!(&chain[0], ChainStep::Operation(step)
        if !crs_more_or_less_equivalent(step.operation.source_crs(), source)
            && crs_more_or_less_equivalent(step.operation.target_crs(), source));
    if reverse_first {
        invert_in_place(chain, 0)?;
    }
    let last = chain.len() - 1;
    let reverse_last = matches!(&chain[last], ChainStep::Operation(step)
        if !crs_more_or_less_equivalent(step.operation.target_crs(), target)
            && crs_more_or_less_equivalent(step.operation.source_crs(), target));
    if reverse_last {
        invert_in_place(chain, last)?;
    }
    Ok(())
}

fn invert_in_place(chain: &mut Vec<ChainStep>, index: usize) -> Result<(), Error> {
    let step = chain.remove(index);
    chain.insert(index, step.inverse()?);
    Ok(())
}

fn conversion_matches_projected(conversion: &Conversion, crs: &Crs) -> bool {
    match crs {
        Crs::Projected(projected) => {
            let ellipsoid = projected.base_crs.datum().ellipsoid();
            conversion.is_equivalent_to(&projected.conversion, ellipsoid, ellipsoid)
        }
        Crs::Geographic(_)
        | Crs::Geodetic(_)
        | Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Compound(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedGeographic(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => false,
    }
}

fn depth_crs_of_height_crs(crs: &Crs) -> Option<Crs> {
    let Crs::Vertical(vertical) = crs else {
        return None;
    };
    let axis = &vertical.coordinate_system.axes[0];
    if axis.direction != AxisDirection::Up {
        return None;
    }
    let base_name = vertical.name.strip_suffix(" height")?;
    Some(Crs::Vertical(VerticalCrs {
        name: format!("{base_name} depth"),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        datum: vertical.datum.clone(),
        coordinate_system: VerticalCs {
            identifiers: Vec::new(),
            axes: vec![CoordinateSystemAxis {
                name: "Gravity-related depth".to_string(),
                identifiers: Vec::new(),
                abbreviation: "D".to_string(),
                direction: AxisDirection::Down,
                unit: axis.unit.clone(),
                minimum_value: None,
                maximum_value: None,
                range_meaning: None,
                meridian: None,
            }],
        },
        geoid_models: Vec::new(),
    }))
}

fn fix_steps(
    code: OperationCode<'_>,
    chain: &mut Vec<ChainStep>,
    source: &Crs,
    target: &Crs,
    fix_direction_allowed: bool,
) -> Result<(), Error> {
    // proj's ConcatenatedOperation::fixSteps, without its DerivedCRS endpoint and PROJ issue 4116 cases
    if fix_direction_allowed {
        fix_first_and_last_direction(chain, source, target)?;
    }
    // proj's extractDerivedCRS: a projected CRS, or a compound CRS whose first component is one
    let derived_endpoint = |crs: &Crs| match crs {
        Crs::Projected(_) => true,
        Crs::Compound(compound) => matches!(compound.components[0], Crs::Projected(_)),
        _ => false,
    };
    let mut index = 0;
    while index < chain.len() {
        let last = chain.len() - 1;
        let previous_target = (index > 0)
            .then(|| chain[index - 1].target_crs().cloned())
            .flatten();
        let next_source = (index < last)
            .then(|| chain[index + 1].source_crs().cloned())
            .flatten();
        match &chain[index] {
            ChainStep::Conversion { crs: None, .. } if index == 0 => {
                if derived_endpoint(source) {
                    return Err(chain_error(
                        code,
                        "a first conversion step from a projected CRS is not supported",
                    ));
                }
                if let (Some(next_source), ChainStep::Conversion { crs, .. }) =
                    (next_source, &mut chain[index])
                {
                    *crs = Some((Arc::new(source.clone()), Arc::new(next_source)));
                }
            }
            ChainStep::Conversion {
                crs: None,
                conversion,
            } if index == last => {
                if derived_endpoint(target) {
                    return Err(chain_error(
                        code,
                        "a last conversion step to a projected CRS is not supported",
                    ));
                }
                if let Some(previous_target) = previous_target {
                    let reverses_projection = fix_direction_allowed
                        && conversion_matches_projected(conversion, &previous_target);
                    if reverses_projection {
                        invert_in_place(chain, index)?;
                    }
                    if let ChainStep::Conversion { crs, .. } = &mut chain[index] {
                        *crs = Some((Arc::new(previous_target), Arc::new(target.clone())));
                    }
                }
            }
            ChainStep::Conversion { conversion, .. } if index > 0 && index < last => {
                let reverses_height_and_depth =
                    epsg_code(&conversion.method.identifiers) == METHOD_HEIGHT_DEPTH_REVERSAL;
                match (previous_target, next_source) {
                    (Some(previous_target), Some(next_source)) => {
                        // PROJ issue 2817: a conversion from a projected to a geographic crs runs inverted
                        let inverted = fix_direction_allowed
                            && matches!(previous_target, Crs::Projected(_))
                            && matches!(next_source, Crs::Geographic(_));
                        if inverted {
                            invert_in_place(chain, index)?;
                        }
                        if let ChainStep::Conversion { crs, .. } = &mut chain[index] {
                            *crs = Some((Arc::new(previous_target), Arc::new(next_source)));
                        }
                    }
                    (Some(previous_target), None) if reverses_height_and_depth => {
                        // EPSG:7987 reverses a height into a depth CRS that is in no step
                        if let Some(depth_crs) = depth_crs_of_height_crs(&previous_target) {
                            if let ChainStep::Conversion { crs, .. } = &mut chain[index] {
                                *crs = Some((Arc::new(previous_target), Arc::new(depth_crs)));
                            }
                        }
                    }
                    _ => {}
                }
            }
            ChainStep::Conversion { .. } => {}
            ChainStep::Operation(KnownInverse { operation, .. }) => {
                let previous_target = if index == 0 {
                    source.clone()
                } else {
                    previous_target.ok_or_else(|| {
                        chain_error(
                            code,
                            &format!("Cannot determine targetCRS of operation at step {index}"),
                        )
                    })?
                };
                let step_source = operation.source_crs();
                let step_target = operation.target_crs();
                let chained = crs_more_or_less_equivalent(step_source, &previous_target);
                if !chained
                    && fix_direction_allowed
                    && crs_more_or_less_equivalent(step_target, &previous_target)
                {
                    invert_in_place(chain, index)?;
                } else if !chained
                    && step_source.name() == previous_target.name()
                    && geographic_and_geocentric(step_source, &previous_target)
                {
                    // EPSG:9103 chains NAD83(2011) geographic 2D with NAD83(2011) geocentric
                    let conversion =
                        geographic_geocentric_conversion(&previous_target, step_source);
                    chain.insert(index, conversion);
                } else if !chained
                    && step_target.name() == previous_target.name()
                    && geographic_and_geocentric(step_target, &previous_target)
                {
                    let conversion =
                        geographic_geocentric_conversion(&previous_target, step_target);
                    chain.insert(index, conversion);
                }
            }
        }
        index += 1;
    }

    let first_source = chain.first().and_then(ChainStep::source_crs);
    if first_source.is_some_and(|first_source| !crs_more_or_less_equivalent(first_source, source)) {
        return Err(chain_error(
            code,
            "The source CRS of the first step of concatenated operation is not the same as the source CRS of the concatenated operation itself",
        ));
    }
    let last_target = chain.last().and_then(ChainStep::target_crs).cloned();
    if let Some(last_target) = last_target {
        if !crs_more_or_less_equivalent(&last_target, target) {
            if last_target.name() == target.name()
                && geographic_and_geocentric(&last_target, target)
            {
                chain.push(geographic_geocentric_conversion(&last_target, target));
            } else {
                return Err(chain_error(
                    code,
                    "The target CRS of the last step of concatenated operation is not the same as the target CRS of the concatenated operation itself",
                ));
            }
        }
    }
    Ok(())
}

fn chain_step(step: &OperationStep<'_>, grid_names: GridNames) -> Result<ChainStep, Error> {
    let chain_step = match step.reference {
        StepReference::Conversion(code) => ChainStep::Conversion {
            conversion: create_conversion(code)?,
            crs: None,
        },
        StepReference::Operation(code) => {
            let built = create_operation_with_known_inverse(code, grid_names)?;
            if matches!(built.operation, CoordinateOperation::Concatenated(_)) {
                return Err(cannot_build(
                    "concatenated operation step",
                    code,
                    "a step should not be a concatenated operation".to_string(),
                ));
            }
            ChainStep::Operation(built)
        }
    };
    match step.direction {
        Some(StepDirection::Reverse) => chain_step.inverse(),
        Some(StepDirection::Forward) | None => Ok(chain_step),
    }
}

fn summed_accuracy(steps: &[CoordinateOperation]) -> Vec<String> {
    // proj sums the step accuracies of a concatenated operation proj.db gives none
    let mut total: Option<f64> = None;
    for step in steps {
        match (step.accuracies(), step) {
            ([accuracy], _) => {
                let Ok(accuracy) = accuracy.parse::<f64>() else {
                    return Vec::new();
                };
                total = Some(total.unwrap_or(0.0) + accuracy);
            }
            (_, CoordinateOperation::Conversion { .. }) => {
                total.get_or_insert(0.0);
            }
            _ => return Vec::new(),
        }
    }
    total
        .map(|total| proj_to_string(total, 15))
        .into_iter()
        .collect()
}

fn concatenated_operation(
    record: &OperationRecord<'static>,
    record_steps: &[OperationStep<'_>],
    grid_names: GridNames,
) -> Result<ConcatenatedOperation, Error> {
    let code = record.code;
    let explicit_directions = record_steps
        .iter()
        .filter(|step| step.direction.is_some())
        .count();
    if explicit_directions > 0 && explicit_directions != record_steps.len() {
        return Err(chain_error(code, "not all steps have a defined direction"));
    }
    let mut chain = record_steps
        .iter()
        .map(|step| chain_step(step, grid_names))
        .collect::<Result<Vec<_>, Error>>()?;
    let source_crs = shared_coordinate_reference_system_of(record.source_crs_code)?;
    let target_crs = shared_coordinate_reference_system_of(record.target_crs_code)?;
    fix_steps(
        code,
        &mut chain,
        &source_crs,
        &target_crs,
        explicit_directions == 0,
    )?;

    let steps = chain
        .into_iter()
        .map(|step| match step {
            ChainStep::Operation(step) => Ok(step.operation),
            ChainStep::Conversion {
                conversion,
                crs: Some((source_crs, target_crs)),
            } => Ok(CoordinateOperation::Conversion {
                conversion,
                source_crs,
                target_crs,
            }),
            ChainStep::Conversion { crs: None, .. } => Err(chain_error(
                code,
                "At least one of the operation lacks a source and/or target CRS",
            )),
        })
        .collect::<Result<Vec<_>, Error>>()?;
    if steps.len() < 2 {
        return Err(chain_error(
            code,
            "ConcatenatedOperation must have at least 2 operations",
        ));
    }
    let chained = steps
        .windows(2)
        .all(|pair| crs_more_or_less_equivalent(pair[1].source_crs(), pair[0].target_crs()));
    if !chained {
        return Err(chain_error(
            code,
            "Inconsistent chaining of CRS in operations",
        ));
    }
    let accuracies = match record.accuracy {
        Some(_) => record_accuracies(record.accuracy),
        None => summed_accuracy(&steps),
    };
    // proj's ConcatenatedOperation::create takes its CRSs from the first and last steps, not from proj.db's record
    let chain_source = Arc::new(steps[0].source_crs().clone());
    let chain_target = Arc::new(steps[steps.len() - 1].target_crs().clone());
    Ok(ConcatenatedOperation {
        name: record.name.to_string(),
        identifiers: operation_identifiers(code),
        remarks: record.remarks.unwrap_or_default().to_string(),
        domains: usage_domains(&record.usages)?,
        source_crs: chain_source,
        target_crs: chain_target,
        steps,
        accuracies,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sexagesimal_values_become_decimal_degrees() {
        assert_eq!(normalize_measure(9110, 40.1), (40.0 + 10.0 / 60.0, 9102));
        assert_eq!(normalize_measure(9110, -0.3), (-(30.0 / 60.0), 9102));
        assert_eq!(normalize_measure(9102, 40.1), (40.1, 9102));
    }

    #[test]
    fn real_columns_print_as_sqlite_prints_them() {
        assert_eq!(sqlite_real_text(2.0), "2.0");
        assert_eq!(sqlite_real_text(0.03), "0.03");
        assert_eq!(sqlite_real_text(999.0), "999.0");
        assert_eq!(sqlite_real_text(1e-5), "1.0e-05");
    }
}
