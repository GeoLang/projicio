// adapted from PROJ src/iso19111/operation/concatenatedoperation.cpp, singleoperation.cpp, oputils.cpp, coordinateoperation.cpp and coordinateoperationfactory.cpp (MIT), see LICENSES/PROJ-MIT.txt

#[cfg(feature = "registry")]
mod search_only;
#[cfg(feature = "registry")]
pub(crate) use search_only::{
    BALLPARK_VERTICAL_TRANSFORMATION, candidates_equivalent, concatenate, crs_equivalent,
    is_null_transformation, operations_strictly_equivalent,
};

use super::execution::ExecutionPlan;
use super::extent::AreaOfUse;
use super::synthesized::axis_order_reversal;
use crate::Error;
use crate::iso19111::common::epsg_code;
use crate::iso19111::coordinate_operation::{
    build_operation_name, modified_identifiers, unsplit_inverse_name,
};
use crate::iso19111::method_and_parameter_codes::{
    METHOD_AXIS_ORDER_REVERSAL_2D, METHOD_AXIS_ORDER_REVERSAL_3D,
};
use crate::iso19111::operation::Conversion;
use crate::iso19111::{
    ConcatenatedOperation, CoordinateEpochs, CoordinateOperation, Crs, PointMotionOperation,
    ProjBasedOperation, ProjStringOperation, proj_to_string, rounded_epoch_in_decimal_year,
};

pub(crate) const BALLPARK_GEOCENTRIC_TRANSLATION: &str = "Ballpark geocentric translation";
pub(crate) const NULL_GEOGRAPHIC_OFFSET: &str = "Null geographic offset";
pub(crate) const NULL_GEOCENTRIC_TRANSLATION: &str = "Null geocentric translation";
pub(crate) const BALLPARK_GEOGRAPHIC_OFFSET: &str = "Ballpark geographic offset";
pub(crate) const INVERSE_OF: &str = "Inverse of ";
const AXIS_ORDER_CHANGE_2D_NAME: &str = "axis order change (2D)";
const AXIS_ORDER_CHANGE_3D_NAME: &str = "axis order change (geographic3D horizontal)";
// proj's getAccuracy gives -1 for an operation of unknown accuracy
pub(crate) const UNKNOWN_ACCURACY: f64 = -1.0;

#[derive(Debug, Clone, PartialEq)]
pub struct CandidateOperation {
    pub(crate) operation: CoordinateOperation,
    pub(crate) has_ballpark_transformation: bool,
    // proj's computedName_: the name joins the step names and is rebuilt on inversion
    computed_name: bool,
    // proj's InverseTransformation keeps the operation it inverts and gives it back when inverted, one entry per step
    inverted_steps: Vec<Option<CoordinateOperation>>,
    coordinate_epoch: Option<f64>,
}

crate::iso19111::saved::saved_struct!(CandidateOperation {
    operation,
    has_ballpark_transformation,
    computed_name,
    inverted_steps,
    coordinate_epoch
});

fn step_inverse(
    step: &CoordinateOperation,
    inverted: &Option<CoordinateOperation>,
) -> Result<CoordinateOperation, Error> {
    match inverted {
        Some(original) => Ok(original.clone()),
        None => inverse_step(step),
    }
}

impl CandidateOperation {
    pub(crate) fn new(operation: CoordinateOperation) -> Self {
        let inverted_steps = vec![None; steps_of(&operation).len()];
        Self {
            operation,
            has_ballpark_transformation: false,
            computed_name: false,
            inverted_steps,
            coordinate_epoch: None,
        }
    }

    pub fn at_epoch(mut self, epoch: f64) -> Self {
        self.coordinate_epoch = Some(epoch);
        self
    }

    pub fn operation(&self) -> &CoordinateOperation {
        &self.operation
    }

    pub fn has_ballpark_transformation(&self) -> bool {
        self.has_ballpark_transformation
    }

    pub fn name(&self) -> &str {
        self.operation.name()
    }

    pub fn source_crs(&self) -> &Crs {
        self.operation.source_crs()
    }

    pub fn target_crs(&self) -> &Crs {
        self.operation.target_crs()
    }

    pub fn accuracy(&self) -> Option<f64> {
        let accuracy = accuracy_of(&self.operation);
        (accuracy >= 0.0).then_some(accuracy)
    }

