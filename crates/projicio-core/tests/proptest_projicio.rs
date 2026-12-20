#![cfg(feature = "registry")]

use std::sync::OnceLock;

use projicio_core::*;
use proptest::prelude::*;

struct RoundTrip {
    forward: Transform,
    inverse: Transform,
}

fn round_trip(
    slot: &'static OnceLock<RoundTrip>,
    geographic: &str,
    projected: &str,
) -> &'static RoundTrip {
    slot.get_or_init(|| RoundTrip {
        forward: Transform::new(geographic, projected).unwrap(),
        inverse: Transform::new(projected, geographic).unwrap(),
    })
}

fn check(trip: &RoundTrip, lon: f64, lat: f64, tolerance: f64) -> Result<(), TestCaseError> {
    let Coord3d { x, y, .. } = trip.forward.convert(Coord3d::new(lon, lat, 0.0))?;
    let Coord3d {
        x: back_lon,
        y: back_lat,
        ..
    } = trip.inverse.convert(Coord3d::new(x, y, 0.0))?;
    prop_assert!(
        (back_lon - lon).abs() < tolerance,
        "lon mismatch: {back_lon} vs {lon}"
    );
    prop_assert!(
        (back_lat - lat).abs() < tolerance,
        "lat mismatch: {back_lat} vs {lat}"
    );
    Ok(())
}

static WEB_MERCATOR: OnceLock<RoundTrip> = OnceLock::new();
static UTM_33N: OnceLock<RoundTrip> = OnceLock::new();
static LAMBERT_93: OnceLock<RoundTrip> = OnceLock::new();
static ETRS_LAEA: OnceLock<RoundTrip> = OnceLock::new();
static ANTARCTIC_POLAR_STEREOGRAPHIC: OnceLock<RoundTrip> = OnceLock::new();
static TRINIDAD_CASSINI: OnceLock<RoundTrip> = OnceLock::new();
static BORNEO_HOTINE: OnceLock<RoundTrip> = OnceLock::new();
static BRAZIL_POLYCONIC: OnceLock<RoundTrip> = OnceLock::new();
static EQUAL_EARTH: OnceLock<RoundTrip> = OnceLock::new();
static MADAGASCAR_LABORDE: OnceLock<RoundTrip> = OnceLock::new();

proptest! {
    #[test]
    fn web_mercator_roundtrip(lon in -179.9f64..179.9, lat in -85.0f64..85.0) {
        check(round_trip(&WEB_MERCATOR, "EPSG:4326", "EPSG:3857"), lon, lat, 1e-9)?;
    }

    #[test]
    fn utm_roundtrip(lon in 9.0f64..21.0, lat in -80.0f64..84.0) {
        check(round_trip(&UTM_33N, "EPSG:4326", "EPSG:32633"), lon, lat, 1e-9)?;
    }

    #[test]
    fn lambert_conformal_conic_roundtrip(lon in -5.0f64..10.0, lat in 41.0f64..52.0) {
        check(round_trip(&LAMBERT_93, "EPSG:4171", "EPSG:2154"), lon, lat, 1e-9)?;
    }

    #[test]
    fn lambert_azimuthal_equal_area_roundtrip(lon in -30.0f64..40.0, lat in 30.0f64..75.0) {
        check(round_trip(&ETRS_LAEA, "EPSG:4258", "EPSG:3035"), lon, lat, 1e-9)?;
    }

    #[test]
    fn polar_stereographic_roundtrip(lon in -179.0f64..179.0, lat in -89.0f64..-60.0) {
        check(round_trip(&ANTARCTIC_POLAR_STEREOGRAPHIC, "EPSG:4326", "EPSG:3031"), lon, lat, 1e-9)?;
    }

    #[test]
    fn cassini_soldner_roundtrip(lon in -64.0f64..-58.0, lat in 7.0f64..14.0) {
        check(round_trip(&TRINIDAD_CASSINI, "EPSG:4302", "EPSG:30200"), lon, lat, 1e-7)?;
    }

    #[test]
    fn hotine_oblique_mercator_roundtrip(lon in 109.0f64..121.0, lat in -2.0f64..10.0) {
        check(round_trip(&BORNEO_HOTINE, "EPSG:4298", "EPSG:29873"), lon, lat, 1e-7)?;
    }

    #[test]
    fn american_polyconic_roundtrip(lon in -74.0f64..-34.0, lat in -34.0f64..6.0) {
        check(round_trip(&BRAZIL_POLYCONIC, "EPSG:4674", "EPSG:5880"), lon, lat, 1e-7)?;
    }

    #[test]
    fn equal_earth_roundtrip(lon in -179.0f64..179.0, lat in -89.0f64..89.0) {
        check(round_trip(&EQUAL_EARTH, "EPSG:4326", "EPSG:8857"), lon, lat, 1e-7)?;
    }

    #[test]
    fn laborde_roundtrip(lon in 42.0f64..51.0, lat in -26.0f64..-11.0) {
        check(round_trip(&MADAGASCAR_LABORDE, "EPSG:4297", "EPSG:8441"), lon, lat, 1e-6)?;
    }

    #[test]
    fn geocentric_roundtrip(
        lon_deg in -179.9f64..179.9,
        lat_deg in -89.9f64..89.9,
        h in -500.0f64..50000.0,
    ) {
        let conversion = GeocentricConversion::new(&Ellipsoid::WGS84).unwrap();
        let start = GeodeticCoord {
            longitude: lon_deg.to_radians(),
            latitude: lat_deg.to_radians(),
            height: h,
        };
        let back = conversion.inverse(conversion.forward(start)?);
        prop_assert!((back.latitude - start.latitude).abs() < 1e-11, "lat mismatch: {back:?}");
        prop_assert!((back.longitude - start.longitude).abs() < 1e-11, "lon mismatch: {back:?}");
        prop_assert!((back.height - h).abs() < 1e-4, "height mismatch: {back:?}");
    }

    #[test]
    fn ellipsoid_b_less_than_a(
        a in 6_000_000.0f64..7_000_000.0,
        inv_f in 200.0f64..400.0,
    ) {
        let e = Ellipsoid::new(a, 1.0 / inv_f);
        prop_assert!(e.b() < a);
        prop_assert!(e.b() > 0.0);
    }
}
