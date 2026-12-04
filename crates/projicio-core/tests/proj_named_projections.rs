use projicio_core::operation_factory::ProjPipeline;
use projicio_core::{Error, ProjErrorCode};

const TOLERANCE: f64 = 1e-9;

fn pipeline(text: &str) -> ProjPipeline {
    ProjPipeline::new(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

#[test]
fn over_leaves_longitudes_past_180_degrees_unwrapped_as_cct() {
    // echo "270 10 0 0" | cct -d 9 +proj=moll +R=1 +over, and the same without +over
    let point = [270_f64.to_radians(), 10_f64.to_radians(), 0.0, 0.0];
    let over = pipeline("+proj=moll +R=1 +over").forward(point).unwrap();
    let wrapped = pipeline("+proj=moll +R=1").forward(point).unwrap();
    assert!((over[0] - 4.202747879).abs() < TOLERANCE, "{over:?}");
    assert!((over[1] - 0.193479906).abs() < TOLERANCE, "{over:?}");
    assert!((wrapped[0] + 1.40091596).abs() < TOLERANCE, "{wrapped:?}");
    assert!((wrapped[1] - 0.193479906).abs() < TOLERANCE, "{wrapped:?}");
}

#[test]
fn ups_south_projects_from_the_south_pole_as_cs2cs() {
    // echo "30 -80" | cs2cs -f %.9f +proj=longlat +ellps=GRS80 +to +proj=ups +south +ellps=GRS80
    let point = [30_f64.to_radians(), (-80_f64).to_radians(), 0.0, 0.0];
    let south = pipeline("+proj=ups +south +ellps=GRS80");
    let projected = south.forward(point).unwrap();
    assert!(
        (projected[0] - 2556475.568486348).abs() < 1e-6,
        "{projected:?}"
    );
    assert!(
        (projected[1] - 2963843.95778913).abs() < 1e-6,
        "{projected:?}"
    );
    let back = south.inverse(projected).unwrap();
    assert!((back[0] - point[0]).abs() < 1e-9, "{back:?}");
    assert!((back[1] - point[1]).abs() < 1e-9, "{back:?}");
}

#[test]
fn geos_sweep_x_swaps_the_view_angle_order_as_cs2cs() {
    // echo "2 1" | cs2cs -f %.9f +proj=longlat +ellps=GRS80 +to +proj=geos +sweep=x +ellps=GRS80 +h=35785831
    let point = [2_f64.to_radians(), 1_f64.to_radians(), 0.0, 0.0];
    let projected = pipeline("+proj=geos +sweep=x +ellps=GRS80 +h=35785831")
        .forward(point)
        .unwrap();
    assert!(
        (projected[0] - 222526.008514683).abs() < 1e-6,
        "{projected:?}"
    );
    assert!(
        (projected[1] - 110553.440792600).abs() < 1e-6,
        "{projected:?}"
    );
    assert!(ProjPipeline::new("+proj=geos +sweep=z +ellps=GRS80 +h=35785831").is_err());
}

#[test]
fn eck4_inverse_past_180_degrees_answers_only_with_over_as_cct() {
    // echo "3.5 0.2 0 0" | cct -d 9 -I +proj=eck4 +R=1 +over, which fails without +over
    let point = [3.5, 0.2, 0.0, 0.0];
    let over = pipeline("+proj=eck4 +R=1 +over").inverse(point).unwrap();
    assert!(
        (over[0].to_degrees() - 238.83205062).abs() < 1e-8,
        "{over:?}"
    );
    assert!(
        (over[1].to_degrees() - 9.704932158).abs() < 1e-8,
        "{over:?}"
    );
    assert!(pipeline("+proj=eck4 +R=1").inverse(point).is_err());
}

fn assert_forward(text: &str, degrees: [f64; 2], expected: [f64; 2]) {
    let point = [degrees[0].to_radians(), degrees[1].to_radians(), 0.0, 0.0];
    let xy = pipeline(text).forward(point).unwrap();
    assert!((xy[0] - expected[0]).abs() < TOLERANCE, "{text}: {xy:?}");
    assert!((xy[1] - expected[1]).abs() < TOLERANCE, "{text}: {xy:?}");
}

fn assert_inverse(text: &str, xy: [f64; 2], expected_degrees: [f64; 2]) {
    let lp = pipeline(text).inverse([xy[0], xy[1], 0.0, 0.0]).unwrap();
    assert!(
        (lp[0].to_degrees() - expected_degrees[0]).abs() < 1e-6,
        "{text}: {lp:?}"
    );
    assert!(
        (lp[1].to_degrees() - expected_degrees[1]).abs() < 1e-6,
        "{text}: {lp:?}"
    );
}

#[test]
fn leac_south_starts_the_cone_at_the_south_pole_as_cct() {
    // echo "10 -30 0 0" | cct -d 9 +proj=leac +R=1 +lat_1=-10 +south, and the same without +south
    let south = "+proj=leac +R=1 +lat_1=-10 +south";
    assert_forward(south, [10.0, -30.0], [0.133466351, -0.547558205]);
    assert_forward(
        "+proj=leac +R=1 +lat_1=-10",
        [10.0, -30.0],
        [0.194146256, -0.487463725],
    );
    assert_inverse(south, [0.133466351, -0.547558205], [10.0, -30.0]);
}

#[test]
fn bipc_ns_leaves_the_grid_unskewed_as_cct() {
    // echo "-100 30 0 0" | cct -d 9 +proj=bipc +R=1 +ns, and the same without +ns
    let unskewed = "+proj=bipc +R=1 +ns";
    assert_forward(unskewed, [-100.0, 30.0], [-0.392310881, 0.257662232]);
    assert_forward(
        "+proj=bipc +R=1",
        [-100.0, 30.0],
        [0.458190803, 0.101778392],
    );
    assert_inverse(unskewed, [-0.392310881, 0.257662232], [-100.0, 30.0]);
}

#[test]
fn imw_p_lon_1_replaces_the_meridian_chosen_from_the_latitudes_as_cct() {
    // echo "3 35 0 0" | cct -d 9 +proj=imw_p +R=1 +lat_1=30 +lat_2=40 +lon_1=5, and the same without +lon_1
    let text = "+proj=imw_p +R=1 +lat_1=30 +lat_2=40 +lon_1=5";
    assert_forward(text, [3.0, 35.0], [0.042721374, 0.087669643]);
    assert_forward(
        "+proj=imw_p +R=1 +lat_1=30 +lat_2=40",
        [3.0, 35.0],
        [0.042721031, 0.087867857],
    );
    assert_inverse(text, [0.042721374, 0.087669643], [3.0, 35.0]);
}

#[test]
fn rpoly_lat_ts_scales_longitudes_as_cct() {
    // echo "40 20 0 0" | cct -d 9 +proj=rpoly +R=1 +lat_ts=30, and the same without +lat_ts
    assert_forward(
        "+proj=rpoly +R=1 +lat_ts=30",
        [40.0, 20.0],
        [0.653268946, 0.427859727],
    );
    assert_forward("+proj=rpoly +R=1", [40.0, 20.0], [0.646809974, 0.426286910]);
    assert!(
        pipeline("+proj=rpoly +R=1")
            .inverse([0.6, 0.4, 0.0, 0.0])
            .is_err()
    );
}

#[test]
fn sch_maps_the_height_through_fwd3d_and_inv3d_as_cct() {
    // echo "45.1 44.9 100 0" | cct -d 9 +proj=sch +ellps=WGS84 +plat_0=30 +plon_0=45 +phdg_0=-12, and "1000 1000 0 0" with -I
    let sch = pipeline("+proj=sch +ellps=WGS84 +plat_0=30 +plon_0=45 +phdg_0=-12");
    let point = [45.1_f64.to_radians(), 44.9_f64.to_radians(), 100.0, 0.0];
    let projected = sch.forward(point).unwrap();
    assert!(
        (projected[0] - 1617547.404220605).abs() < 1e-6,
        "{projected:?}"
    );
    assert!(
        (projected[1] + 347855.967585881).abs() < 1e-6,
        "{projected:?}"
    );
    assert!((projected[2] - 225.464506799).abs() < 1e-6, "{projected:?}");
    let geodetic = sch.inverse([1000.0, 1000.0, 0.0, 0.0]).unwrap();
    assert!(
        (geodetic[0].to_degrees() - 44.987706626).abs() < 1e-8,
        "{geodetic:?}"
    );
    assert!(
        (geodetic[1].to_degrees() - 30.006947721).abs() < 1e-8,
        "{geodetic:?}"
    );
    assert!((geodetic[2] + 0.000522775).abs() < 1e-8, "{geodetic:?}");
}

#[test]
fn polyhedral_nets_duals_and_orientations_unfold_as_cct() {
    // echo "-100 30 0 0" | cct -d 9 with each definition, from PROJ 9.9.0
    let cases = [
        (
            "+proj=tsea +R=1 +net=triangle",
            [-0.250781585, -1.734950611],
        ),
        ("+proj=tsea +R=1 +dual", [-2.435091294, 0.184831502]),
        ("+proj=dsea +R=1 +net=crescent", [-1.290750850, 0.657456934]),
        ("+proj=dsea +R=1 +net=flower", [-1.047881401, 1.163831679]),
        ("+proj=dsea +R=1 +dual", [-2.053462087, 0.275218015]),
        ("+proj=isea +R=1 +dual", [-1.672697257, 0.105015406]),
        ("+proj=isea +R=1 +orient=pole", [-1.655577235, 0.542606142]),
        ("+proj=ivea +R=1 +orient=pole", [-1.658053445, 0.542838546]),
    ];
    for (text, expected) in cases {
        assert_forward(text, [-100.0, 30.0], expected);
        assert_inverse(text, expected, [-100.0, 30.0]);
    }
    assert!(ProjPipeline::new("+proj=dsea +R=1 +net=triangle").is_err());
    assert!(ProjPipeline::new("+proj=isea +R=1 +orient=north").is_err());
}

#[test]
fn isea_on_an_ellipsoid_orients_by_the_authalic_latitude_as_cct() {
    // echo "-100 30 0 0" | cct -d 9 +proj=isea +ellps=WGS84, and the same with +orient_lat=40 +orient_lon=10 +azi=15
    let cases = [
        (
            "+proj=isea +ellps=WGS84",
            [-13080112.467640322, 1738769.804815037],
        ),
        (
            "+proj=isea +ellps=WGS84 +orient_lat=40 +orient_lon=10 +azi=15",
            [-11728253.041837348, 777634.227424454],
        ),
    ];
    let point = [(-100_f64).to_radians(), 30_f64.to_radians(), 0.0, 0.0];
    for (text, expected) in cases {
        let isea = pipeline(text);
        let projected = isea.forward(point).unwrap();
        assert!(
            (projected[0] - expected[0]).abs() < 1e-6,
            "{text}: {projected:?}"
        );
        assert!(
            (projected[1] - expected[1]).abs() < 1e-6,
            "{text}: {projected:?}"
        );
        let back = isea.inverse(projected).unwrap();
        assert!((back[0] - point[0]).abs() < 1e-12, "{text}: {back:?}");
        assert!((back[1] - point[1]).abs() < 1e-12, "{text}: {back:?}");
    }
}

#[test]
fn inverted_projection_without_inverse_is_refused_as_a_pipeline_step() {
    // proj990.sh cct +proj=pipeline +step +proj=urm5 +n=0.5 +inv fails with error 4098, "Pipeline: Inverse operation for urm5 is not available"
    assert!(matches!(
        ProjPipeline::new("+proj=pipeline +step +proj=urm5 +n=0.5 +inv"),
        Err(Error::Proj {
            code: ProjErrorCode::OtherNoInverseOp,
            ..
        })
    ));
    assert!(ProjPipeline::new("+proj=pipeline +step +proj=urm5 +n=0.5").is_ok());
}

fn assert_metres(text: &str, xy: [f64; 4], expected: [f64; 2]) {
    assert!((xy[0] - expected[0]).abs() < 1e-6, "{text}: {xy:?}");
    assert!((xy[1] - expected[1]).abs() < 1e-6, "{text}: {xy:?}");
}

fn assert_degrees(text: &str, lp: [f64; 4], expected: [f64; 2]) {
    assert!(
        (lp[0].to_degrees() - expected[0]).abs() < 1e-9,
        "{text}: {lp:?}"
    );
    assert!(
        (lp[1].to_degrees() - expected[1]).abs() < 1e-9,
        "{text}: {lp:?}"
    );
}

fn degrees(longitude: f64, latitude: f64) -> [f64; 4] {
    [longitude.to_radians(), latitude.to_radians(), 0.0, 0.0]
}

fn error_code(text: &str, error: Error) -> ProjErrorCode {
    match error {
        Error::Proj { code, .. } => code,
        other => panic!("{text}: {other}"),
    }
}

#[test]
fn angles_of_projection_options_read_in_degrees_minutes_and_seconds_as_cct() {
    // echo "10 50 0 0" | proj990.sh cct -d 9 +proj=stere "+lat_0=45d30'N" "+lon_0=10d15'E" +ellps=GRS80
    let text = "+proj=stere +lat_0=45d30'N +lon_0=10d15'E +ellps=GRS80";
    let stere = pipeline(text);
    let projected = stere.forward(degrees(10.0, 50.0)).unwrap();
    assert_metres(text, projected, [-17956.326305461, 500686.654653579]);
    assert_degrees(text, stere.inverse(projected).unwrap(), [10.0, 50.0]);
}

#[test]
fn over_leaves_the_longitude_of_an_epsg_method_projection_unwrapped_as_cct() {
    // echo "270 10 0 0" | proj990.sh cct -d 9 +proj=merc +ellps=GRS80 +over, then without +over, then +over with +lon_0=-100
    let over = "+proj=merc +ellps=GRS80 +over";
    let projected = pipeline(over).forward(degrees(270.0, 10.0)).unwrap();
    assert_metres(over, projected, [30056262.514183864, 1111475.102815937]);
    assert_degrees(
        over,
        pipeline(over).inverse(projected).unwrap(),
        [270.0, 10.0],
    );
    let wrapped = "+proj=merc +ellps=GRS80";
    let projected = pipeline(wrapped).forward(degrees(270.0, 10.0)).unwrap();
    assert_metres(wrapped, projected, [-10018754.171394622, 1111475.102815937]);
    let shifted = "+proj=merc +lon_0=-100 +ellps=GRS80 +over";
    let projected = pipeline(shifted).forward(degrees(270.0, 10.0)).unwrap();
    assert_metres(
        shifted,
        projected,
        [41_188_211.593_511_22, 1111475.102815937],
    );
    assert_degrees(
        shifted,
        pipeline(shifted).inverse(projected).unwrap(),
        [270.0, 10.0],
    );
}

#[test]
fn geoc_reads_geocentric_latitudes_unless_the_setup_sets_es_to_zero_as_cct() {
    // echo "10 50 0 0" | proj990.sh cct -d 9 on each string, robin giving the same with and without +geoc, then cct -d 12 -I on the result
    let cases = [
        (
            "+proj=tmerc +lon_0=9 +ellps=GRS80 +geoc",
            [71413.062489514, 5562391.738185115],
            [10.0, 50.0],
        ),
        (
            "+proj=sinu +ellps=GRS80 +geoc",
            [714137.117373531, 5561912.998225834],
            [10.0, 50.0],
        ),
        (
            "+proj=robin +ellps=GRS80 +geoc",
            [819964.610241446, 5326895.725982913],
            [10.000_000_420_192, 50.000_001_120_518],
        ),
    ];
    for (text, expected, expected_back) in cases {
        let geocentric = pipeline(text);
        let projected = geocentric.forward(degrees(10.0, 50.0)).unwrap();
        assert_metres(text, projected, expected);
        assert_degrees(text, geocentric.inverse(projected).unwrap(), expected_back);
    }
}

#[test]
fn every_step_refuses_lat_0_past_a_pole_and_unknown_names_as_gie() {
    // proj990.sh gie: each operation, expect failure errno invalid_op_illegal_arg_value
    let refused = [
        "+proj=krovak +lat_0=100 +ellps=bessel",
        "+proj=nzmg +k=-1 +ellps=intl",
        "+proj=cart +lat_0=100 +ellps=GRS80",
        "+proj=webmerc +lat_0=100 +ellps=GRS80",
        "+proj=foobar +ellps=GRS80",
        "+proj=pipeline +step +proj=foobar +step +proj=noop",
    ];
    for text in refused {
        let error = ProjPipeline::new(text)
            .err()
            .unwrap_or_else(|| panic!("{text} runs"));
        assert_eq!(
            error_code(text, error),
            ProjErrorCode::InvalidOpIllegalArgValue,
            "{text}"
        );
    }
}

#[test]
fn inverse_of_a_projection_without_one_fails_with_no_inverse_op_as_gie() {
    // proj990.sh gie: each operation, direction inverse, accept 0.5 0.5, expect failure errno no_inverse_op
    for text in [
        "+proj=august +R=1",
        "+proj=guyou +R=1",
        "+proj=peirce_q +R=1 +shape=nhemisphere",
    ] {
        let error = pipeline(text).inverse([0.5, 0.5, 0.0, 0.0]).unwrap_err();
        assert_eq!(
            error_code(text, error),
            ProjErrorCode::OtherNoInverseOp,
            "{text}"
        );
    }
}
