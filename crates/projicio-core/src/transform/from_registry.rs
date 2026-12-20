// adapted from PROJ src/iso19111/crs.cpp, src/iso19111/operation/singleoperation.cpp, src/iso19111/c_api.cpp (proj_normalize_for_visualization) and src/trans.cpp (proj_trans) (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use fearless_simd::Level;

use super::{
    Transform, axis_swaps_with_horizontal_pass_through, in_native_order,
    visualization_order_swaps_axes,
};
use crate::horizontal_shift_grid::{NULL_GRID, accepted_names, grid_list_entries, is_available};
use crate::iso19111::authority_factory::create_coordinate_reference_system;
use crate::iso19111::proj_init::Proj4InitRules;
use crate::iso19111::{Crs, coordinate_metadata_from_user_input};
use crate::operation_factory::{
    CandidateOperation, CandidateOperations, CrsToCrsOptions, OperationChoice,
    operations_with_known_grids_available, operations_with_known_grids_available_at,
};
use crate::{Coord3d, Error};

impl Transform {
    pub fn new(from: &str, to: &str) -> Result<Self, Error> {
        Self::build(from, to, None, CrsToCrsOptions::default())
    }

    pub fn at_epoch(from: &str, to: &str, epoch: f64) -> Result<Self, Error> {
        Self::build(from, to, Some(epoch), CrsToCrsOptions::default())
    }

    pub fn between_epochs(
        from: &str,
        source_epoch: f64,
        to: &str,
        target_epoch: f64,
    ) -> Result<Self, Error> {
        let source = Crs::from_user_input(from)?;
        let target = Crs::from_user_input(to)?;
        Ok(Self::from_operations(
            CandidateOperations::between_epochs(&source, source_epoch, &target, target_epoch)?,
            Some(Level::new()),
        ))
    }

    pub fn with_options(from: &str, to: &str, options: CrsToCrsOptions) -> Result<Self, Error> {
        Self::build(from, to, None, options)
    }

    fn build(
        from: &str,
        to: &str,
        epoch: Option<f64>,
        options: CrsToCrsOptions,
    ) -> Result<Self, Error> {
        let rules = if options.proj4_init_rules {
            Proj4InitRules::Enabled
        } else {
            Proj4InitRules::Disabled
        };
        let source = coordinate_metadata_from_user_input(from, rules)?;
        let target = coordinate_metadata_from_user_input(to, rules)?;
        let has_coordinate_epoch =
            source.coordinate_epoch.is_some() || target.coordinate_epoch.is_some();
        let operations = match epoch {
            Some(_) if has_coordinate_epoch => {
                return Err(Error::UnsupportedCrs(format!(
                    "{from} to {to} has a coordinate epoch after @, so Transform::at_epoch gives a second one"
                )));
            }
            Some(epoch) => CandidateOperations::build(
                Arc::new(source.crs),
                Arc::new(target.crs),
                Some(epoch),
                None,
                options,
            )?,
            None => CandidateOperations::between_coordinate_metadata(source, target, options)?,
        };
        Ok(Self::from_operations(
            operations,
            options.simd_batches.then(Level::new),
        ))
    }

    pub fn explain(&self, point: Coord3d) -> Result<OperationChoice, Error> {
        self.operations
            .explain(in_native_order(point, self.swap_source_axes))
    }
}

const WGS84_GEOGRAPHIC: u32 = 4326;

fn missing_grid_names(operations: &[CandidateOperation]) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for operation in operations {
        for grid in operation.operation().grids_needed() {
            for entry in grid_list_entries(grid.file_name) {
                if entry.name == NULL_GRID || is_available(entry.name) {
                    continue;
                }
                for name in accepted_names(entry.name) {
                    if !missing.contains(&name) {
                        missing.push(name);
                    }
                }
            }
        }
    }
    missing
}

pub fn missing_grids(spec: &str) -> Result<Vec<String>, Error> {
    let crs = Crs::from_user_input(spec)?;
    let wgs84 = create_coordinate_reference_system(WGS84_GEOGRAPHIC)?;
    Ok(missing_grid_names(&operations_with_known_grids_available(
        &crs, &wgs84, None,
    )?))
}

pub fn missing_grids_at(spec: &str, points: &[Coord3d]) -> Result<Vec<String>, Error> {
    let crs = Crs::from_user_input(spec)?;
    let wgs84 = create_coordinate_reference_system(WGS84_GEOGRAPHIC)?;
    let (swap_axes, _) = axis_swaps_with_horizontal_pass_through(
        &crs,
        &wgs84,
        visualization_order_swaps_axes(&crs),
        visualization_order_swaps_axes(&wgs84),
    );
    let native_points: Vec<[f64; 3]> = points
        .iter()
        .map(|&point| in_native_order(point, swap_axes))
        .collect();
    Ok(missing_grid_names(
        &operations_with_known_grids_available_at(&crs, &wgs84, &native_points)?,
    ))
}
