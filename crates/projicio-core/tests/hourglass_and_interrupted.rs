use projicio_core::operation_factory::ProjPipeline;

const DEGREE_TOLERANCE: f64 = 1e-7;

fn pipeline(text: &str) -> ProjPipeline {
    ProjPipeline::new(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

fn inverse_degrees(text: &str, x: f64, y: f64) -> [f64; 2] {
    let geographic = pipeline(text)
        .inverse([x, y, 0.0, 0.0])
        .unwrap_or_else(|error| panic!("{text}: {error}"));
    [geographic[0].to_degrees(), geographic[1].to_degrees()]
}

#[test]
fn hourglass_outinvalid_sets_the_longitude_an_inverse_may_reach() {
    // echo "40000000 15067366.83297 0 0" | cct -d 9 -I with each definition, PROJ 9.9.0
    let point = [40_000_000.0, 15_067_366.832_97, 0.0, 0.0];
    assert!(pipeline("+proj=hourglass").inverse(point).is_err());
    let unlimited = inverse_degrees("+proj=hourglass +outinvalid=0", point[0], point[1]);
    assert!(
        (unlimited[0] - 117.853899743).abs() < DEGREE_TOLERANCE,
        "{unlimited:?}"
    );
    assert!(
        (unlimited[1] - 63.0).abs() < DEGREE_TOLERANCE,
        "{unlimited:?}"
    );
    let three_half_turns =
        inverse_degrees("+proj=hourglass +outinvalid=2 +over", point[0], point[1]);
    assert!(
        (three_half_turns[0] - 477.853899743).abs() < DEGREE_TOLERANCE,
        "{three_half_turns:?}"
    );
}

#[test]
fn interrupted_inverse_refuses_a_longitude_outside_its_gore() {
    // echo "<x> <y> 0 0" | cct -d 9 -I +proj=interrupted +base=sinu, PROJ 9.9.0
    let definition = "+proj=interrupted +base=sinu";
    assert!(
        pipeline(definition)
            .inverse([-6_579_169.0, 6_654_000.0, 0.0, 0.0])
            .is_err()
    );
    let inside = inverse_degrees(definition, -3_000_000.0, 6_654_000.0);
    assert!(
        (inside[0] + 53.762378876).abs() < DEGREE_TOLERANCE,
        "{inside:?}"
    );
    assert!(
        (inside[1] - 59.999346397).abs() < DEGREE_TOLERANCE,
        "{inside:?}"
    );
}

#[test]
fn interrupted_refuses_an_unknown_base_and_no_gores() {
    // cct refuses each with error 1027, PROJ 9.9.0
    for definition in [
        "+proj=interrupted",
        "+proj=interrupted +base=merc",
        "+proj=interrupted +base=sinu +gores=,",
    ] {
        assert!(ProjPipeline::new(definition).is_err(), "{definition}");
    }
}

#[test]
fn interrupted_refuses_more_than_360_equal_gores() {
    pipeline("+proj=interrupted +base=sinu +gores=360");
    let Err(error) = ProjPipeline::new("+proj=interrupted +base=sinu +gores=361") else {
        panic!("361 gores were accepted");
    };
    assert!(error.to_string().contains("361 gores"), "{error}");
}
