use std::path::Path;

use projicio_core::Error;
use projicio_core::horizontal_shift_grid::{accepted_names, register_from_directory};
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::operation_factory::CandidateOperations;

fn epsg_code(text: &str) -> Result<u32, String> {
    text.strip_prefix("EPSG:")
        .unwrap_or(text)
        .parse()
        .map_err(|_| format!("{text} is not an EPSG code"))
}

pub fn candidate_operations(
    from: &str,
    to: &str,
    epoch: Option<f64>,
) -> Result<CandidateOperations, String> {
    let source = create_coordinate_reference_system(epsg_code(from)?).map_err(|e| e.to_string())?;
    let target = create_coordinate_reference_system(epsg_code(to)?).map_err(|e| e.to_string())?;
    let operations = match epoch {
        Some(epoch) => CandidateOperations::at_epoch(&source, &target, epoch),
        None => CandidateOperations::new(&source, &target),
    };
    operations.map_err(|e| e.to_string())
}

pub fn register_candidate_grids(
    directory: &Path,
    operations: &CandidateOperations,
) -> Result<(), Error> {
    for operation in operations.operations() {
        for grid in operation.operation().grids_needed() {
            // cs2cs skips an operation whose grid is not in PROJ_DATA
            let in_directory = accepted_names(grid.file_name)
                .iter()
                .any(|name| directory.join(name).is_file());
            if in_directory {
                register_from_directory(directory, grid.file_name)?;
            }
        }
    }
    Ok(())
}
