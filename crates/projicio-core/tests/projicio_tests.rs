// Comprehensive integration tests for projicio-core.

use projicio_core::{Coord3d, CrsToCrsOptions, Ellipsoid, Transform};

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

// macos's libm gives an easting 1 ulp below the bits glibc's libm gives here and in PROJ
#[cfg(target_os = "linux")]
#[test]
fn utm_zones_from_epsg_codes_match_proj_bit_for_bit() {
    // cs2cs from PROJ 9.8.1 and gdal's osr, where cct over projinfo's pipeline gives a northing 1 ulp higher
    let t = Transform::new("EPSG:4326", "EPSG:32633").unwrap();
    let Coord3d { x, y, .. } = t
        .convert(Coord3d::new(12.57265, 41.881099999999996, 0.0))
        .unwrap();
    assert_eq!((x, y), (298592.19661508605, 4639424.093046518));
}

fn codeless_projected_crs(conversion: &str) -> String {
    // gdalwarp writes a crs with no EPSG code as PROJJSON without ids, named unknown
    r#"{"type":"ProjectedCRS","name":"unknown","base_crs":{"type":"GeographicCRS","name":"unknown","datum":{"type":"GeodeticReferenceFrame","name":"Unknown based on GRS 1980 ellipsoid","ellipsoid":{"name":"GRS 1980","semi_major_axis":6378137,"inverse_flattening":298.257222101}},"coordinate_system":{"subtype":"ellipsoidal","axis":[{"name":"Longitude","abbreviation":"lon","direction":"east","unit":"degree"},{"name":"Latitude","abbreviation":"lat","direction":"north","unit":"degree"}]}},"conversion":CONVERSION,"coordinate_system":{"subtype":"Cartesian","axis":[{"name":"Easting","abbreviation":"E","direction":"east","unit":"metre"},{"name":"Northing","abbreviation":"N","direction":"north","unit":"metre"}]}}"#
        .replace("CONVERSION", conversion)
}

fn to_wgs84(source: &str, easting: f64, northing: f64) -> (f64, f64) {
    let transform = Transform::new(source, "EPSG:4326").unwrap();
    let Coord3d { x, y, .. } = transform
        .convert(Coord3d::new(easting, northing, 0.0))
        .unwrap();
    (x, y)
}

#[test]
fn codeless_lambert_conic_runs_inverse_as_cs2cs() {
    let crs = codeless_projected_crs(
        r#"{"name":"unknown","method":{"name":"Lambert Conic Conformal (2SP)"},"parameters":[{"name":"Latitude of false origin","value":46.5,"unit":"degree"},{"name":"Longitude of false origin","value":7.5,"unit":"degree"},{"name":"Latitude of 1st standard parallel","value":45.5,"unit":"degree"},{"name":"Latitude of 2nd standard parallel","value":47.5,"unit":"degree"},{"name":"Easting at false origin","value":500000,"unit":"metre"},{"name":"Northing at false origin","value":200000,"unit":"metre"}]}"#,
    );
    let (lon, lat) = to_wgs84(&crs, 560_000.0, 160_000.0);
    assert!((lon - 8.276_599_891_9).abs() < 1e-9);
    assert!((lat - 46.137_444_145_2).abs() < 1e-9);
}

#[test]
fn codeless_hyperbolic_cassini_runs_by_method_name_as_cs2cs() {
    let crs = codeless_projected_crs(
        r#"{"name":"unknown","method":{"name":"Hyperbolic Cassini-Soldner"},"parameters":[{"name":"Latitude of natural origin","value":-16.25,"unit":"degree"},{"name":"Longitude of natural origin","value":179.3333333333333,"unit":"degree"},{"name":"False easting","value":250000,"unit":"metre"},{"name":"False northing","value":330000,"unit":"metre"}]}"#,
    );
    let (lon, lat) = to_wgs84(&crs, 260_000.0, 320_000.0);
    assert!((lon - 179.426_921_321_6).abs() < 1e-9);
    assert!((lat - -16.340_344_734_9).abs() < 1e-9);
}

