use projicio_core::operation_factory::ProjPipeline;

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
