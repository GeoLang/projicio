// adapted from PROJ src/iso19111/operation/concatenatedoperation.cpp, singleoperation.cpp, oputils.cpp, coordinateoperation.cpp and coordinateoperationfactory.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::super::execution::pipeline_key;
use super::*;
use crate::iso19111::Criterion;
use crate::iso19111::datum::Ellipsoid;
use crate::iso19111::metadata::Identifier;
use crate::iso19111::operation::{
    operations_are_strictly_equivalent, single_operations_are_equivalent,
};
use crate::iso19111::proj_pipeline::{self, parse_pipeline};
use std::sync::Arc;

pub(crate) const BALLPARK_VERTICAL_TRANSFORMATION: &str = "ballpark vertical transformation";

fn retag(operation: &mut CoordinateOperation, source: &Arc<Crs>, target: &Arc<Crs>) {
    match operation {
        CoordinateOperation::Conversion {
            source_crs,
            target_crs,
            ..
        } => {
            *source_crs = source.clone();
            *target_crs = target.clone();
        }
        CoordinateOperation::Transformation(transformation) => {
            transformation.source_crs = source.clone();
            transformation.target_crs = target.clone();
        }
        CoordinateOperation::Concatenated(concatenated) => {
            concatenated.source_crs = source.clone();
            concatenated.target_crs = target.clone();
        }
        CoordinateOperation::ProjBased(proj_based) => {
            proj_based.source_crs = source.clone();
            proj_based.target_crs = target.clone();
        }
        CoordinateOperation::ProjString(operation) => {
            operation.source_crs = source.clone();
            operation.target_crs = target.clone();
        }
        CoordinateOperation::PointMotion(point_motion) => {
            point_motion.crs = source.clone();
        }
    }
}

fn crs_ends(operation: &CoordinateOperation) -> (Arc<Crs>, Arc<Crs>) {
    match operation {
        CoordinateOperation::Conversion {
            source_crs,
            target_crs,
            ..
        } => (source_crs.clone(), target_crs.clone()),
        CoordinateOperation::Transformation(transformation) => (
            transformation.source_crs.clone(),
            transformation.target_crs.clone(),
        ),
        CoordinateOperation::Concatenated(concatenated) => (
            concatenated.source_crs.clone(),
            concatenated.target_crs.clone(),
        ),
        CoordinateOperation::ProjBased(proj_based) => {
            (proj_based.source_crs.clone(), proj_based.target_crs.clone())
        }
        CoordinateOperation::ProjString(operation) => {
            (operation.source_crs.clone(), operation.target_crs.clone())
        }
        CoordinateOperation::PointMotion(point_motion) => {
            (point_motion.crs.clone(), point_motion.crs.clone())
        }
    }
}

fn retag_with_end_steps(operation: &mut CoordinateOperation, source: &Arc<Crs>, target: &Arc<Crs>) {
    // proj's CoordinateOperation::setCRSsUpdateInverse gives a concatenated operation's first step its source and its last step its target
    retag(operation, source, target);
    let CoordinateOperation::Concatenated(concatenated) = operation else {
        return;
    };
    if let Some(first) = concatenated.steps.first_mut() {
        let (_, first_target) = crs_ends(first);
        retag_with_end_steps(first, source, &first_target);
    }
    if let Some(last) = concatenated.steps.last_mut() {
        let (last_source, _) = crs_ends(last);
        retag_with_end_steps(last, &last_source, target);
    }
}

fn derive_identifiers(operation: &mut CoordinateOperation) {
    let identifiers = modified_identifiers(operation.identifiers(), false, true);
    match operation {
        CoordinateOperation::Conversion { conversion, .. } => {
            conversion.identifiers = identifiers;
        }
        CoordinateOperation::Transformation(transformation) => {
            transformation.identifiers = identifiers;
        }
        CoordinateOperation::Concatenated(concatenated) => {
            concatenated.identifiers = identifiers;
        }
        CoordinateOperation::PointMotion(point_motion) => {
            point_motion.identifiers = identifiers;
        }
        CoordinateOperation::ProjString(operation) => {
            operation.identifiers = identifiers;
        }
        // proj's PROJ-based operations carry no identifier to derive
        CoordinateOperation::ProjBased(_) => {}
    }
}

