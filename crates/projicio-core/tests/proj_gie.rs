#![cfg(feature = "registry")]

mod gie;
mod proj_data;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use gie::{
    AxisTable, Case, Check, Coordinate, Direction, Failure, Outcome, SUITES, Setup, SkipReason,
    gie_files, parse, register_proj_data_grids, register_proj_test_files, run_file,
};
use projicio_core::operation_factory::ProjPipeline;
use projicio_core::{Error, ProjErrorCode, horizontal_shift_grid};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

fn axes() -> AxisTable {
    AxisTable::load(&data().join("crs_axes.tsv")).unwrap()
}

fn cases_of(file: &str) -> Vec<Case> {
    let text = fs::read_to_string(data().join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    parse(&text).unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn case_index(cases: &[Case], line: usize) -> usize {
    cases
        .iter()
        .position(|case| case.line == line)
        .unwrap_or_else(|| panic!("no expect or roundtrip at line {line}"))
}

fn case_at(cases: &[Case], line: usize) -> &Case {
    &cases[case_index(cases, line)]
}

fn outcome_of(cases: &[Case], line: usize) -> Outcome {
    run_file(&cases[..=case_index(cases, line)], &axes())
        .pop()
        .expect("run_file gives one outcome per case")
}

fn coordinate(values: &[f64]) -> Coordinate {
    let mut padded = [0.0; 4];
    padded[..values.len()].copy_from_slice(values);
    Coordinate {
        values: padded,
        dimensions: values.len(),
    }
}

#[test]
fn every_copied_file_parses_and_its_epsg_codes_have_axes() {
    let axes = axes();
    for (_, directory) in SUITES {
        let names = gie_files(&data().join(directory)).unwrap();
        assert!(!names.is_empty(), "{directory} has no gie files");
        for name in names {
            let file = format!("{directory}/{name}");
            let cases = cases_of(&file);
            assert!(!cases.is_empty(), "{file} has no cases");
            for case in &cases {
                let Setup::CrsPair { source, target } = case.setup else {
                    continue;
                };
                for code in [source, target] {
                    assert!(
                        axes.get(code).is_some(),
                        "{file} line {}: EPSG:{code} is missing from crs_axes.tsv",
                        case.line
                    );
                }
            }
        }
    }
}

#[test]
fn crs_pair_reads_coordinates_in_crs_axis_order_and_tolerance_in_millimetres() {
    let cases = cases_of("proj-gie/epsg_no_grid.gie");
    let case = case_at(&cases, 16);
    assert_eq!(
        case.setup,
        Setup::CrsPair {
            source: 4258,
            target: 25832
        }
    );
    assert!((case.tolerance - 1e-4).abs() < 1e-15, "{}", case.tolerance);
    assert_eq!(case.direction, Direction::Forward);
    assert_eq!(case.accept, coordinate(&[55.0, 12.0]));
    assert_eq!(
        case.check,
        Check::Coordinate(coordinate(&[691875.6321, 6098907.825]))
    );
    assert!(case.required_grids.is_empty());

    let finland = case_at(&cases, 59);
    assert_eq!(
        finland.setup,
        Setup::CrsPair {
            source: 4123,
            target: 2393
        }
    );
}

#[test]
fn expect_before_its_accept_reuses_the_previous_accept() {
    let cases = cases_of("proj-gie/epsg_no_grid.gie");
    assert_eq!(case_at(&cases, 29).accept, coordinate(&[55.0, 12.0, 10.0]));
    let outcome = outcome_of(&cases, 29);
    assert!(matches!(outcome, Outcome::Passed), "{outcome:?}");
}

const HEIGHT_AND_TIME: &str = "\
<gie>
crs_src EPSG:4978
crs_dst EPSG:4979
accept 3586475.2672 762328.8513 5201391.7147
expect 55 12 10
expect 55 12 11
expect 55 12
crs_src EPSG:7843
crs_dst EPSG:7912
tolerance 0.1 mm
accept -33.8623 151.2077 0 2026
expect -33.862297056 151.207701181 -0.00101 2026
expect -33.862297056 151.207701181 -0.00101 2025
expect -33.8623 151.2077 0 2026
</gie>
";

#[test]
fn height_is_compared_when_the_expected_coordinate_has_one() {
    let cases = parse(HEIGHT_AND_TIME).unwrap();
    let outcome = |line| outcome_of(&cases, line);

    let three_values = outcome(5);
    assert!(matches!(three_values, Outcome::Passed), "{three_values:?}");
    match outcome(6) {
        Outcome::Failed(Failure::Outside { error }) => {
            assert!((error - 1.0).abs() < 1e-3, "{error}");
        }
        other => panic!("{other:?}"),
    }
    // gie zeroes the output height when the expected coordinate has two values
    let two_values = outcome(7);
    assert!(matches!(two_values, Outcome::Passed), "{two_values:?}");
}

#[test]
fn accepted_time_is_the_epoch_and_is_compared_with_the_expected_time() {
    let cases = parse(HEIGHT_AND_TIME).unwrap();
    let outcome = |line| outcome_of(&cases, line);

    let at_2026 = outcome(12);
    assert!(matches!(at_2026, Outcome::Passed), "{at_2026:?}");
    match outcome(13) {
        Outcome::Failed(Failure::TimeOutside { years }) => {
            assert!((years - 1.0).abs() < 1e-9, "{years}");
        }
        other => panic!("{other:?}"),
    }
    // cs2cs EPSG:7843 EPSG:7912 moves this point by 34 cm at 2026
    match outcome(14) {
        Outcome::Failed(Failure::Outside { error }) => assert!(error > 0.1, "{error}"),
        other => panic!("{other:?}"),
    }
}

const UNREGISTERED_GRID: &str = "\
<gie>
crs_src EPSG:4979
crs_dst EPSG:9518
require_grid not_registered.tif
accept 55 12 10
expect 55 12 -27.8257
</gie>
";

#[test]
fn require_grid_applies_until_the_next_crs_pair() {
    let cases = cases_of("proj-gie/epsg_grid.gie");
    assert_eq!(case_at(&cases, 18).required_grids, ["us_nga_egm08_25.tif"]);
    assert_eq!(case_at(&cases, 84).required_grids, ["fr_ign_RAF20.tif"]);
    let unregistered = parse(UNREGISTERED_GRID).unwrap();
    assert!(matches!(
        outcome_of(&unregistered, 6),
        Outcome::Skipped(SkipReason::RequiredGridNotRegistered)
    ));
}

#[test]
fn strict_continuation_lines_join_into_one_init_pipeline() {
    let cases = cases_of("gigs/5201.gie");
    let case = case_at(&cases, 24);
    assert_eq!(
        case.setup,
        Setup::ProjString {
            operation: "proj=pipeline step init=epsg:4978 inv step init=epsg:4326".to_string(),
            proj4_init_rules: true,
        }
    );
    assert_eq!(case.tolerance, 0.01);
    assert_eq!(
        case.accept,
        coordinate(&[-962479.5924, 555687.8517, 6260738.6526])
    );
    assert_eq!(
        case.check,
        Check::Coordinate(coordinate(&[150.0, 80.0, 1214.137]))
    );
    let outcome = outcome_of(&cases, 24);
    assert!(matches!(outcome, Outcome::Passed), "{outcome:?}");

    assert_eq!(
        case_at(&cases, 250).check,
        Check::Roundtrip {
            trips: 1000,
            tolerance: 0.01
        }
    );
}

#[test]
fn loose_block_operation_runs_until_the_decoration_line() {
    let cases = cases_of("gigs/5204.1.gie.failing");
    let case = case_at(&cases, 16);
    assert_eq!(
        case.setup,
        Setup::ProjString {
            operation: "proj=pipeline step init=epsg:4313 inv step init=epsg:4326".to_string(),
            proj4_init_rules: false,
        }
    );
    assert_eq!(case.tolerance, 2.77777777778e-07);
    assert_eq!(case.accept, coordinate(&[149.99825389, 80.00155167]));
    assert_eq!(case.check, Check::Coordinate(coordinate(&[150.0, 80.0])));
}

#[test]
fn init_epsg_steps_are_refused_without_use_proj4_init_rules() {
    // proj990.sh gie gigs/5204.1.gie.failing fails all 42 cases, the file having no use_proj4_init_rules
    let outcome = outcome_of(&cases_of("gigs/5204.1.gie.failing"), 16);
    assert!(
        matches!(
            outcome,
            Outcome::Failed(Failure::Raised(Error::Proj {
                code: ProjErrorCode::InvalidOpWrongSyntax,
                ..
            }))
        ),
        "{outcome:?}"
    );
}

#[test]
fn direction_and_expected_failures_follow_gie() {
    let cases = cases_of("proj-gie/more_builtins.gie");

    let inverse = case_at(&cases, 22);
    assert!(matches!(inverse.setup, Setup::ProjString { .. }));
    assert_eq!(inverse.direction, Direction::Inverse);
    assert_eq!(inverse.tolerance, 0.001);
    assert_eq!(inverse.accept, coordinate(&[300000.0, 400000.0]));
    assert_eq!(
        inverse.check,
        Check::Coordinate(coordinate(&[-42.7562158333, 85.5911341667]))
    );
    assert_eq!(case_at(&cases, 27).direction, Direction::Forward);

    assert_eq!(
        case_at(&cases, 78).check,
        Check::Failure {
            errno: Some(ProjErrorCode::InvalidOpMissingArg)
        }
    );
    // gie counts an error code only after the word errno
    assert_eq!(case_at(&cases, 209).check, Check::Failure { errno: None });

    let reverse = case_at(&cases, 756);
    assert_eq!(reverse.direction, Direction::Inverse);
    assert_eq!(reverse.accept, coordinate(&[0.0, 0.0, 0.0, 0.0]));
    assert_eq!(reverse.check, Check::Failure { errno: None });
}

#[test]
fn roundtrip_takes_a_count_and_an_optional_tolerance() {
    let cases = cases_of("proj-gie/more_builtins.gie");
    assert_eq!(
        case_at(&cases, 44).check,
        Check::Coordinate(coordinate(&[144.968, -37.79848, 46.378, 0.0]))
    );
    assert_eq!(
        case_at(&cases, 46).check,
        Check::Roundtrip {
            trips: 100,
            tolerance: 1.0
        }
    );
    assert_eq!(
        case_at(&cases, 702).check,
        Check::Roundtrip {
            trips: 1,
            tolerance: 1.0
        }
    );
}

#[test]
fn tolerance_unit_glued_to_the_number_reads_as_metres() {
    let cases = cases_of("proj-gie/more_builtins.gie");
    assert_eq!(case_at(&cases, 701).tolerance, 1.0);
    let outcome = outcome_of(&cases, 701);
    assert!(matches!(outcome, Outcome::Passed), "{outcome:?}");
}

#[test]
fn degrees_minutes_seconds_coordinates_parse() {
    let cases = cases_of("proj-gie/more_builtins.gie");
    assert_eq!(
        case_at(&cases, 320).accept,
        coordinate(&[-(83.0 + 10.0 / 60.0), 43.75])
    );
}

const WEB_MERCATOR: &str = "\
<gie>
crs_src EPSG:4326
crs_dst EPSG:3857
accept 10 20
expect 2226389.8158654715 1118889.9748579597
expect 2226389.8158654715 1118989.9748579597
crs_src EPSG:3857
crs_dst EPSG:4326
accept 2226389.8158654715 1118889.9748579597
expect 10 20
expect 20 10
</gie>
";

#[test]
fn runner_converts_and_compares_in_each_crs_axis_order() {
    let cases = parse(WEB_MERCATOR).unwrap();
    let outcome = |line| outcome_of(&cases, line);

    let forward = outcome(5);
    assert!(matches!(forward, Outcome::Passed), "{forward:?}");
    match outcome(6) {
        Outcome::Failed(Failure::Outside { error }) => {
            assert!((error - 100.0).abs() < 1e-6, "{error}");
        }
        other => panic!("{other:?}"),
    }

    let inverse = outcome(10);
    assert!(matches!(inverse, Outcome::Passed), "{inverse:?}");
    match outcome(11) {
        Outcome::Failed(Failure::Outside { error }) => assert!(error > 1e6, "{error}"),
        other => panic!("{other:?}"),
    }
}

fn outcome_at(file: &str, line: usize) -> Outcome {
    outcome_of(&cases_of(file), line)
}

#[test]
fn proj_string_operations_run_in_both_directions() {
    let cases = [
        // utm and its inverse under the pipeline parameter zone=32, which PROJStringFormatter cancels
        ("proj-gie/more_builtins.gie", 135),
        ("proj-gie/more_builtins.gie", 140),
        ("proj-gie/more_builtins.gie", 149),
        ("proj-gie/more_builtins.gie", 151),
        // a one-step pipeline to UTM zone 32 and back
        ("proj-gie/more_builtins.gie", 185),
        ("proj-gie/more_builtins.gie", 188),
        // geogoffset by one degree and three metres, then its roundtrip
        ("proj-gie/more_builtins.gie", 711),
        ("proj-gie/more_builtins.gie", 712),
        ("proj-gie/more_builtins.gie", 719),
        // cart on GRS80 forward and inverse
        ("proj-gie/more_builtins.gie", 832),
        ("proj-gie/more_builtins.gie", 841),
        ("proj-gie/more_builtins.gie", 862),
        ("proj-gie/more_builtins.gie", 871),
        // metres to decimetres and centimetres to millimetres
        ("proj-gie/unitconvert.gie", 10),
        ("proj-gie/axisswap.gie", 16),
        ("proj-gie/axisswap.gie", 17),
    ];
    for (file, line) in cases {
        let outcome = outcome_at(file, line);
        assert!(
            matches!(outcome, Outcome::Passed),
            "{file} line {line}: {outcome:?}"
        );
    }
}

#[test]
fn operation_proj_create_refuses_counts_as_the_expected_failure() {
    let cases = [
        // two projections in a row, and latlong, merc and helmert, have mismatched units
        ("proj-gie/4D-API_cs2cs-style.gie", 277),
        ("proj-gie/4D-API_cs2cs-style.gie", 283),
        // proj= before the first step
        ("proj-gie/4D-API_cs2cs-style.gie", 297),
        // a nested pipeline, a step outside a pipeline and a pipeline without a step
        ("proj-gie/more_builtins.gie", 230),
        ("proj-gie/more_builtins.gie", 233),
        ("proj-gie/more_builtins.gie", 236),
    ];
    for (file, line) in cases {
        let outcome = outcome_at(file, line);
        assert!(
            matches!(outcome, Outcome::Passed),
            "{file} line {line}: {outcome:?}"
        );
    }
}

// cct -d 6 on these operations prints the expected coordinates, and +exact=F rotates as without +exact
const MOLODENSKY_BADEKAS_EXACT: &str = "\
<gie>
operation +proj=molobadekas +convention=coordinate_frame +exact +x=-270.933 +y=115.599 +z=-360.226 +rx=-5.266 +ry=-1.238 +rz=2.381 +s=-5.109 +px=2464351.59 +py=-5783466.61 +pz=974809.81
tolerance 0.01 mm
accept 3565285.0 855949.0 5201383.0
expect 3565110.450874 855910.061780 5201164.076552
operation +proj=molobadekas +convention=coordinate_frame +exact +x=-270.933 +y=115.599 +z=-360.226 +rx=-5266 +ry=-1238 +rz=2381 +s=-5.109 +px=2464351.59 +py=-5783466.61 +pz=974809.81
tolerance 0.01 mm
accept 3565285.0 855949.0 5201383.0
expect 3666659.099111 732526.240584 5362423.869927
operation +proj=molobadekas +convention=position_vector +exact +x=-270.933 +y=115.599 +z=-360.226 +rx=-5266 +ry=-1238 +rz=2381 +s=-5.109 +px=2464351.59 +py=-5783466.61 +pz=974809.81
tolerance 0.01 mm
accept 3565285.0 855949.0 5201383.0
expect 3462909.635384 974177.217615 5035892.986597
direction inverse
expect 3667213.935021 732349.319872 5363184.459501
operation +proj=molobadekas +convention=coordinate_frame +exact +x=-270.933 +y=115.599 +z=-360.226 +s=-5.109 +px=2464351.59 +py=-5783466.61 +pz=974809.81
tolerance 0.01 mm
accept 3565285.0 855949.0 5201383.0
expect 3565008.442331 856030.678226 5201001.180438
operation +proj=molobadekas +convention=position_vector +exact=F +x=-270.933 +y=115.599 +z=-360.226 +rx=-5266 +ry=-1238 +rz=2381 +s=-5.109 +px=2464351.59 +py=-5783466.61 +pz=974809.81
tolerance 0.01 mm
accept 3565285.0 855949.0 5201383.0
expect 3462999.577798 976644.224552 5038103.612071
</gie>
";

const EXPECTED_ERROR_CODES: &str = "\
<gie>
operation +proj=adams_hemi +R=6370997
accept 100 -76
expect failure errno coord_transfm_outside_projection_domain
expect failure errno coord_transfm_invalid_coord
accept 10 95
expect failure errno coord_transfm_invalid_coord
operation +proj=helmert +rx=1
expect failure errno invalid_op_missing_arg
expect failure errno invalid_op_illegal_arg_value
expect failure
</gie>
";

#[test]
fn expected_failure_passes_only_with_the_error_code_proj_sets() {
    let cases = parse(EXPECTED_ERROR_CODES).unwrap();
    let outcome = |line| outcome_of(&cases, line);
    // adams.cpp refuses a longitude more than 90 degrees from the central meridian, and fwd.cpp a latitude past the pole
    for line in [4, 7, 9, 11] {
        let passed = outcome(line);
        assert!(matches!(passed, Outcome::Passed), "line {line}: {passed:?}");
    }
    for (line, code) in [
        (5, ProjErrorCode::CoordTransfmInvalidCoord),
        (10, ProjErrorCode::InvalidOpIllegalArgValue),
    ] {
        match outcome(line) {
            Outcome::Failed(Failure::WrongErrorCode { expected, .. }) => {
                assert_eq!(expected, code, "line {line}")
            }
            other => panic!("line {line}: {other:?}"),
        }
    }
}

#[test]
fn unknown_error_code_name_does_not_parse() {
    let text =
        "<gie>\noperation +proj=merc\nexpect failure errno coord_transfm_somewhere\n</gie>\n";
    assert!(parse(text).is_err());
}

fn assert_every_case_passes(text: &str) {
    let cases = parse(text).unwrap();
    let outcomes = run_file(&cases, &axes());
    for (case, outcome) in cases.iter().zip(&outcomes) {
        assert!(
            matches!(outcome, Outcome::Passed),
            "line {}: {outcome:?}",
            case.line
        );
    }
}

#[test]
fn molodensky_badekas_with_exact_rotates_by_the_exact_matrix() {
    assert_every_case_passes(MOLODENSKY_BADEKAS_EXACT);
}

#[test]
fn quoted_grid_name_with_spaces_is_read_before_and_after_the_first_step() {
    // proj_trans of PROJ 9.9.0 gives this for both pipelines, with ntf_r93.gsb copied to this name
    horizontal_shift_grid::register_file(
        "ntf r93 copy.gsb",
        data().join("proj-gie/tests/ntf_r93.gsb"),
    )
    .unwrap();
    for text in [
        "+proj=pipeline +grids=\"ntf r93 copy.gsb\" +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=hgridshift +step +proj=unitconvert +xy_in=rad +xy_out=deg",
        "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=hgridshift +grids=\"ntf r93 copy.gsb\" +step +proj=unitconvert +xy_in=rad +xy_out=deg",
    ] {
        let pipeline = ProjPipeline::new(text).unwrap_or_else(|error| panic!("{text}: {error}"));
        let [longitude, latitude, ..] = pipeline.forward([2.25, 46.5, 0.0, 0.0]).unwrap();
        assert!(
            (longitude - 2.2492956215).abs() < 1e-10,
            "{text}: {longitude}"
        );
        assert!(
            (latitude - 46.499948399168).abs() < 1e-10,
            "{text}: {latitude}"
        );
    }
}

const REAL_HORNER: &str = "+proj=horner +ellps=intl +deg=4 +fwd_origin=877605.269066,6125810.306769 +fwd_v=6.1258112678e+06,9.9999971567e-01,1.5372750011e-10,5.9300860915e-15,2.2609497633e-19,4.3188227445e-05,2.8225130416e-10,7.8740007114e-16,-1.7453997279e-19,1.6877465415e-10,-1.1234649773e-14,-1.7042333358e-18,-7.9303467953e-15,-5.2906832535e-19,3.9984284847e-19 +fwd_u=8.7760574982e+05,9.9999752475e-01,2.8817299305e-10,5.5641310680e-15,-1.5544700949e-18,-4.1357045890e-05,4.2106213519e-11,2.8525551629e-14,-1.9107771273e-18,3.3615590093e-10,2.4380247154e-14,-2.0241230315e-18,1.2429019719e-15,5.3886155968e-19,-1.0167505000e-18";
const REAL_HORNER_INVERSE: &str = "+inv_origin=877605.760036,6125811.281773 +inv_v=6.1258103208e+06,1.0000002826e+00,-1.5372762184e-10,-5.9304261011e-15,-2.2612705361e-19,-4.3188331419e-05,-2.8225549995e-10,-7.8529116371e-16,1.7476576773e-19,-1.6875687989e-10,1.1236475299e-14,1.7042518057e-18,7.9300735257e-15,5.2881862699e-19,-3.9990736798e-19 +inv_u=8.7760527928e+05,1.0000024735e+00,-2.8817540032e-10,-5.5627059451e-15,1.5543637570e-18,4.1357152105e-05,-4.2114813612e-11,-2.8523713454e-14,1.9109017837e-18,-3.3616407783e-10,-2.4382678126e-14,2.0245020199e-18,-1.2441377565e-15,-5.3885232238e-19,1.0167203661e-18";
const COMPLEX_HORNER: &str = "+proj=horner +ellps=intl +deg=3 +fwd_origin=4.94690026817276e+05,6.13342113183056e+06 +fwd_c=6.13258562111350e+06,6.19480105709997e+05,9.99378966275206e-01,-2.82153291753490e-02,-2.27089979140026e-10,-1.77019590701470e-09,1.08522286274070e-14,2.11430298751604e-15";
const COMPLEX_HORNER_INVERSE: &str = "+inv_origin=6.19480258923588e+05,6.13258568148837e+06 +inv_c=6.13342118787027e+06,4.94690181709311e+05,9.99824464710368e-01,2.82279070814774e-02,7.66123542220864e-11,1.78425334628927e-09,-1.05584823306400e-14,-3.32554258683744e-15";

#[test]
fn horner_runs_real_and_complex_polynomials_in_both_directions() {
    // the polynomials of PROJ's gie_self_tests.cpp, with the coordinates cct -d 6 prints for them
    assert_every_case_passes(&format!(
        "\
<gie>
operation {REAL_HORNER} {REAL_HORNER_INVERSE}
tolerance 0.01 mm
accept 900354.8539 6145305.4245 12 2020
expect 900354.031857 6145307.131157 12 2020
direction inverse
expect 900355.675853 6145303.717844 12 2020
operation {COMPLEX_HORNER} {COMPLEX_HORNER_INVERSE}
tolerance 0.01 mm
accept 495136.8544 6130821.2945
expect 620000.000043 6129999.999962
direction inverse
accept 620000 6130000
expect 495136.854359 6130821.294539
operation {COMPLEX_HORNER} +uneg +vneg
tolerance 0.01 mm
accept 495136.8544 6130821.2945
expect 618960.189209 6135171.231060
</gie>
"
    ));
}

#[test]
fn horner_inverts_by_iteration_without_inverse_coefficients() {
    // cct -I -d 6 prints these with +range=10000000, and refuses them at the default range, which horner.cpp compares with the whole northing
    assert_every_case_passes(&format!(
        "\
<gie>
operation {REAL_HORNER}
tolerance 0.01 mm
direction inverse
accept 900354.8539 6145305.4245
expect 900355.675914 6145303.717795
operation {COMPLEX_HORNER}
tolerance 0.01 mm
direction inverse
accept 620000 6130000
expect 495136.854358 6130821.294539
operation {COMPLEX_HORNER} +uneg +vneg
tolerance 0.01 mm
direction inverse
accept 620000 6130000
expect 494243.199277 6136020.969122
</gie>
"
    ));
}

#[test]
fn horner_refuses_points_out_of_range_and_incomplete_definitions() {
    assert_every_case_passes(&format!(
        "\
<gie>
operation {REAL_HORNER} {REAL_HORNER_INVERSE}
accept 1400000 6125810
expect failure errno coord_transfm_outside_projection_domain
operation {REAL_HORNER} +range=10000
direction inverse
accept 900354.8539 6145305.4245
expect failure errno coord_transfm_outside_projection_domain
operation +proj=horner +deg=0 +fwd_origin=0,0 +fwd_c=1,2
direction inverse
accept 5 7
expect failure
operation +proj=horner +fwd_origin=0,0
expect failure errno invalid_op_missing_arg
operation +proj=horner +deg=10001 +fwd_origin=0,0
expect failure errno invalid_op_illegal_arg_value
operation +proj=horner +deg=1 +fwd_origin=0,0 +fwd_u=0,1 +fwd_v=0,1,0
expect failure errno invalid_op_missing_arg
operation +proj=horner +deg=1 +fwd_origin=0,0 +fwd_u=0,1,0 +fwd_v=0,1,0 +inv_origin=0,0
expect failure errno invalid_op_missing_arg
</gie>
"
    ));
}

// PROJ_DATA=tests/data/proj-gie:<PROJ 9.9.0>/share/proj gie on this text passes all six cases
const GRID_LISTS: &str = "\
<gie>
operation +proj=pipeline +step +proj=cart +ellps=GRS80 +step +proj=deformation +grids=@tests/missing.tif,tests/nkgrf03vel_realigned_extract.tif,null +ellps=GRS80 +dt=1 +step +proj=cart +ellps=GRS80 +inv
tolerance 0.05 mm
accept 21.5 63 0
expect 21.5000000049 62.9999999937 0.0083
accept 2 49 0
expect 2 49 0
operation +proj=deformation +grids=@tests/missing_a.tif,@tests/missing_b.tif +dt=1
accept 3565285.0 855949.0 5201383.0
expect failure errno coord_transfm_outside_grid
operation +proj=hgridshift +grids=@tests/missing_a.gsb,@tests/missing_b.gsb
tolerance 0.1 mm
accept 2 49 0
expect 2 49 0
operation +proj=pipeline +step +inv +proj=lcc +lat_1=46.8 +lat_0=46.8 +lon_0=0 +k_0=0.99987742 +x_0=600000 +y_0=2200000 +ellps=clrk80ign +pm=paris +step +proj=push +v_3 +step +proj=cart +ellps=clrk80ign +step +proj=xyzgridshift +grids=@tests/missing.tif,tests/subset_of_gr3df97a.tif,null +grid_ref=output_crs +ellps=GRS80 +step +proj=cart +ellps=GRS80 +inv +step +proj=pop +v_3 +step +proj=lcc +lat_0=46.5 +lon_0=3 +lat_1=49 +lat_2=44 +x_0=700000 +y_0=6600000 +ellps=GRS80
tolerance 1 mm
accept 814149.529 1887019.768 0
expect 860690.804 6319036.849 0
operation +proj=xyzgridshift +grids=tests/subset_of_gr3df97a.tif,null +ellps=GRS80
tolerance 0.1 mm
accept 3565285.0 855949.0 5201383.0
expect 3565285.0 855949.0 5201383.0
</gie>
";

#[test]
fn grid_lists_skip_missing_optional_grids_and_fall_back_to_the_null_grid() {
    // deformation and xyzgridshift take the first grid covering the point, deformation fails each point when no grid opened, and hgridshift passes it through
    register_proj_test_files(&data()).unwrap();
    let cases = parse(GRID_LISTS).unwrap();
    let outcomes = run_file(&cases, &axes());
    assert_eq!(outcomes.len(), 6);
    for (case, outcome) in cases.iter().zip(&outcomes) {
        assert!(
            matches!(outcome, Outcome::Passed),
            "line {}: {outcome:?}",
            case.line
        );
    }
}

fn listed_cases(manifest: &str) -> Vec<(String, usize)> {
    let text = fs::read_to_string(data().join(manifest)).unwrap();
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|entry| {
            let mut fields = entry.splitn(3, ' ');
            let (Some(file), Some(line)) = (fields.next(), fields.next()) else {
                panic!("{manifest}: want `file line`, got {entry:?}");
            };
            let line: usize = line
                .parse()
                .unwrap_or_else(|e| panic!("{manifest}: {entry:?}: {e}"));
            (file.to_string(), line)
        })
        .collect()
}

#[test]
fn proj_test_files_register_under_the_names_the_suites_give() {
    let unreadable = register_proj_test_files(&data()).unwrap();
    let registered = [
        "tests/test_hgrid.tif",
        "tests/test_nodata.gtx",
        "tests/simple_model_degree_horizontal.json",
        "BETA2007.gsb",
        "egm96_15.gtx",
        "tests/test_vgrid_bigendian.tif",
        "tests/test_vgrid_bigendian_bigtiff.tif",
    ];
    for name in registered {
        assert!(horizontal_shift_grid::is_registered(name), "{name}");
    }
    // grids.cpp opens no grid with 8-bit samples, and geotiff-reader refuses them too
    let byte_samples = unreadable
        .iter()
        .find(|file| file.name == "tests/test_vgrid_unsupported_byte.tif")
        .expect("8-bit TIFF is listed as unreadable");
    assert!(
        byte_samples.reason.contains("u8"),
        "{}",
        byte_samples.reason
    );
}

#[test]
fn cases_after_one_operation_run_on_one_pipeline() {
    register_proj_test_files(&data()).unwrap();
    let cases = cases_of("proj-gie/gridshift.gie");
    // gridshift.cpp switches to the HORIZONTAL_OFFSET grids on the PJ at line 188's point, so the roundtrip at 189 applies no height shift either way
    let after_line_188 = outcome_of(&cases, 189);
    assert!(
        matches!(after_line_188, Outcome::Passed),
        "{after_line_188:?}"
    );
    let alone = run_file(std::slice::from_ref(case_at(&cases, 189)), &axes()).remove(0);
    assert!(matches!(alone, Outcome::Failed(_)), "{alone:?}");
}

type FileOutcomes = (Vec<Case>, Vec<Outcome>);

fn file_outcomes(file: &str, axes: &AxisTable) -> FileOutcomes {
    let cases = cases_of(file);
    let outcomes = run_file(&cases, axes);
    (cases, outcomes)
}

#[test]
fn every_listed_case_still_passes() {
    let axes = axes();
    register_proj_test_files(&data()).unwrap();
    let grids_registered = register_proj_data_grids();
    let mut files: HashMap<String, FileOutcomes> = HashMap::new();
    let mut regressions = Vec::new();
    for (file, line) in listed_cases("gie_passing.txt") {
        let (cases, outcomes) = files
            .entry(file.clone())
            .or_insert_with(|| file_outcomes(&file, &axes));
        let index = case_index(cases, line);
        match &outcomes[index] {
            Outcome::Passed => {}
            Outcome::Skipped(SkipReason::RequiredGridNotRegistered) if !grids_registered => {}
            Outcome::Failed(failure) => regressions.push(format!(
                "{file} line {line}: {failure}, tolerance {:.3e}",
                cases[index].tolerance
            )),
            Outcome::Skipped(reason) => regressions.push(format!(
                "{file} line {line}: skipped for {}",
                reason.label()
            )),
        }
    }
    assert!(
        regressions.is_empty(),
        "{} listed cases no longer pass:\n{}",
        regressions.len(),
        regressions.join("\n")
    );
}

#[test]
fn every_known_failure_still_fails() {
    let axes = axes();
    register_proj_test_files(&data()).unwrap();
    let grids_registered = register_proj_data_grids();
    let mut files: HashMap<String, FileOutcomes> = HashMap::new();
    let mut changed = Vec::new();
    for (file, line) in listed_cases("gie_known_failures.txt") {
        let (cases, outcomes) = files
            .entry(file.clone())
            .or_insert_with(|| file_outcomes(&file, &axes));
        match &outcomes[case_index(cases, line)] {
            Outcome::Failed(_) => {}
            Outcome::Skipped(SkipReason::RequiredGridNotRegistered) if !grids_registered => {}
            Outcome::Passed => changed.push(format!("{file} line {line}: passes")),
            Outcome::Skipped(reason) => changed.push(format!(
                "{file} line {line}: skipped for {}",
                reason.label()
            )),
        }
    }
    assert!(
        changed.is_empty(),
        "{} known failures no longer fail:\n{}",
        changed.len(),
        changed.join("\n")
    );
}

#[test]
fn crs_pairs_run_in_projicio_axis_order() {
    let cases = cases_of("proj-gie/epsg_no_grid.gie");
    // line 16 is ETRS89 to ETRS89 / UTM zone 32N, line 59 KKJ to YKJ with northing first
    for line in [16, 59] {
        let outcome = outcome_of(&cases, line);
        assert!(
            matches!(outcome, Outcome::Passed),
            "line {line}: {outcome:?}"
        );
    }
}

#[test]
fn operations_given_by_urn_run_as_proj_db_defines_them() {
    let cases = cases_of("proj-gie/nkg.gie");
    assert_eq!(
        case_at(&cases, 10).setup,
        Setup::OperationUrn {
            urn: "urn:ogc:def:coordinateOperation:NKG::ITRF2000_TO_NKG_ETRF00".to_string()
        }
    );
    // line 10 is ITRF2000 to NKG_ETRF00, 40 ITRF2014 to Denmark, 224 ITRF2014 to Norway through the NKG_ETRF14 grid
    let lines = [10, 40, 224];
    if !register_proj_data_grids() {
        for line in lines {
            let outcome = outcome_of(&cases, line);
            assert!(
                matches!(
                    outcome,
                    Outcome::Skipped(SkipReason::RequiredGridNotRegistered)
                ),
                "line {line}: {outcome:?}"
            );
        }
        return;
    }
    for line in lines {
        let outcome = outcome_of(&cases, line);
        assert!(
            matches!(outcome, Outcome::Passed),
            "line {line}: {outcome:?}"
        );
    }
}
