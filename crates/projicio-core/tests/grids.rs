#![cfg(feature = "registry")]

// Datum shift grids driving Transform.
//
// This is its own test binary on purpose. A registered grid stays registered for the life
// of the process, so every test uses grid names of its own, and the tests that check a
// refusal before registering do so in sequence within one test.

use projicio_core::{
    Coord3d, CrsToCrsOptions, Error, Transform, horizontal_shift_grid, missing_grids,
    missing_grids_at,
};

// ═══════════════════════════════════════════════════════════════════════════
// Synthetic NTv2 builder
// ═══════════════════════════════════════════════════════════════════════════

/// Build a valid single sub-grid NTv2 file applying a constant shift.
///
/// Layout per the NTv2 specification: an 11 record overview header, an 11 record
/// sub-grid header, then one 16 byte record per node. Records are 8 ASCII bytes of tag
/// followed by 8 bytes of value. Longitudes in the header are positive WEST, which is
/// why `west` is larger than `east` for a box straddling the prime meridian.
///
/// A constant shift keeps the expected output exact: bilinear interpolation of equal
/// corner values returns that value, so no interpolation tolerance enters the test.
fn synthetic_ntv2(
    south: f64,
    north: f64,
    east_pos_west: f64,
    west_pos_west: f64,
    inc: f64,
    lat_shift_sec: f32,
    lon_shift_sec: f32,
) -> Vec<u8> {
    fn rec(tag: &str, payload: &[u8]) -> Vec<u8> {
        let mut v = format!("{tag:<8}").into_bytes();
        v.extend_from_slice(payload);
        assert_eq!(v.len(), 16, "NTv2 records are 16 bytes");
        v
    }
    fn text(s: &str) -> Vec<u8> {
        format!("{s:<8}").into_bytes()
    }
    /// An i32 value padded to the 8 byte value slot.
    fn int(v: i32) -> Vec<u8> {
        let mut b = v.to_le_bytes().to_vec();
        b.extend_from_slice(&[0; 4]);
        b
    }

    let mut b = Vec::new();
    // NUM_OREC carries 11, which is also how a reader detects endianness.
    b.extend(rec("NUM_OREC", &int(11)));
    b.extend(rec("NUM_SREC", &int(11)));
    b.extend(rec("NUM_FILE", &int(1)));
    b.extend(rec("GS_TYPE", &text("SECONDS")));
    b.extend(rec("VERSION", &text("NTv2.0")));
    b.extend(rec("SYSTEM_F", &text("SRC")));
    b.extend(rec("SYSTEM_T", &text("DST")));
    for (tag, v) in [
        ("MAJOR_F", 6_378_206.4f64),
        ("MINOR_F", 6_356_583.8),
        ("MAJOR_T", 6_378_137.0),
        ("MINOR_T", 6_356_752.314),
    ] {
        b.extend(rec(tag, &v.to_le_bytes()));
    }
    assert_eq!(b.len(), 176);

    let (s, n) = (south * 3600.0, north * 3600.0);
    let (e, w) = (east_pos_west * 3600.0, west_pos_west * 3600.0);
    let i = inc * 3600.0;

    // The same node counts the reader derives, so GS_COUNT agrees with the header box.
    let rows = (((n - s).abs() / i + 0.5) + 1.0).floor() as usize;
    let cols = (((w - e).abs() / i + 0.5) + 1.0).floor() as usize;
    let count = rows * cols;

    b.extend(rec("SUB_NAME", &text("TESTGRID")));
    b.extend(rec("PARENT", &text("NONE")));
    b.extend(rec("CREATED", &text("01011990")));
    b.extend(rec("UPDATED", &text("01011990")));
    b.extend(rec("S_LAT", &s.to_le_bytes()));
    b.extend(rec("N_LAT", &n.to_le_bytes()));
    b.extend(rec("E_LONG", &e.to_le_bytes()));
    b.extend(rec("W_LONG", &w.to_le_bytes()));
    b.extend(rec("LAT_INC", &i.to_le_bytes()));
    b.extend(rec("LONG_INC", &i.to_le_bytes()));
    b.extend(rec("GS_COUNT", &int(count as i32)));

    for _ in 0..count {
        b.extend_from_slice(&lat_shift_sec.to_le_bytes());
        b.extend_from_slice(&lon_shift_sec.to_le_bytes());
        // Accuracy columns, unused by the interpolation.
        b.extend_from_slice(&0.0f32.to_le_bytes());
        b.extend_from_slice(&0.0f32.to_le_bytes());
    }
    b
}

