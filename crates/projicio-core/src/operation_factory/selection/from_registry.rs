// adapted from PROJ src/crs_to_crs.cpp (proj_create_crs_to_crs_from_pj, pj_create_prepared_operations), src/coord_operation.cpp, src/trans.cpp (proj_trans, pj_get_suggested_operation) and src/filemanager.cpp (pj_load_ini) (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use super::{
    CandidateOperations, ChosenOperation, CrsToCrsOptions, MissingGrid, OperationChoice,
    PreparedArea, PreparedAreas, PreparedCandidate, SkippedOperation, no_operation, prepare_areas,
};
use crate::Error;
use crate::horizontal_shift_grid::{
    NULL_GRID, grid_alternative_for_file, grid_list_entries, is_available,
};
use crate::iso19111::authority_factory::create_coordinate_reference_system;
use crate::iso19111::{
    CoordinateEpochs, CoordinateMetadata, CoordinateOperation, Crs, rounded_epoch_in_decimal_year,
};
use crate::operation_factory::candidate::CandidateOperation;
use crate::operation_factory::context::{GridAvailabilityUse, OperationContext};
use crate::operation_factory::execution::GeographicToCrs;
use crate::operation_factory::search::{accepts_coordinate_epoch, create_operations};

pub fn crs_to_crs_operations(
    source: &Crs,
    target: &Crs,
    epoch: Option<f64>,
    coordinate_epochs: Option<CoordinateEpochs>,
    options: CrsToCrsOptions,
    grid_availability: GridAvailabilityUse,
) -> Result<Vec<CandidateOperation>, Error> {
    let context = OperationContext {
        allow_ballpark: options.allow_ballpark,
        coordinate_epochs,
        coordinate_epoch: epoch,
        ..OperationContext::crs_to_crs(grid_availability)
    };
    Ok(create_operations(source, target, &context)?
        .into_iter()
        .map(|operation| match epoch {
            Some(epoch) => operation.at_epoch(epoch),
            None => operation,
        })
        .collect())
}

fn authority_code(operation: &CoordinateOperation) -> Option<String> {
    let identifier = operation.identifiers().first()?;
    Some(format!("{}:{}", identifier.code_space, identifier.code))
}

fn step_codes(operation: &CandidateOperation) -> Vec<String> {
    operation
        .steps()
        .iter()
        .filter_map(authority_code)
        .collect()
}

fn missing_grids_of(operation: &CandidateOperation) -> Vec<MissingGrid> {
    let mut missing = Vec::new();
    for grid in operation.operation().grids_needed() {
        for entry in grid_list_entries(grid.file_name) {
            if entry.name == NULL_GRID || is_available(entry.name) {
                continue;
            }
            let alternative = grid_alternative_for_file(entry.name);
            missing.push(MissingGrid {
                name: alternative
                    .and_then(|alternative| alternative.proj_grid_name)
                    .unwrap_or(entry.name)
                    .to_string(),
                url: alternative
                    .and_then(|alternative| alternative.url)
                    .map(str::to_string),
            });
        }
    }
    missing
}

fn candidates_with_known_grids_available(
    source: &Crs,
    target: &Crs,
    epoch: Option<f64>,
) -> Result<(Vec<PreparedCandidate>, Option<PreparedAreas>), Error> {
    // proj_create_crs_to_crs_from_pj prepares this list under warn or error for a missing best grid, before its second search
    let mut candidates: Vec<PreparedCandidate> = crs_to_crs_operations(
        source,
        target,
        epoch,
        None,
        CrsToCrsOptions::default(),
        GridAvailabilityUse::KnownAvailable,
    )?
    .into_iter()
    .map(PreparedCandidate::new)
    .collect();
    if candidates.is_empty() {
        return Err(no_operation(source, target));
    }
    if candidates.len() == 1 && candidates[0].plan.is_ok() {
        return Ok((candidates, None));
    }
    let source_to_bounds =
        GeographicToCrs::new(source).map_err(|error| error.into_error(source.name()))?;
    let target_to_bounds =
        GeographicToCrs::new(target).map_err(|error| error.into_error(target.name()))?;
    let areas = prepare_areas(&candidates, &source_to_bounds, &target_to_bounds);
    match areas.as_slice() {
        [] => Err(no_operation(source, target)),
        [only] => Ok((vec![candidates.swap_remove(only.candidate)], None)),
        _ => Ok((
            candidates,
            Some(PreparedAreas::new(areas, source_to_bounds)),
        )),
    }
}

pub fn operations_with_known_grids_available(
    source: &Crs,
    target: &Crs,
    epoch: Option<f64>,
) -> Result<Vec<CandidateOperation>, Error> {
    let (candidates, _) = candidates_with_known_grids_available(source, target, epoch)?;
    Ok(candidates
        .into_iter()
        .map(|candidate| candidate.operation)
        .collect())
}

