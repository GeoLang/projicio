// adapted from PROJ src/iso19111/operation/singleoperation.cpp, conversion.cpp, transformation.cpp and parametervalue.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use super::common::{Measure, UnitOfMeasure, UnitType, epsg_code, names_are_equivalent};
use super::coordinate_operation::inverse_method;
use super::crs::Crs;
use super::datum::Ellipsoid;
use super::metadata::{Identifier, is_equivalent_name};
use super::method_and_parameter_codes::{
    METHOD_COORDINATE_FRAME_FULL_MATRIX_GEOCENTRIC, METHOD_COORDINATE_FRAME_GEOCENTRIC,
    METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC, METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D,
    METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D, METHOD_POSITION_VECTOR_GEOCENTRIC,
};
use super::wkt::{PARAM_NAME_CODES, method_epsg_code};

const METHOD_LAMBERT_CONIC_CONFORMAL_1SP: i32 = 9801;
pub(crate) const METHOD_LAMBERT_CONIC_CONFORMAL_2SP: i32 = 9802;
const METHOD_MERCATOR_VARIANT_A: i32 = 9804;
const METHOD_MERCATOR_VARIANT_B: i32 = 9805;
const METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA: i32 = 9820;
const METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA_SPHERICAL: i32 = 1027;
const METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA: i32 = 9835;
const METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA_SPHERICAL: i32 = 9834;
const METHOD_EQUIDISTANT_CYLINDRICAL: i32 = 1028;
const METHOD_EQUIDISTANT_CYLINDRICAL_SPHERICAL: i32 = 1029;

const METHOD_POSITION_VECTOR_GEOGRAPHIC_2D: i32 = 9606;
pub(crate) const METHOD_COORDINATE_FRAME_GEOGRAPHIC_2D: i32 = 9607;
const METHOD_POSITION_VECTOR_GEOGRAPHIC_3D: i32 = 1037;
const METHOD_COORDINATE_FRAME_GEOGRAPHIC_3D: i32 = 1038;
const METHOD_COORDINATE_FRAME_GEOG3D_TO_COMPOUND: i32 = 1149;
const METHOD_COORDINATE_FRAME_FULL_MATRIX_GEOGRAPHIC_2D: i32 = 1133;
const METHOD_COORDINATE_FRAME_FULL_MATRIX_GEOGRAPHIC_3D: i32 = 1140;

const PARAMETER_LATITUDE_OF_NATURAL_ORIGIN: i32 = 8801;
const PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN: i32 = 8805;
const PARAMETER_AZIMUTH_PROJECTION_CENTRE: i32 = 8813;
const PARAMETER_ANGLE_RECTIFIED_TO_SKEW_GRID: i32 = 8814;
pub(crate) const PARAMETER_LATITUDE_1ST_STD_PARALLEL: i32 = 8823;
pub(crate) const PARAMETER_LATITUDE_2ND_STD_PARALLEL: i32 = 8824;
const PARAMETER_X_AXIS_TRANSLATION: i32 = 8605;
const PARAMETER_Y_AXIS_TRANSLATION: i32 = 8606;
const PARAMETER_Z_AXIS_TRANSLATION: i32 = 8607;
const PARAMETER_X_AXIS_ROTATION: i32 = 8608;
const PARAMETER_Y_AXIS_ROTATION: i32 = 8609;
const PARAMETER_Z_AXIS_ROTATION: i32 = 8610;
const PARAMETER_SCALE_DIFFERENCE: i32 = 8611;
pub(crate) const PARAMETER_EPSG_CODE_FOR_INTERPOLATION_CRS: i32 = 1048;
pub(crate) const PARAMETER_EPSG_CODE_FOR_HORIZONTAL_CRS: i32 = 1037;

#[derive(Debug, Clone, PartialEq)]
pub struct OperationMethod {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    // io.cpp sets proj_method "tmerc approx" for +approx, which conversion.cpp writes back as +approx and tmerc.cpp runs with the Evenden-Snyder series
    pub approximate_transverse_mercator: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OperationParameter {
    pub name: String,
    pub identifiers: Vec<Identifier>,
}

impl OperationParameter {
    pub fn epsg_code(&self) -> i32 {
        // OperationParameter::getEPSGCode
        let code = epsg_code(&self.identifiers);
        if code != 0 {
            return code;
        }
        if let Some((_, code)) = PARAM_NAME_CODES
            .iter()
            .find(|(parameter_name, _)| is_equivalent_name(&self.name, parameter_name))
        {
            return *code;
        }
        if is_equivalent_name(&self.name, "Latitude of origin") {
            return PARAMETER_LATITUDE_OF_NATURAL_ORIGIN;
        }
        if is_equivalent_name(&self.name, "Scale factor") {
            return PARAMETER_SCALE_FACTOR_AT_NATURAL_ORIGIN;
        }
        0
    }

