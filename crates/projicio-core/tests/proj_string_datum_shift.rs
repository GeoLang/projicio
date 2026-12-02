use projicio_core::operation_factory::ProjPipeline;

const TOLERANCE_METRES: f64 = 1e-6;

fn assert_near(actual: [f64; 4], expected: [f64; 4]) {
    let close = actual
        .iter()
        .zip(&expected)
        .all(|(actual, expected)| (actual - expected).abs() <= TOLERANCE_METRES);
    assert!(close, "{actual:?} is not {expected:?}");
}

#[test]
fn helmert_with_towgs84_undoes_its_own_shift_forward_and_zeroes_the_time() {
    // cct -d 4 proj=helmert towgs84=1,2,3 at 3565285 855949 5201383, forward and with -I
    let pipeline = ProjPipeline::new("+proj=helmert +towgs84=1,2,3").unwrap();
    let point = [3_565_285.0, 855_949.0, 5_201_383.0, f64::INFINITY];
    assert_near(
        pipeline.forward(point).unwrap(),
        [3_565_285.0, 855_949.0, 5_201_383.0, 0.0],
    );
    assert_near(
        pipeline.inverse(point).unwrap(),
        [3_565_284.0, 855_947.0, 5_201_380.0, 0.0],
    );
}

#[test]
fn null_towgs84_keeps_the_time_of_a_point_without_one() {
    // cct -d 10 proj=latlong ellps=GRS80 towgs84=0,0,0 at 16.82 55.17 61 changes the ellipsoid and prints inf as the time
    let pipeline = ProjPipeline::new("+proj=latlong +ellps=GRS80 +towgs84=0,0,0").unwrap();
    let [longitude, latitude, height, time] = pipeline
        .forward([
            16.82_f64.to_radians(),
            55.17_f64.to_radians(),
            61.0,
            f64::INFINITY,
        ])
        .unwrap();
    assert!((longitude.to_degrees() - 16.82).abs() < 1e-10);
    assert!((latitude.to_degrees() - 55.1700000009).abs() < 1e-10);
    assert!((height - 61.0000705523).abs() < 1e-6);
    assert_eq!(time, f64::INFINITY);
}
