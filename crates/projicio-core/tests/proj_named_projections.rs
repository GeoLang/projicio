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
