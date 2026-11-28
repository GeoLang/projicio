use std::path::Path;

use projicio_core::Error;
use projicio_core::horizontal_shift_grid::{accepted_names, register_from_directory};
use projicio_core::operation_factory::CandidateOperations;

pub fn epsg_code(text: &str) -> Result<u32, String> {
    text.strip_prefix("EPSG:")
        .unwrap_or(text)
        .parse()
        .map_err(|_| format!("{text} is not an EPSG code"))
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
