use projicio_core::operation_factory::ProjPipeline;
use projicio_core::{Error, ProjErrorCode};

const METRE_TOLERANCE: f64 = 1e-4;

fn pipeline(text: &str) -> ProjPipeline {
    ProjPipeline::new(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

#[test]
fn ob_tran_of_merc_applies_lon_0_and_false_origin_once_as_cct() {
    // echo "15 50 0 0" | cct -d 9 with this definition
    let definition = "+proj=ob_tran +o_proj=merc +ellps=WGS84 +o_lat_p=40 +o_lon_p=20 +lon_0=10 +x_0=1000 +y_0=2000";
    let point = [15_f64.to_radians(), 50_f64.to_radians(), 0.0, 0.0];
    let projected = pipeline(definition).forward(point).unwrap();
    assert!(
        (projected[0] - 2584897.637970226).abs() < METRE_TOLERANCE,
        "{projected:?}"
    );
    assert!(
        (projected[1] - 13871.014351304).abs() < METRE_TOLERANCE,
        "{projected:?}"
    );
}

#[test]
fn ob_tran_of_tmerc_keeps_lat_0_and_k_0_inside_the_rotation_as_cct() {
    // echo "15 50 0 0" | cct -d 9 with this definition, and cct -I back
    let definition = "+proj=ob_tran +o_proj=tmerc +ellps=GRS80 +o_lat_p=70 +o_lon_p=-30 +lon_0=10 +lat_0=5 +k_0=0.9996 +x_0=500000 +y_0=100";
    let operation = pipeline(definition);
    let point = [15_f64.to_radians(), 50_f64.to_radians(), 0.0, 0.0];
    let projected = operation.forward(point).unwrap();
    assert!(
        (projected[0] + 2078068.687030152).abs() < METRE_TOLERANCE,
        "{projected:?}"
    );
    assert!(
        (projected[1] - 3082424.752541688).abs() < METRE_TOLERANCE,
        "{projected:?}"
    );
    let geographic = operation
        .inverse([-2078068.687030152, 3082424.752541688, 0.0, 0.0])
        .unwrap();
    assert!(
        (geographic[0].to_degrees() - 15.0).abs() < 1e-9,
        "{geographic:?}"
    );
    assert!(
        (geographic[1].to_degrees() - 50.0).abs() < 1e-9,
        "{geographic:?}"
    );
}

#[test]
fn ob_tran_of_projections_setting_their_own_origin_runs_their_fwd_alone_as_cct() {
    // echo "<longitude> <latitude> 0 0" | proj990.sh cct -d 9 with each definition
    let cases = [
        (
            "+proj=ob_tran +o_proj=utm +zone=32 +ellps=GRS80 +o_lat_p=40 +o_lon_p=10 +lon_0=5 +x_0=100",
            [10.0_f64, 20.0],
            [1498812.2181748, -3400545.816331216],
        ),
        (
            "+proj=ob_tran +o_proj=omerc +ellps=GRS80 +lat_0=40 +lonc=10 +alpha=30 +o_lat_p=40 +o_lon_p=10 +lon_0=5 +x_0=100",
            [10.0, 20.0],
            [-1406966.410183151, -7883520.583798984],
        ),
        (
            "+proj=ob_tran +o_proj=krovak +ellps=GRS80 +o_lat_p=60 +o_lon_p=15 +lon_0=3 +x_0=100 +y_0=100",
            [15.0, 50.0],
            [2619738.158488979, -4125487.669835504],
        ),
        (
            "+proj=ob_tran +o_proj=mod_krovak +ellps=GRS80 +o_lat_p=60 +o_lon_p=15 +czech +lat_0=49 +k=0.9998",
            [15.0, 50.0],
            [-2842225.304987077, 4030968.431397873],
        ),
        (
            "+proj=ob_tran +o_proj=nzmg +ellps=GRS80 +o_lat_p=89 +o_lon_p=0 +lon_0=173 +x_0=2510000 +y_0=6023150",
            [175.0, -40.0],
            [2680769.029141504, 6021234.095016348],
        ),
    ];
    for (definition, [longitude, latitude], [x, y]) in cases {
        let point = [longitude.to_radians(), latitude.to_radians(), 0.0, 0.0];
        let projected = pipeline(definition).forward(point).unwrap();
        assert!(
            (projected[0] - x).abs() < METRE_TOLERANCE
                && (projected[1] - y).abs() < METRE_TOLERANCE,
            "{definition}: {projected:?}"
        );
    }
}

#[test]
fn ob_tran_of_utm_and_krovak_inverts_as_cct() {
    // proj990.sh cct -d 9 -I with each definition gives back the point the forward case starts from
    let cases = [
        (
            "+proj=ob_tran +o_proj=utm +zone=32 +ellps=GRS80 +o_lat_p=40 +o_lon_p=10 +lon_0=5 +x_0=100",
            [1498812.2181748, -3400545.816331216],
            [10.0, 20.0],
        ),
        (
            "+proj=ob_tran +o_proj=krovak +ellps=GRS80 +o_lat_p=60 +o_lon_p=15 +lon_0=3 +x_0=100 +y_0=100",
            [2619738.158488979, -4125487.669835504],
            [15.0, 50.0],
        ),
    ];
    for (definition, [x, y], [longitude, latitude]) in cases {
        let geographic = pipeline(definition).inverse([x, y, 0.0, 0.0]).unwrap();
        assert!(
            (geographic[0].to_degrees() - longitude).abs() < 1e-9
                && (geographic[1].to_degrees() - latitude).abs() < 1e-9,
            "{definition}: {geographic:?}"
        );
    }
}

#[test]
fn ob_tran_of_steps_that_are_not_projections_calls_their_2d_fwd_as_cct() {
    // echo "10 20 0 0" | proj990.sh cct -d 12; molodensky's radians output passes through unscaled, cart's and helmert's is scaled by the semi-major axis
    let cases = [
        (
            "+proj=ob_tran +o_proj=molodensky +a=6378160 +rf=298.25 +da=-23 +df=-8.120449e-8 +dx=-134 +dy=-48 +dz=149 +o_lat_p=40 +o_lon_p=10",
            [0.362717281948, -0.511006660150],
            1e-11,
        ),
        (
            "+proj=ob_tran +o_proj=cart +ellps=GRS80 +o_lat_p=40 +o_lon_p=10",
            [33201495263954.516, 12600224806485.19],
            1.0,
        ),
        (
            "+proj=ob_tran +o_proj=helmert +theta=10 +x=1 +y=2 +o_lat_p=40 +o_lon_p=10 +ellps=GRS80",
            [8691436.440261617, 9496830.223166928],
            METRE_TOLERANCE,
        ),
    ];
    let point = [10_f64.to_radians(), 20_f64.to_radians(), 0.0, 0.0];
    for (definition, [x, y], tolerance) in cases {
        let output = pipeline(definition).forward(point).unwrap();
        assert!(
            (output[0] - x).abs() < tolerance && (output[1] - y).abs() < tolerance,
            "{definition}: {output:?}"
        );
    }
}

#[test]
fn ob_tran_of_a_step_without_a_2d_fwd_fails_each_point_as_cct() {
    // proj990.sh cct reports "No inverse operation" for this point, after creating the operation
    let operation = pipeline("+proj=ob_tran +o_proj=geoc +ellps=GRS80 +o_lat_p=40 +o_lon_p=10");
    let point = [10_f64.to_radians(), 20_f64.to_radians(), 0.0, 0.0];
    assert!(operation.forward(point).is_err());
}

#[test]
fn ob_tran_of_a_pipeline_is_refused_as_cct() {
    // proj990.sh cct with each definition fails with error 1027, "Projection to be rotated is unknown"
    for definition in [
        "+proj=ob_tran +o_proj=pipeline +o_lat_p=40 +o_lon_p=10",
        "+proj=pipeline +step +proj=ob_tran +o_proj=pipeline +o_lat_p=40 +o_lon_p=10",
    ] {
        assert!(
            matches!(
                ProjPipeline::new(definition),
                Err(Error::Proj {
                    code: ProjErrorCode::InvalidOpIllegalArgValue,
                    ..
                })
            ),
            "{definition}"
        );
    }
}

#[test]
fn ob_tran_without_a_2d_fwd_is_refused_as_a_pipeline_step() {
    // proj990.sh cct with this pipeline fails with error 1025, "Pipeline: Forward operation for ob_tran is not available"
    let definition = "+proj=pipeline +step +proj=ob_tran +o_proj=sch +plat_0=10 +plon_0=10 +phdg_0=0 +o_lat_p=40 +o_lon_p=10 +step +proj=affine +s11=2";
    assert!(matches!(
        ProjPipeline::new(definition),
        Err(Error::Proj {
            code: ProjErrorCode::InvalidOpWrongSyntax,
            ..
        })
    ));
}
