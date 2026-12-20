use projicio_core::{Coord3d, Transform, horizontal_shift_grid};

fn fixture_text(name: &str) -> String {
    let path = format!(
        "{}/tests/data/saved_transform/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(path).unwrap()
}

fn fixture(name: &str) -> Transform {
    Transform::from_saved(&fixture_text(name)).unwrap()
}

#[test]
fn a_saved_projection_converts_in_batches_without_the_registry() {
    // projicio transform --saved epsg_4326_to_32618.json, which save-transform --from EPSG:4326 --to EPSG:32618 printed
    let transform = fixture("epsg_4326_to_32618.json");
    let mut points = [
        Coord3d::new(-74.006, 40.7128, 0.0),
        Coord3d::new(-77.3, 10.1, 5.0),
        Coord3d::new(-75.0, 0.0, 0.0),
        Coord3d::new(-70.5, 59.9, 100.0),
        Coord3d::new(-73.0, 45.0, 0.0),
    ];
    transform.convert_in_place(&mut points).unwrap();
    let expected = [
        Coord3d::new(583959.372324085, 4507350.998243321, 0.0),
        Coord3d::new(247943.8160740285, 1117356.4287052837, 5.0),
        Coord3d::new(500000.0, 0.0, 0.0),
        Coord3d::new(751627.9526344149, 6648830.038525909, 100.0),
        Coord3d::new(657630.6407299502, 4984896.171271757, 0.0),
    ];
    // points after the last full batch of four use the platform's libm, which differs by an ulp between msvc and glibc
    for (got, expected) in points.iter().zip(expected) {
        let largest_difference = [got.x - expected.x, got.y - expected.y, got.z - expected.z]
            .into_iter()
            .map(f64::abs)
            .fold(0.0, f64::max);
        assert!(largest_difference < 1e-9, "{got:?} against {expected:?}");
    }
}

fn register_conus() {
    // horizontal_shift_grid::register_file raises for a name registered before, and the tests share one process
    static CONUS: std::sync::Once = std::sync::Once::new();
    CONUS.call_once(|| {
        horizontal_shift_grid::register_file(
            "conus",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/data/proj-gie/tests/conus"
            ),
        )
        .unwrap();
    });
}

#[test]
fn a_saved_grid_transform_finds_its_grid_by_the_old_proj_name_without_the_registry() {
    // the operation reads us_noaa_conus.tif, and the proj.db grid_alternatives row saved beside it gives conus as its older name
    register_conus();
    let transform = fixture("epsg_4267_to_4269.json");
    let converted = [
        Coord3d::new(-100.0, 35.0, 0.0),
        Coord3d::new(-75.5, 39.0, 0.0),
    ]
    .map(|point| transform.convert(point).unwrap());
    assert_eq!(
        converted,
        [
            Coord3d::new(-100.00038407166934, 35.00005278555619, 0.0),
            Coord3d::new(-75.49964458667822, 39.00011282249534, 0.0),
        ]
    );
}

#[test]
fn a_saved_grid_transform_raises_naming_the_operation_when_its_grid_is_not_registered() {
    let saved = fixture_text("epsg_4267_to_4269.json").replace(
        r#""type":"Filename","value":"us_noaa_conus.tif""#,
        r#""type":"Filename","value":"projicio-unregistered.tif""#,
    );
    assert!(saved.contains("projicio-unregistered.tif"));
    let error = Transform::from_saved(&saved).unwrap_err();
    assert!(error.to_string().contains("NAD27 to NAD83 (1)"), "{error}");
}

#[test]
fn a_saved_transform_missing_a_key_raises() {
    register_conus();
    let saved = fixture_text("epsg_4267_to_4269.json");
    let without_area_choice = saved.replace(r#""chooses_by_area":true,"#, "");
    assert_ne!(without_area_choice, saved);
    let error = Transform::from_saved(&without_area_choice).unwrap_err();
    assert!(error.to_string().contains("chooses_by_area"), "{error}");
}

#[test]
fn a_saved_grid_alternative_unlike_the_known_one_raises() {
    register_conus();
    fixture("epsg_4267_to_4269.json");
    let saved = fixture_text("epsg_4267_to_4269.json");
    let inverted = saved.replace(
        r#""inverse_direction":false"#,
        r#""inverse_direction":true"#,
    );
    assert_ne!(inverted, saved);
    let error = Transform::from_saved(&inverted).unwrap_err();
    assert!(error.to_string().contains("conus.las"), "{error}");
}
