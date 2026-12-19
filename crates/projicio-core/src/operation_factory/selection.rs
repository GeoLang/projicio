// adapted from PROJ src/crs_to_crs.cpp (proj_create_crs_to_crs_from_pj, pj_create_prepared_operations), src/coord_operation.cpp, src/trans.cpp (proj_trans, pj_get_suggested_operation) and src/filemanager.cpp (pj_load_ini) (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use super::candidate::{CandidateOperation, operation_domains};
use super::context::{GridAvailabilityUse, OperationContext};
use super::execution::{ExecutionPlan, GeographicToCrs, NotExecutable, ProjectionLanes};
use super::extent::AreaOfUse;
use super::search::{accepts_coordinate_epoch, create_operations};
use crate::Error;
use crate::iso19111::authority_factory::create_coordinate_reference_system;
use crate::iso19111::{CoordinateEpochs, CoordinateMetadata, Crs, rounded_epoch_in_decimal_year};

// proj_trans tries the best operation and two more before it falls back
const ATTEMPTS: usize = 3;
// reproject_bbox in crs_to_crs.cpp samples each edge of an area of use at 21 points
const EDGE_STEPS: usize = 20;

struct PreparedCandidate {
    operation: CandidateOperation,
    plan: Result<ExecutionPlan, NotExecutable>,
}

impl PreparedCandidate {
    fn new(operation: CandidateOperation) -> Self {
        let plan = ExecutionPlan::new(&operation);
        Self { operation, plan }
    }