#[test]
fn projected_crs_with_east_and_west_axes_is_refused_as_proj_axisswap() {
    let crs = codeless_projected_crs(
        r#"{"name":"unknown","method":{"name":"Transverse Mercator"},"parameters":[{"name":"Latitude of natural origin","value":0,"unit":"degree"},{"name":"Longitude of natural origin","value":-75,"unit":"degree"},{"name":"Scale factor at natural origin","value":0.9996,"unit":"unity"},{"name":"False easting","value":500000,"unit":"metre"},{"name":"False northing","value":0,"unit":"metre"}]}"#,
    )
    .replace(
        r#""name":"Northing","abbreviation":"N","direction":"north""#,
        r#""name":"Westing","abbreviation":"W","direction":"west""#,
    );
    // cs2cs EPSG:4326 on this crs fails with "axisswap: duplicate axes specified"
    let error = Transform::new("EPSG:4326", &crs)
        .and_then(|transform| transform.convert(Coord3d::new(40.0, -75.0, 0.0)))
        .unwrap_err();
    assert!(error.to_string().contains("same axis"), "{error}");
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
    let expected: Vec<Coord3d> = coords
        .iter()
        .map(|&point| t.convert(point).unwrap())
        .collect();
    assert_eq!(t.convert_batch(&coords).unwrap(), expected);
    let mut in_place = coords.clone();
    t.convert_in_place(&mut in_place).unwrap();
    assert_eq!(in_place, expected);
    let mut on_threads = coords.clone();
    t.convert_in_place_on_threads(&mut on_threads, std::num::NonZeroUsize::new(2).unwrap())
        .unwrap();
    assert_eq!(on_threads, expected);
}

#[test]
fn batches_without_simd_equal_convert() {
    let t = Transform::new("EPSG:4326", "EPSG:32618").unwrap();
    let points: Vec<Coord3d> = (0..10_001)
        .map(|index| {
            let fraction = f64::from(index) / 10_000.0;
            Coord3d::new(
                -75.0 + 40.0 * (fraction - 0.5),
                89.0 * (2.0 * fraction - 1.0),
                12.5,
            )
        })
        .collect();
    let without_simd = CrsToCrsOptions {
        simd_batches: false,
        ..CrsToCrsOptions::default()
    };
    let scalar = Transform::with_options("EPSG:4326", "EPSG:32618", without_simd).unwrap();
    let mut converted = points.clone();
    scalar.convert_in_place(&mut converted).unwrap();
    let expected: Vec<Coord3d> = points
        .iter()
        .map(|&point| t.convert(point).unwrap())
        .collect();
    assert_eq!(converted, expected);
}

#[test]
fn simd_batches_raise_the_error_of_their_first_failing_point() {
    let t = Transform::new("EPSG:4326", "EPSG:32618").unwrap();
    let outside = Coord3d::new(-75.0, 91.0, 0.0);
    let mut points = vec![Coord3d::new(-75.0, 10.0, 0.0); 8];
    points[5] = outside;
    let expected = t.convert(outside).unwrap_err().to_string();
    let error = t.convert_in_place(&mut points).unwrap_err().to_string();
    assert_eq!(error, expected);
}

#[test]
fn test_transform_invalid_epsg_format() {
    let result = Transform::new("not_a_crs", "EPSG:4326");
    assert!(result.is_err());
}

#[test]
fn transform_between_epochs_runs_the_time_dependent_helmert_at_the_source_epoch_as_cs2cs() {
    // printf '50 10 0\n' | PROJ_NETWORK=OFF cs2cs -d 12 --s_epoch 2020 --t_epoch 2025 EPSG:9000 EPSG:8999 prints 49.999999994913 10.000000022223 0.004079741426
    let t = Transform::between_epochs("EPSG:9000", 2020.0, "EPSG:8999", 2025.0).unwrap();
    let Coord3d { x: lon, y: lat, z } = t.convert(Coord3d::new(10.0, 50.0, 0.0)).unwrap();
    assert!((lon - 10.000000022223).abs() < 1e-11, "longitude {lon}");
    assert!((lat - 49.999999994913).abs() < 1e-11, "latitude {lat}");
    assert!((z - 0.004079741426).abs() < 1e-6, "height {z}");
}

