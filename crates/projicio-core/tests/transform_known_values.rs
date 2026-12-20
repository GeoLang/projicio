#![cfg(feature = "registry")]

// Known-value tests for national grids built from the embedded EPSG registry.
//
// The projection-only cases use a source CRS on the same datum as the target so
// no datum shift is involved and the published numbers apply exactly.

use projicio_core::{Coord3d, CrsToCrsOptions, Error, ProjErrorCode, Transform, missing_grids};

/// Degrees from a degree/minute/second triple, so test inputs can be written the
/// way the source documents print them.
fn dms(d: f64, m: f64, s: f64) -> f64 {
    d.signum() * (d.abs() + m / 60.0 + s / 3600.0)
}

// ═══════════════════════════════════════════════════════════════════════════
// Known-value transforms, published sources
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_bng_27700_iogp_worked_example() {
    // IOGP Geomatics Guidance Note 7 part 2 (373-07-02, September 2019) pages 54-55,
    // Transverse Mercator worked example for OSGB 1936 / British National Grid:
    // lat 50 deg 30' 00" N, lon 00 deg 30' 00" E gives E 577274.99 m, N 69740.50 m.
    // https://www.iogp.org/wp-content/uploads/2019/09/373-07-02.pdf
    // EPSG:4277 is OSGB 1936 geographic, the same datum as EPSG:27700, so this is
    // the pure projection the guidance note computes.
    let t = Transform::new("EPSG:4277", "EPSG:27700").unwrap();
    let Coord3d { x: e, y: n, .. } = t
        .convert(Coord3d::new(dms(0.0, 30.0, 0.0), dms(50.0, 30.0, 0.0), 0.0))
        .unwrap();
    assert!((e - 577_274.99).abs() < 0.01, "easting {e}");
    assert!((n - 69_740.50).abs() < 0.01, "northing {n}");
}

#[test]
fn test_laea_europe_3035_iogp_worked_example() {
    // IOGP Geomatics Guidance Note 7 part 2 (373-07-02, September 2019) page 79,
    // Lambert Azimuthal Equal Area worked example for ETRS89 / ETRS-LAEA:
    // lat 50 deg N, lon 5 deg E gives E 3962799.45 m, N 2999718.85 m.
    // https://www.iogp.org/wp-content/uploads/2019/09/373-07-02.pdf
    // EPSG:4258 is ETRS89 geographic, the same datum as EPSG:3035.
    let t = Transform::new("EPSG:4258", "EPSG:3035").unwrap();
    let Coord3d { x: e, y: n, .. } = t.convert(Coord3d::new(5.0, 50.0, 0.0)).unwrap();
    assert!((e - 3_962_799.45).abs() < 0.01, "easting {e}");
    assert!((n - 2_999_718.85).abs() < 0.01, "northing {n}");
}

#[test]
fn test_laea_europe_3035_iogp_worked_example_inverse() {
    let t = Transform::new("EPSG:3035", "EPSG:4258").unwrap();
    let Coord3d { x: lon, y: lat, .. } = t
        .convert(Coord3d::new(3_962_799.45, 2_999_718.85, 0.0))
        .unwrap();
    assert!((lon - 5.0).abs() < 1e-7, "longitude {lon}");
    assert!((lat - 50.0).abs() < 1e-7, "latitude {lat}");
}

/// Lambert-93 easting and northing from the constants IGN publishes for the
/// projection, using IGN's own forward algorithm.
///
/// IGN Notes Techniques NT/G 71 "Projection cartographique conique conforme de
/// Lambert - Algorithmes" (1st ed. January 1995) tabulates, for Lambert-93,
/// n = 0.7256077650, c = 11754255.426 m, Xs = 700000.0 m, Ys = 12655612.050 m,
/// on GRS 1980 with central meridian 3 deg E.
/// https://geodesie.ign.fr/files/geodesie/2025-02/NTG_71.pdf
///
/// This is an independent check of the projection: projicio derives its own conic
/// constants from the standard parallels, while this derives nothing and applies the
/// published ones. Ys is published to a tenth of a millimetre, which sets the floor
/// on how closely the two can agree.
fn ign_lambert93(lon_deg: f64, lat_deg: f64) -> (f64, f64) {
    const N: f64 = 0.725_607_765_0;
    const C: f64 = 11_754_255.426;
    const XS: f64 = 700_000.0;
    const YS: f64 = 12_655_612.050;

    let f: f64 = 1.0 / 298.257_222_101;
    let e = (2.0 * f - f * f).sqrt();
    let phi = lat_deg.to_radians();
    let lam = lon_deg.to_radians() - 3.0_f64.to_radians();

    // isometric latitude, IGN ALG0001
    let l = ((std::f64::consts::FRAC_PI_4 + phi / 2.0).tan()
        * ((1.0 - e * phi.sin()) / (1.0 + e * phi.sin())).powf(e / 2.0))
    .ln();

    // IGN ALG0003
    let r = C * (-N * l).exp();
    let gamma = N * lam;
    (XS + r * gamma.sin(), YS - r * gamma.cos())
}