pub fn operations_with_known_grids_available_at(
    source: &Crs,
    target: &Crs,
    points: &[[f64; 3]],
) -> Result<Vec<CandidateOperation>, Error> {
    let (candidates, prepared_areas) = candidates_with_known_grids_available(source, target, None)?;
    let Some(prepared_areas) = prepared_areas else {
        // proj_create_crs_to_crs hands back a lone operation, which runs without an area check
        return Ok(candidates
            .into_iter()
            .map(|candidate| candidate.operation)
            .collect());
    };
    let covers_a_point = |index: usize| {
        prepared_areas.areas.iter().any(|area| {
            area.candidate == index
                && points
                    .iter()
                    .any(|&point| prepared_areas.area_contains(area, point))
        })
    };
    Ok(candidates
        .into_iter()
        .enumerate()
        .filter(|(index, _)| covers_a_point(*index))
        .map(|(_, candidate)| candidate.operation)
        .collect())
}

impl CandidateOperations {
    pub fn new(source: &Crs, target: &Crs) -> Result<Self, Error> {
        Self::build(
            Arc::new(source.clone()),
            Arc::new(target.clone()),
            None,
            None,
            CrsToCrsOptions::default(),
        )
    }

    pub fn at_epoch(source: &Crs, target: &Crs, epoch: f64) -> Result<Self, Error> {
        Self::build(
            Arc::new(source.clone()),
            Arc::new(target.clone()),
            Some(epoch),
            None,
            CrsToCrsOptions::default(),
        )
    }

    pub fn between_epochs(
        source: &Crs,
        source_epoch: f64,
        target: &Crs,
        target_epoch: f64,
    ) -> Result<Self, Error> {
        Self::between_coordinate_metadata(
            CoordinateMetadata {
                crs: source.clone(),
                coordinate_epoch: Some(source_epoch),
            },
            CoordinateMetadata {
                crs: target.clone(),
                coordinate_epoch: Some(target_epoch),
            },
            CrsToCrsOptions::default(),
        )
    }

    pub(crate) fn between_coordinate_metadata(
        source: CoordinateMetadata,
        target: CoordinateMetadata,
        options: CrsToCrsOptions,
    ) -> Result<Self, Error> {
        // proj_create_crs_to_crs between CoordinateMetadata, as cs2cs builds for "EPSG:a@epoch" or --s_epoch and --t_epoch
        for metadata in [&source, &target] {
            if metadata.coordinate_epoch.is_some() && !accepts_coordinate_epoch(&metadata.crs)? {
                return Err(Error::UnsupportedCrs(format!(
                    "{}: Coordinate epoch should not be provided for a static CRS",
                    metadata.crs.name()
                )));
            }
        }
        let coordinate_epochs = source
            .coordinate_epoch
            .zip(target.coordinate_epoch)
            .map(|(source, target)| CoordinateEpochs { source, target });
        // proj writes set +v_4 with the rounded source epoch, or the target epoch when only the target has one, before the steps of every operation it returns
        let epoch = source
            .coordinate_epoch
            .or(target.coordinate_epoch)
            .map(rounded_epoch_in_decimal_year);
        Self::build(
            Arc::new(source.crs),
            Arc::new(target.crs),
            epoch,
            coordinate_epochs,
            options,
        )
    }

    pub fn with_options(
        source: &Crs,
        target: &Crs,
        options: CrsToCrsOptions,
    ) -> Result<Self, Error> {
        Self::build(
            Arc::new(source.clone()),
            Arc::new(target.clone()),
            None,
            None,
            options,
        )
    }

    pub fn from_epsg(source_code: u32, target_code: u32) -> Result<Self, Error> {
        Self::new(
            &create_coordinate_reference_system(source_code)?,
            &create_coordinate_reference_system(target_code)?,
        )
    }

    pub fn explain(&self, point: [f64; 3]) -> Result<OperationChoice, Error> {
        let chosen = &self.candidates[self.convert_choosing_candidate(point)?.candidate].operation;
        let with_every_grid = crs_to_crs_operations(
            &self.source,
            &self.target,
            self.epoch,
            self.coordinate_epochs,
            self.options,
            GridAvailabilityUse::IgnoreGridAvailability,
        )?;
        let (mut skipped, missing_grid_candidates): (
            Vec<SkippedOperation>,
            Vec<PreparedCandidate>,
        ) = with_every_grid
            .into_iter()
            .filter_map(|operation| {
                let accuracy = operation.accuracy()?;
                let more_accurate = chosen
                    .accuracy()
                    .is_none_or(|chosen_accuracy| accuracy < chosen_accuracy);
                let missing_grids = missing_grids_of(&operation);
                if !more_accurate || missing_grids.is_empty() {
                    return None;
                }
                let skipped = SkippedOperation {
                    name: operation.name().to_string(),
                    code: authority_code(operation.operation()),
                    step_codes: step_codes(&operation),
                    accuracy,
                    missing_grids,
                };
                Some((skipped, PreparedCandidate::new(operation)))
            })
            .unzip();
        if !missing_grid_candidates.is_empty() {
            let source_to_bounds = GeographicToCrs::new(&self.source)
                .map_err(|error| error.into_error(self.source.name()))?;
            let target_to_bounds = GeographicToCrs::new(&self.target)
                .map_err(|error| error.into_error(self.target.name()))?;
            let areas = prepare_areas(
                &missing_grid_candidates,
                &source_to_bounds,
                &target_to_bounds,
            );
            let prepared_areas = PreparedAreas::new(areas, source_to_bounds);
            let covers_point = |index: usize| {
                prepared_areas.areas.iter().any(|area| {
                    area.candidate == index && prepared_areas.area_contains(area, point)
                })
            };
            skipped = skipped
                .into_iter()
                .enumerate()
                .filter(|(index, _)| covers_point(*index))
                .map(|(_, skipped)| skipped)
                .collect();
        }
        skipped.sort_by(|a, b| a.accuracy.total_cmp(&b.accuracy));
        Ok(OperationChoice {
            chosen: ChosenOperation {
                name: chosen.name().to_string(),
                code: authority_code(chosen.operation()),
                step_codes: step_codes(chosen),
                accuracy: chosen.accuracy(),
                is_ballpark: chosen.has_ballpark_transformation(),
            },
            skipped,
        })
    }