const SEC: f64 = 1.0 / 3600.0;
// PROJ's NTv2Grid::valueAt casts each shift in radians to float, which moves a constant shift by up to 1e-10 degrees
const GRID_SHIFT_TOLERANCE_DEGREES: f64 = 1e-9;

#[test]
fn point_outside_the_grid_errors_naming_it() {
    let grid = synthetic_ntv2(0.0, 4.0, 0.0, 4.0, 1.0, 1.0, 1.0);
    horizontal_shift_grid::register_bytes("projicio-test-tinybox.gsb", &grid).unwrap();

    let src = "+proj=longlat +ellps=clrk66 +nadgrids=projicio-test-tinybox.gsb";
    let t = Transform::new(src, "EPSG:4326").unwrap();

    // inside the box, which spans 4W to 0 and 0N to 4N
    let Coord3d { x: lon, y: lat, .. } = t.convert(Coord3d::new(-2.0, 2.0, 0.0)).unwrap();
    assert!(
        (lat - (2.0 + SEC)).abs() < GRID_SHIFT_TOLERANCE_DEGREES,
        "lat {lat}"
    );
    assert!(
        (lon - (-2.0 - SEC)).abs() < GRID_SHIFT_TOLERANCE_DEGREES,
        "lon {lon}"
    );

    let err = t
        .convert(Coord3d::new(50.0, 50.0, 0.0))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("outside") && err.contains("projicio-test-tinybox.gsb"),
        "{err}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// OSTN15 shaped: a real national grid transform driven by a registered grid
// ═══════════════════════════════════════════════════════════════════════════

/// EPSG:27700 as OS defines the projection, with the datum shift taken from a named
/// grid rather than the 7 parameter Helmert the embedded definition carries.
///
/// This is the shape of a real OSTN15 setup. With the OS file registered as
/// "OSTN15_NTv2_OSGBtoETRS.gsb" this is the string a user writes, and the projection
/// parameters here are the published EPSG:27700 ones. See docs/guide.md for how to obtain
/// the real file and validate against OS test points, which cannot be done here because
/// projicio embeds no grid data.
fn bng_via_grid(grid_name: &str) -> String {
    format!(
        "+proj=tmerc +lat_0=49 +lon_0=-2 +k=0.9996012717 +x_0=400000 +y_0=-100000 \
         +ellps=airy +nadgrids={grid_name} +units=m +no_defs"
    )
}

/// The same projection with no datum information, so no shift is applied at all.
const BNG_PROJECTION_ONLY: &str = concat!(
    "+proj=tmerc +lat_0=49 +lon_0=-2 +k=0.9996012717 +x_0=400000 +y_0=-100000 ",
    "+ellps=airy +units=m +no_defs"
);

const OSGB36_GEOGRAPHIC_ONLY: &str = "+proj=longlat +ellps=airy +no_defs";

/// A grid over Great Britain, 8W to 2E and 49N to 61N. In the header longitudes are
/// positive west, so 2E is -2, and so is the longitude shift for a point that moves
/// east. Read in the grid's forward direction, from the source datum towards WGS84,
/// this adds 3 arc seconds of latitude and 2 arc seconds of eastward longitude. It
/// stands in for what OSTN15 does at metre level.
fn gb_grid() -> Vec<u8> {
    synthetic_ntv2(49.0, 61.0, -2.0, 8.0, 2.0, 3.0, -2.0)
}

#[test]
fn test_ostn15_shaped_grid_drives_the_datum_shift() {
    let name = "projicio-test-ostn15-shift.gsb";
    horizontal_shift_grid::register_bytes(name, &gb_grid()).unwrap();

    let (lon, lat) = (-0.1275, 51.50722); // central London
    let gridded = Transform::new("EPSG:4258", &bng_via_grid(name)).unwrap();
    let Coord3d { x: e, y: n, .. } = gridded.convert(Coord3d::new(lon, lat, 0.0)).unwrap();

    // The destination applies the grid in the inverse direction, so an ETRS89 point
    // lands on the OSGB36 geodetic point whose forward shift returns it. For a constant
    // grid that is the input minus the shift, so 3 arc seconds south and 2 arc seconds
    // west. Project that directly, with no datum involved, and the two must agree.
    // A millimetre of tolerance, since the inverse grid shift is solved iteratively.
    let plain = Transform::new(OSGB36_GEOGRAPHIC_ONLY, BNG_PROJECTION_ONLY).unwrap();
    let Coord3d {
        x: want_e,
        y: want_n,
        ..
    } = plain
        .convert(Coord3d::new(lon - 2.0 * SEC, lat - 3.0 * SEC, 0.0))
        .unwrap();
    assert!((e - want_e).abs() < 1e-3, "easting {e} vs {want_e}");
    assert!((n - want_n).abs() < 1e-3, "northing {n} vs {want_n}");

    // And the grid genuinely changed the answer: with no OSTN15 registered, EPSG:27700
    // falls back on a Helmert shift, and these two must land tens of metres apart.
    let helmert = Transform::new("EPSG:4258", "EPSG:27700").unwrap();
    let Coord3d { x: he, y: hn, .. } = helmert.convert(Coord3d::new(lon, lat, 0.0)).unwrap();
    let moved = (e - he).hypot(n - hn);
    assert!(
        (10.0..500.0).contains(&moved),
        "grid path should differ from the Helmert path by tens of metres, got {moved}"
    );
}

#[test]
fn test_gridded_bng_roundtrips() {
    // Its own grid name, since a name can only be registered once per process and
    // tests run in parallel.
    let name = "projicio-test-ostn15-roundtrip.gsb";
    horizontal_shift_grid::register_bytes(name, &gb_grid()).unwrap();

    let spec = bng_via_grid(name);
    let forward = Transform::new("EPSG:4258", &spec).unwrap();
    let inverse = Transform::new(&spec, "EPSG:4258").unwrap();
    let (lon, lat) = (-2.5, 53.4);
    let Coord3d { x: e, y: n, .. } = forward.convert(Coord3d::new(lon, lat, 0.0)).unwrap();
    let Coord3d {
        x: back_lon,
        y: back_lat,
        ..
    } = inverse.convert(Coord3d::new(e, n, 0.0)).unwrap();
    assert!((back_lon - lon).abs() < 1e-9, "lon {back_lon}");
    assert!((back_lat - lat).abs() < 1e-9, "lat {back_lat}");
}

#[test]
#[ignore = "needs the real OS grid, set PROJICIO_OSTN15_GSB to its path"]
fn test_ostn15_real_grid_os_test_point_tp01() {
    // Validation against the real Ordnance Survey grid, which cannot ship with the
    // crate. Get OSTN15_NTv2_OSGBtoETRS.gsb from the NTv2 format files zip at
    // https://www.ordnancesurvey.co.uk/geodesy-positioning/coordinate-transformations/resources
    // then run:
    //   PROJICIO_OSTN15_GSB=/path/to/OSTN15_NTv2_OSGBtoETRS.gsb \
    //     cargo test -p projicio-core --test grids -- --ignored ostn15_real
    //
    // Expected values are OS test point TP01, from the developer pack files
    // OSTN15_OSGM15_TestInput_ETRStoOSGB.txt and OSTN15_OSGM15_TestOutput_ETRStoOSGB.txt:
    //   TP01,49.92226393730,-6.29977752014,100.000  ->  TP01,91492.146,11318.804,46.519
    // The same pair is quoted from the OS developer pack in
    // https://github.com/OSGeo/PROJ/issues/2173
    let Ok(path) = std::env::var("PROJICIO_OSTN15_GSB") else {
        panic!("set PROJICIO_OSTN15_GSB to the path of OSTN15_NTv2_OSGBtoETRS.gsb");
    };

    let name = "OSTN15_NTv2_OSGBtoETRS.gsb";
    horizontal_shift_grid::register_file(name, &path).unwrap();

    let t = Transform::new("EPSG:4258", &bng_via_grid(name)).unwrap();
    let Coord3d { x: e, y: n, .. } = t
        .convert(Coord3d::new(-6.299_777_520_14, 49.922_263_937_30, 0.0))
        .unwrap();

    // OS publishes the grid to a millimetre, so agree to a millimetre.
    assert!((e - 91_492.146).abs() < 0.001, "easting {e}");
    assert!((n - 11_318.804).abs() < 0.001, "northing {n}");
}

// ═══════════════════════════════════════════════════════════════════════════
// What a CRS still needs
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn missing_grids_empties_once_the_named_grid_is_registered() {
    let name = "projicio-test-missing-grids.gsb";
    let spec = format!("+proj=longlat +ellps=clrk66 +nadgrids={name}");
    assert_eq!(missing_grids(&spec).unwrap(), [name]);

    horizontal_shift_grid::register_bytes(name, &synthetic_ntv2(0.0, 2.0, 0.0, 2.0, 1.0, 1.0, 1.0))
        .unwrap();
    assert!(missing_grids(&spec).unwrap().is_empty());
}

#[test]
fn test_nad27_codes_before_and_after_registering_conus() {
    // EPSG:1241, NAD27 to NAD83 (1), reads us_noaa_conus.tif, and NADCON5's EPSG:8555 grid is never registered here
    let conus_names = ["us_noaa_conus.tif", "conus"];
    let missing = missing_grids("EPSG:4267").unwrap();
    for name in conus_names {
        assert!(missing.iter().any(|listed| listed == name), "{missing:?}");
    }
    // cs2cs -d 9 EPSG:4267 EPSG:4269 with PROJ_DATA holding proj.db and proj.ini prints 35.000081672 -100.000388755
    let Coord3d { x: lon, y: lat, .. } = Transform::new("EPSG:4267", "EPSG:4269")
        .unwrap()
        .convert(Coord3d::new(-100.0, 35.0, 0.0))
        .unwrap();
    assert!((lat - 35.000_081_672).abs() < 1e-9, "lat {lat}");
    assert!((lon + 100.000_388_755).abs() < 1e-9, "lon {lon}");

    // 30N to 40N and 95W to 105W, 3 arc seconds north and 2 arc seconds west
    horizontal_shift_grid::register_bytes(
        "us_noaa_conus.tif",
        &synthetic_ntv2(30.0, 40.0, 95.0, 105.0, 1.0, 3.0, 2.0),
    )
    .unwrap();

    let missing = missing_grids("EPSG:4267").unwrap();
    for name in conus_names {
        assert!(!missing.iter().any(|listed| listed == name), "{missing:?}");
    }
    let Coord3d { x: lon, y: lat, .. } = Transform::new("EPSG:4267", "EPSG:4269")
        .unwrap()
        .convert(Coord3d::new(-100.0, 35.0, 0.0))
        .unwrap();
    assert!(
        (lat - (35.0 + 3.0 * SEC)).abs() < GRID_SHIFT_TOLERANCE_DEGREES,
        "lat {lat}"
    );
    assert!(
        (lon - (-100.0 - 2.0 * SEC)).abs() < GRID_SHIFT_TOLERANCE_DEGREES,
        "lon {lon}"
    );
}

#[test]
fn nad27_76_in_ontario_needs_its_grid_without_ballpark_and_shifts_once_registered() {
    let toronto = Coord3d::new(-79.38, 43.65, 0.0);
    let without_ballpark = || {
        Transform::with_options(
            "EPSG:4608",
            "EPSG:4326",
            CrsToCrsOptions {
                allow_ballpark: false,
                ..CrsToCrsOptions::default()
            },
        )
        .and_then(|transform| transform.convert(toronto))
    };
    // echo 43.65 -79.38 | cs2cs --no-ballpark EPSG:4608 EPSG:4326 with PROJ_DATA holding proj.db and proj.ini exits 3 with "cannot initialize transformation"
    let error = without_ballpark().unwrap_err();
    assert!(matches!(error, Error::NoOperation { .. }), "{error}");
    assert_eq!(
        missing_grids_at("EPSG:4608", &[toronto]).unwrap(),
        ["ca_nrc_MAY76V20.tif", "MAY76V20.gsb"]
    );

    // 40N to 50N and 75W to 85W, 2 arc seconds north and 3 arc seconds west
    horizontal_shift_grid::register_bytes(
        "MAY76V20.gsb",
        &synthetic_ntv2(40.0, 50.0, 75.0, 85.0, 1.0, 2.0, 3.0),
    )
    .unwrap();

    assert!(
        missing_grids_at("EPSG:4608", &[toronto])
            .unwrap()
            .is_empty()
    );
    // echo 43.65 -79.38 | cs2cs -d 12 --no-ballpark EPSG:4608 EPSG:4326 with PROJ_DATA holding proj.db, proj.ini and this grid as MAY76V20.gsb prints 43.650555555577 -79.380833333313
    let Coord3d { x: lon, y: lat, .. } = without_ballpark().unwrap();
    assert!(
        (lat - 43.650_555_555_577).abs() < GRID_SHIFT_TOLERANCE_DEGREES,
        "lat {lat}"
    );
    assert!(
        (lon + 79.380_833_333_313).abs() < GRID_SHIFT_TOLERANCE_DEGREES,
        "lon {lon}"
    );
}

#[test]
fn missing_grids_raises_for_a_spec_it_cannot_read() {
    assert!(missing_grids("+proj=nonexistent +datum=WGS84").is_err());
}

#[test]
fn register_from_a_file_on_disk() {
    let dir = std::env::temp_dir().join("projicio-grid-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fromdisk.gsb");
    std::fs::write(&path, synthetic_ntv2(0.0, 2.0, 0.0, 2.0, 1.0, 4.0, 0.0)).unwrap();

    horizontal_shift_grid::register_file("projicio-test-fromdisk.gsb", &path).unwrap();
    assert!(horizontal_shift_grid::is_registered(
        "projicio-test-fromdisk.gsb"
    ));

    let src = "+proj=longlat +ellps=clrk66 +nadgrids=projicio-test-fromdisk.gsb";
    let t = Transform::new(src, "EPSG:4326").unwrap();
    let Coord3d { y: lat, .. } = t.convert(Coord3d::new(-1.0, 1.0, 0.0)).unwrap();
    assert!(
        (lat - (1.0 + 4.0 * SEC)).abs() < GRID_SHIFT_TOLERANCE_DEGREES,
        "lat {lat}"
    );
}

#[test]
fn unregistered_grid_in_a_proj_string_errors_at_convert_naming_it() {
    let name = "projicio-test-never-registered.gsb";
    let src = format!("+proj=longlat +ellps=clrk66 +nadgrids={name}");
    let t = Transform::new(&src, "EPSG:4326").unwrap();
    let err = t
        .convert(Coord3d::new(-100.0, 35.0, 0.0))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("not registered") && err.contains(name),
        "{err}"
    );
}