#[test]
fn test_lambert93_2154_matches_ign_published_constants() {
    let t = Transform::new("EPSG:4171", "EPSG:2154").unwrap();
    // Paris, Nantes, Strasbourg, Marseille: spread across the zone so a wrong conic
    // cannot hide near the origin.
    for (lon, lat) in [(2.35, 48.85), (-1.55, 47.22), (7.75, 48.58), (5.37, 43.3)] {
        let Coord3d { x: e, y: n, .. } = t.convert(Coord3d::new(lon, lat, 0.0)).unwrap();
        let (want_e, want_n) = ign_lambert93(lon, lat);
        assert!((e - want_e).abs() < 0.001, "easting {e} vs {want_e}");
        assert!((n - want_n).abs() < 0.001, "northing {n} vs {want_n}");
    }
}

#[test]
fn test_lambert93_2154_false_origin() {
    // EPSG:2154 places its false origin at lat 46.5 N, lon 3 E with easting 700000 m
    // and northing 6600000 m, so that pair is exact by definition.
    // https://epsg.io/2154, and IGN as cited on ign_lambert93 above.
    let t = Transform::new("EPSG:4171", "EPSG:2154").unwrap();
    let Coord3d { x: e, y: n, .. } = t.convert(Coord3d::new(3.0, 46.5, 0.0)).unwrap();
    assert!((e - 700_000.0).abs() < 1e-6, "easting {e}");
    assert!((n - 6_600_000.0).abs() < 1e-6, "northing {n}");
}

#[test]
fn test_state_plane_26985_ngs_datasheet() {
    // NOAA NGS datasheet for mark JV7114 (designation 20322, Montgomery County MD),
    // NAD83(2011) epoch 2010.00, State Plane Maryland zone 1900 = EPSG:26985:
    //   NAD 83(2011) POSITION- 39 00 38.66215(N) 077 09 15.14805(W)
    //   ;SPC MD - 149,209.682   386,644.192   MT
    // https://www.ngs.noaa.gov/cgi-bin/ds_mark.prl?PidBox=JV7114
    // EPSG:4269 is NAD83 geographic, the same datum as EPSG:26985.
    let t = Transform::new("EPSG:4269", "EPSG:26985").unwrap();
    let Coord3d { x: e, y: n, .. } = t
        .convert(Coord3d::new(
            dms(-77.0, 9.0, 15.14805),
            dms(39.0, 0.0, 38.66215),
            0.0,
        ))
        .unwrap();
    assert!((e - 386_644.192).abs() < 0.001, "easting {e}");
    assert!((n - 149_209.682).abs() < 0.001, "northing {n}");
}

#[test]
fn test_state_plane_2248_ngs_datasheet_us_survey_feet() {
    // Same NGS mark JV7114, the US survey foot form of the Maryland zone (EPSG:2248):
    //   ;SPC MD - 489,532.10  1,268,515.15   sFT
    // https://www.ngs.noaa.gov/cgi-bin/ds_mark.prl?PidBox=JV7114
    // This is the unit handling check: the grid is identical to EPSG:26985 but the
    // axis unit is the US survey foot, not the metre.
    let t = Transform::new("EPSG:4269", "EPSG:2248").unwrap();
    let Coord3d { x: e, y: n, .. } = t
        .convert(Coord3d::new(
            dms(-77.0, 9.0, 15.14805),
            dms(39.0, 0.0, 38.66215),
            0.0,
        ))
        .unwrap();
    assert!((e - 1_268_515.15).abs() < 0.01, "easting {e}");
    assert!((n - 489_532.10).abs() < 0.01, "northing {n}");
}

