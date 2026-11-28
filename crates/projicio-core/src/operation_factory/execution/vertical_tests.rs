use super::*;
use crate::iso19111::authority_factory::create_coordinate_operation;
use crate::registry::OperationCode;

struct CctCase {
    input: [f64; 3],
    output: [f64; 3],
}

fn plan_of(candidate: &CandidateOperation) -> ExecutionPlan {
    match ExecutionPlan::new(candidate) {
        Ok(plan) => plan,
        Err(error) => panic!("{} does not run: {}", candidate.name(), error.reason),
    }
}

fn registry_candidate(code: u32) -> CandidateOperation {
    CandidateOperation::new(create_coordinate_operation(OperationCode::Epsg(code)).unwrap())
}

fn assert_runs_as_cct(code: u32, case: &CctCase, tolerance: f64) {
    let output = plan_of(&registry_candidate(code))
        .run(case.input, None)
        .unwrap();
    for axis in 0..3 {
        assert!(
            (output[axis] - case.output[axis]).abs() < tolerance,
            "EPSG:{code} gives {output:?}, cct gives {:?}",
            case.output
        );
    }
}

#[test]
fn vertical_offset_and_slope_reads_longitude_and_latitude_in_degrees() {
    // EPSG:5208 RH2000 height to EVRF2007 height
    assert_runs_as_cct(5208, &EPSG_5208_CCT, 1e-9);
}

#[test]
fn inverse_vertical_offset_and_slope_runs_as_cct_inverse() {
    let inverse = registry_candidate(5208).inverse().unwrap();
    let output = plan_of(&inverse)
        .run(EPSG_5208_CCT_INVERSE.input, None)
        .unwrap();
    for axis in 0..3 {
        assert!(
            (output[axis] - EPSG_5208_CCT_INVERSE.output[axis]).abs() < 1e-9,
            "{output:?}"
        );
    }
}

#[test]
fn geographic_2d_with_height_offsets_reads_a_compound_source() {
    // EPSG:15596 Tokyo + JSLD height to WGS 84
    assert_runs_as_cct(15596, &EPSG_15596_CCT, 1e-9);
}

#[test]
fn cartesian_grid_offsets_shift_projected_coordinates() {
    // EPSG:15487 TWD67 / TM2 zone 121 to TWD97 / TM2 zone 121
    assert_runs_as_cct(15487, &EPSG_15487_CCT, 1e-6);
}

const EPSG_5208_CCT: CctCase = CctCase {
    input: [18.0, 59.3, 10.0],
    output: [18.000000000000, 59.300000000000, 9.992660531693],
};

// cct -I -d 12 on the same pipeline and input
const EPSG_5208_CCT_INVERSE: CctCase = CctCase {
    input: [18.0, 59.3, 10.0],
    output: [18.000000000000, 59.300000000000, 10.007339468307],
};

const EPSG_15596_CCT: CctCase = CctCase {
    input: [35.0, 139.0, 50.0],
    output: [35.002205555556, 138.996119444444, 76.900000000000],
};

const EPSG_15487_CCT: CctCase = CctCase {
    input: [250000.0, 2650000.0, 0.0],
    output: [250828.589000, 2649793.085000, 0.000000],
};