    fn is_equivalent_to(&self, other: &Self) -> bool {
        if names_are_equivalent(&self.name, &other.name) {
            return true;
        }
        let code = self.epsg_code();
        code != 0 && code == other.epsg_code()
    }

    fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        self.name.eq_ignore_ascii_case(&other.name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParameterValue {
    Measure(Measure),
    Integer(i32),
    Filename(String),
    Text(String),
}

impl ParameterValue {
    fn is_equivalent_to(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Measure(measure), Self::Measure(other_measure)) => {
                measure.is_equivalent_to(other_measure, 2e-10)
            }
            (Self::Integer(value), Self::Integer(other_value)) => value == other_value,
            (Self::Filename(name), Self::Filename(other_name)) => name == other_name,
            (Self::Text(text), Self::Text(other_text)) => text == other_text,
            _ => false,
        }
    }

    fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Measure(measure), Self::Measure(other_measure)) => {
                measure.is_identical_to(other_measure)
            }
            (Self::Integer(value), Self::Integer(other_value)) => value == other_value,
            (Self::Filename(name), Self::Filename(other_name)) => name == other_name,
            (Self::Text(text), Self::Text(other_text)) => text == other_text,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OperationParameterValue {
    pub parameter: OperationParameter,
    pub value: ParameterValue,
}

impl OperationParameterValue {
    fn is_equivalent_to(&self, other: &Self) -> bool {
        if !self.parameter.is_equivalent_to(&other.parameter) {
            return false;
        }
        if self.value.is_equivalent_to(&other.value) {
            return true;
        }
        let code = self.parameter.epsg_code();
        if code != PARAMETER_AZIMUTH_PROJECTION_CENTRE
            && code != PARAMETER_ANGLE_RECTIFIED_TO_SKEW_GRID
        {
            return false;
        }
        let (ParameterValue::Measure(measure), ParameterValue::Measure(other_measure)) =
            (&self.value, &other.value)
        else {
            return false;
        };
        let degree = UnitOfMeasure::degree();
        let a = (measure.convert_to_unit(&degree) + 360.0) % 360.0;
        let b = (other_measure.convert_to_unit(&degree) + 360.0) % 360.0;
        (a - b).abs() <= 1e-10 * a.abs()
    }

    fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        self.parameter.is_strictly_equivalent_to(&other.parameter)
            && self.value.is_strictly_equivalent_to(&other.value)
    }
}

pub(crate) fn operations_are_strictly_equivalent(
    method: &OperationMethod,
    values: &[OperationParameterValue],
    other_method: &OperationMethod,
    other_values: &[OperationParameterValue],
) -> bool {
    // SingleOperation::_isEquivalentTo and OperationMethod::_isEquivalentTo under STRICT, which take parameters in order
    method.name.eq_ignore_ascii_case(&other_method.name)
        && values.len() == other_values.len()
        && values
            .iter()
            .zip(other_values)
            .all(|(value, other_value)| value.is_strictly_equivalent_to(other_value))
}