// ═══════════════════════════════════════════════════════════════════════════
// Agreement between two CRSs on the same grid
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_etrs89_utm32n_agrees_with_wgs84_utm32n() {
    // EPSG:25832 (ETRS89 / UTM 32N, GRS80) and EPSG:32632 (WGS84 / UTM 32N) share the
    // same grid definition and their ellipsoids differ only in the 9th digit of the
    // flattening, so the two must agree to well under a millimetre.
    let etrs89 = Transform::new("EPSG:4258", "EPSG:25832").unwrap();
    let wgs84 = Transform::new("EPSG:4326", "EPSG:32632").unwrap();

    for (lon, lat) in [(9.0, 52.0), (6.5, 47.5), (11.9, 58.0), (7.1, 50.7)] {
        let Coord3d { x: fe, y: fn_, .. } = etrs89.convert(Coord3d::new(lon, lat, 0.0)).unwrap();
        let Coord3d { x: ne, y: nn, .. } = wgs84.convert(Coord3d::new(lon, lat, 0.0)).unwrap();
        assert!(
            (fe - ne).abs() < 0.001,
            "easting {fe} vs {ne} at {lon},{lat}"
        );
        assert!(
            (fn_ - nn).abs() < 0.001,
            "northing {fn_} vs {nn} at {lon},{lat}"
        );
    }
}

#[test]
fn test_etrs89_utm32n_natural_origin() {
    // EPSG:25832 has latitude of natural origin 0, longitude of natural origin 9 E,
    // false easting 500000 m and false northing 0, so that pair is exact by
    // definition. https://epsg.io/25832
    // Also guards against a units or radians/degrees slip at the engine boundary.
    let t = Transform::new("EPSG:4258", "EPSG:25832").unwrap();
    let Coord3d { x: e, y: n, .. } = t.convert(Coord3d::new(9.0, 0.0, 0.0)).unwrap();
    assert!((e - 500_000.0).abs() < 1e-6, "easting {e}");
    assert!(n.abs() < 1e-6, "northing {n}");
}

