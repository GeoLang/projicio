use std::path::Path;

use projicio_core::horizontal_shift_grid::{accepted_names, register_from_directory};
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::{CoordinateEpochs, Crs};
use projicio_core::operation_factory::{
    CrsToCrsOptions, GridAvailabilityUse, crs_to_crs_operations,
};

fn epsg_crs(text: &str) -> Result<Crs, String> {
    let code = text
        .strip_prefix("EPSG:")
        .unwrap_or(text)
        .parse()
        .map_err(|_| format!("{text} is not an EPSG code"))?;
    create_coordinate_reference_system(code).map_err(|e| e.to_string())
}

fn crs_and_coordinate_epoch(text: &str) -> Result<(Crs, Option<f64>), String> {
    // cs2cs reads "EPSG:8254@2010" as a CRS at a coordinate epoch
    let Some((code, epoch)) = text.split_once('@') else {
        return Ok((epsg_crs(text)?, None));
    };
    let epoch = epoch
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("{text} has a non-numeric value after @"))?;
    Ok((epsg_crs(code.trim())?, Some(epoch)))
}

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
    let (source, source_epoch) = crs_and_coordinate_epoch(from)?;
    let (target, target_epoch) = crs_and_coordinate_epoch(to)?;
    let (epoch, coordinate_epochs) = match (source_epoch, target_epoch, epoch_column) {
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
        source,
        target,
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
