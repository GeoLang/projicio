use projicio_core::operation_factory::ProjPipeline;
use projicio_core::{Error, ProjErrorCode};

const TOLERANCE_METRES: f64 = 1e-6;
const TOLERANCE_DEGREES: f64 = 1e-9;

fn assert_near(actual: [f64; 4], expected: [f64; 4]) {
    // an infinite time matches an infinite time
    let close = actual.iter().zip(&expected).all(|(actual, expected)| {
        actual == expected || (actual - expected).abs() <= TOLERANCE_METRES
    });
    assert!(close, "{actual:?} is not {expected:?}");
}

fn in_radians([longitude, latitude, height]: [f64; 3]) -> [f64; 4] {
    [
        longitude.to_radians(),
        latitude.to_radians(),
        height,
        f64::INFINITY,
    ]
}

fn assert_degrees_near(actual: [f64; 4], [longitude, latitude, height]: [f64; 3]) {
    let close = (actual[0].to_degrees() - longitude).abs() <= TOLERANCE_DEGREES
        && (actual[1].to_degrees() - latitude).abs() <= TOLERANCE_DEGREES
        && (actual[2] - height).abs() <= TOLERANCE_METRES;
    assert!(
        close,
        "{actual:?} is not {longitude} {latitude} {height} in degrees"
    );
}

#[test]
fn helmert_with_towgs84_undoes_its_own_shift_forward_and_zeroes_the_time_inverse() {
    // proj990.sh cct -d 4 +proj=helmert +towgs84=1,2,3 at 3565285 855949 5201383 prints inf as the time, and 0 with -I
    let pipeline = ProjPipeline::new("+proj=helmert +towgs84=1,2,3").unwrap();
    let point = [3_565_285.0, 855_949.0, 5_201_383.0, f64::INFINITY];
    assert_near(
        pipeline.forward(point).unwrap(),
        [3_565_285.0, 855_949.0, 5_201_383.0, f64::INFINITY],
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

#[test]
fn geoc_converts_the_latitude_on_the_wgs84_side_of_the_towgs84_shift() {
    // proj990.sh cct -d 12 +proj=latlong +ellps=intl +towgs84=100,200,300 +geoc at 10 50 0, forward and with -I
    let pipeline =
        ProjPipeline::new("+proj=latlong +ellps=intl +towgs84=100,200,300 +geoc").unwrap();
    let point = in_radians([10.0, 50.0, 0.0]);
    assert_degrees_near(
        pipeline.forward(point).unwrap(),
        [9.997484998528, 50.190193638132, -512.895062606782],
    );
    assert_degrees_near(
        pipeline.inverse(point).unwrap(),
        [10.002504783567, 49.809591881607, 512.899154421873],
    );
}

#[test]
fn over_keeps_the_longitude_unwrapped_through_the_nadgrids_shift() {
    // proj990.sh cct -d 10 +proj=latlong +ellps=intl +nadgrids=null at 190 50 0 prints -170 50 0, and 190 50 0 with +over
    let point = in_radians([190.0, 50.0, 0.0]);
    let wrapped = ProjPipeline::new("+proj=latlong +ellps=intl +nadgrids=null").unwrap();
    assert_degrees_near(wrapped.forward(point).unwrap(), [-170.0, 50.0, 0.0]);
    let over = ProjPipeline::new("+proj=latlong +ellps=intl +nadgrids=null +over").unwrap();
    assert_degrees_near(over.forward(point).unwrap(), [190.0, 50.0, 0.0]);
}

#[test]
fn nadgrids_of_only_missing_optional_grids_pass_points_through() {
    // proj990.sh cct -d 4 +proj=latlong +ellps=clrk66 +nadgrids=@foo.gsb at 10 50 0 prints 10 50 0 inf, forward and with -I
    let pipeline = ProjPipeline::new("+proj=latlong +ellps=clrk66 +nadgrids=@foo.gsb").unwrap();
    let point = in_radians([10.0, 50.0, 0.0]);
    assert_near(pipeline.forward(point).unwrap(), point);
    assert_near(pipeline.inverse(point).unwrap(), point);
}

#[test]
fn molobadekas_refuses_towgs84_with_coordinate_frame() {
    // proj990.sh cct +proj=molobadekas +convention=coordinate_frame +towgs84=1,2,3 +x=1 fails with error 1027, and with position_vector prints 3565285 855947 5201380 inf at 3565285 855949 5201383
    let refused =
        ProjPipeline::new("+proj=molobadekas +convention=coordinate_frame +towgs84=1,2,3 +x=1");
    assert!(matches!(
        refused,
        Err(Error::Proj {
            code: ProjErrorCode::InvalidOpIllegalArgValue,
            ..
        })
    ));
    let pipeline =
        ProjPipeline::new("+proj=molobadekas +convention=position_vector +towgs84=1,2,3 +x=1")
            .unwrap();
    let point = [3_565_285.0, 855_949.0, 5_201_383.0, f64::INFINITY];
    assert_near(
        pipeline.forward(point).unwrap(),
        [3_565_285.0, 855_947.0, 5_201_380.0, f64::INFINITY],
    );
}

#[test]
fn towgs84_on_geocent_runs_the_helmert_on_angles() {
    // proj990.sh cct -d 12 +proj=geocent +ellps=intl +towgs84=100,200,300 prints 0 0 -300 at 10 50 0, and with -I 100 and 200 radians at -99.8 -199.1 -300
    let pipeline = ProjPipeline::new("+proj=geocent +ellps=intl +towgs84=100,200,300").unwrap();
    assert_near(
        pipeline.forward(in_radians([10.0, 50.0, 0.0])).unwrap(),
        [0.0, 0.0, -300.0, f64::INFINITY],
    );
    assert_near(
        pipeline
            .inverse([-99.8, -199.1, -300.0, f64::INFINITY])
            .unwrap(),
        [100.0, 200.0, 0.0, 0.0],
    );
}