    pub fn area_of_use(&self) -> Option<AreaOfUse> {
        extent_of(&self.operation).area
    }

    pub fn steps(&self) -> &[CoordinateOperation] {
        steps_of(&self.operation)
    }

    pub fn convert(&self, point: [f64; 3]) -> Result<[f64; 3], Error> {
        // a point in the source CRS's units and axis order, through the grids registered in horizontal_shift_grid
        ExecutionPlan::new(self)
            .map_err(|error| error.into_error(self.name()))?
            .run(point, self.coordinate_epoch)
    }

    pub(crate) fn grid_file_names(&self) -> Vec<String> {
        self.operation
            .grids_needed()
            .iter()
            .map(|grid| grid.file_name.to_string())
            .collect()
    }

    pub fn inverse(&self) -> Result<Self, Error> {
        let mut steps = Vec::new();
        let mut inverted_steps = Vec::new();
        for (step, inverted) in self.steps().iter().zip(&self.inverted_steps).rev() {
            steps.push(step_inverse(step, inverted)?);
            inverted_steps.push(Some(step.clone()));
        }
        let operation = match &self.operation {
            CoordinateOperation::Concatenated(concatenated) => {
                let name = if self.computed_name {
                    concatenated_name(&steps)
                } else {
                    inverse_name(&self.operation)
                };
                CoordinateOperation::Concatenated(ConcatenatedOperation {
                    name,
                    identifiers: modified_identifiers(&concatenated.identifiers, true, false),
                    remarks: concatenated.remarks.clone(),
                    domains: concatenated.domains.clone(),
                    source_crs: concatenated.target_crs.clone(),
                    target_crs: concatenated.source_crs.clone(),
                    steps,
                    accuracies: concatenated.accuracies.clone(),
                })
            }
            _ => steps.pop().expect("a single operation has one step"),
        };
        Ok(Self {
            operation,
            has_ballpark_transformation: self.has_ballpark_transformation,
            computed_name: self.computed_name,
            inverted_steps,
            coordinate_epoch: self.coordinate_epoch,
        })
    }
}

pub(crate) fn steps_of(operation: &CoordinateOperation) -> &[CoordinateOperation] {
    match operation {
        CoordinateOperation::Concatenated(concatenated) => &concatenated.steps,
        single => std::slice::from_ref(single),
    }
}

