use std::path::Path;

use projicio_core::horizontal_shift_grid::{accepted_names, register_from_directory};
use projicio_core::iso19111::{CoordinateEpochs, CoordinateMetadata, Crs};
use projicio_core::operation_factory::{
    CrsToCrsOptions, GridAvailabilityUse, crs_to_crs_operations,
};

pub struct OperationRequest {
    pub source: Crs,
    pub target: Crs,
    // the fourth input column, or the epoch after @ when one CRS has one
    pub epoch: Option<f64>,
    // the epochs after @ when both CRSs have one
    pub coordinate_epochs: Option<CoordinateEpochs>,
}

pub fn operation_request(
    from: &str,
    to: &str,
    epoch_column: Option<f64>,
) -> Result<OperationRequest, String> {
    let source = CoordinateMetadata::from_user_input(from).map_err(|e| e.to_string())?;
    let target = CoordinateMetadata::from_user_input(to).map_err(|e| e.to_string())?;
    let (epoch, coordinate_epochs) = match (
        source.coordinate_epoch,
        target.coordinate_epoch,
        epoch_column,
    ) {
        (Some(source_epoch), Some(target_epoch), None) => (
            Some(source_epoch),
            Some(CoordinateEpochs {
                source: source_epoch,
                target: target_epoch,
            }),
        ),
        // proj writes set +v_4 with the one epoch given, at the start and the end of the pipeline
        (Some(epoch), None, None) | (None, Some(epoch), None) => (Some(epoch), None),
        (None, None, epoch_column) => (epoch_column, None),
        (Some(_), _, Some(_)) | (_, Some(_), Some(_)) => {
            return Err(format!(
                "{from} to {to}: give an epoch after @ or an epoch column, not both"
            ));
        }
    };
    Ok(OperationRequest {
        source: source.crs,
        target: target.crs,
        epoch,
        coordinate_epochs,
    })
}

pub fn register_candidate_grids(
    directory: &Path,
    request: &OperationRequest,
) -> Result<(), String> {
    let listed = crs_to_crs_operations(
        &request.source,
        &request.target,
        request.epoch,
        request.coordinate_epochs,
        CrsToCrsOptions::default(),
        GridAvailabilityUse::KnownAvailable,
    )
    .map_err(|e| e.to_string())?;
    for operation in &listed {
        for grid in operation.operation().grids_needed() {
            // cs2cs leaves out an operation whose grid is not in PROJ_DATA
            let in_directory = accepted_names(grid.file_name)
                .iter()
                .any(|name| directory.join(name).is_file());
            if in_directory {
                register_from_directory(directory, grid.file_name).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}