pub(crate) fn is_time_dependent(method_name: &str) -> bool {
    let lowercase = method_name.to_ascii_lowercase();
    lowercase.contains("time dependent") || lowercase.contains("time-dependent")
}

pub(crate) fn is_null_transformation(name: &str) -> bool {
    if name.contains(" + ") {
        return false;
    }
    [
        BALLPARK_GEOCENTRIC_TRANSLATION,
        BALLPARK_GEOGRAPHIC_OFFSET,
        NULL_GEOGRAPHIC_OFFSET,
        NULL_GEOCENTRIC_TRANSLATION,
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

pub(crate) fn crs_equivalent(crs: &Crs, other: &Crs) -> bool {
    // proj's CoordinateOperationFactory compares CRSs with no DatabaseContext
    crs.is_equivalent_without_aliases_to(other, Criterion::Equivalent)
}

fn source_ellipsoid(crs: &Crs) -> Option<&Ellipsoid> {
    match crs {
        Crs::Geographic(geographic) => Some(geographic.datum.ellipsoid()),
        Crs::Geodetic(geodetic) => Some(geodetic.datum.ellipsoid()),
        // proj compares an InverseConversion through its forward conversion, whose source is the base CRS
        Crs::Projected(projected) => Some(projected.base_crs.datum().ellipsoid()),
        Crs::DerivedProjected(derived) => Some(derived.base_crs.base_crs.datum().ellipsoid()),
        Crs::DerivedGeographic(derived) => Some(derived.base_crs.datum().ellipsoid()),
        Crs::DerivedGeodetic(derived) => Some(derived.base_crs.datum().ellipsoid()),
        Crs::Bound(bound) => source_ellipsoid(&bound.source_crs),
        Crs::Compound(compound) => compound.components.first().and_then(source_ellipsoid),
        Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => None,
    }
}

fn conversions_equivalent(
    conversion: &Conversion,
    source: &Crs,
    other: &Conversion,
    other_source: &Crs,
) -> bool {
    match (source_ellipsoid(source), source_ellipsoid(other_source)) {
        (Some(ellipsoid), Some(other_ellipsoid)) => {
            conversion.is_equivalent_to(other, ellipsoid, other_ellipsoid)
        }
        _ => single_operations_are_equivalent(
            &conversion.method,
            &conversion.parameter_values,
            &other.method,
            &other.parameter_values,
        ),
    }
}

pub(crate) fn steps_equivalent(step: &CoordinateOperation, other: &CoordinateOperation) -> bool {
    match (step, other) {
        // proj's SingleOperation::_isEquivalentTo under EQUIVALENT compares methods and parameter values, and no CRS
        (CoordinateOperation::Transformation(a), CoordinateOperation::Transformation(b)) => {
            a.is_equivalent_to(b)
        }
        (
            CoordinateOperation::Conversion {
                conversion: a,
                source_crs: a_source,
                ..
            },
            CoordinateOperation::Conversion {
                conversion: b,
                source_crs: b_source,
                ..
            },
        ) => conversions_equivalent(a, a_source, b, b_source),
        _ => false,
    }
}

pub(crate) fn candidates_equivalent(a: &CandidateOperation, b: &CandidateOperation) -> bool {
    let (a_steps, b_steps) = (a.steps(), b.steps());
    a_steps.len() == b_steps.len()
        && a_steps
            .iter()
            .zip(b_steps)
            .all(|(step, other)| steps_equivalent(step, other))
}

pub(crate) fn operations_strictly_equivalent(
    operation: &CoordinateOperation,
    other: &CoordinateOperation,
) -> bool {
    // proj's _isEquivalentTo under STRICT compares names, methods and parameter values in order, and no CRS
    match (operation, other) {
        (CoordinateOperation::Transformation(a), CoordinateOperation::Transformation(b)) => {
            a.is_strictly_equivalent_to(b)
        }
        (
            CoordinateOperation::Conversion { conversion: a, .. },
            CoordinateOperation::Conversion { conversion: b, .. },
        ) => a.is_strictly_equivalent_to(b),
        (CoordinateOperation::PointMotion(a), CoordinateOperation::PointMotion(b)) => {
            a.name.eq_ignore_ascii_case(&b.name)
                && operations_are_strictly_equivalent(
                    &a.method,
                    &a.parameter_values,
                    &b.method,
                    &b.parameter_values,
                )
        }
        (CoordinateOperation::Concatenated(a), CoordinateOperation::Concatenated(b)) => {
            a.name.eq_ignore_ascii_case(&b.name) && steps_strictly_equivalent(&a.steps, &b.steps)
        }
        // proj compares a PROJBasedOperation's method name, which holds its PROJ string
        (CoordinateOperation::ProjBased(a), CoordinateOperation::ProjBased(b)) => {
            a.name.eq_ignore_ascii_case(&b.name)
                && pipeline_key(operation).is_some_and(|key| Some(key) == pipeline_key(other))
        }
        (CoordinateOperation::ProjString(a), CoordinateOperation::ProjString(b)) => {
            a.name.eq_ignore_ascii_case(&b.name) && a.proj_string == b.proj_string
        }
        _ => false,
    }
}

fn steps_strictly_equivalent(
    steps: &[CoordinateOperation],
    others: &[CoordinateOperation],
) -> bool {
    steps.len() == others.len()
        && steps
            .iter()
            .zip(others)
            .all(|(step, other)| operations_strictly_equivalent(step, other))
}

pub(crate) fn concatenate(
    operations: Vec<CandidateOperation>,
    check_extent: bool,
) -> Result<Option<CandidateOperation>, Error> {
    // proj's ConcatenatedOperation::createComputeMetadata, None where it throws InvalidOperationEmptyIntersection
    if operations.len() == 1 {
        return Ok(operations.into_iter().next());
    }
    let has_ballpark_transformation = operations
        .iter()
        .any(|operation| operation.has_ballpark_transformation);
    let mut steps: Vec<CoordinateOperation> = Vec::new();
    let mut inverted_steps: Vec<Option<CoordinateOperation>> = Vec::new();
    for operation in &operations {
        steps.extend(operation.steps().iter().cloned());
        inverted_steps.extend(operation.inverted_steps.iter().cloned());
    }

    if steps.len() > 2 {
        loop {
            let mut changed = false;
            for index in 0..steps.len() - 1 {
                let (step, next) = (&steps[index], &steps[index + 1]);
                let cancels =
                    steps_equivalent(step, &step_inverse(next, &inverted_steps[index + 1])?)
                        && crs_equivalent(step.source_crs(), next.target_crs());
                if cancels {
                    steps.drain(index..index + 2);
                    inverted_steps.drain(index..index + 2);
                    changed = true;
                    break;
                }
            }
            if !changed || steps.len() <= 2 {
                break;
            }
        }
    }
    if steps.len() == 1 {
        return Ok(Some(CandidateOperation {
            operation: steps.pop().expect("one step is left"),
            has_ballpark_transformation,
            computed_name: false,
            inverted_steps,
            coordinate_epoch: None,
        }));
    }

    let extent = extent_of_steps(&steps);
    if check_extent && extent.empty_intersection {
        return Ok(None);
    }
    let accuracy = accuracy_of_steps(&steps);
    let accuracies = if accuracy >= 0.0 {
        vec![proj_to_string(accuracy, 15)]
    } else {
        Vec::new()
    };
    let source_crs = Arc::new(steps[0].source_crs().clone());
    let target_crs = Arc::new(steps[steps.len() - 1].target_crs().clone());
    Ok(Some(CandidateOperation {
        operation: CoordinateOperation::Concatenated(ConcatenatedOperation {
            name: concatenated_name(&steps),
            identifiers: Vec::<Identifier>::new(),
            remarks: String::new(),
            domains: extent.area.iter().map(AreaOfUse::to_domain).collect(),
            source_crs,
            target_crs,
            steps,
            accuracies,
        }),
        has_ballpark_transformation,
        computed_name: true,
        inverted_steps,
        coordinate_epoch: None,
    }))
}

impl CandidateOperation {
    pub(crate) fn with_ballpark(mut self, has_ballpark_transformation: bool) -> Self {
        self.has_ballpark_transformation = has_ballpark_transformation;
        self
    }

    pub(crate) fn inverse_of_step(&self, index: usize) -> Result<CoordinateOperation, Error> {
        step_inverse(&self.steps()[index], &self.inverted_steps[index])
    }

    pub(crate) fn step_candidates(&self) -> Vec<CandidateOperation> {
        self.steps()
            .iter()
            .zip(&self.inverted_steps)
            .map(|(step, inverted)| CandidateOperation {
                inverted_steps: vec![inverted.clone()],
                ..CandidateOperation::new(step.clone())
            })
            .collect()
    }

    pub fn from_registry(code: crate::registry::OperationCode<'_>) -> Result<Self, Error> {
        Ok(Self::new(
            crate::iso19111::authority_factory::create_coordinate_operation(code)?,
        ))
    }

    pub(crate) fn accuracy_or_unknown(&self) -> f64 {
        accuracy_of(&self.operation)
    }

    pub(crate) fn has_identifiers(&self) -> bool {
        !self.operation.identifiers().is_empty()
            || self
                .steps()
                .iter()
                .any(|step| !step.identifiers().is_empty())
    }

    pub(crate) fn requires_coordinate_epoch(&self) -> bool {
        // proj's requiresPerCoordinateInputTime
        self.steps().iter().any(|step| match step {
            CoordinateOperation::Transformation(transformation) => {
                is_time_dependent(&transformation.method.name)
            }
            // proj's requiresPerCoordinateInputTime is false once the operation has a source coordinate epoch
            CoordinateOperation::PointMotion(point_motion) => {
                point_motion.coordinate_epochs.is_none()
            }
            CoordinateOperation::ProjBased(proj_based) => proj_based
                .steps
                .iter()
                .any(|step| CandidateOperation::new(step.clone()).requires_coordinate_epoch()),
            CoordinateOperation::ProjString(operation) => parse_pipeline(&operation.proj_string)
                .is_ok_and(|steps| proj_pipeline::requires_per_coordinate_input_time(&steps)),
            CoordinateOperation::Conversion { .. } | CoordinateOperation::Concatenated(_) => false,
        })
    }

    pub(crate) fn with_crs(mut self, source: &Crs, target: &Crs) -> Self {
        let source = Arc::new(source.clone());
        let target = Arc::new(target.clone());
        retag_with_end_steps(&mut self.operation, &source, &target);
        let (first_target, last_source) = match &self.operation {
            CoordinateOperation::Concatenated(concatenated) => (
                concatenated.steps.first().map(|step| crs_ends(step).1),
                concatenated.steps.last().map(|step| crs_ends(step).0),
            ),
            _ => (Some(target.clone()), Some(source.clone())),
        };
        // proj's setCRSsUpdateInverse also moves the operation an inverted step came from
        if let (Some(first_target), Some(Some(inverted))) =
            (first_target, self.inverted_steps.first_mut())
        {
            retag_with_end_steps(inverted, &first_target, &source);
        }
        if let (Some(last_source), Some(Some(inverted))) =
            (last_source, self.inverted_steps.last_mut())
        {
            retag_with_end_steps(inverted, &target, &last_source);
        }
        self
    }

    pub(crate) fn with_derived_identifiers(mut self) -> Self {
        derive_identifiers(&mut self.operation);
        let single = !matches!(self.operation, CoordinateOperation::Concatenated(_));
        if let (true, Some(Some(inverted))) = (single, self.inverted_steps.first_mut()) {
            derive_identifiers(inverted);
        }
        self
    }

    pub(crate) fn interpolation_crs(&self) -> Option<&Crs> {
        match &self.operation {
            CoordinateOperation::Transformation(transformation) => {
                transformation.interpolation_crs.as_deref()
            }
            _ => None,
        }
    }

    pub(crate) fn with_interpolation_crs(mut self, interpolation: &Crs) -> Self {
        // proj's setInterpolationCRS, whose value the setCRSsUpdateInverse after it gives the inverse too
        let interpolation = Arc::new(interpolation.clone());
        if let CoordinateOperation::Transformation(transformation) = &mut self.operation {
            transformation.interpolation_crs = Some(interpolation.clone());
        }
        if let Some(Some(CoordinateOperation::Transformation(inverted))) =
            self.inverted_steps.first_mut()
        {
            inverted.interpolation_crs = Some(interpolation);
        }
        self
    }
}