pub(crate) fn concatenated_name(steps: &[CoordinateOperation]) -> String {
    // proj's computeConcatenatedName
    steps
        .iter()
        .map(|step| match step.name() {
            "" => "unnamed",
            name => name,
        })
        .collect::<Vec<_>>()
        .join(" + ")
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

fn inverse_name(operation: &CoordinateOperation) -> String {
    // proj's createPropertiesForInverse
    let forward_name = operation.name();
    let is_transformation = matches!(operation, CoordinateOperation::Transformation(_));
    let is_concatenated = matches!(operation, CoordinateOperation::Concatenated(_));
    let operation_type = [
        BALLPARK_GEOCENTRIC_TRANSLATION,
        BALLPARK_GEOGRAPHIC_OFFSET,
        NULL_GEOGRAPHIC_OFFSET,
        NULL_GEOCENTRIC_TRANSLATION,
    ]
    .into_iter()
    .find(|prefix| forward_name.starts_with(prefix))
    .unwrap_or(
        if is_transformation || forward_name.starts_with("Transformation from ") {
            "Transformation"
        } else if matches!(operation, CoordinateOperation::Conversion { .. }) {
            "Conversion"
        } else {
            "Operation"
        },
    );
    let source = operation.source_crs();
    let target = operation.target_crs();
    if !forward_name.is_empty() {
        let tokenized = !is_transformation
            && !is_concatenated
            && (forward_name.starts_with(INVERSE_OF) || forward_name.contains(" + "));
        if tokenized {
            let tokens = split_on_plus_outside_quotes(forward_name);
            return tokens
                .iter()
                .rev()
                .map(|token| match token.strip_prefix(INVERSE_OF) {
                    Some(forward_token) => forward_token.to_string(),
                    None if token == AXIS_ORDER_CHANGE_2D_NAME
                        || token == AXIS_ORDER_CHANGE_3D_NAME =>
                    {
                        token.clone()
                    }
                    None => format!("{INVERSE_OF}{token}"),
                })
                .collect::<Vec<_>>()
                .join(" + ");
        }
        if forward_name != build_operation_name(operation_type, source, target) {
            return unsplit_inverse_name(forward_name);
        }
    }
    build_operation_name(operation_type, target, source)
}

pub(crate) fn inverse_step(step: &CoordinateOperation) -> Result<CoordinateOperation, Error> {
    let name = inverse_name(step);
    match step {
        // proj's Conversion::inverse gives an axis order reversal the name of the forward one
        CoordinateOperation::Conversion {
            conversion,
            source_crs,
            target_crs,
        } if matches!(
            epsg_code(&conversion.method.identifiers),
            METHOD_AXIS_ORDER_REVERSAL_2D | METHOD_AXIS_ORDER_REVERSAL_3D
        ) =>
        {
            let three_dimensional =
                epsg_code(&conversion.method.identifiers) == METHOD_AXIS_ORDER_REVERSAL_3D;
            Ok(axis_order_reversal(three_dimensional, target_crs, source_crs).operation)
        }
        CoordinateOperation::Conversion {
            conversion,
            source_crs,
            target_crs,
        } => Ok(CoordinateOperation::Conversion {
            conversion: Conversion {
                name,
                ..conversion.inverse()?
            },
            source_crs: target_crs.clone(),
            target_crs: source_crs.clone(),
        }),
        CoordinateOperation::Transformation(transformation) => {
            let mut inverse = transformation.inverse()?;
            inverse.name = name;
            Ok(CoordinateOperation::Transformation(inverse))
        }
        CoordinateOperation::Concatenated(_) => {
            Ok(CandidateOperation::new(step.clone()).inverse()?.operation)
        }
        CoordinateOperation::PointMotion(point_motion) => Ok(CoordinateOperation::PointMotion(
            point_motion_inverse(point_motion),
        )),
        CoordinateOperation::ProjBased(proj_based) => {
            // proj's PROJBasedOperation::inverse keeps the forward steps and flips inverse_
            Ok(CoordinateOperation::ProjBased(ProjBasedOperation {
                name,
                source_crs: proj_based.target_crs.clone(),
                target_crs: proj_based.source_crs.clone(),
                inverse: !proj_based.inverse,
                ..proj_based.clone()
            }))
        }
        CoordinateOperation::ProjString(operation) => {
            Ok(CoordinateOperation::ProjString(ProjStringOperation {
                name,
                ..operation.inverse()?
            }))
        }
    }
}

pub(super) fn point_motion_name(name: &str, epochs: CoordinateEpochs) -> String {
    // proj's PointMotionOperation::cloneWithEpochs and inverse rename the operation after its epochs
    let base = name.split(" from epoch ").next().unwrap_or(name);
    format!(
        "{base} from epoch {} to epoch {}",
        proj_to_string(rounded_epoch_in_decimal_year(epochs.source), 15),
        proj_to_string(rounded_epoch_in_decimal_year(epochs.target), 15)
    )
}

fn point_motion_inverse(point_motion: &PointMotionOperation) -> PointMotionOperation {
    // proj's PointMotionOperation::inverse swaps the epochs, and is a plain copy without them
    let Some(epochs) = point_motion.coordinate_epochs else {
        return point_motion.clone();
    };
    let swapped = CoordinateEpochs {
        source: epochs.target,
        target: epochs.source,
    };
    PointMotionOperation {
        name: point_motion_name(&point_motion.name, swapped),
        coordinate_epochs: Some(swapped),
        ..point_motion.clone()
    }
}

pub(crate) fn accuracy_of(operation: &CoordinateOperation) -> f64 {
    // proj's getAccuracy
    if matches!(operation, CoordinateOperation::Conversion { .. }) {
        return 0.0;
    }
    match operation.accuracies().first() {
        Some(accuracy) => accuracy.parse().unwrap_or(UNKNOWN_ACCURACY),
        None => match operation {
            CoordinateOperation::Concatenated(concatenated) => {
                accuracy_of_steps(&concatenated.steps)
            }
            _ => UNKNOWN_ACCURACY,
        },
    }
}

pub(crate) fn accuracy_of_steps(steps: &[CoordinateOperation]) -> f64 {
    // proj's getAccuracy over a step list, without its ETRS89 no-op special case
    let mut accuracy = UNKNOWN_ACCURACY;
    for step in steps {
        let step_accuracy = accuracy_of(step);
        if step_accuracy < 0.0 {
            return UNKNOWN_ACCURACY;
        }
        if accuracy < 0.0 {
            accuracy = 0.0;
        }
        accuracy += step_accuracy;
    }
    accuracy
}

pub(crate) struct OperationExtent {
    pub(crate) area: Option<AreaOfUse>,
    pub(crate) empty_intersection: bool,
}

pub(crate) fn extent_of(operation: &CoordinateOperation) -> OperationExtent {
    // proj's getExtent, where a conversion counts as valid over the world
    if matches!(operation, CoordinateOperation::Conversion { .. }) {
        return OperationExtent {
            area: Some(AreaOfUse::world()),
            empty_intersection: false,
        };
    }
    if let Some(area) = AreaOfUse::from_domains(operation_domains(operation)) {
        return OperationExtent {
            area: Some(area),
            empty_intersection: false,
        };
    }
    match operation {
        CoordinateOperation::Concatenated(concatenated) => extent_of_steps(&concatenated.steps),
        _ => OperationExtent {
            area: None,
            empty_intersection: false,
        },
    }
}

pub(crate) fn operation_domains(
    operation: &CoordinateOperation,
) -> &[crate::iso19111::common::ObjectDomain] {
    match operation {
        CoordinateOperation::Conversion { .. } => &[],
        CoordinateOperation::Transformation(transformation) => &transformation.domains,
        CoordinateOperation::PointMotion(point_motion) => &point_motion.domains,
        CoordinateOperation::Concatenated(concatenated) => &concatenated.domains,
        CoordinateOperation::ProjBased(proj_based) => &proj_based.domains,
        CoordinateOperation::ProjString(operation) => &operation.domains,
    }
}

pub(crate) fn extent_of_steps(steps: &[CoordinateOperation]) -> OperationExtent {
    let mut result: Option<AreaOfUse> = None;
    for step in steps {
        let step_extent = extent_of(step);
        let Some(step_area) = step_extent.area else {
            if step_extent.empty_intersection {
                return step_extent;
            }
            continue;
        };
        result = match result {
            None => Some(step_area),
            Some(area) => match area.intersection(&step_area) {
                Some(intersection) => Some(intersection),
                None => {
                    return OperationExtent {
                        area: None,
                        empty_intersection: true,
                    };
                }
            },
        };
    }
    OperationExtent {
        area: result,
        empty_intersection: false,
    }
}

#[cfg(all(test, feature = "registry"))]
mod tests {
    use super::*;

    fn time_dependent_fixture(file_name: &str) -> String {
        let path = format!(
            "{}/tests/data/datum_transformation/{file_name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn cct_rows(file_name: &str) -> Vec<[f64; 4]> {
        time_dependent_fixture(file_name)
            .lines()
            .map(|line| {
                let values: Vec<f64> = line
                    .split_whitespace()
                    .map(|value| value.parse().unwrap())
                    .collect();
                <[f64; 4]>::try_from(values).unwrap()
            })
            .collect()
    }

    fn assert_row_matches(
        operation: &CandidateOperation,
        given: &[f64; 4],
        expected: &[f64; 4],
        label: &str,
    ) {
        let [latitude, longitude, height] = operation
            .clone()
            .at_epoch(given[3])
            .convert([given[0], given[1], given[2]])
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(
            (latitude - expected[0]).abs() < 1e-9
                && (longitude - expected[1]).abs() < 1e-9
                && (height - expected[2]).abs() < 1e-3,
            "{label}: got {latitude} {longitude} {height}, cct {expected:?}"
        );
    }

    #[test]
    fn time_dependent_geographic_operations_run_at_each_epoch_as_cct() {
        for method_code in [1054, 1058] {
            let name = format!("method_{method_code}");
            let forward = CandidateOperation::new(
                CoordinateOperation::from_projjson(&time_dependent_fixture(&format!(
                    "{name}.json"
                )))
                .unwrap(),
            );
            let inverse = forward.inverse().unwrap();
            let input = cct_rows(&format!("{name}.input.txt"));
            let forward_rows = cct_rows(&format!("{name}.cct_forward.txt"));
            let inverse_rows = cct_rows(&format!("{name}.cct_inverse.txt"));
            assert_eq!(input.len(), forward_rows.len());
            for (given, expected) in input.iter().zip(&forward_rows) {
                assert_row_matches(&forward, given, expected, &format!("{name} forward"));
            }
            for (given, expected) in forward_rows.iter().zip(&inverse_rows) {
                assert_row_matches(&inverse, given, expected, &format!("{name} inverse"));
            }
        }
    }

    fn parsed_helmert_writes_and_runs(
        file_name: &str,
        point: [f64; 3],
        epoch: Option<f64>,
        proj_string: &str,
        expected: [f64; 3],
    ) {
        let operation =
            CoordinateOperation::from_projjson(&time_dependent_fixture(file_name)).unwrap();
        assert_eq!(
            crate::operation_factory::proj_string_text(&operation).unwrap(),
            proj_string,
            "{file_name}"
        );
        let mut candidate = CandidateOperation::new(operation);
        if let Some(epoch) = epoch {
            candidate = candidate.at_epoch(epoch);
        }
        let converted = candidate.convert(point).unwrap();
        assert!(
            converted
                .iter()
                .zip(expected)
                .all(|(got, want)| (got - want).abs() < 1e-6),
            "{file_name}: {converted:?} is not {expected:?}"
        );
    }

    #[test]
    fn parsed_inverse_helmert_matched_by_name_writes_and_runs_as_proj_runs_the_registered_inverse()
    {
        // EPSG:5900 with its CRSs swapped and the method "Inverse of Time-dependent Position Vector tfm (geocentric)", INVERSE(EPSG):1053
        parsed_helmert_writes_and_runs(
            "parsed_inverse_time_dependent_position_vector.json",
            [4_000_000.0, 1_000_000.0, 4_800_000.0],
            Some(2010.0),
            // projinfo 9.9.0 -s EPSG:8397 -t EPSG:4896 --spatial-test intersects -o PROJ -q --single-line, for INVERSE(EPSG):5900
            "+proj=pipeline +step +inv +proj=helmert +x=0.056 +y=0.048 +z=-0.037 +rx=0 +ry=0 +rz=0 +s=0 +dx=0 +dy=0 +dz=0 +drx=5.4e-05 +dry=0.000518 +drz=-0.000781 +ds=0 +t_epoch=1989 +convention=position_vector",
            // echo 4000000 1000000 4800000 2010 | cs2cs 9.9.0 -d 6 EPSG:8397 EPSG:4896
            [3_999_999.611_343, 1_000_000.296_447, 4_800_000.242_454],
        );
        // EPSG:7704 with its CRSs swapped and the method "Inverse of CF rotation (geocentric domain)", INVERSE(EPSG):1032
        parsed_helmert_writes_and_runs(
            "parsed_inverse_cf_helmert.json",
            [2_800_000.0, 1_500_000.0, 5_500_000.0],
            None,
            // projinfo 9.9.0 -s EPSG:7679 -t EPSG:4922 --spatial-test intersects -o PROJ -q --single-line, for INVERSE(EPSG):7704
            "+proj=pipeline +step +inv +proj=helmert +x=-1.443 +y=0.156 +z=0.222 +rx=-0.0023 +ry=0.00354 +rz=-0.13421 +s=-0.228 +convention=coordinate_frame",
            // echo 2800000 1500000 5500000 | cs2cs 9.9.0 -d 6 EPSG:7679 EPSG:4922
            [2_800_003.151_796, 1_499_998.425_456, 5_500_000.967_219],
        );
    }

    #[test]
    fn inverse_of_a_conversion_chain_reverses_its_tokens() {
        assert_eq!(
            split_on_plus_outside_quotes("Inverse of A + 'B + C' + D"),
            ["Inverse of A", "'B + C'", "D"]
        );
    }

    #[test]
    fn null_transformation_names_have_no_step_separator() {
        assert!(is_null_transformation(
            "Ballpark geographic offset from NAD27 to WGS 84"
        ));
        assert!(!is_null_transformation(
            "Ballpark geographic offset from A to B + C"
        ));
        assert!(!is_null_transformation("NAD27 to WGS 84 (4)"));
    }
}
