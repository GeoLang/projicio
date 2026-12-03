use projicio_core::operation_factory::ProjPipeline;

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
