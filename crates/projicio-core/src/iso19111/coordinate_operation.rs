// adapted from PROJ src/iso19111/operation/coordinateoperation.cpp, concatenatedoperation.cpp, singleoperation.cpp, transformation.cpp, conversion.cpp and oputils.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::borrow::Cow;
use std::sync::Arc;

use super::common::{Measure, ObjectDomain, UnitOfMeasure, epsg_code};
use super::crs::Crs;
#[cfg(feature = "registry")]
use super::datum::Ellipsoid;
use super::metadata::Identifier;
use super::method_and_parameter_codes::{
    GEOGRAPHIC_GEOCENTRIC_LATITUDE, METHOD_CARTESIAN_GRID_OFFSETS, METHOD_CHANGE_VERTICAL_UNIT,
    METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR, METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC,
    METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D, METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D,
    METHOD_GEOGRAPHIC_2D_OFFSETS, METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS,
    METHOD_GEOGRAPHIC_3D_OFFSETS, METHOD_GEOGRAPHIC_GEOCENTRIC, METHOD_HEIGHT_DEPTH_REVERSAL,
    METHOD_LONGITUDE_ROTATION, METHOD_VERTICAL_OFFSET, PARAMETER_EASTING_OFFSET,
    PARAMETER_GEOID_HEIGHT, PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE,
    PARAMETER_LATITUDE_OFFSET, PARAMETER_LONGITUDE_OFFSET, PARAMETER_NORTHING_OFFSET,
    PARAMETER_ORDINATE_1_EVAL_POINT, PARAMETER_ORDINATE_2_EVAL_POINT,
    PARAMETER_UNIT_CONVERSION_SCALAR, PARAMETER_VERTICAL_OFFSET,
};
#[cfg(feature = "registry")]
use super::operation::single_operations_are_equivalent;
use super::operation::{
    Conversion, HelmertMethodKind, OperationMethod, OperationParameter, OperationParameterValue,
    ParameterValue, Transformation, helmert_method_kind,
};
use super::proj_pipeline::{self, inverted_pipeline_text};
use crate::Error;

pub(crate) const PARAMETER_X_AXIS_TRANSLATION: i32 = 8605;
pub(crate) const PARAMETER_Y_AXIS_TRANSLATION: i32 = 8606;
pub(crate) const PARAMETER_Z_AXIS_TRANSLATION: i32 = 8607;
pub(crate) const PARAMETER_X_AXIS_ROTATION: i32 = 8608;
pub(crate) const PARAMETER_Y_AXIS_ROTATION: i32 = 8609;
pub(crate) const PARAMETER_Z_AXIS_ROTATION: i32 = 8610;
pub(crate) const PARAMETER_SCALE_DIFFERENCE: i32 = 8611;
pub(crate) const PARAMETER_RATE_X_AXIS_TRANSLATION: i32 = 1040;
pub(crate) const PARAMETER_RATE_Y_AXIS_TRANSLATION: i32 = 1041;
pub(crate) const PARAMETER_RATE_Z_AXIS_TRANSLATION: i32 = 1042;
pub(crate) const PARAMETER_RATE_X_AXIS_ROTATION: i32 = 1043;
pub(crate) const PARAMETER_RATE_Y_AXIS_ROTATION: i32 = 1044;
pub(crate) const PARAMETER_RATE_Z_AXIS_ROTATION: i32 = 1045;
pub(crate) const PARAMETER_RATE_SCALE_DIFFERENCE: i32 = 1046;
pub(crate) const PARAMETER_REFERENCE_EPOCH: i32 = 1047;
pub(crate) const PARAMETER_TRANSFORMATION_REFERENCE_EPOCH: i32 = 1049;
pub(crate) const PARAMETER_ORDINATE_3_EVAL_POINT: i32 = 8667;
pub(crate) const PARAMETER_LATITUDE_DIFFERENCE_FILE: i32 = 8657;
pub(crate) const PARAMETER_LONGITUDE_DIFFERENCE_FILE: i32 = 8658;
pub(crate) const PARAMETER_GEOCENTRIC_TRANSLATION_FILE: i32 = 8727;
pub(crate) const PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE: i32 = 1050;
pub(crate) const PARAMETER_POINT_MOTION_VELOCITY_NORTH_GRID_FILE: i32 = 1072;
pub(crate) const PARAMETER_TIN_OFFSET_FILE: i32 = 1064;
const PARAMETER_SEMI_MAJOR_AXIS_DIFFERENCE: i32 = 8654;
const PARAMETER_FLATTENING_DIFFERENCE: i32 = 8655;

// proj_constants.h has these names, which proj's createOpParamNameEPSGCode gives the codes
const EPSG_PARAMETER_NAMES: [(i32, &str); 35] = [
    (PARAMETER_X_AXIS_TRANSLATION, "X-axis translation"),
    (PARAMETER_Y_AXIS_TRANSLATION, "Y-axis translation"),
    (PARAMETER_Z_AXIS_TRANSLATION, "Z-axis translation"),
    (PARAMETER_X_AXIS_ROTATION, "X-axis rotation"),
    (PARAMETER_Y_AXIS_ROTATION, "Y-axis rotation"),
    (PARAMETER_Z_AXIS_ROTATION, "Z-axis rotation"),
    (PARAMETER_SCALE_DIFFERENCE, "Scale difference"),
    (
        PARAMETER_RATE_X_AXIS_TRANSLATION,
        "Rate of change of X-axis translation",
    ),
    (
        PARAMETER_RATE_Y_AXIS_TRANSLATION,
        "Rate of change of Y-axis translation",
    ),
    (
        PARAMETER_RATE_Z_AXIS_TRANSLATION,
        "Rate of change of Z-axis translation",
    ),
    (
        PARAMETER_RATE_X_AXIS_ROTATION,
        "Rate of change of X-axis rotation",
    ),
    (
        PARAMETER_RATE_Y_AXIS_ROTATION,
        "Rate of change of Y-axis rotation",
    ),
    (
        PARAMETER_RATE_Z_AXIS_ROTATION,
        "Rate of change of Z-axis rotation",
    ),
    (
        PARAMETER_RATE_SCALE_DIFFERENCE,
        "Rate of change of Scale difference",
    ),
    (PARAMETER_REFERENCE_EPOCH, "Parameter reference epoch"),
    (
        PARAMETER_TRANSFORMATION_REFERENCE_EPOCH,
        "Transformation reference epoch",
    ),
    (
        PARAMETER_ORDINATE_1_EVAL_POINT,
        "Ordinate 1 of evaluation point",
    ),
    (
        PARAMETER_ORDINATE_2_EVAL_POINT,
        "Ordinate 2 of evaluation point",
    ),
    (
        PARAMETER_ORDINATE_3_EVAL_POINT,
        "Ordinate 3 of evaluation point",
    ),
    (
        PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE,
        "Latitude and longitude difference file",
    ),
    (
        PARAMETER_LATITUDE_DIFFERENCE_FILE,
        "Latitude difference file",
    ),
    (
        PARAMETER_LONGITUDE_DIFFERENCE_FILE,
        "Longitude difference file",
    ),
    (
        PARAMETER_GEOCENTRIC_TRANSLATION_FILE,
        "Geocentric translation file",
    ),
    (
        PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
        "Point motion velocity grid file",
    ),
    (
        PARAMETER_POINT_MOTION_VELOCITY_NORTH_GRID_FILE,
        "Point motion velocity north grid file",
    ),
    (PARAMETER_TIN_OFFSET_FILE, "TIN offset file"),
    (PARAMETER_LATITUDE_OFFSET, "Latitude offset"),
    (PARAMETER_LONGITUDE_OFFSET, "Longitude offset"),
    (PARAMETER_VERTICAL_OFFSET, "Vertical Offset"),
    (PARAMETER_GEOID_HEIGHT, "Geoid height"),
    (PARAMETER_EASTING_OFFSET, "Easting offset"),
    (PARAMETER_NORTHING_OFFSET, "Northing offset"),
    (
        PARAMETER_SEMI_MAJOR_AXIS_DIFFERENCE,
        "Semi-major axis length difference",
    ),
    (PARAMETER_FLATTENING_DIFFERENCE, "Flattening difference"),
    (PARAMETER_UNIT_CONVERSION_SCALAR, "Unit conversion scalar"),
];