    pub(crate) fn reversed(&self) -> Result<Self, Error> {
        Self::build(
            Arc::clone(&self.target),
            Arc::clone(&self.source),
            self.epoch,
            self.coordinate_epochs.map(|epochs| CoordinateEpochs {
                source: epochs.target,
                target: epochs.source,
            }),
            self.options,
        )
    }

    pub(crate) fn build(
        source: Arc<Crs>,
        target: Arc<Crs>,
        epoch: Option<f64>,
        coordinate_epochs: Option<CoordinateEpochs>,
        options: CrsToCrsOptions,
    ) -> Result<Self, Error> {
        let candidates_with = |grid_availability| -> Result<Vec<PreparedCandidate>, Error> {
            Ok(crs_to_crs_operations(
                &source,
                &target,
                epoch,
                coordinate_epochs,
                options,
                grid_availability,
            )?
            .into_iter()
            .map(PreparedCandidate::new)
            .collect())
        };
        let candidate_operations =
            |candidates: Vec<PreparedCandidate>, prepared_areas: Option<PreparedAreas>| Self {
                source: source.clone(),
                target: target.clone(),
                epoch,
                coordinate_epochs,
                options,
                candidates,
                prepared_areas,
            };
        // proj_create_crs_to_crs_from_pj with the network off: ONLY_BEST=YES counts known grids as available, proj.ini's only_best_default = off leaves out operations whose grid is missing
        let grid_availability = if options.only_best {
            GridAvailabilityUse::KnownAvailable
        } else {
            GridAvailabilityUse::DiscardOperationIfMissingGrid
        };
        let mut candidates = candidates_with(grid_availability)?;
        if candidates.is_empty() {
            return Err(no_operation(&source, &target));
        }
        // proj_create_crs_to_crs_from_pj keeps the best candidate alone when either CRS is an engineering CRS, whose coordinates no area of use is given in
        if source.is_engineering() || target.is_engineering() {
            candidates.truncate(1);
        }
        if candidates.len() == 1 {
            if options.only_best {
                // proj_create_crs_to_crs_from_pj returns no object for a single operation that cannot run under ONLY_BEST=YES
                if let Err(not_executable) = &candidates[0].plan {
                    return Err(not_executable
                        .clone()
                        .into_error(candidates[0].operation.name()));
                }
            }
            return Ok(candidate_operations(candidates, None));
        }
        let source_to_bounds =
            GeographicToCrs::new(&source).map_err(|error| error.into_error(source.name()))?;
        let target_to_bounds =
            GeographicToCrs::new(&target).map_err(|error| error.into_error(target.name()))?;
        let mut areas = prepare_areas(&candidates, &source_to_bounds, &target_to_bounds);
        if areas.is_empty() {
            return Err(no_operation(&source, &target));
        }
        let is_executable_non_ballpark = |area: &PreparedArea| {
            let candidate = &candidates[area.candidate];
            !candidate.operation.has_ballpark_transformation && candidate.plan.is_ok()
        };
        // proj_create_crs_to_crs_from_pj searches again discarding missing grids only on warn or error for a missing best grid, which only ONLY_BEST=YES turns on here
        if options.only_best && !areas.iter().any(is_executable_non_ballpark) {
            let discarding = candidates_with(GridAvailabilityUse::DiscardOperationIfMissingGrid)?;
            if !prepare_areas(&discarding, &source_to_bounds, &target_to_bounds).is_empty() {
                candidates.retain(|candidate| !candidate.operation.has_ballpark_transformation);
                candidates.extend(discarding);
                areas = prepare_areas(&candidates, &source_to_bounds, &target_to_bounds);
            }
        }
        if areas.len() == 1 {
            let only = areas[0].candidate;
            return Ok(candidate_operations(
                vec![candidates.swap_remove(only)],
                None,
            ));
        }
        Ok(candidate_operations(
            candidates,
            Some(PreparedAreas::new(areas, source_to_bounds)),
        ))
    }
}
