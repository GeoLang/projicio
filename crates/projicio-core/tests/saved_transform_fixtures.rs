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

fn saved_with_shared_objects(shared: &[String]) -> String {
    format!(
        r#"{{"format":"projicio saved transform","version":2,"simd_batches":true,"operations":{{"grid_alternatives":[],"source_crs":{{"shared":{}}}}},"shared":[{}]}}"#,
        shared.len() - 1,
        shared.join(",")
    )
}

#[test]
fn a_saved_transform_whose_shared_objects_double_in_length_raises() {
    let mut shared = vec!["{}".to_string()];
    for index in 0..60 {
        shared.push(format!(
            r#"{{"first":{{"shared":{index}}},"second":{{"shared":{index}}}}}"#
        ));
    }
    let error = Transform::from_saved(&saved_with_shared_objects(&shared)).unwrap_err();
    assert!(error.to_string().contains("longer than"), "{error}");
}

fn saved_with_nested_bound_crs(count: usize) -> String {
    let mut shared = vec!["{}".to_string()];
    for index in 0..count {
        shared.push(format!(
            r#"{{"type":"BoundCRS","name":"","identifiers":[],"remarks":"","domains":[],"source_crs":{{"shared":{index}}}}}"#
        ));
    }
    saved_with_shared_objects(&shared)
}

#[test]
fn a_saved_transform_nested_too_deep_raises() {
    let error = Transform::from_saved(&saved_with_nested_bound_crs(100_000)).unwrap_err();
    assert!(error.to_string().contains("nested 65 deep"), "{error}");
}

#[test]
fn a_saved_transform_nested_as_deep_as_allowed_is_read_to_its_innermost_object() {
    let error = Transform::from_saved(&saved_with_nested_bound_crs(62)).unwrap_err();
    assert!(error.to_string().contains("{} has no type"), "{error}");
}

fn edited_projection(edit: impl Fn(&mut serde_json::Value)) -> String {
    let mut saved: serde_json::Value =
        serde_json::from_str(&fixture_text("epsg_4326_to_32618.json")).unwrap();
    edit(&mut saved);
    saved.to_string()
}

#[test]
fn a_saved_compound_crs_with_no_components_raises() {
    let saved = edited_projection(|saved| {
        saved["operations"]["chooses_by_area"] = true.into();
        saved["operations"]["source_crs"] = serde_json::json!({
            "type": "CompoundCRS",
            "name": "",
            "identifiers": [],
            "remarks": "",
            "domains": [],
            "components": [],
        });
    });
    let error = Transform::from_saved(&saved).unwrap_err();
    assert!(
        error.to_string().contains("at least 2 components"),
        "{error}"
    );
}

#[test]
fn a_saved_crs_with_no_axes_raises() {
    for crs in ["source_crs", "target_crs"] {
        let saved = edited_projection(|saved| {
            let index = saved["operations"][crs]["shared"].as_u64().unwrap() as usize;
            saved["shared"][index]["coordinate_system"]["axes"] = serde_json::json!([]);
        });
        let error = Transform::from_saved(&saved).unwrap_err();
        assert!(error.to_string().contains("0 axes"), "{error}");
    }
}

#[test]
fn a_saved_geocentric_crs_with_no_axes_raises() {
    let saved = edited_projection(|saved| {
        let index = saved["operations"]["source_crs"]["shared"]
            .as_u64()
            .unwrap() as usize;
        let datum = saved["shared"][index]["datum"].clone();
        saved["operations"]["chooses_by_area"] = true.into();
        saved["operations"]["source_crs"] = serde_json::json!({
            "type": "GeodeticCRS",
            "name": "",
            "identifiers": [],
            "remarks": "",
            "domains": [],
            "deprecated": false,
            "datum": datum,
            "coordinate_system": {"type": "Cartesian", "identifiers": [], "axes": []},
        });
    });
    let error = Transform::from_saved(&saved).unwrap_err();
    assert!(error.to_string().contains("0 axes"), "{error}");
}