    fn run(&self, point: [f64; 3], epoch: Option<f64>) -> Result<[f64; 3], Error> {
        match &self.plan {
            Ok(plan) => plan.run(point, epoch),
            Err(not_executable) => Err(not_executable.clone().into_error(self.operation.name())),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Bounds {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl Bounds {
    fn contains(&self, x: f64, y: f64) -> bool {
        (self.min_x..=self.max_x).contains(&x) && (self.min_y..=self.max_y).contains(&y)
    }

    fn is_world(&self) -> bool {
        self.min_x == -180.0 && self.min_y == -90.0 && self.max_x == 180.0 && self.max_y == 90.0
    }
}

struct PreparedArea {
    candidate: usize,
    source_bounds: Bounds,
    accuracy: f64,
    pseudo_area: f64,
    is_offshore: bool,
    is_unknown_area_name: bool,
    is_priority_operation: bool,
}

fn is_priority_operation(name: &str) -> bool {
    // coord_operation.cpp prefers NADCON5 NAD83 to NAD83(HARN) and the null GDA94 and GDA2020 transformations
    [
        "NAD83 to NAD83(HARN) (47)",
        "NAD83 to NAD83(HARN) (48)",
        "NAD83 to NAD83(HARN) (49)",
        "NAD83 to NAD83(HARN) (50)",
        "GDA94 to WGS 84 (1)",
        "GDA2020 to WGS 84 (2)",
    ]
    .iter()
    .any(|special| name.contains(special))
}

#[cold]
#[inline(never)]
fn wrap_longitude(longitude: f64) -> f64 {
    // llvm hoists an inlined float remainder out of its branch, which runs fmod on every point
    (longitude + 180.0) % 360.0 - 180.0
}

fn normalize_longitude(longitude: f64) -> f64 {
    // pj_get_suggested_operation's normalizeLongitude
    if longitude > 180.0 {
        let shifted = longitude - 360.0;
        if shifted > 180.0 {
            return wrap_longitude(shifted);
        }
        return shifted;
    }
    if longitude < -180.0 {
        let shifted = longitude + 360.0;
        if shifted < -180.0 {
            return wrap_longitude(shifted);
        }
        return shifted;
    }
    longitude
}

fn reproject_bounds(
    to_crs: &GeographicToCrs,
    west: f64,
    south: f64,
    east: f64,
    north: f64,
) -> Bounds {
    // crs_to_crs.cpp's reproject_bbox, and the longitude and latitude box kept for a geocentric CRS
    if to_crs.is_geocentric() {
        return Bounds {
            min_x: west,
            min_y: south,
            max_x: east,
            max_y: north,
        };
    }
    if west == -180.0 && east == 180.0 && south == -90.0 && north == 90.0 {
        return Bounds {
            min_x: -f64::MAX,
            min_y: -f64::MAX,
            max_x: f64::MAX,
            max_y: f64::MAX,
        };
    }
    let mut bounds = Bounds {
        min_x: f64::MAX,
        min_y: f64::MAX,
        max_x: -f64::MAX,
        max_y: -f64::MAX,
    };
    let step_longitude = (east - west) / EDGE_STEPS as f64;
    let step_latitude = (north - south) / EDGE_STEPS as f64;
    for step in 0..=EDGE_STEPS {
        let longitude = west + step as f64 * step_longitude;
        let latitude = south + step as f64 * step_latitude;
        for (sample_longitude, sample_latitude) in [
            (longitude, south),
            (longitude, north),
            (west, latitude),
            (east, latitude),
        ] {
            if let Some([x, y]) = to_crs.convert(sample_longitude, sample_latitude) {
                bounds.min_x = bounds.min_x.min(x);
                bounds.min_y = bounds.min_y.min(y);
                bounds.max_x = bounds.max_x.max(x);
                bounds.max_y = bounds.max_y.max(y);
            }
        }
    }
    bounds
}

struct PreparedAreas {
    areas: Vec<PreparedArea>,
    source_to_bounds: GeographicToCrs,
    source_is_longitude_first_degree: bool,
    source_is_latitude_first_degree: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrsToCrsOptions {
    pub allow_ballpark: bool,
    pub only_best: bool,
    // proj_context_use_proj4_init_rules, which lets a PROJ string CRS read +init=epsg: and +init=IGNF:
    pub proj4_init_rules: bool,
    pub simd_batches: bool,
}

impl Default for CrsToCrsOptions {
    fn default() -> Self {
        // proj_create_crs_to_crs_from_pj with no ALLOW_BALLPARK or ONLY_BEST option, PROJ's shipped proj.ini, whose only_best_default is off, and a context with no PROJ.4 init rules
        Self {
            allow_ballpark: true,
            only_best: false,
            proj4_init_rules: false,
            simd_batches: true,
        }
    }
}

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

pub struct CandidateOperations {
    source: Arc<Crs>,
    target: Arc<Crs>,
    epoch: Option<f64>,
    only_best: bool,
    candidates: Vec<PreparedCandidate>,
    // None when proj_create_crs_to_crs hands back one operation, which runs without an area check
    prepared_areas: Option<PreparedAreas>,
}

fn no_operation(source: &Crs, target: &Crs) -> Error {
    Error::NoOperation {
        source_crs: source.name().to_string(),
        target_crs: target.name().to_string(),
    }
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

    pub fn source_crs(&self) -> &Crs {
        &self.source
    }

    pub fn target_crs(&self) -> &Crs {
        &self.target
    }

    pub fn operations(&self) -> impl Iterator<Item = &CandidateOperation> {
        self.candidates.iter().map(|candidate| &candidate.operation)
    }

    pub(crate) fn projection_lanes(&self) -> Option<ProjectionLanes<'_>> {
        if self.prepared_areas.is_some() {
            return None;
        }
        self.candidates[0].plan.as_ref().ok()?.projection_lanes()
    }

    pub fn convert(&self, point: [f64; 3]) -> Result<[f64; 3], Error> {
        let Some(prepared_areas) = &self.prepared_areas else {
            return self.candidates[0].run(point, self.epoch);
        };
        let mut excluded: [Option<usize>; ATTEMPTS - 1] = [None; ATTEMPTS - 1];
        let mut last_error = None;
        for attempt in 0..ATTEMPTS {
            let Some(best) = prepared_areas.suggested_area(point, &excluded) else {
                break;
            };
            let candidate = &self.candidates[prepared_areas.areas[best].candidate];
            match candidate.run(point, self.epoch) {
                Ok(converted) => return Ok(converted),
                // proj_trans returns the best operation's failure under ONLY_BEST=YES
                Err(error) if self.only_best => return Err(error),
                Err(error) => last_error = Some(error),
            }
            if attempt == ATTEMPTS - 1 {
                break;
            }
            excluded[attempt] = Some(best);
        }
        // proj_trans falls back on the first operation that needs no grid, wherever its area of use is
        let fallback = prepared_areas
            .areas
            .iter()
            .map(|area| &self.candidates[area.candidate])
            .find(|candidate| candidate.operation.grid_file_names().is_empty());
        match fallback {
            Some(candidate) => candidate.run(point, self.epoch),
            None => Err(last_error.unwrap_or_else(|| no_operation(&self.source, &self.target))),
        }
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
                only_best: options.only_best,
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

impl PreparedAreas {
    fn new(areas: Vec<PreparedArea>, source_to_bounds: GeographicToCrs) -> Self {
        Self {
            areas,
            source_is_longitude_first_degree: source_to_bounds.is_longitude_first_degree(),
            source_is_latitude_first_degree: source_to_bounds.is_latitude_first_degree(),
            source_to_bounds,
        }
    }

    fn area_contains(&self, area: &PreparedArea, point: [f64; 3]) -> bool {
        let bounds = &area.source_bounds;
        if self.source_to_bounds.is_geocentric() {
            if bounds.is_world() {
                return true;
            }
            return self
                .source_to_bounds
                .bounds_coordinates(point)
                .is_some_and(|[longitude, latitude]| bounds.contains(longitude, latitude));
        }
        let [x, y, _] = point;
        if bounds.contains(x, y) {
            return true;
        }
        let x_range = bounds.min_x..=bounds.max_x;
        let y_range = bounds.min_y..=bounds.max_y;
        if self.source_is_longitude_first_degree && y_range.contains(&y) {
            return x_range.contains(&normalize_longitude(x));
        }
        if self.source_is_latitude_first_degree && x_range.contains(&x) {
            return y_range.contains(&normalize_longitude(y));
        }
        false
    }

    fn suggested_area(&self, point: [f64; 3], excluded: &[Option<usize>]) -> Option<usize> {
        // pj_get_suggested_operation in the forward direction
        let mut best: Option<usize> = None;
        let mut best_accuracy = f64::MAX;
        for (index, area) in self.areas.iter().enumerate() {
            if excluded.contains(&Some(index)) || !self.area_contains(area, point) {
                continue;
            }
            let better = match best {
                None => true,
                Some(best_index) => {
                    let best_area = &self.areas[best_index];
                    let more_accurate = area.accuracy >= 0.0 && area.accuracy < best_accuracy;
                    // proj prefers the smaller of two areas of equal accuracy, and an onshore one over an offshore one
                    let smaller_with_same_accuracy = area.accuracy == best_accuracy
                        && area.pseudo_area < best_area.pseudo_area
                        && !(area.is_unknown_area_name && !best_area.is_unknown_area_name)
                        && !best_area.is_priority_operation;
                    (more_accurate || smaller_with_same_accuracy) && !area.is_offshore
                }
            };
            if !better {
                continue;
            }
            best = Some(index);
            best_accuracy = area.accuracy;
        }
        best
    }
}

fn accuracy_as_proj_reports(operation: &CandidateOperation) -> f64 {
    // proj_coordoperation_get_accuracy gives -1 for an operation with no accuracy or one it cannot read
    operation
        .operation
        .accuracies()
        .first()
        .and_then(|accuracy| accuracy.parse().ok())
        .unwrap_or(-1.0)
}

fn prepare_areas(
    candidates: &[PreparedCandidate],
    source_to_bounds: &GeographicToCrs,
    target_to_bounds: &GeographicToCrs,
) -> Vec<PreparedArea> {
    // pj_create_prepared_operations, which splits an area crossing the antimeridian in two
    let mut areas = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let operation = &candidate.operation;
        // proj_get_area_of_use reads the operation's first usage and counts an operation without one as valid over the world
        let usage = AreaOfUse::from_domains(operation_domains(&operation.operation));
        let (west, south, east, north) =
            usage.as_ref().map_or((-180.0, -90.0, 180.0, 90.0), |area| {
                let bounding_box = area.bounding_box;
                (
                    bounding_box.west,
                    bounding_box.south,
                    bounding_box.east,
                    bounding_box.north,
                )
            });
        let area_name = usage
            .as_ref()
            .and_then(|area| area.description.clone())
            .unwrap_or_default();
        let parts = if west <= east {
            vec![(west, east)]
        } else {
            vec![(west, 180.0), (-180.0, east)]
        };
        for (part_west, part_east) in parts {
            let source_bounds =
                reproject_bounds(source_to_bounds, part_west, south, part_east, north);
            let target_bounds =
                reproject_bounds(target_to_bounds, part_west, south, part_east, north);
            if source_bounds.min_x > source_bounds.max_x
                || target_bounds.min_x > target_bounds.max_x
            {
                continue;
            }
            let (radians_west, radians_east) = (part_west.to_radians(), part_east.to_radians());
            let radians_east = if radians_west > radians_east {
                radians_east + 2.0 * std::f64::consts::PI
            } else {
                radians_east
            };
            areas.push(PreparedArea {
                candidate: index,
                source_bounds,
                accuracy: accuracy_as_proj_reports(operation),
                pseudo_area: (radians_east - radians_west)
                    * (north.to_radians().sin() - south.to_radians().sin()),
                is_offshore: area_name.contains("- offshore"),
                is_unknown_area_name: area_name.is_empty() || area_name == "unknown",
                is_priority_operation: is_priority_operation(operation.name()),
            });
        }
    }
    areas
}