#[test]
fn transform_runs_at_the_coordinate_epoch_of_either_crs_as_cs2cs() {
    let cases = [
        // printf '40 -100 0\n' | PROJ_NETWORK=OFF cs2cs -d 12 EPSG:7912@2010 EPSG:6319 prints 39.999993744684 -99.999988541536 0.963528054766
        (
            "EPSG:7912@2010",
            "EPSG:6319",
            -99.999988541536,
            39.999993744684,
            0.963528054766,
        ),
        // printf '40 -100 0\n' | PROJ_NETWORK=OFF cs2cs -d 12 EPSG:6319 EPSG:7912@2010 prints 40.000006255317 -100.000011458470 -0.963527565822
        (
            "EPSG:6319",
            "EPSG:7912@2010",
            -100.000011458470,
            40.000006255317,
            -0.963527565822,
        ),
    ];
    for (from, to, expected_lon, expected_lat, expected_height) in cases {
        let t = Transform::new(from, to).unwrap();
        let Coord3d { x: lon, y: lat, z } = t.convert(Coord3d::new(-100.0, 40.0, 0.0)).unwrap();
        assert!(
            (lon - expected_lon).abs() < 1e-11,
            "{from} to {to}: longitude {lon}"
        );
        assert!(
            (lat - expected_lat).abs() < 1e-11,
            "{from} to {to}: latitude {lat}"
        );
        assert!(
            (z - expected_height).abs() < 1e-6,
            "{from} to {to}: height {z}"
        );
    }
}

#[test]
fn transform_with_both_coordinate_epochs_runs_as_between_epochs() {
    // printf '50 10 0\n' | PROJ_NETWORK=OFF cs2cs -d 12 EPSG:9000@2020 EPSG:8999@2025 prints 49.999999994913 10.000000022223 0.004079741426
    let t = Transform::new("EPSG:9000@2020", "EPSG:8999@2025").unwrap();
    let Coord3d { x: lon, y: lat, z } = t.convert(Coord3d::new(10.0, 50.0, 0.0)).unwrap();
    assert!((lon - 10.000000022223).abs() < 1e-11, "longitude {lon}");
    assert!((lat - 49.999999994913).abs() < 1e-11, "latitude {lat}");
    assert!((z - 0.004079741426).abs() < 1e-6, "height {z}");
}

#[test]
fn transform_refuses_a_coordinate_epoch_on_a_static_crs_as_cs2cs() {
    // printf '40 -100\n' | cs2cs EPSG:4267@2010 EPSG:4269 prints "Coordinate epoch should not be provided for a static CRS"
    let Err(error) = Transform::new("EPSG:4267@2010", "EPSG:4269") else {
        panic!("NAD27 is static");
    };
    assert!(error.to_string().contains("static CRS"), "{error}");
}

#[test]
fn transform_at_epoch_refuses_a_second_coordinate_epoch() {
    assert!(Transform::at_epoch("EPSG:7912@2010", "EPSG:6319", 2015.0).is_err());
}

#[test]
fn transform_between_epochs_refuses_a_static_crs_as_cs2cs() {
    // printf -- '-41.3 174.8 100\n' | cs2cs "EPSG:7907@2020" "EPSG:4959@2020" prints "Coordinate epoch should not be provided for a static CRS"
    let Err(error) = Transform::between_epochs("EPSG:7907", 2020.0, "EPSG:4959", 2020.0) else {
        panic!("NZGD2000 is static");
    };
    assert!(error.to_string().contains("static CRS"), "{error}");
}
