#![cfg(feature = "registry")]

use projicio_core::{Bounds, Bounds3d, Coord3d, RECOMMENDED_DENSIFY_POINTS, Transform};

const LAEA: &str =
    "+proj=laea +lat_0=45 +lon_0=-100 +x_0=0 +y_0=0 +a=6370997 +b=6370997 +units=m +no_defs";

const INTERRUPTED_GOODE: &str = "PROJCS[\"Interrupted_Goode_Homolosine\",GEOGCS[\"GCS_unnamed ellipse\",DATUM[\"D_unknown\",SPHEROID[\"Unknown\",6378137,298.257223563]],PRIMEM[\"Greenwich\",0],UNIT[\"Degree\",0.0174532925199433]],PROJECTION[\"Interrupted_Goode_Homolosine\"],UNIT[\"metre\",1,AUTHORITY[\"EPSG\",\"9001\"]],AXIS[\"Easting\",EAST],AXIS[\"Northing\",NORTH]]";

fn bounds(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Bounds {
    Bounds {
        min_x,
        min_y,
        max_x,
        max_y,
    }
}

fn near(actual: Bounds, expected: Bounds, tolerance: f64) -> bool {
    [
        (actual.min_x, expected.min_x),
        (actual.min_y, expected.min_y),
        (actual.max_x, expected.max_x),
        (actual.max_y, expected.max_y),
    ]
    .iter()
    .all(|(actual, expected)| (actual - expected).abs() <= tolerance)
}

fn converted(from: &str, to: &str, x: f64, y: f64) -> Coord3d {
    Transform::new(from, to)
        .unwrap()
        .convert(Coord3d::new(x, y, 0.0))
        .unwrap()
}

#[test]
fn proj_trans_bounds_cases_match_proj() {
    // test_c_api.cpp in PROJ 9.9.1, with the axis order proj_normalize_for_visualization gives, which Transform takes
    let cases = [
        // proj_trans_bounds_antimeridian_xy, inverse
        (
            "EPSG:3851",
            "EPSG:4167",
            bounds(
                1722483.900174921,
                5228058.6143420935,
                4624385.494808555,
                8692574.544944234,
            ),
            bounds(153.2799922, -56.7471249, -162.1813873, -24.6148194),
            1.0,
        ),
        // proj_trans_bounds_beyond_global_bounds
        (
            "EPSG:6933",
            "EPSG:4326",
            bounds(
                -17367531.3203125,
                -7314541.19921875,
                17367531.3203125,
                7314541.19921875,
            ),
            bounds(-180.0, -85.0445994113099, 180.0, 85.0445994113099),
            1.0,
        ),
        // proj_trans_bounds_ignore_inf
        (
            "OGC:CRS84",
            "ESRI:102036",
            bounds(-180.0, -90.0, 180.0, 1.3),
            bounds(-49621755.4, -116576598.5, 49621755.4, 50132027.2),
            1.0,
        ),
        // proj_trans_bounds_ignore_inf_geographic
        (
            INTERRUPTED_GOODE,
            "OGC:CRS84",
            bounds(-15028000.0, 7515000.0, -14975000.0, 7556000.0),
            bounds(-179.2133, 70.9345, -177.9054, 71.4364),
            1.0,
        ),
        // proj_trans_bounds_noop_geographic
        (
            "EPSG:4284",
            "EPSG:4284",
            bounds(19.57, 35.14, -168.97, 81.91),
            bounds(19.57, 35.14, -168.97, 81.91),
            0.0,
        ),
        // proj_trans_bounds__north_pole_xy
        (
            "EPSG:32661",
            "EPSG:4326",
            bounds(
                -1371213.7625429356,
                -1405880.71737131,
                5371213.762542935,
                5405880.71737131,
            ),
            bounds(-180.0, 48.656, 180.0, 90.0),
            1.0,
        ),
        // proj_trans_bounds__south_pole_xy
        (
            "EPSG:32761",
            "EPSG:4326",
            bounds(
                -1371213.7625429356,
                -1405880.71737131,
                5371213.762542935,
                5405880.71737131,
            ),
            bounds(-180.0, -90.0, 180.0, -48.656),
            1.0,
        ),
        // proj_trans_bounds_from_pipeline_x_y_to_lon_lat, whose pipeline is EPSG:3844 to EPSG:4326
        (
            "EPSG:3844",
            "EPSG:4326",
            bounds(4e5, 4e5, 4.5e5, 4.5e5),
            bounds(23.717708, 45.092624, 24.363125, 45.547942),
            1e-6,
        ),
        // proj_trans_bounds_from_pipeline_lon_lat_to_x_y
        (
            "EPSG:4326",
            "EPSG:3844",
            bounds(23.717708, 45.092624, 24.363125, 45.547942),
            bounds(4e5, 4e5, 4.5e5, 4.5e5),
            1e3,
        ),
    ];
    for (from, to, source, expected, tolerance) in cases {
        let result = Transform::new(from, to)
            .unwrap()
            .transform_bounds(source, RECOMMENDED_DENSIFY_POINTS)
            .unwrap();
        assert!(
            near(result, expected, tolerance),
            "{from} to {to}: {result:?}"
        );
    }
}

#[test]
fn compound_target_without_its_geoid_grid_returns_the_box() {
    // test_c_api.cpp proj_trans_bounds_to_compound_crs, where the missing EGM96 grid leaves the noop ballpark operation
    let source = bounds(-120.0, 40.0, -80.0, 64.0);
    let result = Transform::new("EPSG:4326", "EPSG:9707")
        .unwrap()
        .transform_bounds(source, 0)
        .unwrap();
    assert!(near(result, source, 1e-8), "{result:?}");
}

#[test]
fn extremes_between_samples_widen_the_box_beyond_proj() {
    let laea_lowest = converted("EPSG:4326", LAEA, -100.0, 40.0).y;
    let nzcs_highest = converted("EPSG:4167", "EPSG:3851", 173.0, -25.88).y;
    let ups_north = |longitude| converted("EPSG:4326", "EPSG:32661", longitude, 60.0).x;
    let ups_south = |longitude| converted("EPSG:4326", "EPSG:32761", longitude, -60.0).x;
    // test_c_api.cpp values for PROJ's box, and the converted points where an edge reaches its extreme between two samples
    let cases = [
        // proj_trans_bounds_densify_0, the southern edge is lowest at lon_0 since laea is symmetric about it
        (
            "EPSG:4326",
            LAEA,
            bounds(-120.0, 40.0, -80.0, 64.0),
            0,
            bounds(-1684649.41338, -350356.81377, 1684649.41338, 2234551.18559),
            bounds(-1684649.41338, laea_lowest, 1684649.41338, 2234551.18559),
        ),
        // proj_trans_bounds_densify_100, whose nearest sample is 0.198 degrees from lon_0
        (
            "EPSG:4326",
            LAEA,
            bounds(-120.0, 40.0, -80.0, 64.0),
            100,
            bounds(-1684649.41338, -555777.79210, 1684649.41338, 2234551.18559),
            bounds(-1684649.41338, laea_lowest, 1684649.41338, 2234551.18559),
        ),
        // proj_trans_bounds_antimeridian_xy, the northern edge is highest at the central meridian 173 of EPSG:3851
        (
            "EPSG:4167",
            "EPSG:3851",
            bounds(160.6, -55.95, -171.2, -25.88),
            21,
            bounds(
                1722483.900174921,
                5228058.6143420935,
                4624385.494808555,
                8692574.544944234,
            ),
            bounds(
                1722483.900174921,
                5228058.6143420935,
                4624385.494808555,
                nzcs_highest,
            ),
        ),
        // proj_trans_bounds__north_pole_xy inverse, whose samples along 60 degrees north miss longitudes 90 and -90
        (
            "EPSG:4326",
            "EPSG:32661",
            bounds(-180.0, 60.0, 180.0, 90.0),
            21,
            bounds(-1371213.76, -1405880.72, 5371213.76, 5405880.72),
            bounds(ups_north(-90.0), -1405880.72, ups_north(90.0), 5405880.72),
        ),
        // proj_trans_bounds__south_pole_xy inverse
        (
            "EPSG:4326",
            "EPSG:32761",
            bounds(-180.0, -90.0, 180.0, -60.0),
            21,
            bounds(-1371213.76, -1405880.72, 5371213.76, 5405880.72),
            bounds(ups_south(-90.0), -1405880.72, ups_south(90.0), 5405880.72),
        ),
    ];
    for (from, to, source, densify_points, proj, expected) in cases {
        let result = Transform::new(from, to)
            .unwrap()
            .transform_bounds(source, densify_points)
            .unwrap();
        assert!(
            near(result, expected, 1.0),
            "{to}, {densify_points}: {result:?}"
        );
        assert!(
            !near(result, proj, 1.0),
            "{to}, {densify_points}: {result:?}"
        );
        let holds_proj_box = result.min_x <= proj.min_x + 1.0
            && result.min_y <= proj.min_y + 1.0
            && result.max_x >= proj.max_x - 1.0
            && result.max_y >= proj.max_y - 1.0;
        assert!(holds_proj_box, "{to}, {densify_points}: {result:?}");
    }
    let refined = Transform::new("EPSG:4326", LAEA)
        .unwrap()
        .transform_bounds(bounds(-120.0, 40.0, -80.0, 64.0), 0)
        .unwrap();
    assert!((refined.min_y - laea_lowest).abs() < 1e-6, "{refined:?}");
}

#[test]
fn proj_trans_bounds_3d_cases_match_proj() {
    let laea_lowest = converted("EPSG:4326", LAEA, -100.0, 40.0).y;
    let geocentric = Bounds3d {
        min_x: 4102234.41,
        min_y: 143362.39,
        min_z: 4790558.75,
        max_x: 4189946.59,
        max_y: 219418.53,
        max_z: 4862865.64,
    };
    let geographic_from_geocentric = Bounds3d {
        min_x: 2.0,
        min_y: 49.0,
        min_z: -57187.0,
        max_x: 3.0,
        max_y: 50.0,
        max_z: 56862.2,
    };
    // test_c_api.cpp in PROJ 9.9.1, with tolerances for x and y, then for z
    let cases = [
        // proj_trans_bounds_3d_densify_0_geog3D_to_proj2D, with the southern edge's minimum between the corners
        (
            "EPSG:4979",
            LAEA,
            Bounds3d {
                min_x: -120.0,
                min_y: 40.0,
                min_z: 0.0,
                max_x: -80.0,
                max_y: 64.0,
                max_z: 100.0,
            },
            0,
            Bounds3d {
                min_x: -1684649.41338,
                min_y: laea_lowest,
                min_z: 0.0,
                max_x: 1684649.41338,
                max_y: 2234551.18559,
                max_z: 100.0,
            },
            (1.0, 0.0),
        ),
        // proj_trans_bounds_3d_noop
        (
            "EPSG:4979",
            "EPSG:4979",
            Bounds3d {
                min_x: 40.0,
                min_y: -120.0,
                min_z: 0.0,
                max_x: 64.0,
                max_y: -80.0,
                max_z: 100.0,
            },
            0,
            Bounds3d {
                min_x: 40.0,
                min_y: -120.0,
                min_z: 0.0,
                max_x: 64.0,
                max_y: -80.0,
                max_z: 100.0,
            },
            (0.0, 0.0),
        ),
        // proj_trans_bounds_3d_geog3D_to_geocentric
        (
            "EPSG:4979",
            "EPSG:4978",
            Bounds3d {
                min_x: 2.0,
                min_y: 49.0,
                min_z: 0.0,
                max_x: 3.0,
                max_y: 50.0,
                max_z: 100.0,
            },
            0,
            geocentric,
            (1.0, 1.0),
        ),
        // proj_trans_bounds_3d_geocentric_to_geog3D
        (
            "EPSG:4978",
            "EPSG:4979",
            geocentric,
            2,
            geographic_from_geocentric,
            (0.15, 1.0),
        ),
        // proj_trans_bounds_3d_geocentric_to_geog2D_lon_lat_ordered
        (
            "EPSG:4978",
            "+proj=longlat +datum=WGS84 +type=crs",
            geocentric,
            2,
            geographic_from_geocentric,
            (0.15, 1.0),
        ),
        // proj_trans_bounds_3D_ignore_inf
        (
            "OGC:CRS84",
            "ESRI:102036",
            Bounds3d {
                min_x: -180.0,
                min_y: -90.0,
                min_z: 0.0,
                max_x: 180.0,
                max_y: 1.3,
                max_z: 0.0,
            },
            21,
            Bounds3d {
                min_x: -49621755.4,
                min_y: -116576598.5,
                min_z: 0.0,
                max_x: 49621755.4,
                max_y: 50132027.2,
                max_z: 0.0,
            },
            (1.0, 1.0),
        ),
    ];
    for (from, to, source, densify_points, expected, (horizontal_tolerance, vertical_tolerance)) in
        cases
    {
        let result = Transform::new(from, to)
            .unwrap()
            .transform_bounds_3d(source, densify_points)
            .unwrap();
        let within = [
            (result.min_x, expected.min_x, horizontal_tolerance),
            (result.min_y, expected.min_y, horizontal_tolerance),
            (result.max_x, expected.max_x, horizontal_tolerance),
            (result.max_y, expected.max_y, horizontal_tolerance),
            (result.min_z, expected.min_z, vertical_tolerance),
            (result.max_z, expected.max_z, vertical_tolerance),
        ]
        .iter()
        .all(|(actual, expected, tolerance)| (actual - expected).abs() <= *tolerance);
        assert!(within, "{from} to {to}: {result:?}");
    }
}

#[test]
fn invalid_boxes_and_densify_counts_raise() {
    let to_geographic = Transform::new("EPSG:3857", "EPSG:4326").unwrap();
    let from_geographic = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
    let web_mercator_box = bounds(0.0, 0.0, 1e6, 1e6);
    assert!(
        to_geographic
            .transform_bounds(web_mercator_box, 10_001)
            .is_err()
    );
    assert!(to_geographic.transform_bounds(web_mercator_box, 1).is_err());
    assert!(to_geographic.transform_bounds(web_mercator_box, 2).is_ok());
    let latitudes_reversed = bounds(-10.0, 50.0, 10.0, 40.0);
    assert!(
        from_geographic
            .transform_bounds(latitudes_reversed, 21)
            .is_err()
    );
    // ESRI:102036 is a south polar gnomonic projection, whose horizon is near the equator
    let beyond_the_horizon = bounds(-180.0, 10.0, 180.0, 80.0);
    assert!(
        Transform::new("OGC:CRS84", "ESRI:102036")
            .unwrap()
            .transform_bounds(beyond_the_horizon, 21)
            .is_err()
    );
}
