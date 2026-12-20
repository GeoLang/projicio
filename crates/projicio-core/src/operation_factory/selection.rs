// adapted from PROJ src/crs_to_crs.cpp (proj_create_crs_to_crs_from_pj, pj_create_prepared_operations), src/coord_operation.cpp, src/trans.cpp (proj_trans, pj_get_suggested_operation) and src/filemanager.cpp (pj_load_ini) (MIT), see LICENSES/PROJ-MIT.txt

#[cfg(feature = "registry")]
mod from_registry;
mod saved;

#[cfg(feature = "registry")]
pub use from_registry::{
    crs_to_crs_operations, operations_with_known_grids_available,
    operations_with_known_grids_available_at,
};

use std::sync::Arc;

use super::candidate::{CandidateOperation, operation_domains};
use super::execution::{ExecutionPlan, GeographicToCrs, NotExecutable, ProjectionLanes};
use super::extent::AreaOfUse;
use crate::iso19111::{CoordinateEpochs, Crs};
use crate::{Bounds, Error};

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

pub(crate) struct ConversionWithCandidate {
    pub(crate) converted: [f64; 3],
    pub(crate) candidate: usize,
}

pub struct CandidateOperations {
    source: Arc<Crs>,
    target: Arc<Crs>,
    epoch: Option<f64>,
    coordinate_epochs: Option<CoordinateEpochs>,
    options: CrsToCrsOptions,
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

#[derive(Debug, Clone, PartialEq)]
pub struct ChosenOperation {
    pub name: String,
    pub code: Option<String>,
    pub step_codes: Vec<String>,
    pub accuracy: Option<f64>,
    pub is_ballpark: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MissingGrid {
    pub name: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SkippedOperation {
    pub name: String,
    pub code: Option<String>,
    pub step_codes: Vec<String>,
    pub accuracy: f64,
    pub missing_grids: Vec<MissingGrid>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OperationChoice {
    pub chosen: ChosenOperation,
    pub skipped: Vec<SkippedOperation>,
}

impl CandidateOperations {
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
        Ok(self.convert_choosing_candidate(point)?.converted)
    }

    #[inline]
    pub(crate) fn convert_with_candidate(
        &self,
        candidate: usize,
        point: [f64; 3],
    ) -> Result<[f64; 3], Error> {
        self.candidates[candidate].run(point, self.epoch)
    }

    pub(crate) fn convert_choosing_candidate(
        &self,
        point: [f64; 3],
    ) -> Result<ConversionWithCandidate, Error> {
        let converted_by = |candidate: usize| -> Result<ConversionWithCandidate, Error> {
            Ok(ConversionWithCandidate {
                converted: self.convert_with_candidate(candidate, point)?,
                candidate,
            })
        };
        let Some(prepared_areas) = &self.prepared_areas else {
            return converted_by(0);
        };
        let mut excluded: [Option<usize>; ATTEMPTS - 1] = [None; ATTEMPTS - 1];
        let mut last_error = None;
        for attempt in 0..ATTEMPTS {
            let Some(best) = prepared_areas.suggested_area(point, &excluded) else {
                break;
            };
            match converted_by(prepared_areas.areas[best].candidate) {
                Ok(conversion) => return Ok(conversion),
                // proj_trans returns the best operation's failure under ONLY_BEST=YES
                Err(error) if self.options.only_best => return Err(error),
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
            .map(|area| area.candidate)
            .find(|&candidate| {
                self.candidates[candidate]
                    .operation
                    .grid_file_names()
                    .is_empty()
            });
        match fallback {
            Some(candidate) => converted_by(candidate),
            None => Err(last_error.unwrap_or_else(|| no_operation(&self.source, &self.target))),
        }
    }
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