// ═══════════════════════════════════════════════════════════════════════════
// Roundtrips
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_roundtrips() {
    let cases: &[(&str, &str, f64, f64)] = &[
        ("EPSG:4277", "EPSG:27700", -2.5, 53.4),
        ("EPSG:4258", "EPSG:3035", 5.0, 50.0),
        ("EPSG:4258", "EPSG:25832", 9.5, 52.5),
        ("EPSG:4171", "EPSG:2154", 2.35, 48.85),
        ("EPSG:4269", "EPSG:2229", -118.25, 34.05),
    ];
    // 1e-7 degrees is roughly a centimetre, which is well inside the iteration
    // tolerance of the inverse solvers and still catches a wrong inverse.
    for &(geo, grid, lon, lat) in cases {
        let forward = Transform::new(geo, grid).unwrap();
        let inverse = Transform::new(grid, geo).unwrap();
        let Coord3d { x, y, .. } = forward.convert(Coord3d::new(lon, lat, 0.0)).unwrap();
        let Coord3d {
            x: back_lon,
            y: back_lat,
            ..
        } = inverse.convert(Coord3d::new(x, y, 0.0)).unwrap();
        assert!((back_lon - lon).abs() < 1e-7, "{grid} lon {back_lon}");
        assert!((back_lat - lat).abs() < 1e-7, "{grid} lat {back_lat}");
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Grids a CRS still needs
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_missing_grids_is_empty_when_no_grid_is_involved() {
    for spec in ["EPSG:4326", "EPSG:32632", "+proj=merc +ellps=WGS84"] {
        assert!(missing_grids(spec).unwrap().is_empty(), "{spec}");
    }
}

#[test]
fn test_missing_grids_names_ostn15_for_british_national_grid() {
    let missing = missing_grids("EPSG:27700").unwrap();
    assert!(
        missing.iter().any(|name| name.contains("OSTN15")),
        "{missing:?}"
    );
}

#[test]
fn test_missing_grids_raises_for_a_spec_it_cannot_read() {
    for spec in ["EPSG:99999", "nonsense", "+proj=nonsuch"] {
        assert!(missing_grids(spec).is_err(), "{spec}");
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Error behaviour
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_garbage_code_errors_cleanly() {
    for bad in ["EPSG:99999", "EPSG:0", "EPSG:4294967295"] {
        let err = Transform::new("EPSG:4326", bad).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("not in the registry"), "{bad} gave {msg}");
    }
}

#[test]
fn test_deprecated_google_mercator_900913_converts_as_cs2cs_does() {
    // echo "40.7128 -74.006" | cs2cs -d 6 EPSG:4326 EPSG:900913 with only proj.db in PROJ_DATA
    let t = Transform::new("EPSG:4326", "EPSG:900913").unwrap();
    let Coord3d { x, y, .. } = t.convert(Coord3d::new(-74.006, 40.7128, 0.0)).unwrap();
    assert!((x - (-8_238_310.235_647)).abs() < 1e-5, "{x}");
    assert!((y - 4_970_071.579_142).abs() < 1e-5, "{y}");
}

#[test]
fn test_deprecated_crs_whose_method_proj_finds_by_name_convert_as_cs2cs_does() {
    // printf '40 -74\n' | cs2cs -d 6 EPSG:<from> EPSG:<to> with only proj.db in PROJ_DATA
    for (from, to, expected_x, expected_y) in [
        // cs2cs reaches EPSG:3785 and 3786 from EPSG:4326 only through a ballpark offset
        (
            "EPSG:4055",
            "EPSG:3785",
            -8_237_642.318_702,
            4_865_942.279_503,
        ),
        (
            "EPSG:4047",
            "EPSG:3786",
            -8_228_433.612_503,
            4_447_801.952_704,
        ),
        (
            "EPSG:4047",
            "EPSG:4088",
            -8_228_433.612_503,
            4_447_801.952_704,
        ),
        (
            "EPSG:4326",
            "EPSG:32662",
            -8_237_642.318_702,
            4_429_529.030_351,
        ),
        (
            "EPSG:4326",
            "EPSG:32663",
            -8_237_642.318_702,
            4_429_529.030_351,
        ),
    ] {
        let t = Transform::new(from, to).unwrap();
        let Coord3d { x, y, .. } = t.convert(Coord3d::new(-74.0, 40.0, 0.0)).unwrap();
        assert!((x - expected_x).abs() < 1e-5, "{to}: {x}");
        assert!((y - expected_y).abs() < 1e-5, "{to}: {y}");
    }
}

#[test]
fn test_garbage_code_as_source_errors_cleanly() {
    assert!(Transform::new("EPSG:99999", "EPSG:4326").is_err());
    assert!(Transform::new("EPSG:99999", "EPSG:27700").is_err());
}

#[test]
fn test_non_numeric_crs_errors_cleanly() {
    for bad in ["", "EPSG:", "EPSG:abc", "nonsense", "EPSG:-1"] {
        let err = Transform::new(bad, "EPSG:4326").unwrap_err();
        assert!(err.to_string().contains("unsupported CRS"), "{bad}");
    }
}

#[test]
fn test_projstring_pair_is_accepted() {
    // two PROJ strings on the same ellipsoid name the same datum, so only the projection runs
    let t = Transform::new(
        "+proj=longlat +ellps=GRS80",
        "+proj=laea +lat_0=52 +lon_0=10 +x_0=4321000 +y_0=3210000 +ellps=GRS80 +units=m",
    )
    .unwrap();
    let Coord3d { x: e, y: n, .. } = t.convert(Coord3d::new(5.0, 50.0, 0.0)).unwrap();
    // Same IOGP worked example as above, reached without an EPSG code.
    assert!((e - 3_962_799.45).abs() < 0.01, "easting {e}");
    assert!((n - 2_999_718.85).abs() < 0.01, "northing {n}");
}

#[test]
fn test_aeqd_projstring_keeps_distance_from_center() {
    // geodukt buffers in a local aeqd plane so metric distances hold in any crs
    let t = Transform::new("EPSG:4326", "+proj=aeqd +lat_0=45 +lon_0=7 +datum=WGS84").unwrap();
    let Coord3d { x, y, .. } = t.convert(Coord3d::new(7.0, 45.0, 0.0)).unwrap();
    assert!(
        x.abs() < 1e-6 && y.abs() < 1e-6,
        "center maps to origin, got ({x}, {y})"
    );
    // one degree north of center, the northing is the meridian arc length
    let Coord3d { x, y, .. } = t.convert(Coord3d::new(7.0, 46.0, 0.0)).unwrap();
    assert!(
        x.abs() < 1e-3,
        "meridian point stays on the y axis, got {x}"
    );
    assert!((y - 111_131.8).abs() < 10.0, "northing {y}");
}

#[test]
fn test_bad_projstring_errors_cleanly() {
    let err = Transform::new("+ellps=WGS84", "EPSG:4326").unwrap_err();
    assert!(err.to_string().contains("unsupported CRS"), "{err}");
    // proj990.sh projinfo fails on both with Error 1027 (Invalid value for an argument)
    for bad in ["+proj=nonsuch", "+proj="] {
        let err = Transform::new(bad, "EPSG:4326").unwrap_err();
        assert!(
            matches!(
                err,
                Error::Proj {
                    code: ProjErrorCode::InvalidOpIllegalArgValue,
                    ..
                }
            ),
            "{bad} gave {err}"
        );
    }
}

#[test]
fn test_a_datum_known_only_by_its_ellipsoid_has_only_a_ballpark_answer() {
    // echo 500000 5000000 | cs2cs -d 12 +proj=utm +zone=32 +ellps=intl +to EPSG:4326 prints 45.152637611567 9.000000000000
    let t = Transform::new("+proj=utm +zone=32 +ellps=intl", "EPSG:4326").unwrap();
    let Coord3d { x: lon, y: lat, .. } = t
        .convert(Coord3d::new(500_000.0, 5_000_000.0, 0.0))
        .unwrap();
    assert!((lon - 9.0).abs() < 1e-9, "longitude {lon}");
    assert!((lat - 45.152_637_611_567).abs() < 1e-9, "latitude {lat}");
    // cs2cs --no-ballpark with the same CRSs exits 3 with "cannot initialize transformation"
    let no_ballpark = CrsToCrsOptions {
        allow_ballpark: false,
        ..CrsToCrsOptions::default()
    };
    let err = Transform::with_options("+proj=utm +zone=32 +ellps=intl", "EPSG:4326", no_ballpark)
        .unwrap_err();
    assert!(err.to_string().contains("WGS 84"), "{err}");
}

// ═══════════════════════════════════════════════════════════════════════════
// Agreement with cs2cs
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_wgs84_projections_match_cs2cs() {
    // these WGS 84 pairs need no datum shift, the expected values are cs2cs 9.9.0's
    let t = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
    let Coord3d { x, y, .. } = t.convert(Coord3d::new(-74.006, 40.7128, 0.0)).unwrap();
    assert!((x - -8_238_310.235_647_004).abs() < 1e-6, "x {x}");
    assert!((y - 4_970_071.579_142_427).abs() < 1e-6, "y {y}");

    let t = Transform::new("EPSG:4326", "EPSG:32618").unwrap();
    let Coord3d { x: e, y: n, .. } = t.convert(Coord3d::new(-74.006, 40.7128, 0.0)).unwrap();
    assert!((e - 583_959.372_324_085).abs() < 1e-6, "easting {e}");
    assert!((n - 4_507_350.998_243_321).abs() < 1e-6, "northing {n}");

    let t = Transform::new("EPSG:4326", "EPSG:32755").unwrap();
    let Coord3d { x: e, y: n, .. } = t.convert(Coord3d::new(151.2093, -33.8688, 0.0)).unwrap();
    assert!((e - 889_449.997_062_198).abs() < 1e-6, "easting {e}");
    assert!((n - 6_244_409.977_258_302).abs() < 1e-6, "northing {n}");
}

#[test]
fn test_wgs84_to_british_national_grid_shifts_datum() {
    let t = Transform::new("EPSG:4326", "EPSG:27700").unwrap();
    let Coord3d { x: e, y: n, .. } = t.convert(Coord3d::new(-0.1275, 51.50722, 0.0)).unwrap();
    // Central London, roughly 530 km east and 180 km north of the grid origin.
    assert!((e - 530_000.0).abs() < 1_000.0, "easting {e}");
    assert!((n - 180_000.0).abs() < 1_000.0, "northing {n}");
}
