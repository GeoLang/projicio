#![cfg(feature = "registry")]

use std::path::Path;

use projicio_core::{Coord3d, Transform, horizontal_shift_grid};

#[test]
fn only_files_directly_in_a_proj_directory_are_opened() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/proj-gie/tests");
    let root = std::env::temp_dir().join(format!("projicio-grid-names-{}", std::process::id()));
    let proj_data = root.join("proj-data");
    std::fs::create_dir_all(&proj_data).unwrap();
    std::fs::copy(fixtures.join("ntf_r93.gsb"), root.join("outside.gsb")).unwrap();
    std::fs::copy(fixtures.join("ntf_r93.gsb"), proj_data.join("inside.gsb")).unwrap();
    // rust 2024 makes set_var unsafe because another thread can read the environment at the same time, and this file holds one test
    unsafe {
        std::env::set_var("PROJ_DATA", &proj_data);
        std::env::set_var("PROJ_SKIP_READ_USER_WRITABLE_DIRECTORY", "YES");
    }
    horizontal_shift_grid::search_proj_directories();
    let convert_with_grid = |name: &str| {
        Transform::new(
            &format!("+proj=longlat +ellps=clrk80ign +nadgrids={name} +type=crs"),
            "EPSG:4326",
        )
        .and_then(|transform| transform.convert(Coord3d::new(2.35, 48.85, 0.0)))
    };

    let absolute = root.join("outside.gsb").display().to_string();
    for name in [absolute.as_str(), "../outside.gsb", "./inside.gsb"] {
        assert!(!horizontal_shift_grid::is_available(name), "{name}");
        // without its grid a transform may still convert by a ballpark operation
        let _ = convert_with_grid(name);
        assert!(!horizontal_shift_grid::is_registered(name), "{name}");
    }
    convert_with_grid("inside.gsb").unwrap();
    assert!(horizontal_shift_grid::is_registered("inside.gsb"));

    std::fs::remove_dir_all(&root).unwrap();
}