pub(crate) fn epsg_parameter(code: i32) -> OperationParameter {
    let (_, name) = EPSG_PARAMETER_NAMES
        .iter()
        .find(|(parameter_code, _)| *parameter_code == code)
        .unwrap_or_else(|| panic!("EPSG parameter {code} is missing from the name table"));
    OperationParameter {
        name: (*name).to_string(),
        identifiers: vec![Identifier::new("EPSG", &code.to_string())],
    }
}

const METHOD_MOLODENSKY: i32 = 9604;
const METHOD_ABRIDGED_MOLODENSKY: i32 = 9605;

const INVERSE_OF: &str = "Inverse of ";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoordinateEpochs {
    // decimal years
    pub source: f64,
    pub target: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PointMotionOperation {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    // a point motion operation moves points within one crs
    pub crs: Arc<Crs>,
    pub method: OperationMethod,
    pub parameter_values: Vec<OperationParameterValue>,
    pub accuracies: Vec<String>,
    // proj's PointMotionOperation::cloneWithEpochs sets these, and only then does the operation have a PROJ string
    pub coordinate_epochs: Option<CoordinateEpochs>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConcatenatedOperation {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub source_crs: Arc<Crs>,
    pub target_crs: Arc<Crs>,
    pub steps: Vec<CoordinateOperation>,
    pub accuracies: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalHorizontalCrs {
    // the vertical step of proj's MyPROJStringExportableHorizVertical runs in the geographic target crs
    Target,
    // the vertical step of proj's MyPROJStringExportableHorizVerticalHorizPROJBased runs in its interpolation crs
    Interpolation,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjBasedOperation {
    pub name: String,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub source_crs: Arc<Crs>,
    pub target_crs: Arc<Crs>,
    // the crs at whose longitude and latitude vertical grids are read, which createPROJBased leaves out of proj's interpolationCRS
    pub interpolation_crs: Option<Arc<Crs>>,
    // proj's PROJBasedOperation::inverse keeps the forward operation's steps and runs them inverted when inverse is set
    pub steps: Vec<CoordinateOperation>,
    pub inverse: bool,
    pub horizontal_crs: VerticalHorizontalCrs,
    // proj's push and pop of v_1 v_2 around a Helmert there and back
    pub restores_horizontal: bool,
    pub accuracies: Vec<String>,
}

// proj's PROJBasedOperation as factory.cpp createCoordinateOperation builds it for proj.db's PROJ:PROJString method
#[derive(Debug, Clone, PartialEq)]
pub struct ProjStringOperation {
    pub name: String,
    pub identifiers: Vec<Identifier>,
    pub remarks: String,
    pub domains: Vec<ObjectDomain>,
    pub source_crs: Arc<Crs>,
    pub target_crs: Arc<Crs>,
    pub proj_string: String,
    pub accuracies: Vec<String>,
}

impl ProjStringOperation {
    pub fn method_name(&self) -> String {
        // projbasedoperation.cpp PROJBasedOperation::create names the method after the PROJ string
        format!("PROJ-based operation method: {}", self.proj_string)
    }

    pub fn inverse(&self) -> Result<ProjStringOperation, Error> {
        // projbasedoperation.cpp PROJBasedOperation::inverse with oputils.cpp createPropertiesForInverse for an operation that is no transformation
        let operation_type = if self.name.starts_with("Transformation from ") {
            "Transformation"
        } else {
            "Operation"
        };
        let built_name = build_operation_name(operation_type, &self.source_crs, &self.target_crs);
        let name = if self.name.is_empty() || self.name == built_name {
            build_operation_name(operation_type, &self.target_crs, &self.source_crs)
        } else {
            inverse_conversion_name(&self.name)
        };
        Ok(ProjStringOperation {
            name,
            identifiers: modified_identifiers(&self.identifiers, true, false),
            remarks: self.remarks.clone(),
            domains: self.domains.clone(),
            source_crs: self.target_crs.clone(),
            target_crs: self.source_crs.clone(),
            proj_string: inverted_pipeline_text(&self.proj_string)?,
            accuracies: self.accuracies.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CoordinateOperation {
    // proj gives a conversion the crs it runs between when it chains the conversion
    Conversion {
        conversion: Conversion,
        source_crs: Arc<Crs>,
        target_crs: Arc<Crs>,
    },
    Transformation(Transformation),
    PointMotion(PointMotionOperation),
    Concatenated(ConcatenatedOperation),
    // proj's PROJBasedOperation as coordinateoperationfactory.cpp builds it between compound crs, one step to proj's sort
    ProjBased(ProjBasedOperation),
    ProjString(ProjStringOperation),
}

impl CoordinateOperation {
    pub fn name(&self) -> &str {
        match self {
            Self::Conversion { conversion, .. } => &conversion.name,
            Self::Transformation(transformation) => &transformation.name,
            Self::PointMotion(operation) => &operation.name,
            Self::Concatenated(operation) => &operation.name,
            Self::ProjBased(operation) => &operation.name,
            Self::ProjString(operation) => &operation.name,
        }
    }

    pub fn identifiers(&self) -> &[Identifier] {
        match self {
            Self::Conversion { conversion, .. } => &conversion.identifiers,
            Self::Transformation(transformation) => &transformation.identifiers,
            Self::PointMotion(operation) => &operation.identifiers,
            Self::Concatenated(operation) => &operation.identifiers,
            Self::ProjBased(_) => &[],
            Self::ProjString(operation) => &operation.identifiers,
        }
    }

    pub fn remarks(&self) -> &str {
        match self {
            // TODO: proj's conversions carry remarks, which projicio's Conversion does not hold
            Self::Conversion { .. } => "",
            Self::Transformation(transformation) => &transformation.remarks,
            Self::PointMotion(operation) => &operation.remarks,
            Self::Concatenated(operation) => &operation.remarks,
            Self::ProjBased(operation) => &operation.remarks,
            Self::ProjString(operation) => &operation.remarks,
        }
    }

    pub fn source_crs(&self) -> &Crs {
        match self {
            Self::Conversion { source_crs, .. } => source_crs,
            Self::Transformation(transformation) => &transformation.source_crs,
            Self::PointMotion(operation) => &operation.crs,
            Self::Concatenated(operation) => &operation.source_crs,
            Self::ProjBased(operation) => &operation.source_crs,
            Self::ProjString(operation) => &operation.source_crs,
        }
    }

    pub fn target_crs(&self) -> &Crs {
        match self {
            Self::Conversion { target_crs, .. } => target_crs,
            Self::Transformation(transformation) => &transformation.target_crs,
            Self::PointMotion(operation) => &operation.crs,
            Self::Concatenated(operation) => &operation.target_crs,
            Self::ProjBased(operation) => &operation.target_crs,
            Self::ProjString(operation) => &operation.target_crs,
        }
    }

    pub fn accuracies(&self) -> &[String] {
        match self {
            // proj counts a conversion as exact without giving it an accuracy
            Self::Conversion { .. } => &[],
            Self::Transformation(transformation) => &transformation.accuracies,
            Self::PointMotion(operation) => &operation.accuracies,
            Self::Concatenated(operation) => &operation.accuracies,
            Self::ProjBased(operation) => &operation.accuracies,
            Self::ProjString(operation) => &operation.accuracies,
        }
    }
}

#[cfg(feature = "registry")]
fn geodetic_source_ellipsoid(crs: &Crs) -> Option<&Ellipsoid> {
    match crs {
        Crs::Geographic(geographic) => Some(geographic.datum.ellipsoid()),
        Crs::Geodetic(geodetic) => Some(geodetic.datum.ellipsoid()),
        Crs::DerivedGeographic(derived) => Some(derived.base_crs.datum().ellipsoid()),
        Crs::DerivedGeodetic(derived) => Some(derived.base_crs.datum().ellipsoid()),
        _ => None,
    }
}

#[cfg(feature = "registry")]
fn single_operation_method_and_values(
    operation: &CoordinateOperation,
) -> Option<(&OperationMethod, &[OperationParameterValue])> {
    match operation {
        CoordinateOperation::Conversion { conversion, .. } => {
            Some((&conversion.method, conversion.parameter_values.as_slice()))
        }
        CoordinateOperation::Transformation(transformation) => Some((
            &transformation.method,
            transformation.parameter_values.as_slice(),
        )),
        CoordinateOperation::PointMotion(operation) => {
            Some((&operation.method, operation.parameter_values.as_slice()))
        }
        CoordinateOperation::Concatenated(_)
        | CoordinateOperation::ProjBased(_)
        | CoordinateOperation::ProjString(_) => None,
    }
}

#[cfg(feature = "registry")]
fn steps_are_equivalent(steps: &[CoordinateOperation], others: &[CoordinateOperation]) -> bool {
    steps.len() == others.len()
        && steps
            .iter()
            .zip(others)
            .all(|(step, other)| step.is_equivalent_to(other))
}

impl CoordinateOperation {
    #[cfg(feature = "registry")]
    pub(crate) fn is_equivalent_to(&self, other: &Self) -> bool {
        // _isEquivalentTo under EQUIVALENT, where a concatenated operation equals only one of the same steps
        match (self, other) {
            (Self::Concatenated(concatenated), Self::Concatenated(other_concatenated)) => {
                steps_are_equivalent(&concatenated.steps, &other_concatenated.steps)
            }
            // PROJ names the method of a PROJ-based operation after its PROJ string, so it equals only another of the same string
            (Self::ProjString(operation), Self::ProjString(other_operation)) => {
                operation.proj_string == other_operation.proj_string
            }
            (Self::ProjBased(operation), Self::ProjBased(other_operation)) => {
                operation.inverse == other_operation.inverse
                    && operation.horizontal_crs == other_operation.horizontal_crs
                    && operation.restores_horizontal == other_operation.restores_horizontal
                    && steps_are_equivalent(&operation.steps, &other_operation.steps)
            }
            (Self::PointMotion(operation), Self::PointMotion(other_operation))
                if operation.coordinate_epochs != other_operation.coordinate_epochs =>
            {
                false
            }
            (
                Self::Conversion {
                    conversion,
                    source_crs,
                    ..
                },
                Self::Conversion {
                    conversion: other_conversion,
                    source_crs: other_source_crs,
                    ..
                },
            ) => match (
                geodetic_source_ellipsoid(source_crs),
                geodetic_source_ellipsoid(other_source_crs),
            ) {
                (Some(ellipsoid), Some(other_ellipsoid)) => {
                    conversion.is_equivalent_to(other_conversion, ellipsoid, other_ellipsoid)
                }
                _ => single_operations_are_equivalent(
                    &conversion.method,
                    &conversion.parameter_values,
                    &other_conversion.method,
                    &other_conversion.parameter_values,
                ),
            },
            (Self::Transformation(transformation), Self::Transformation(other_transformation)) => {
                transformation.is_equivalent_to(other_transformation)
            }
            (Self::Transformation(transformation), _)
            | (_, Self::Transformation(transformation))
                if transformation.is_inverse_transformation =>
            {
                false
            }
            _ => match (
                single_operation_method_and_values(self),
                single_operation_method_and_values(other),
            ) {
                (Some((method, values)), Some((other_method, other_values))) => {
                    single_operations_are_equivalent(method, values, other_method, other_values)
                }
                _ => false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridNeeded<'a> {
    pub file_name: &'a str,
    pub alternative: Option<&'static projicio_epsg_format::records::GridAlternativeRecord<'static>>,
}

impl CoordinateOperation {
    fn file_names(&self) -> Vec<&str> {
        let parameter_values = match self {
            // projbasedoperation.cpp PROJBasedOperation::gridsNeeded lists the grids of a string it can parse, and none otherwise
            Self::ProjString(operation) => {
                return proj_pipeline::grid_names(&operation.proj_string);
            }
            Self::Conversion { conversion, .. } => &conversion.parameter_values,
            Self::Transformation(transformation) => &transformation.parameter_values,
            Self::PointMotion(operation) => &operation.parameter_values,
            Self::Concatenated(ConcatenatedOperation { steps, .. })
            | Self::ProjBased(ProjBasedOperation { steps, .. }) => {
                return steps
                    .iter()
                    .flat_map(CoordinateOperation::file_names)
                    .collect();
            }
        };
        parameter_values
            .iter()
            .filter_map(|parameter_value| match &parameter_value.value {
                ParameterValue::Filename(file_name) => Some(file_name.as_str()),
                ParameterValue::Measure(_)
                | ParameterValue::Integer(_)
                | ParameterValue::Text(_) => None,
            })
            .collect()
    }

    pub fn grids_needed(&self) -> Vec<GridNeeded<'_>> {
        let mut file_names = self.file_names();
        file_names.sort_unstable();
        file_names.dedup();
        file_names
            .into_iter()
            .map(|file_name| GridNeeded {
                file_name,
                alternative: crate::horizontal_shift_grid::grid_alternative_for_file(file_name),
            })
            .collect()
    }
}

fn crs_qualifier(crs: &Crs) -> &'static str {
    match crs {
        Crs::Geodetic(_) | Crs::DerivedGeodetic(_) => " (geocentric)",
        Crs::Geographic(geographic) if geographic.coordinate_system.axes.len() == 2 => " (geog2D)",
        Crs::DerivedGeographic(derived) if derived.coordinate_system.axes.len() == 2 => " (geog2D)",
        Crs::Geographic(_) | Crs::DerivedGeographic(_) => " (geog3D)",
        Crs::Projected(_)
        | Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Compound(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => "",
    }
}

pub(crate) fn build_operation_name(operation_type: &str, source: &Crs, target: &Crs) -> String {
    let (mut source_qualifier, mut target_qualifier) = ("", "");
    if source.name() == target.name() {
        source_qualifier = crs_qualifier(source);
        target_qualifier = crs_qualifier(target);
        if source_qualifier == target_qualifier {
            source_qualifier = "";
            target_qualifier = "";
        }
    }
    format!(
        "{operation_type} from {}{source_qualifier} to {}{target_qualifier}",
        source.name(),
        target.name()
    )
}

pub(crate) fn modified_identifiers(
    identifiers: &[Identifier],
    inverse: bool,
    derived_from: bool,
) -> Vec<Identifier> {
    identifiers
        .iter()
        .map(|identifier| {
            let mut authority = identifier.code_space.clone();
            if derived_from {
                authority = format!("DERIVED_FROM({authority})");
            }
            if inverse {
                authority = match authority
                    .strip_prefix("INVERSE(")
                    .and_then(|rest| rest.strip_suffix(')'))
                {
                    Some(forward_authority) => forward_authority.to_string(),
                    None => format!("INVERSE({authority})"),
                };
            }
            Identifier::new(&authority, &identifier.code)
        })
        .collect()
}

pub(crate) fn inverse_method(method: &OperationMethod) -> OperationMethod {
    let name = match method.name.strip_prefix(INVERSE_OF) {
        Some(forward_name) => forward_name.to_string(),
        None => format!("{INVERSE_OF}{}", method.name),
    };
    OperationMethod {
        name,
        approximate_transverse_mercator: false,
        identifiers: modified_identifiers(&method.identifiers, true, false),
    }
}

fn split_on_plus_outside_quotes(name: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_string = false;
    let mut characters = name.char_indices();
    while let Some((index, character)) = characters.next() {
        if in_string {
            current.push(character);
            in_string = character != '\'';
        } else if index + 3 < name.len() && name[index..].starts_with(" + ") {
            tokens.push(std::mem::take(&mut current));
            characters.next();
            characters.next();
        } else {
            in_string = character == '\'';
            current.push(character);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

const AXIS_ORDER_CHANGE_2D_NAME: &str = "axis order change (2D)";
const AXIS_ORDER_CHANGE_3D_NAME: &str = "axis order change (geographic3D horizontal)";

fn inverse_conversion_name(forward_name: &str) -> String {
    // proj's createPropertiesForInverse for a conversion chained without its crs
    if forward_name.is_empty() {
        return String::new();
    }
    if !forward_name.starts_with(INVERSE_OF) && !forward_name.contains(" + ") {
        return format!("{INVERSE_OF}{forward_name}");
    }
    let tokens = split_on_plus_outside_quotes(forward_name);
    let inverted: Vec<String> = tokens
        .iter()
        .rev()
        .map(|token| match token.strip_prefix(INVERSE_OF) {
            Some(forward_token) => forward_token.to_string(),
            None if token == AXIS_ORDER_CHANGE_2D_NAME || token == AXIS_ORDER_CHANGE_3D_NAME => {
                token.clone()
            }
            None => format!("{INVERSE_OF}{token}"),
        })
        .collect();
    inverted.join(" + ")
}

pub(crate) fn unsplit_inverse_name(forward_name: &str) -> String {
    // createPropertiesForInverse names a transformation or concatenated operation without splitting its name on " + "
    if forward_name.contains(" + ") {
        return format!("{INVERSE_OF}'{forward_name}'");
    }
    match forward_name.strip_prefix(INVERSE_OF) {
        Some(inverted) => inverted
            .strip_prefix('\'')
            .and_then(|quoted| quoted.strip_suffix('\''))
            .unwrap_or(inverted)
            .to_string(),
        None => format!("{INVERSE_OF}{forward_name}"),
    }
}

pub(crate) fn inverse_transformation_name(
    forward_name: &str,
    source: &Crs,
    target: &Crs,
) -> String {
    let operation_type = "Transformation";
    if forward_name.is_empty()
        || forward_name == build_operation_name(operation_type, source, target)
    {
        return build_operation_name(operation_type, target, source);
    }
    unsplit_inverse_name(forward_name)
}

fn forward_identifiers(identifiers: &[Identifier]) -> Vec<Identifier> {
    // io.cpp buildId removes INVERSE() where an authority has it, and keeps any other authority
    identifiers
        .iter()
        .map(|identifier| {
            let authority = &identifier.code_space;
            let forward_authority = authority
                .strip_prefix("INVERSE(")
                .and_then(|rest| rest.strip_suffix(')'))
                .unwrap_or(authority);
            Identifier::new(forward_authority, &identifier.code)
        })
        .collect()
}

fn inverted_scale(parameter_values: &[OperationParameterValue]) -> Vec<OperationParameterValue> {
    // proj's inverse of a change of vertical unit divides one by the factor
    parameter_values
        .iter()
        .map(|parameter_value| match &parameter_value.value {
            ParameterValue::Measure(measure)
                if parameter_value.parameter.epsg_code() == PARAMETER_UNIT_CONVERSION_SCALAR =>
            {
                let factor = measure.si_value();
                OperationParameterValue {
                    parameter: parameter_value.parameter.clone(),
                    value: ParameterValue::Measure(Measure::new(
                        if factor == 0.0 { 0.0 } else { 1.0 / factor },
                        UnitOfMeasure::scale_unity(),
                    )),
                }
            }
            _ => parameter_value.clone(),
        })
        .collect()
}

impl Conversion {
    pub(in crate::iso19111) fn read_as_inverse_when_named_so(self) -> Result<Conversion, Error> {
        // io.cpp buildConversion reads a conversion and method both named "Inverse of " as the inverse of the conversion without those prefixes
        let (Some(name), Some(method_name)) = (
            self.name.strip_prefix(INVERSE_OF),
            self.method.name.strip_prefix(INVERSE_OF),
        ) else {
            return Ok(self);
        };
        Conversion {
            name: name.to_string(),
            identifiers: forward_identifiers(&self.identifiers),
            method: OperationMethod {
                name: method_name.to_string(),
                approximate_transverse_mercator: self.method.approximate_transverse_mercator,
                identifiers: forward_identifiers(&self.method.identifiers),
            },
            parameter_values: self.parameter_values,
            interpolation_crs: self.interpolation_crs,
        }
        .inverse()
    }

    pub fn inverse(&self) -> Result<Conversion, Error> {
        // proj's Conversion::inverse builds the vertical unit, height depth, geographic geocentric and geocentric latitude conversions again with the same method
        let method_code = epsg_code(&self.method.identifiers);
        let zero_factor = self.parameter_values.iter().any(|parameter_value| {
            parameter_value.parameter.epsg_code() == PARAMETER_UNIT_CONVERSION_SCALAR
                && matches!(&parameter_value.value, ParameterValue::Measure(measure) if measure.si_value() == 0.0)
        });
        if method_code == METHOD_CHANGE_VERTICAL_UNIT && zero_factor {
            return Err(Error::Factory {
                kind: "conversion",
                code: self.name.clone(),
                reason: "Invalid conversion factor".to_string(),
            });
        }
        let self_inverse = method_code == METHOD_GEOGRAPHIC_GEOCENTRIC
            || self.method.name == GEOGRAPHIC_GEOCENTRIC_LATITUDE;
        let inverse = match method_code {
            _ if self_inverse => Conversion {
                name: inverse_conversion_name(&self.name),
                interpolation_crs: self.interpolation_crs.clone(),
                identifiers: modified_identifiers(&self.identifiers, true, false),
                method: self.method.clone(),
                parameter_values: self.parameter_values.clone(),
            },
            METHOD_CHANGE_VERTICAL_UNIT
            | METHOD_CHANGE_VERTICAL_UNIT_WITHOUT_FACTOR
            | METHOD_HEIGHT_DEPTH_REVERSAL => Conversion {
                name: inverse_conversion_name(&self.name),
                interpolation_crs: self.interpolation_crs.clone(),
                identifiers: modified_identifiers(&self.identifiers, true, false),
                method: self.method.clone(),
                parameter_values: inverted_scale(&self.parameter_values),
            },
            // proj's InverseConversion, written as a Conversion with inverted names
            _ => Conversion {
                name: inverse_conversion_name(&self.name),
                interpolation_crs: self.interpolation_crs.clone(),
                identifiers: modified_identifiers(&self.identifiers, true, false),
                method: inverse_method(&self.method),
                parameter_values: self.parameter_values.clone(),
            },
        };
        Ok(inverse)
    }
}

fn negate(value: f64) -> f64 {
    // proj avoids writing -0
    if value == 0.0 { 0.0 } else { -value }
}

fn parameter_measure(parameter_values: &[OperationParameterValue], code: i32) -> Option<&Measure> {
    parameter_values
        .iter()
        .find(|parameter_value| parameter_value.parameter.epsg_code() == code)
        .and_then(|parameter_value| match &parameter_value.value {
            ParameterValue::Measure(measure) => Some(measure),
            ParameterValue::Integer(_) | ParameterValue::Filename(_) | ParameterValue::Text(_) => {
                None
            }
        })
}

fn contains_ignoring_case(text: &str, needle: &str) -> bool {
    text.to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

impl Transformation {
    pub fn inverse(&self) -> Result<Transformation, Error> {
        // proj's Transformation::inverseAsTransformation: negated parameters where the
        // method has a closed-form inverse, an "Inverse of" wrapper otherwise
        let method_code = epsg_code(&self.method.identifiers);
        let measure = |code: i32| {
            parameter_measure(&self.parameter_values, code).ok_or_else(|| Error::Factory {
                kind: "inverse of transformation",
                code: self.name.clone(),
                reason: format!("it has no EPSG parameter {code}"),
            })
        };
        let negated_si = |code: i32, unit: &UnitOfMeasure| -> Result<_, Error> {
            Ok(OperationParameterValue {
                parameter: epsg_parameter(code),
                value: ParameterValue::Measure(Measure::new(
                    negate(measure(code)?.si_value()),
                    unit.clone(),
                )),
            })
        };
        let negated_in_unit = |code: i32| -> Result<_, Error> {
            let forward = measure(code)?;
            Ok(OperationParameterValue {
                parameter: epsg_parameter(code),
                value: ParameterValue::Measure(Measure::new(
                    negate(forward.value),
                    forward.unit.clone(),
                )),
            })
        };
        let metre = UnitOfMeasure::metre();
        let translations = || -> Result<Vec<_>, Error> {
            [
                PARAMETER_X_AXIS_TRANSLATION,
                PARAMETER_Y_AXIS_TRANSLATION,
                PARAMETER_Z_AXIS_TRANSLATION,
            ]
            .into_iter()
            .map(|code| negated_si(code, &metre))
            .collect()
        };
        let is_geocentric_translation =
            (contains_ignoring_case(&self.method.name, "Geocentric translations")
                && !contains_ignoring_case(&self.method.name, "grid"))
                || matches!(
                    method_code,
                    METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC
                        | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D
                        | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D
                );
        let offsets = |codes: &[i32]| -> Result<Vec<_>, Error> {
            codes.iter().map(|code| negated_in_unit(*code)).collect()
        };
        let negated_parameters = if is_geocentric_translation {
            Some(translations()?)
        } else {
            match method_code {
                METHOD_MOLODENSKY | METHOD_ABRIDGED_MOLODENSKY => {
                    let mut values = translations()?;
                    values.push(negated_si(PARAMETER_SEMI_MAJOR_AXIS_DIFFERENCE, &metre)?);
                    values.push(negated_si(
                        PARAMETER_FLATTENING_DIFFERENCE,
                        &UnitOfMeasure::scale_unity(),
                    )?);
                    Some(values)
                }
                METHOD_LONGITUDE_ROTATION => Some(offsets(&[PARAMETER_LONGITUDE_OFFSET])?),
                METHOD_GEOGRAPHIC_2D_OFFSETS => Some(offsets(&[
                    PARAMETER_LATITUDE_OFFSET,
                    PARAMETER_LONGITUDE_OFFSET,
                ])?),
                METHOD_GEOGRAPHIC_3D_OFFSETS => Some(offsets(&[
                    PARAMETER_LATITUDE_OFFSET,
                    PARAMETER_LONGITUDE_OFFSET,
                    PARAMETER_VERTICAL_OFFSET,
                ])?),
                METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS => Some(offsets(&[
                    PARAMETER_LATITUDE_OFFSET,
                    PARAMETER_LONGITUDE_OFFSET,
                    PARAMETER_GEOID_HEIGHT,
                ])?),
                METHOD_CARTESIAN_GRID_OFFSETS => Some(offsets(&[
                    PARAMETER_EASTING_OFFSET,
                    PARAMETER_NORTHING_OFFSET,
                ])?),
                METHOD_VERTICAL_OFFSET => Some(offsets(&[PARAMETER_VERTICAL_OFFSET])?),
                METHOD_CHANGE_VERTICAL_UNIT => Some(inverted_scale(&self.parameter_values)),
                _ => None,
            }
        };
        let name = inverse_transformation_name(&self.name, &self.source_crs, &self.target_crs);
        let identifiers = modified_identifiers(&self.identifiers, true, false);
        let inverse = match negated_parameters {
            Some(parameter_values) => Transformation {
                name,
                identifiers,
                remarks: self.remarks.clone(),
                domains: self.domains.clone(),
                source_crs: self.target_crs.clone(),
                target_crs: self.source_crs.clone(),
                interpolation_crs: None,
                method: self.method.clone(),
                parameter_values,
                // proj's createLongitudeRotation sets buildAccuracyZero
                accuracies: if method_code == METHOD_LONGITUDE_ROTATION {
                    vec!["0".to_string()]
                } else {
                    self.accuracies.clone()
                },
                is_inverse_transformation: false,
                operation_version: None,
            },
            None => Transformation {
                name,
                identifiers,
                remarks: self.remarks.clone(),
                domains: self.domains.clone(),
                source_crs: self.target_crs.clone(),
                target_crs: self.source_crs.clone(),
                interpolation_crs: self.interpolation_crs.clone(),
                method: inverse_method(&self.method),
                parameter_values: self.parameter_values.clone(),
                accuracies: self.accuracies.clone(),
                is_inverse_transformation: !self.is_inverse_transformation,
                operation_version: None,
            },
        };
        Ok(inverse)
    }

    pub(crate) fn as_written(&self) -> Cow<'_, Self> {
        // proj's InverseTransformation export writes the helmert of createApproximateInverseIfPossible when there is one
        self.approximate_helmert()
            .map_or(Cow::Borrowed(self), Cow::Owned)
    }

    pub(crate) fn approximate_helmert(&self) -> Option<Transformation> {
        // proj's createApproximateInverseIfPossible, applied to the forward of an InverseTransformation
        if !self.is_inverse_transformation {
            return None;
        }
        let method = inverse_method(&self.method);
        let method_code = epsg_code(&method.identifiers);
        let parameter_count = self.parameter_values.len();
        let time_dependent = contains_ignoring_case(&method.name, "time dependent")
            || contains_ignoring_case(&method.name, "time-dependent");
        let seven_parameters = matches!(
            helmert_method_kind(&method, parameter_count),
            Some(HelmertMethodKind::CoordinateFrame | HelmertMethodKind::PositionVector)
        ) && !time_dependent;
        let named_helmert = contains_ignoring_case(&method.name, "Coordinate Frame")
            || contains_ignoring_case(&method.name, "Position Vector");
        // epsg methods 1053 to 1058 are the time-dependent position vector and coordinate frame methods
        let fifteen_parameters = (parameter_count == 15 && named_helmert && time_dependent)
            || (1053..=1058).contains(&method_code);
        if !seven_parameters && !fifteen_parameters {
            return None;
        }
        // proj's parameterValueNumeric reads a missing parameter as 0
        let value_in = |code: i32, unit: &UnitOfMeasure| {
            parameter_measure(&self.parameter_values, code)
                .map_or(0.0, |measure| measure.convert_to_unit(unit))
        };
        let measured = |code: i32, value: f64, unit: UnitOfMeasure| OperationParameterValue {
            parameter: epsg_parameter(code),
            value: ParameterValue::Measure(Measure::new(value, unit)),
        };
        let metre = UnitOfMeasure::metre();
        let arc_second = UnitOfMeasure::arc_second();
        let mut negated_units = vec![
            (PARAMETER_X_AXIS_TRANSLATION, metre.clone()),
            (PARAMETER_Y_AXIS_TRANSLATION, metre.clone()),
            (PARAMETER_Z_AXIS_TRANSLATION, metre),
            (PARAMETER_X_AXIS_ROTATION, arc_second.clone()),
            (PARAMETER_Y_AXIS_ROTATION, arc_second.clone()),
            (PARAMETER_Z_AXIS_ROTATION, arc_second),
            (
                PARAMETER_SCALE_DIFFERENCE,
                UnitOfMeasure::parts_per_million(),
            ),
        ];
        if fifteen_parameters {
            let metre_per_year = UnitOfMeasure::metre_per_year();
            let arc_second_per_year = UnitOfMeasure::arc_second_per_year();
            let parts_per_million_per_year = UnitOfMeasure::parts_per_million_per_year();
            negated_units.extend([
                (PARAMETER_RATE_X_AXIS_TRANSLATION, metre_per_year.clone()),
                (PARAMETER_RATE_Y_AXIS_TRANSLATION, metre_per_year.clone()),
                (PARAMETER_RATE_Z_AXIS_TRANSLATION, metre_per_year),
                (PARAMETER_RATE_X_AXIS_ROTATION, arc_second_per_year.clone()),
                (PARAMETER_RATE_Y_AXIS_ROTATION, arc_second_per_year.clone()),
                (PARAMETER_RATE_Z_AXIS_ROTATION, arc_second_per_year),
                (PARAMETER_RATE_SCALE_DIFFERENCE, parts_per_million_per_year),
            ]);
        }
        let mut parameter_values: Vec<OperationParameterValue> = negated_units
            .into_iter()
            .map(|(code, unit)| measured(code, negate(value_in(code, &unit)), unit))
            .collect();
        if fifteen_parameters {
            let year = UnitOfMeasure::year();
            parameter_values.push(measured(
                PARAMETER_REFERENCE_EPOCH,
                value_in(PARAMETER_REFERENCE_EPOCH, &year),
                year,
            ));
        }
        let exact = [
            PARAMETER_X_AXIS_ROTATION,
            PARAMETER_Y_AXIS_ROTATION,
            PARAMETER_Z_AXIS_ROTATION,
            PARAMETER_SCALE_DIFFERENCE,
            PARAMETER_RATE_X_AXIS_ROTATION,
            PARAMETER_RATE_Y_AXIS_ROTATION,
            PARAMETER_RATE_Z_AXIS_ROTATION,
            PARAMETER_RATE_SCALE_DIFFERENCE,
        ]
        .into_iter()
        .all(|code| {
            parameter_measure(&self.parameter_values, code)
                .is_none_or(|measure| measure.value == 0.0)
        });
        let name = if exact {
            self.name.clone()
        } else {
            format!("{} (approx. inversion)", self.name)
        };
        let method_identifiers = if method_code == 0 {
            Vec::new()
        } else {
            vec![Identifier::new("EPSG", &method_code.to_string())]
        };
        Some(Transformation {
            name,
            identifiers: self.identifiers.clone(),
            remarks: self.remarks.clone(),
            domains: self.domains.clone(),
            source_crs: self.source_crs.clone(),
            target_crs: self.target_crs.clone(),
            interpolation_crs: None,
            method: OperationMethod {
                name: method.name,
                approximate_transverse_mercator: false,
                identifiers: method_identifiers,
            },
            parameter_values,
            accuracies: self.accuracies.clone(),
            is_inverse_transformation: false,
            operation_version: None,
        })
    }
}

#[cfg(all(test, feature = "registry"))]
mod tests {
    use super::*;
    use crate::iso19111::authority_factory::create_coordinate_operation;
    use crate::iso19111::coordinate_system::EllipsoidalCs;
    use crate::iso19111::crs::GeographicCrs;
    use crate::iso19111::datum::{
        Ellipsoid, EllipsoidShape, GeodeticDatum, GeodeticReferenceFrame, PrimeMeridian,
    };
    use crate::registry::OperationCode;

    fn geographic(name: &str) -> Crs {
        let ellipsoid = Ellipsoid {
            name: "GRS 1980".to_string(),
            identifiers: Vec::new(),
            semi_major_axis: Measure::new(6_378_137.0, UnitOfMeasure::metre()),
            shape: EllipsoidShape::InverseFlattening(298.257_222_101),
            celestial_body: crate::iso19111::datum::EARTH.to_string(),
        };
        Crs::Geographic(GeographicCrs {
            name: name.to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            deprecated: false,
            datum: GeodeticDatum::ReferenceFrame(Arc::new(GeodeticReferenceFrame {
                name: name.to_string(),
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                anchor: None,
                anchor_epoch: None,
                ellipsoid,
                prime_meridian: PrimeMeridian::greenwich(),
                dynamic: None,
            })),
            coordinate_system: EllipsoidalCs::latitude_longitude(&UnitOfMeasure::degree()),
            coordinate_system_is_implicit: false,
            wkt1_compound_form: None,
        })
    }

    #[test]
    fn inverse_names_follow_proj() {
        let a = geographic("A");
        let b = geographic("B");
        assert_eq!(
            inverse_transformation_name("ED50 to WGS 84 (18)", &a, &b),
            "Inverse of ED50 to WGS 84 (18)"
        );
        assert_eq!(inverse_transformation_name("Inverse of X", &a, &b), "X");
        assert_eq!(inverse_transformation_name("Inverse of 'X'", &a, &b), "X");
        assert_eq!(
            inverse_transformation_name("Transformation from A to B", &a, &b),
            "Transformation from B to A"
        );
        assert_eq!(inverse_conversion_name("TM35FIN"), "Inverse of TM35FIN");
        assert_eq!(inverse_conversion_name("Inverse of TM35FIN"), "TM35FIN");
        assert_eq!(
            inverse_conversion_name("Inverse of P + Q"),
            "Inverse of Q + P"
        );
    }

    #[test]
    fn inverse_identifiers_wrap_and_unwrap_the_authority() {
        let forward = [Identifier::new("EPSG", "1311")];
        let inverse = modified_identifiers(&forward, true, false);
        assert_eq!(inverse, [Identifier::new("INVERSE(EPSG)", "1311")]);
        assert_eq!(modified_identifiers(&inverse, true, false), forward);
        assert_eq!(
            modified_identifiers(&forward, true, true),
            [Identifier::new("INVERSE(DERIVED_FROM(EPSG))", "1311")]
        );
    }

    #[test]
    fn change_of_vertical_unit_with_a_zero_factor_has_no_inverse() {
        let unit_change = |factor: f64| Conversion {
            name: "Change of vertical unit".to_string(),
            interpolation_crs: None,
            identifiers: Vec::new(),
            method: OperationMethod {
                name: "Change of Vertical Unit".to_string(),
                approximate_transverse_mercator: false,
                identifiers: vec![Identifier::new(
                    "EPSG",
                    &METHOD_CHANGE_VERTICAL_UNIT.to_string(),
                )],
            },
            parameter_values: vec![OperationParameterValue {
                parameter: epsg_parameter(PARAMETER_UNIT_CONVERSION_SCALAR),
                value: ParameterValue::Measure(Measure::new(factor, UnitOfMeasure::scale_unity())),
            }],
        };
        // conversion.cpp Conversion::inverse throws "Invalid conversion factor"
        let error = unit_change(0.0).inverse().unwrap_err().to_string();
        assert!(error.contains("Invalid conversion factor"), "{error}");
        let inverse = unit_change(0.3048).inverse().unwrap();
        assert!(matches!(
            &inverse.parameter_values[0].value,
            ParameterValue::Measure(measure) if (measure.value - 1.0 / 0.3048).abs() < 1e-12
        ));
    }

    #[test]
    fn inverse_of_a_helmert_is_equivalent_only_to_another_inverse_on_its_left() {
        let CoordinateOperation::Transformation(forward) =
            create_coordinate_operation(OperationCode::Epsg(9189)).unwrap()
        else {
            panic!("EPSG:9189 is a transformation");
        };
        let inverse_transformation = forward.inverse().unwrap();
        let plain = CoordinateOperation::Transformation(Transformation {
            is_inverse_transformation: false,
            ..inverse_transformation.clone()
        });
        let inverse = CoordinateOperation::Transformation(inverse_transformation);
        // InverseCoordinateOperation::_isEquivalentTo is false against a plain Transformation, which compares only methods and values
        assert!(!inverse.is_equivalent_to(&plain));
        assert!(plain.is_equivalent_to(&inverse));
        let other_inverse = CoordinateOperation::Transformation(forward.inverse().unwrap());
        assert!(inverse.is_equivalent_to(&other_inverse));
    }

    #[test]
    fn inverse_of_a_time_dependent_helmert_writes_its_negated_parameters_in_proj_units() {
        let CoordinateOperation::Transformation(forward) =
            create_coordinate_operation(OperationCode::Epsg(6276)).unwrap()
        else {
            panic!("EPSG:6276 is a transformation");
        };
        let inverse = CoordinateOperation::Transformation(forward.inverse().unwrap());
        let written: serde_json::Value =
            serde_json::from_str(&inverse.to_projjson().unwrap()).unwrap();
        let written_fields: serde_json::Map<String, serde_json::Value> =
            ["name", "method", "parameters", "id"]
                .into_iter()
                .map(|key| (key.to_string(), written[key].clone()))
                .collect();
        // projinfo -s EPSG:4938 -t EPSG:5332 -o PROJJSON --spatial-test intersects -q, the name, method, parameters and id of the first operation, with PROJ 9.9.1
        let expected = r#"{"name":"Inverse of ITRF2008 to GDA94 (1) (approx. inversion)","method":{"name":"Time-dependent Coordinate Frame rotation (geocen)","id":{"authority":"EPSG","code":1056}},"parameters":[{"name":"X-axis translation","value":0.08468,"unit":"metre","id":{"authority":"EPSG","code":8605}},{"name":"Y-axis translation","value":0.01942,"unit":"metre","id":{"authority":"EPSG","code":8606}},{"name":"Z-axis translation","value":-0.03201,"unit":"metre","id":{"authority":"EPSG","code":8607}},{"name":"X-axis rotation","value":0.0004254,"unit":{"type":"AngularUnit","name":"arc-second","conversion_factor":4.84813681109536e-06},"id":{"authority":"EPSG","code":8608}},{"name":"Y-axis rotation","value":-0.0022578,"unit":{"type":"AngularUnit","name":"arc-second","conversion_factor":4.84813681109536e-06},"id":{"authority":"EPSG","code":8609}},{"name":"Z-axis rotation","value":-0.0024015,"unit":{"type":"AngularUnit","name":"arc-second","conversion_factor":4.84813681109536e-06},"id":{"authority":"EPSG","code":8610}},{"name":"Scale difference","value":-0.00971,"unit":{"type":"ScaleUnit","name":"parts per million","conversion_factor":1e-06},"id":{"authority":"EPSG","code":8611}},{"name":"Rate of change of X-axis translation","value":-0.00142,"unit":{"type":"LinearUnit","name":"metres per year","conversion_factor":3.16887651727315e-08},"id":{"authority":"EPSG","code":1040}},{"name":"Rate of change of Y-axis translation","value":-0.00134,"unit":{"type":"LinearUnit","name":"metres per year","conversion_factor":3.16887651727315e-08},"id":{"authority":"EPSG","code":1041}},{"name":"Rate of change of Z-axis translation","value":-0.0009,"unit":{"type":"LinearUnit","name":"metres per year","conversion_factor":3.16887651727315e-08},"id":{"authority":"EPSG","code":1042}},{"name":"Rate of change of X-axis rotation","value":-0.0015461,"unit":{"type":"AngularUnit","name":"arc-seconds per year","conversion_factor":1.53631468932076e-13},"id":{"authority":"EPSG","code":1043}},{"name":"Rate of change of Y-axis rotation","value":-0.001182,"unit":{"type":"AngularUnit","name":"arc-seconds per year","conversion_factor":1.53631468932076e-13},"id":{"authority":"EPSG","code":1044}},{"name":"Rate of change of Z-axis rotation","value":-0.0011551,"unit":{"type":"AngularUnit","name":"arc-seconds per year","conversion_factor":1.53631468932076e-13},"id":{"authority":"EPSG","code":1045}},{"name":"Rate of change of Scale difference","value":-0.000109,"unit":{"type":"ScaleUnit","name":"parts per million per year","conversion_factor":3.16887651727315e-14},"id":{"authority":"EPSG","code":1046}},{"name":"Parameter reference epoch","value":1994,"unit":{"type":"TimeUnit","name":"year","conversion_factor":31556925.445},"id":{"authority":"EPSG","code":1047}}],"id":{"authority":"INVERSE(EPSG)","code":6276}}"#;
        assert_eq!(
            serde_json::Value::Object(written_fields),
            serde_json::from_str::<serde_json::Value>(expected).unwrap()
        );
    }
}
