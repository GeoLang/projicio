#![cfg(feature = "registry")]

use projicio_core::{Coord3d, Transform, horizontal_shift_grid};

fn grid_points(longitudes: (f64, f64), latitudes: (f64, f64)) -> Vec<Coord3d> {
    const SIDE: usize = 23;
    let step = |(low, high): (f64, f64), index: usize| {
        low + (high - low) * (index as f64 + 0.37) / SIDE as f64
    };
    (0..SIDE * SIDE)
        .map(|index| {
            Coord3d::new(
                step(longitudes, index % SIDE),
                step(latitudes, index / SIDE),
                12.5,
            )
        })
        .collect()
}

fn bits(point: Coord3d) -> [u64; 3] {
    [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()]
}

fn assert_saved_converts_bit_identically(from: &str, to: &str, points: &[Coord3d]) {
    let original = Transform::new(from, to).unwrap();
    let loaded = Transform::from_saved(&original.to_saved()).unwrap();
    for point in points {
        let expected = original.convert(*point).unwrap();
        let got = loaded.convert(*point).unwrap();
        assert_eq!(bits(got), bits(expected), "{from} to {to} at {point:?}");
    }
    let mut expected = points.to_vec();
    original.convert_in_place(&mut expected).unwrap();
    let mut got = points.to_vec();
    loaded.convert_in_place(&mut got).unwrap();
    for ((point, got), expected) in points.iter().zip(got).zip(expected) {
        assert_eq!(
            bits(got),
            bits(expected),
            "{from} to {to} in place at {point:?}"
        );
    }
}

#[test]
fn a_saved_projection_converts_bit_identically_with_simd() {
    assert_saved_converts_bit_identically(
        "EPSG:4326",
        "EPSG:32618",
        &grid_points((-80.0, -70.0), (0.0, 60.0)),
    );
}

#[test]
fn a_saved_helmert_converts_bit_identically() {
    assert_saved_converts_bit_identically(
        "EPSG:4289",
        "EPSG:4326",
        &grid_points((3.4, 7.2), (50.8, 53.5)),
    );
}

#[test]
fn a_saved_transform_chooses_the_operation_of_each_area_as_the_original() {
    let madrid = Coord3d::new(-3.7, 40.4, 0.0);
    let berlin = Coord3d::new(13.4, 52.5, 0.0);
    let original = Transform::new("EPSG:4230", "EPSG:4326").unwrap();
    let chosen = |point| original.explain(point).unwrap().chosen.name;
    assert_ne!(chosen(madrid), chosen(berlin));
    let mut points = grid_points((-10.0, 30.0), (35.0, 70.0));
    points.extend([madrid, berlin]);
    assert_saved_converts_bit_identically("EPSG:4230", "EPSG:4326", &points);
}

#[test]
fn a_saved_grid_transform_converts_bit_identically() {
    horizontal_shift_grid::register_file(
        "conus",
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/proj-gie/tests/conus"
        ),
    )
    .unwrap();
    let point = Coord3d::new(-100.0, 35.0, 0.0);
    let shifted = Transform::new("EPSG:4267", "EPSG:4269")
        .unwrap()
        .convert(point)
        .unwrap();
    assert!((shifted.x - point.x).abs() > 1e-5, "{shifted:?}");
    assert_saved_converts_bit_identically(
        "EPSG:4267",
        "EPSG:4269",
        &grid_points((-120.0, -75.0), (26.0, 48.0)),
    );
    assert_fixture_is_current("epsg_4267_to_4269.json", "EPSG:4267", "EPSG:4269");
}

fn assert_fixture_is_current(name: &str, from: &str, to: &str) {
    let path = format!(
        "{}/tests/data/saved_transform/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let fixture = std::fs::read_to_string(path).unwrap();
    assert_eq!(
        fixture.strip_suffix('\n'),
        Some(Transform::new(from, to).unwrap().to_saved().as_str()),
        "{name}"
    );
}

#[test]
fn the_saved_projection_fixture_is_current() {
    assert_fixture_is_current("epsg_4326_to_32618.json", "EPSG:4326", "EPSG:32618");
}

#[test]
fn a_saved_transform_of_another_version_raises() {
    let saved = Transform::new("EPSG:4326", "EPSG:3857")
        .unwrap()
        .to_saved()
        .replace("\"version\":2", "\"version\":1");
    let error = Transform::from_saved(&saved).unwrap_err();
    assert!(error.to_string().contains("version"), "{error}");
}

#[test]
fn a_saved_transform_writes_each_repeated_object_once() {
    let saved = Transform::new("EPSG:4326", "EPSG:32618")
        .unwrap()
        .to_saved();
    for name in [
        "WGS 84 / UTM zone 18N",
        "World Geodetic System 1984 ensemble",
    ] {
        let written = format!("\"name\":\"{name}\"");
        assert_eq!(saved.matches(&written).count(), 1, "{name}");
    }
}

#[test]
fn a_saved_transform_with_a_reference_to_no_shared_object_raises() {
    let saved = Transform::new("EPSG:4326", "EPSG:3857").unwrap().to_saved();
    let broken = saved.replacen("{\"shared\":0}", "{\"shared\":1000}", 1);
    assert_ne!(broken, saved);
    let error = Transform::from_saved(&broken).unwrap_err();
    assert!(error.to_string().contains("shared object 1000"), "{error}");
}
