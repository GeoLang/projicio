use std::env::VarError;
use std::path::PathBuf;

pub const PROJ_DATA: &str = "/usr/share/proj";
// names the directory holding the grids, and turns a missing grid into a failure
const GRID_DIRECTORY_VARIABLE: &str = "PROJICIO_PROJ_DATA_DIR";

pub fn proj_data_directory(grid_names: &[&str]) -> Option<PathBuf> {
    // None skips the test where proj-data is not installed and the variable is unset
    let required_directory = match std::env::var(GRID_DIRECTORY_VARIABLE) {
        Ok(directory) => Some(directory),
        Err(VarError::NotPresent) => None,
        Err(error) => panic!("{GRID_DIRECTORY_VARIABLE}: {error}"),
    };
    let directory = PathBuf::from(required_directory.as_deref().unwrap_or(PROJ_DATA));
    let missing: Vec<&str> = grid_names
        .iter()
        .copied()
        .filter(|grid_name| !directory.join(grid_name).is_file())
        .collect();
    if missing.is_empty() {
        return Some(directory);
    }
    assert!(
        required_directory.is_none(),
        "{} absent from {}, and {GRID_DIRECTORY_VARIABLE} is set",
        missing.join(", "),
        directory.display()
    );
    None
}