#[test]
fn unregistered_grid_in_a_proj_string_with_only_best_errors_at_construction_naming_it() {
    // echo "-100 35" | cs2cs --only-best -d 9 +proj=longlat +ellps=clrk66 +nadgrids=projicio-test-never-registered.gsb +to EPSG:4326 exits 3 with "cannot initialize transformation"
    let name = "projicio-test-never-registered.gsb";
    let src = format!("+proj=longlat +ellps=clrk66 +nadgrids={name}");
    let only_best = CrsToCrsOptions {
        only_best: true,
        ..CrsToCrsOptions::default()
    };
    let error = Transform::with_options(&src, "EPSG:4326", only_best).unwrap_err();
    assert!(
        matches!(&error, Error::OperationNotExecutable { reason, .. } if reason.contains("not registered") && reason.contains(name)),
        "{error}"
    );
}

#[test]
fn null_grid_in_a_list_permits_no_shift() {
    // grids.cpp's null grid is a zero shift over the world, so an optional missing grid before it changes nothing
    let src = "+proj=longlat +ellps=clrk66 +nadgrids=@projicio-test-absent,@null";
    let t = Transform::new(src, "EPSG:4326").unwrap();
    let Coord3d { x: lon, y: lat, .. } = t.convert(Coord3d::new(-100.0, 35.0, 0.0)).unwrap();
    assert!(
        (lon + 100.0).abs() < 1e-12 && (lat - 35.0).abs() < 1e-12,
        "{lon} {lat}"
    );
}
