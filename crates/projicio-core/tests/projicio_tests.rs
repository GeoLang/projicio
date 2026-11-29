// Comprehensive integration tests for projicio-core.

use projicio_core::{Coord3d, Ellipsoid, Transform};

// ═══════════════════════════════════════════════════════════════════════════
// Ellipsoid tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_ellipsoid_wgs84_parameters() {
    let e = Ellipsoid::WGS84;
    assert_eq!(e.a, 6_378_137.0);
    assert!((e.f - 1.0 / 298.257_223_563).abs() < 1e-15);
}

#[test]
fn test_ellipsoid_semi_minor_axis() {
    let e = Ellipsoid::WGS84;
    // b ≈ 6356752.3 for WGS84
    let b = e.b();
    assert!((b - 6_356_752.314).abs() < 1.0);
}

#[test]
fn test_ellipsoid_eccentricity() {
    let e = Ellipsoid::WGS84;
    let e2 = e.e2();
    // e² ≈ 0.00669437999
    assert!((e2 - 0.006_694_38).abs() < 1e-6);
}

#[test]
fn test_ellipsoid_sphere_has_zero_flattening() {
    let s = Ellipsoid::SPHERE;
    assert_eq!(s.f, 0.0);
    assert_eq!(s.b(), s.a);
    assert_eq!(s.e2(), 0.0);
}

// ═══════════════════════════════════════════════════════════════════════════
// Transform (high-level API) tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_transform_4326_to_3857() {
    let t = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
    let Coord3d { x, y, .. } = t.convert(Coord3d::new(0.0, 0.0, 0.0)).unwrap();
    assert!(x.abs() < 1.0);
    assert!(y.abs() < 1.0);
}

#[test]
fn test_transform_3857_to_4326_london() {
    let t = Transform::new("EPSG:3857", "EPSG:4326").unwrap();
    // Web Mercator coords for London (approx)
    let Coord3d { x: lon, y: lat, .. } =
        t.convert(Coord3d::new(-14226.0, 6_711_568.0, 0.0)).unwrap();
    assert!((lon - (-0.1278)).abs() < 0.1); // approximate
    assert!((lat - 51.5074).abs() < 0.5);
}

#[test]
fn test_transform_identity_4326_to_4326() {
    let t = Transform::new("EPSG:4326", "EPSG:4326").unwrap();
    let Coord3d { x, y, .. } = t.convert(Coord3d::new(-3.0, 51.0, 0.0)).unwrap();
    assert!((x - (-3.0)).abs() < 1e-10);
    assert!((y - 51.0).abs() < 1e-10);
}

#[test]
fn test_transform_utm_zone() {
    let t = Transform::new("EPSG:4326", "EPSG:32630").unwrap(); // UTM zone 30N
    let Coord3d {
        x: easting,
        y: northing,
        ..
    } = t.convert(Coord3d::new(-3.0, 51.0, 0.0)).unwrap();
    // Central meridian → easting ≈ 500000
    assert!((easting - 500_000.0).abs() < 1.0);
    assert!(northing > 5_000_000.0);
}

#[test]
fn test_transform_unsupported_crs() {
    let result = Transform::new("EPSG:4326", "EPSG:99999");
    assert!(result.is_err());
}

#[test]
fn test_transform_batch() {
    let t = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
    let coords = vec![
        Coord3d::new(0.0, 0.0, 0.0),
        Coord3d::new(1.0, 1.0, 0.0),
        Coord3d::new(-1.0, -1.0, 0.0),
    ];
    let results = t.convert_batch(&coords).unwrap();
    assert_eq!(results.len(), 3);
}

#[test]
fn test_transform_invalid_epsg_format() {
    let result = Transform::new("not_a_crs", "EPSG:4326");
    assert!(result.is_err());
}

#[test]
fn transform_between_epochs_runs_the_time_dependent_helmert_at_the_source_epoch_as_cs2cs() {
    // printf '50 10 0\n' | PROJ_NETWORK=OFF cs2cs -d 12 "EPSG:9000@2020" "EPSG:8999@2025" prints 49.999999994913 10.000000022223 0.004079741426
    let t = Transform::between_epochs("EPSG:9000", 2020.0, "EPSG:8999", 2025.0).unwrap();
    let Coord3d { x: lon, y: lat, z } = t.convert(Coord3d::new(10.0, 50.0, 0.0)).unwrap();
    assert!((lon - 10.000000022223).abs() < 1e-11, "longitude {lon}");
    assert!((lat - 49.999999994913).abs() < 1e-11, "latitude {lat}");
    assert!((z - 0.004079741426).abs() < 1e-6, "height {z}");
}

#[test]
fn transform_between_epochs_refuses_a_static_crs_as_cs2cs() {
    // printf -- '-41.3 174.8 100\n' | cs2cs "EPSG:7907@2020" "EPSG:4959@2020" prints "Coordinate epoch should not be provided for a static CRS"
    let Err(error) = Transform::between_epochs("EPSG:7907", 2020.0, "EPSG:4959", 2020.0) else {
        panic!("NZGD2000 is static");
    };
    assert!(error.to_string().contains("static CRS"), "{error}");
}
