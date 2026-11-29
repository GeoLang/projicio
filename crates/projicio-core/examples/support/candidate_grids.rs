use std::path::Path;

use projicio_core::horizontal_shift_grid::{accepted_names, register_from_directory};
use projicio_core::iso19111::Crs;
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::operation_factory::{
    CrsToCrsOptions, GridAvailabilityUse, crs_to_crs_operations,
};

pub fn epsg_crs(text: &str) -> Result<Crs, String> {
    let code = text
        .strip_prefix("EPSG:")
        .unwrap_or(text)
        .parse()
        .map_err(|_| format!("{text} is not an EPSG code"))?;
    create_coordinate_reference_system(code).map_err(|e| e.to_string())
}

pub fn register_candidate_grids(
    directory: &Path,
    from: &str,
    to: &str,
    epoch: Option<f64>,
) -> Result<(), String> {
    // CandidateOperations reads the grids of its candidates when it is built
    let (source, target) = (epsg_crs(from)?, epsg_crs(to)?);
    let listed = crs_to_crs_operations(
        &source,
        &target,
        epoch,
        CrsToCrsOptions::default(),
        GridAvailabilityUse::KnownAvailable,
    )
    .map_err(|e| e.to_string())?;
    for operation in listed {
        for grid in operation.operation().grids_needed() {
            // cs2cs skips an operation whose grid is not in PROJ_DATA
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