fn parameter_value_by_code(
    values: &[OperationParameterValue],
    code: i32,
) -> Option<&ParameterValue> {
    values
        .iter()
        .find(|value| value.parameter.epsg_code() == code)
        .map(|value| &value.value)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conversion {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub method: OperationMethod,
    pub parameter_values: Vec<OperationParameterValue>,
    pub interpolation_crs: Option<Arc<Crs>>,
}

impl Conversion {
    pub(crate) fn is_equivalent_to(
        &self,
        other: &Self,
        source_ellipsoid: &Ellipsoid,
        other_source_ellipsoid: &Ellipsoid,
    ) -> bool {
        let operation = SingleOperation {
            method: &self.method,
            values: &self.parameter_values,
            conversion_with_source_ellipsoid: Some((self, source_ellipsoid)),
        };
        let other_operation = SingleOperation {
            method: &other.method,
            values: &other.parameter_values,
            conversion_with_source_ellipsoid: Some((other, other_source_ellipsoid)),
        };
        let both_sources_are_spheres =
            source_ellipsoid.is_sphere() && other_source_ellipsoid.is_sphere();
        operation.is_equivalent_to(&other_operation, both_sources_are_spheres, false)
    }

    pub(crate) fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        self.name.eq_ignore_ascii_case(&other.name)
            && operations_are_strictly_equivalent(
                &self.method,
                &self.parameter_values,
                &other.method,
                &other.parameter_values,
            )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transformation {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<super::common::ObjectDomain>,
    pub source_crs: Arc<Crs>,
    pub target_crs: Arc<Crs>,
    pub interpolation_crs: Option<Arc<Crs>>,
    pub method: OperationMethod,
    pub parameter_values: Vec<OperationParameterValue>,
    // proj keeps an accuracy as the text proj.db or the input gave
    pub accuracies: Vec<String>,
    pub is_inverse_transformation: bool,
    pub operation_version: Option<String>,
}

pub(crate) fn single_operations_are_equivalent(
    method: &OperationMethod,
    values: &[OperationParameterValue],
    other_method: &OperationMethod,
    other_values: &[OperationParameterValue],
) -> bool {
    // SingleOperation::_isEquivalentTo under EQUIVALENT
    let operation = SingleOperation {
        method,
        values,
        conversion_with_source_ellipsoid: None,
    };
    let other_operation = SingleOperation {
        method: other_method,
        values: other_values,
        conversion_with_source_ellipsoid: None,
    };
    operation.is_equivalent_to(&other_operation, false, false)
}

impl Transformation {
    pub(crate) fn is_equivalent_to(&self, other: &Self) -> bool {
        // InverseCoordinateOperation::_isEquivalentTo compares names and forwards, and only with another inverse
        if self.is_inverse_transformation {
            return other.is_inverse_transformation
                && is_equivalent_name(&self.name, &other.name)
                && single_operations_are_equivalent(
                    &inverse_method(&self.method),
                    &self.parameter_values,
                    &inverse_method(&other.method),
                    &other.parameter_values,
                );
        }
        single_operations_are_equivalent(
            &self.method,
            &self.parameter_values,
            &other.method,
            &other.parameter_values,
        )
    }

    pub(crate) fn is_strictly_equivalent_to(&self, other: &Self) -> bool {
        if self.is_inverse_transformation {
            return other.is_inverse_transformation
                && self.name.eq_ignore_ascii_case(&other.name)
                && operations_are_strictly_equivalent(
                    &inverse_method(&self.method),
                    &self.parameter_values,
                    &inverse_method(&other.method),
                    &other.parameter_values,
                );
        }
        self.name.eq_ignore_ascii_case(&other.name)
            && operations_are_strictly_equivalent(
                &self.method,
                &self.parameter_values,
                &other.method,
                &other.parameter_values,
            )
    }
}

fn contains_ignoring_case(text: &str, needle: &str) -> bool {
    text.to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HelmertMethodKind {
    CoordinateFrame,
    PositionVector,
    GeocentricTranslations,
}

pub(crate) fn helmert_method_kind(
    method: &OperationMethod,
    parameter_count: usize,
) -> Option<HelmertMethodKind> {
    let method_code = epsg_code(&method.identifiers);
    let is_coordinate_frame = (parameter_count == 7
        && contains_ignoring_case(&method.name, "Coordinate Frame"))
        || matches!(
            method_code,
            METHOD_COORDINATE_FRAME_GEOCENTRIC
                | METHOD_COORDINATE_FRAME_FULL_MATRIX_GEOCENTRIC
                | METHOD_COORDINATE_FRAME_GEOGRAPHIC_2D
                | METHOD_COORDINATE_FRAME_FULL_MATRIX_GEOGRAPHIC_2D
                | METHOD_COORDINATE_FRAME_FULL_MATRIX_GEOGRAPHIC_3D
                | METHOD_COORDINATE_FRAME_GEOGRAPHIC_3D
                | METHOD_COORDINATE_FRAME_GEOG3D_TO_COMPOUND
        );
    let is_position_vector = (parameter_count == 7
        && contains_ignoring_case(&method.name, "Position Vector"))
        || matches!(
            method_code,
            METHOD_POSITION_VECTOR_GEOCENTRIC
                | METHOD_POSITION_VECTOR_GEOGRAPHIC_2D
                | METHOD_POSITION_VECTOR_GEOGRAPHIC_3D
        );
    let is_translation = (parameter_count == 3
        && contains_ignoring_case(&method.name, "Geocentric translations"))
        || matches!(
            method_code,
            METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC
                | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D
                | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D
        );
    if is_coordinate_frame {
        Some(HelmertMethodKind::CoordinateFrame)
    } else if is_position_vector {
        Some(HelmertMethodKind::PositionVector)
    } else if is_translation {
        Some(HelmertMethodKind::GeocentricTranslations)
    } else {
        None
    }
}

pub(crate) fn towgs84_parameters(
    method: &OperationMethod,
    values: &[OperationParameterValue],
) -> Option<[f64; 7]> {
    let kind = helmert_method_kind(method, values.len())?;
    // GDAL WKT1 TOWGS84 uses the position vector convention
    let rotation_sign = if kind == HelmertMethodKind::CoordinateFrame {
        -1.0
    } else {
        1.0
    };
    let fix_negative_zero = |value: f64| if value == 0.0 { 0.0 } else { value };
    let arc_second = UnitOfMeasure::arc_second();
    let mut parameters = [0.0; 7];
    let mut found = [false; 7];
    for value in values {
        let ParameterValue::Measure(measure) = &value.value else {
            continue;
        };
        let (index, number) = match value.parameter.epsg_code() {
            PARAMETER_X_AXIS_TRANSLATION => (0, measure.si_value()),
            PARAMETER_Y_AXIS_TRANSLATION => (1, measure.si_value()),
            PARAMETER_Z_AXIS_TRANSLATION => (2, measure.si_value()),
            PARAMETER_X_AXIS_ROTATION => (
                3,
                fix_negative_zero(rotation_sign * measure.convert_to_unit(&arc_second)),
            ),
            PARAMETER_Y_AXIS_ROTATION => (
                4,
                fix_negative_zero(rotation_sign * measure.convert_to_unit(&arc_second)),
            ),
            PARAMETER_Z_AXIS_ROTATION => (
                5,
                fix_negative_zero(rotation_sign * measure.convert_to_unit(&arc_second)),
            ),
            PARAMETER_SCALE_DIFFERENCE => (
                6,
                measure.convert_to_unit(&UnitOfMeasure::parts_per_million()),
            ),
            _ => continue,
        };
        parameters[index] = number;
        found[index] = true;
    }
    let translations_found = found[..3].iter().all(|&f| f);
    let rotations_and_scale_found = found[3..].iter().all(|&f| f);
    if translations_found
        && (kind == HelmertMethodKind::GeocentricTranslations || rotations_and_scale_found)
    {
        Some(parameters)
    } else {
        None
    }
}

impl Transformation {
    pub(crate) fn towgs84_parameters(&self) -> Option<[f64; 7]> {
        // proj's Transformation::getTOWGS84Parameters reads an InverseTransformation through createApproximateInverseIfPossible, and fails when there is none
        if self.is_inverse_transformation {
            return self.approximate_helmert()?.towgs84_parameters();
        }
        towgs84_parameters(&self.method, &self.parameter_values)
    }
}

fn is_towgs84_method(code: i32) -> bool {
    matches!(
        code,
        METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC
            | METHOD_POSITION_VECTOR_GEOCENTRIC
            | METHOD_COORDINATE_FRAME_GEOCENTRIC
            | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D
            | METHOD_POSITION_VECTOR_GEOGRAPHIC_2D
            | METHOD_COORDINATE_FRAME_GEOGRAPHIC_2D
            | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D
            | METHOD_POSITION_VECTOR_GEOGRAPHIC_3D
            | METHOD_COORDINATE_FRAME_GEOGRAPHIC_3D
            | METHOD_COORDINATE_FRAME_GEOG3D_TO_COMPOUND
    )
}

fn are_spherical_variants(code: i32, other_code: i32) -> bool {
    let pairs = [
        (
            METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA,
            METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA_SPHERICAL,
        ),
        (
            METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA,
            METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA_SPHERICAL,
        ),
        (
            METHOD_EQUIDISTANT_CYLINDRICAL,
            METHOD_EQUIDISTANT_CYLINDRICAL_SPHERICAL,
        ),
    ];
    pairs
        .iter()
        .any(|&(a, b)| (code == a && other_code == b) || (code == b && other_code == a))
}

struct SingleOperation<'a> {
    method: &'a OperationMethod,
    values: &'a [OperationParameterValue],
    conversion_with_source_ellipsoid: Option<(&'a Conversion, &'a Ellipsoid)>,
}

impl SingleOperation<'_> {
    fn methods_are_equivalent(&self, other: &Self) -> bool {
        if !names_are_equivalent(&self.method.name, &other.method.name)
            || self.values.len() != other.values.len()
        {
            return false;
        }
        let mut candidates = vec![true; other.values.len()];
        for value in self.values {
            let matched = (0..other.values.len()).find(|&index| {
                candidates[index]
                    && value
                        .parameter
                        .is_equivalent_to(&other.values[index].parameter)
            });
            let Some(index) = matched else {
                return false;
            };
            candidates[index] = false;
        }
        true
    }

    fn is_equivalent_to(
        &self,
        other: &Self,
        both_sources_are_spheres: bool,
        in_other_direction: bool,
    ) -> bool {
        let method_code = method_epsg_code(self.method);
        let other_method_code = method_epsg_code(other.method);
        let equivalent_methods = (method_code != 0 && method_code == other_method_code)
            || self.methods_are_equivalent(other)
            || (are_spherical_variants(method_code, other_method_code) && both_sources_are_spheres);

        if !equivalent_methods {
            if is_towgs84_method(method_code) && is_towgs84_method(other_method_code) {
                let (Some(parameters), Some(other_parameters)) = (
                    towgs84_parameters(self.method, self.values),
                    towgs84_parameters(other.method, other.values),
                ) else {
                    return false;
                };
                return parameters
                    .iter()
                    .zip(other_parameters)
                    .all(|(a, b)| (a - b).abs() <= 1e-10 * a.abs());
            }
            // PROJ converts from 2SP to 1SP, the direction with fewer degrees of freedom
            if method_code == METHOD_LAMBERT_CONIC_CONFORMAL_1SP
                && other_method_code == METHOD_LAMBERT_CONIC_CONFORMAL_2SP
            {
                return other.is_equivalent_to(self, both_sources_are_spheres, false);
            }
            let convertible = matches!(
                (method_code, other_method_code),
                (METHOD_MERCATOR_VARIANT_A, METHOD_MERCATOR_VARIANT_B)
                    | (METHOD_MERCATOR_VARIANT_B, METHOD_MERCATOR_VARIANT_A)
                    | (
                        METHOD_LAMBERT_CONIC_CONFORMAL_2SP,
                        METHOD_LAMBERT_CONIC_CONFORMAL_1SP
                    )
            );
            let Some((conversion, ellipsoid)) = self
                .conversion_with_source_ellipsoid
                .filter(|_| convertible)
            else {
                return false;
            };
            let Some(converted) = conversion.convert_to_other_method(ellipsoid, other_method_code)
            else {
                return false;
            };
            let converted_operation = SingleOperation {
                method: &converted.method,
                values: &converted.parameter_values,
                conversion_with_source_ellipsoid: Some((&converted, ellipsoid)),
            };
            return converted_operation.is_equivalent_to(other, both_sources_are_spheres, false);
        }

        let mut candidates = vec![true; other.values.len()];
        let mut equivalent = true;
        let mut found_missing_arguments = self.values.len() != other.values.len();

        for value in self.values {
            if !equivalent {
                break;
            }
            equivalent = false;
            let mut same_name_different_value = false;
            for (index, other_value) in other.values.iter().enumerate() {
                if !candidates[index] {
                    continue;
                }
                if value.is_equivalent_to(other_value) {
                    candidates[index] = false;
                    equivalent = true;
                    break;
                }
                same_name_different_value =
                    value.parameter.is_equivalent_to(&other_value.parameter);
                if same_name_different_value {
                    candidates[index] = false;
                    break;
                }
            }

            if !equivalent && method_code == METHOD_LAMBERT_CONIC_CONFORMAL_2SP {
                // PROJ: the two standard parallels of LCC 2SP can be swapped
                let parameter_code = value.parameter.epsg_code();
                if parameter_code == PARAMETER_LATITUDE_1ST_STD_PARALLEL
                    || parameter_code == PARAMETER_LATITUDE_2ND_STD_PARALLEL
                {
                    let first =
                        parameter_value_by_code(self.values, PARAMETER_LATITUDE_1ST_STD_PARALLEL);
                    let second =
                        parameter_value_by_code(self.values, PARAMETER_LATITUDE_2ND_STD_PARALLEL);
                    let other_first =
                        parameter_value_by_code(other.values, PARAMETER_LATITUDE_1ST_STD_PARALLEL);
                    let other_second =
                        parameter_value_by_code(other.values, PARAMETER_LATITUDE_2ND_STD_PARALLEL);
                    if let (Some(first), Some(second), Some(other_first), Some(other_second)) =
                        (first, second, other_first, other_second)
                    {
                        equivalent = first.is_equivalent_to(other_second)
                            && second.is_equivalent_to(other_first);
                    }
                }
            }

            if equivalent {
                continue;
            }
            if same_name_different_value {
                break;
            }

            // PROJ: a parameter missing from the other operation must hold its neutral value
            found_missing_arguments = true;
            let ParameterValue::Measure(measure) = &value.value else {
                break;
            };
            equivalent = if measure.unit.unit_type == UnitType::Scale {
                measure.si_value() == 1.0
            } else {
                measure.si_value() == 0.0
            };
        }

        if equivalent && found_missing_arguments && !in_other_direction {
            return other.is_equivalent_to(self, both_sources_are_spheres, true);
        }
        if !equivalent && method_code == METHOD_LAMBERT_CONIC_CONFORMAL_2SP {
            // PROJ compares two differing LCC 2SP formulations through their LCC 1SP equivalents
            if let (Some((conversion, ellipsoid)), Some((other_conversion, other_ellipsoid))) = (
                self.conversion_with_source_ellipsoid,
                other.conversion_with_source_ellipsoid,
            ) {
                let as_1sp = conversion
                    .convert_to_other_method(ellipsoid, METHOD_LAMBERT_CONIC_CONFORMAL_1SP);
                let other_as_1sp = other_conversion
                    .convert_to_other_method(other_ellipsoid, METHOD_LAMBERT_CONIC_CONFORMAL_1SP);
                if let (Some(as_1sp), Some(other_as_1sp)) = (as_1sp, other_as_1sp) {
                    equivalent = as_1sp.is_equivalent_to(&other_as_1sp, ellipsoid, other_ellipsoid);
                }
            }
        }
        equivalent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameter(
        name: &str,
        code: &str,
        value: f64,
        unit: UnitOfMeasure,
    ) -> OperationParameterValue {
        OperationParameterValue {
            parameter: OperationParameter {
                name: name.to_string(),
                identifiers: vec![Identifier::new("EPSG", code)],
            },
            value: ParameterValue::Measure(Measure::new(value, unit)),
        }
    }

    fn grs80() -> Ellipsoid {
        Ellipsoid {
            name: "GRS 1980".to_string(),
            identifiers: Vec::new(),
            semi_major_axis: Measure::new(6378137.0, UnitOfMeasure::metre()),
            shape: crate::iso19111::datum::EllipsoidShape::InverseFlattening(298.257222101),
            celestial_body: crate::iso19111::datum::EARTH.to_string(),
        }
    }

    fn lcc(first_parallel: f64, second_parallel: f64) -> Conversion {
        Conversion {
            name: "unknown".to_string(),
            interpolation_crs: None,
            identifiers: Vec::new(),
            method: OperationMethod {
                name: "Lambert Conic Conformal (2SP)".to_string(),
                approximate_transverse_mercator: false,
                identifiers: vec![Identifier::new("EPSG", "9802")],
            },
            parameter_values: vec![
                parameter(
                    "Latitude of false origin",
                    "8821",
                    42.5,
                    UnitOfMeasure::degree(),
                ),
                parameter(
                    "Latitude of 1st standard parallel",
                    "8823",
                    first_parallel,
                    UnitOfMeasure::degree(),
                ),
                parameter(
                    "Latitude of 2nd standard parallel",
                    "8824",
                    second_parallel,
                    UnitOfMeasure::degree(),
                ),
            ],
        }
    }

    #[test]
    fn lcc_2sp_with_swapped_standard_parallels_is_equivalent() {
        assert!(lcc(25.0, 60.0).is_equivalent_to(&lcc(60.0, 25.0), &grs80(), &grs80()));
        assert!(!lcc(25.0, 60.0).is_equivalent_to(&lcc(26.0, 60.0), &grs80(), &grs80()));
    }

    #[test]
    fn missing_parameter_at_its_neutral_value_is_equivalent() {
        let mut with_false_easting = lcc(25.0, 60.0);
        with_false_easting.parameter_values.push(parameter(
            "Easting at false origin",
            "8826",
            0.0,
            UnitOfMeasure::metre(),
        ));
        assert!(with_false_easting.is_equivalent_to(&lcc(25.0, 60.0), &grs80(), &grs80()));

        with_false_easting.parameter_values[3] = parameter(
            "Easting at false origin",
            "8826",
            500000.0,
            UnitOfMeasure::metre(),
        );
        assert!(!with_false_easting.is_equivalent_to(&lcc(25.0, 60.0), &grs80(), &grs80()));
    }
}
