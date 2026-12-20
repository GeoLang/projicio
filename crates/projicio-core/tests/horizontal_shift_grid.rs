#![cfg(feature = "registry")]

use projicio_core::horizontal_shift_grid::InterpolationCrs;
use projicio_core::operation_factory::ProjPipeline;
use projicio_core::{
    DatumTransformation, Ellipsoid, Error, GeodeticCoord, ProjErrorCode,
    grid_transformation_from_epsg_method, horizontal_shift_grid, transformation_from_epsg_method,
};

const NADCON: u32 = 9613;
const NTV1: u32 = 9614;
const NTV2: u32 = 9615;
const NADCON5_2D: u32 = 1074;
const GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN: u32 = 1087;
const LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE: u32 = 8656;
const LATITUDE_DIFFERENCE_FILE: u32 = 8657;
const LONGITUDE_DIFFERENCE_FILE: u32 = 8658;
const GEOCENTRIC_TRANSLATION_FILE: u32 = 8727;

const DEGREE_TOLERANCE: f64 = 1e-9;

fn grid_shift(
    method_code: u32,
    grid_files: &[(u32, &str)],
) -> Result<Box<dyn DatumTransformation + Send + Sync>, Error> {
    // hgridshift and gridshift read neither ellipsoid nor an interpolation CRS
    grid_transformation_from_epsg_method(
        method_code,
        grid_files,
        &Ellipsoid::GRS80,
        &Ellipsoid::GRS80,
        None,
    )
}

const FIXTURE_DIRECTORY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/horizontal_shift_grid"
);
const PROJ_TEST_FILE_DIRECTORY: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/proj-gie/tests");

fn data_path(file_name: &str) -> String {
    format!("{FIXTURE_DIRECTORY}/{file_name}")
}

fn rows(fixture: &str, kind: &str) -> Vec<Option<[f64; 4]>> {
    let text = std::fs::read_to_string(data_path(&format!("{fixture}.{kind}.txt"))).unwrap();
    // cct writes a point it cannot transform as a comment line, then the reason in parentheses
    text.lines()
        .filter(|line| !line.trim_start().starts_with('('))
        .map(|line| {
            if line.starts_with('#') {
                return None;
            }
            let numbers: Vec<f64> = line
                .split_whitespace()
                .map(|value| value.parse().unwrap())
                .collect();
            Some(<[f64; 4]>::try_from(numbers).unwrap())
        })
        .collect()
}

fn point(longitude_degrees: f64, latitude_degrees: f64) -> GeodeticCoord {
    GeodeticCoord {
        longitude: longitude_degrees.to_radians(),
        latitude: latitude_degrees.to_radians(),
        height: 0.0,
    }
}

fn assert_degrees(
    context: &str,
    got: GeodeticCoord,
    longitude: f64,
    latitude: f64,
    tolerance: f64,
) {
    let got_longitude = got.longitude.to_degrees();
    let got_latitude = got.latitude.to_degrees();
    let close =
        |got: f64, want: f64| (got - want).abs() < tolerance || (got.is_nan() && want.is_nan());
    assert!(
        close(got_longitude, longitude) && close(got_latitude, latitude),
        "{context}: got longitude {got_longitude} latitude {got_latitude}, want {longitude} {latitude}"
    );
}

fn assert_matches_cct(context: &str, got: Result<GeodeticCoord, Error>, cct: Option<[f64; 4]>) {
    // cct rows are latitude then longitude in degrees, and None where cct reports an error
    match cct {
        Some(cct) => assert_degrees(context, got.unwrap(), cct[1], cct[0], DEGREE_TOLERANCE),
        None => assert!(got.is_err(), "{context}: cct fails, got {got:?}"),
    }
}

enum CctInverse {
    Absent,
    OfForwardOutput,
    // for grids whose forward output includes NaN, which cct cannot read back
    OfInput,
}

struct CctCase<'a> {
    input: &'a str,
    fixture: &'a str,
    grid_file: &'a str,
    grid_directory: &'a str,
    method_code: u32,
    parameter_code: u32,
    inverse: CctInverse,
}

fn check_against_cct(case: CctCase) {
    horizontal_shift_grid::register_file(
        case.grid_file,
        format!("{}/{}", case.grid_directory, case.grid_file),
    )
    .unwrap();
    let transformation =
        grid_shift(case.method_code, &[(case.parameter_code, case.grid_file)]).unwrap();
    let input = rows(case.input, "input");
    let forward = rows(case.fixture, "cct_forward");
    assert!(!input.is_empty() && input.len() == forward.len());
    for (row, (given, cct)) in input.iter().zip(&forward).enumerate() {
        let given = given.unwrap();
        let got = transformation.forward(point(given[1], given[0]), None);
        assert_matches_cct(&format!("{} forward row {row}", case.fixture), got, *cct);
    }
    let inverse_input = match case.inverse {
        CctInverse::Absent => return,
        CctInverse::OfForwardOutput => forward,
        CctInverse::OfInput => input,
    };
    let inverse = rows(case.fixture, "cct_inverse");
    assert_eq!(inverse_input.len(), inverse.len());
    for (row, (given, cct)) in inverse_input.iter().zip(&inverse).enumerate() {
        let given = given.unwrap();
        let got = transformation.inverse(point(given[1], given[0]), None);
        assert_matches_cct(&format!("{} inverse row {row}", case.fixture), got, *cct);
    }
}

#[test]
fn ntv2_with_a_subgrid_matches_cct_both_ways() {
    // the point at latitude 46.5 longitude 2.5 sits on the subgrid edge, and cct inverts its shift through the parent grid
    check_against_cct(CctCase {
        input: "nonlinear_with_subgrid",
        fixture: "nonlinear_with_subgrid",
        grid_file: "nonlinear_with_subgrid.gsb",
        grid_directory: FIXTURE_DIRECTORY,
        method_code: NTV2,
        parameter_code: LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE,
        inverse: CctInverse::OfForwardOutput,
    });
}

#[test]
fn ntv1_matches_cct_both_ways() {
    check_against_cct(CctCase {
        input: "nonlinear_ntv1",
        fixture: "nonlinear_ntv1",
        grid_file: "nonlinear_ntv1.dat",
        grid_directory: FIXTURE_DIRECTORY,
        method_code: NTV1,
        parameter_code: LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE,
        inverse: CctInverse::OfForwardOutput,
    });
}

#[test]
fn big_endian_ntv2_matches_cct() {
    // the grid shifts every point past its own north edge, so cct has no inverse to compare
    check_against_cct(CctCase {
        input: "test_hgrid_big_endian",
        fixture: "test_hgrid_big_endian",
        grid_file: "test_hgrid_big_endian.gsb",
        grid_directory: PROJ_TEST_FILE_DIRECTORY,
        method_code: NTV2,
        parameter_code: LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE,
        inverse: CctInverse::Absent,
    });
}

#[test]
fn ctable2_matches_cct() {
    // the grid's shifts are velocities read as radians, which move every point off the grid
    check_against_cct(CctCase {
        input: "nkgrf03vel_realigned_xy_extract",
        fixture: "nkgrf03vel_realigned_xy_extract",
        grid_file: "nkgrf03vel_realigned_xy_extract.ct2",
        grid_directory: PROJ_TEST_FILE_DIRECTORY,
        method_code: NADCON,
        parameter_code: LATITUDE_DIFFERENCE_FILE,
        inverse: CctInverse::Absent,
    });
}

fn check_geotiff_hgridshift_against_cct(fixture: &str) {
    check_against_cct(CctCase {
        input: "geotiff_parent_area",
        fixture,
        grid_file: &format!("{fixture}.tif"),
        grid_directory: FIXTURE_DIRECTORY,
        method_code: NTV2,
        parameter_code: LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE,
        inverse: CctInverse::OfForwardOutput,
    });
}

#[test]
fn geotiff_ifds_without_grid_names_nest_by_extent_as_cct_does() {
    check_geotiff_hgridshift_against_cct("geotiff_unnamed_subgrid");
}

#[test]
fn geotiff_pixel_is_area_places_nodes_half_a_pixel_in_as_cct_does() {
    check_geotiff_hgridshift_against_cct("geotiff_pixel_is_area");
}

#[test]
fn geotiff_with_the_south_row_first_matches_cct() {
    check_geotiff_hgridshift_against_cct("geotiff_bottom_up");
}

#[test]
fn geotiff_integer_bands_with_gdal_scale_and_offset_match_cct() {
    check_geotiff_hgridshift_against_cct("geotiff_scale_offset");
}

#[test]
fn geotiff_west_positive_longitude_shifts_match_cct() {
    check_geotiff_hgridshift_against_cct("geotiff_west_positive");
}

#[test]
fn geotiff_shifts_in_degrees_and_radians_match_cct() {
    check_geotiff_hgridshift_against_cct("geotiff_degree");
    check_geotiff_hgridshift_against_cct("geotiff_radian");
}

#[test]
fn geotiff_reading_stops_at_the_first_ifd_proj_cannot_read() {
    // the second ifd holds 8 bit samples, and the named subgrid after it goes unread, as in cct
    check_geotiff_hgridshift_against_cct("geotiff_unreadable_second_ifd");

    let name = "geotiff_unreadable_first_ifd.tif";
    let error = horizontal_shift_grid::register_file(name, data_path(name))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(name)
            && error.contains("IFD 0")
            && error.contains("Unsupported combination"),
        "{error}"
    );
    assert!(!horizontal_shift_grid::is_registered(name));
}

#[test]
fn geotiff_reading_keeps_the_grids_before_an_ifd_geotiff_reader_refuses() {
    // the second ifd has no georeferencing, and cct logs "No GeoPixelScale tag" and shifts by the first grid alone
    check_geotiff_hgridshift_against_cct("geotiff_ungeoreferenced_second_ifd");
}

#[test]
fn hgridshift_geotiff_nan_shift_gives_nan_both_ways_as_cct_does() {
    check_against_cct(CctCase {
        input: "geotiff_nan_in_strips",
        fixture: "geotiff_nan_in_strips",
        grid_file: "geotiff_nan_in_strips.tif",
        grid_directory: FIXTURE_DIRECTORY,
        method_code: NTV2,
        parameter_code: LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE,
        inverse: CctInverse::OfInput,
    });
}

#[test]
fn gridshift_nodata_and_nan_nodes_in_strips_put_points_outside_as_cct_does() {
    check_against_cct(CctCase {
        input: "gridshift_nodata",
        fixture: "gridshift_nodata",
        grid_file: "gridshift_nodata.tif",
        grid_directory: FIXTURE_DIRECTORY,
        method_code: NADCON5_2D,
        parameter_code: LATITUDE_DIFFERENCE_FILE,
        inverse: CctInverse::OfInput,
    });
}

#[test]
fn gridshift_nan_node_in_a_256_tile_gives_nan_as_cct_does() {
    check_against_cct(CctCase {
        input: "gridshift_nan_in_256_tile",
        fixture: "gridshift_nan_in_256_tile",
        grid_file: "gridshift_nan_in_256_tile.tif",
        grid_directory: FIXTURE_DIRECTORY,
        method_code: NADCON5_2D,
        parameter_code: LATITUDE_DIFFERENCE_FILE,
        inverse: CctInverse::OfInput,
    });
}

#[test]
fn gridshift_mixing_grid_types_sticks_to_horizontal_offset_grids_as_cct_does() {
    // the third point lies in the GEOGRAPHIC_3D_OFFSET grid, and cct shifts it through the HORIZONTAL_OFFSET grid with no height offset
    let fixture = "gridshift_mixed_types";
    let grid_file = "gridshift_mixed_types.tif";
    horizontal_shift_grid::register_file(grid_file, data_path(grid_file)).unwrap();
    let input = rows(fixture, "input");
    for (kind, inverse) in [("cct_forward", false), ("cct_inverse", true)] {
        let transformation =
            grid_shift(NADCON5_2D, &[(LATITUDE_DIFFERENCE_FILE, grid_file)]).unwrap();
        let expected = rows(fixture, kind);
        assert_eq!(input.len(), expected.len());
        for (row, (given, cct)) in input.iter().zip(&expected).enumerate() {
            let given = given.unwrap();
            let start = GeodeticCoord {
                height: given[2],
                ..point(given[1], given[0])
            };
            let got = if inverse {
                transformation.inverse(start, None)
            } else {
                transformation.forward(start, None)
            };
            let context = format!("{fixture} {kind} row {row}");
            let Some(cct) = cct else {
                assert!(got.is_err(), "{context}: cct fails, got {got:?}");
                continue;
            };
            let got = got.unwrap();
            assert_degrees(&context, got, cct[1], cct[0], DEGREE_TOLERANCE);
            assert!(
                (got.height - cct[2]).abs() < 1e-9,
                "{context}: got height {}, want {}",
                got.height,
                cct[2]
            );
        }
    }
}

#[test]
fn gridshift_fails_each_point_in_a_grid_whose_offsets_it_cannot_read_as_cct_does() {
    let grid_file = "gridshift_degree_offsets.tif";
    horizontal_shift_grid::register_file(grid_file, data_path(grid_file)).unwrap();
    // printf '2 46 0\n10 10 0\n' | cct +proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=gridshift +grids=$PWD/gridshift_degree_offsets.tif +step +proj=unitconvert +xy_in=rad +xy_out=deg logs "gridshift: Only unit=arc-second currently handled" and fails both points as outside the grid
    let pipeline = ProjPipeline::new(&format!("+proj=gridshift +grids={grid_file}")).unwrap();
    for (longitude, latitude, reason) in [
        (2.0_f64, 46.0_f64, "Only unit=arc-second"),
        (10.0, 10.0, "outside grid"),
    ] {
        let point = [longitude.to_radians(), latitude.to_radians(), 0.0, 0.0];
        for result in [pipeline.forward(point), pipeline.inverse(point)] {
            match result {
                Err(Error::Proj {
                    code: ProjErrorCode::CoordTransfmOutsideGrid,
                    reason: message,
                }) => assert!(message.contains(reason), "{message}"),
                other => panic!("{longitude} {latitude}: {other:?}"),
            }
        }
    }
}

#[test]
fn xyzgridshift_fails_each_point_in_a_grid_whose_unit_it_cannot_read_as_cct_does() {
    let grid_file = "nkgrf03vel_realigned_extract.tif";
    horizontal_shift_grid::register_file(
        grid_file,
        format!("{PROJ_TEST_FILE_DIRECTORY}/{grid_file}"),
    )
    .unwrap();
    // printf '21.5 63 0\n' | cct +proj=pipeline +step +proj=cart +ellps=GRS80 +step +proj=xyzgridshift +grids=$PWD/nkgrf03vel_realigned_extract.tif +ellps=GRS80 +step +inv +proj=cart +ellps=GRS80 logs "xyzgridshift: Only unit=metre currently handled" and fails the point
    let pipeline = ProjPipeline::new(&format!(
        "+proj=pipeline +step +proj=cart +ellps=GRS80 +step +proj=xyzgridshift +grids={grid_file} +ellps=GRS80 +step +inv +proj=cart +ellps=GRS80"
    ))
    .unwrap();
    let point = [21.5_f64.to_radians(), 63.0_f64.to_radians(), 0.0, 0.0];
    let error = pipeline.forward(point).unwrap_err().to_string();
    assert!(error.contains("Only unit=metre"), "{error}");
}

fn proj_test_file_under(name: &str, file_name: &str) -> String {
    horizontal_shift_grid::register_file(name, format!("{PROJ_TEST_FILE_DIRECTORY}/{file_name}"))
        .unwrap();
    name.to_string()
}

fn assert_fails_without_error_code(result: Result<[f64; 4], Error>) {
    assert!(
        matches!(result, Err(Error::ProjectionError(_))),
        "{result:?}"
    );
}

fn assert_fails_outside_grid(result: Result<[f64; 4], Error>) {
    assert!(
        matches!(
            result,
            Err(Error::Proj {
                code: ProjErrorCode::CoordTransfmOutsideGrid,
                ..
            })
        ),
        "{result:?}"
    );
}

fn assert_close(got: [f64; 4], want: [f64; 4], tolerance: f64) {
    let close = got
        .iter()
        .zip(&want)
        .all(|(got, want)| got == want || (got - want).abs() < tolerance);
    assert!(close, "got {got:?}, want {want:?}");
}

#[test]
fn deformation_grids_outside_every_grid_shift_by_huge_val_as_cct_does() {
    let grids = proj_test_file_under(
        "huge_val_shift_nkgrf03vel_realigned_extract.tif",
        "nkgrf03vel_realigned_extract.tif",
    );
    let pipeline = |epoch: &str| {
        ProjPipeline::new(&format!(
            "+proj=deformation +grids={grids} +t_epoch={epoch} +ellps=GRS80"
        ))
        .unwrap()
    };
    let point = [6_378_137.0, 0.0, 0.0, 2000.0];
    // proj990.sh cct +proj=deformation +grids=tests/nkgrf03vel_realigned_extract.tif +ellps=GRS80 at 6378137 0 0 2000 prints -inf -inf -inf 2000 with +t_epoch=2010, -nan with +t_epoch=2000, and fails with (null) with +t_epoch=1990 and with -I +t_epoch=2010
    assert_eq!(
        pipeline("2010").forward(point).unwrap(),
        [
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            2000.0
        ]
    );
    let unshifted = pipeline("2000").forward(point).unwrap();
    assert!(
        unshifted[..3].iter().all(|value| value.is_nan()),
        "{unshifted:?}"
    );
    assert_fails_without_error_code(pipeline("1990").forward(point));
    assert_fails_without_error_code(pipeline("2010").inverse(point));
}

#[test]
fn deformation_xy_and_z_grids_fail_outside_every_grid_with_its_error_code_as_cct_does() {
    let horizontal = proj_test_file_under(
        "outside_nkgrf03vel_realigned_xy_extract.ct2",
        "nkgrf03vel_realigned_xy_extract.ct2",
    );
    let vertical = proj_test_file_under(
        "outside_nkgrf03vel_realigned_z_extract.gtx",
        "nkgrf03vel_realigned_z_extract.gtx",
    );
    // proj990.sh cct +proj=deformation +xy_grids=tests/nkgrf03vel_realigned_xy_extract.ct2 +z_grids=tests/nkgrf03vel_realigned_z_extract.gtx +t_epoch=2010 +ellps=GRS80 fails with "Coordinate to transform falls outside grid" at 6378137 0 0 2000, forward and with -I
    let pipeline = ProjPipeline::new(&format!(
        "+proj=deformation +xy_grids={horizontal} +z_grids={vertical} +t_epoch=2010 +ellps=GRS80"
    ))
    .unwrap();
    let point = [6_378_137.0, 0.0, 0.0, 2000.0];
    assert_fails_outside_grid(pipeline.forward(point));
    assert_fails_outside_grid(pipeline.inverse(point));
}

#[test]
fn xyzgridshift_fails_outside_every_grid_without_an_error_code_as_cct_does() {
    let grids = proj_test_file_under(
        "outside_xyzgridshift_nkgrf03vel_realigned_extract.tif",
        "nkgrf03vel_realigned_extract.tif",
    );
    // proj990.sh cct +proj=xyzgridshift +grids=tests/nkgrf03vel_realigned_extract.tif +ellps=GRS80 fails with (null) at 0 0 0 2000 and 6378137 0 0 2000, forward and with -I, with and without +grid_ref=output_crs
    for grid_reference in ["", "+grid_ref=output_crs"] {
        let pipeline = ProjPipeline::new(&format!(
            "+proj=xyzgridshift +grids={grids} +ellps=GRS80 {grid_reference}"
        ))
        .unwrap();
        for point in [[0.0, 0.0, 0.0, 2000.0], [6_378_137.0, 0.0, 0.0, 2000.0]] {
            assert_fails_without_error_code(pipeline.forward(point));
            assert_fails_without_error_code(pipeline.inverse(point));
        }
    }
}

#[test]
fn optional_deformation_grid_of_the_wrong_format_is_left_out_as_cct_does() {
    let ntv1 = proj_test_file_under("optional_deformation_ntv1_can.dat", "ntv1_can.dat");
    let velocities = proj_test_file_under(
        "optional_list_nkgrf03vel_realigned_extract.tif",
        "nkgrf03vel_realigned_extract.tif",
    );
    let inside = [
        2_701_317.566_857_673_7,
        1_064_077.287_547_616_5,
        5_659_978.124_154_041_5,
        2000.0,
    ];
    // proj990.sh cct -d 10 +proj=deformation +grids=@tests/ntv1_can.dat,tests/nkgrf03vel_realigned_extract.tif +t_epoch=2010 +ellps=GRS80 prints 2701317.5268277046 1064077.2691371725 5659978.0532027595 2000 at 2701317.5668576737 1064077.2875476165 5659978.1241540415 2000
    let deformation = ProjPipeline::new(&format!(
        "+proj=deformation +grids=@{ntv1},{velocities} +t_epoch=2010 +ellps=GRS80"
    ))
    .unwrap();
    assert_close(
        deformation.forward(inside).unwrap(),
        [
            2_701_317.526_827_704_6,
            1_064_077.269_137_172_5,
            5_659_978.053_202_759_5,
            2000.0,
        ],
        1e-6,
    );
    // proj990.sh cct +proj=deformation +grids=@tests/ntv1_can.dat +t_epoch=2010 +ellps=GRS80 fails with "Coordinate to transform falls outside grid" at the same point
    let without_grids = ProjPipeline::new(&format!(
        "+proj=deformation +grids=@{ntv1} +t_epoch=2010 +ellps=GRS80"
    ))
    .unwrap();
    assert_fails_outside_grid(without_grids.forward(inside));
}

#[test]
fn optional_horizontal_and_vertical_grids_of_the_wrong_format_are_left_out_as_cct_does() {
    let ntv1 = proj_test_file_under("optional_shift_ntv1_can.dat", "ntv1_can.dat");
    let gtx = proj_test_file_under(
        "optional_egm96_15_downsampled.gtx",
        "egm96_15_downsampled.gtx",
    );
    let point = [(-80.0_f64).to_radians(), 50.0_f64.to_radians(), 0.0, 0.0];
    // proj990.sh cct -d 10 +proj=hgridshift +grids=@tests/egm96_15_downsampled.gtx,tests/ntv1_can.dat prints -79.9997612250 50.0000858528 0 at -80 50 0
    let horizontal = ProjPipeline::new(&format!("+proj=hgridshift +grids=@{gtx},{ntv1}")).unwrap();
    let [longitude, latitude, height, _] = horizontal.forward(point).unwrap();
    assert_close(
        [longitude.to_degrees(), latitude.to_degrees(), height, 0.0],
        [-79.999_761_225_0, 50.000_085_852_8, 0.0, 0.0],
        1e-9,
    );
    // proj990.sh cct -d 10 +proj=vgridshift +grids=@tests/ntv1_can.dat,tests/egm96_15_downsampled.gtx prints -80 50 39.9350150435 at -80 50 0
    let vertical = ProjPipeline::new(&format!("+proj=vgridshift +grids=@{ntv1},{gtx}")).unwrap();
    assert_close(
        vertical.forward(point).unwrap(),
        [point[0], point[1], 39.935_015_043_5, 0.0],
        1e-9,
    );
}

const ARC_SECONDS_PER_DEGREE: f64 = 3600.0;

struct GeneratedGrid {
    south: f64,
    west: f64,
    step: f64,
    columns: usize,
    rows: usize,
}

const GENERATED: GeneratedGrid = GeneratedGrid {
    south: 50.0,
    west: 10.0,
    step: 1.0,
    columns: 3,
    rows: 2,
};

fn generated_shift(column: usize, row: usize) -> (f64, f64) {
    (
        1.0 + column as f64 + 10.0 * row as f64,
        2.0 * (column as f64 + 1.0) + 0.5 * row as f64,
    )
}

fn ntv2_record(out: &mut Vec<u8>, label: &str, value: [u8; 8]) {
    out.extend_from_slice(format!("{label:<8}").as_bytes());
    out.extend_from_slice(&value);
}

fn ntv2_text(text: &str) -> [u8; 8] {
    let mut value = [b' '; 8];
    value[..text.len()].copy_from_slice(text.as_bytes());
    value
}

fn ntv2_integer(number: i32) -> [u8; 8] {
    let mut value = [0; 8];
    value[..4].copy_from_slice(&number.to_le_bytes());
    value
}

fn ntv2_overview(out: &mut Vec<u8>, subfile_count: i32) {
    ntv2_record(out, "NUM_OREC", ntv2_integer(11));
    ntv2_record(out, "NUM_SREC", ntv2_integer(11));
    ntv2_record(out, "NUM_FILE", ntv2_integer(subfile_count));
    ntv2_record(out, "GS_TYPE", ntv2_text("SECONDS"));
    ntv2_record(out, "VERSION", ntv2_text("NTv2.0"));
    for label in ["SYSTEM_F", "SYSTEM_T"] {
        ntv2_record(out, label, ntv2_text("TEST"));
    }
    for label in ["MAJOR_F", "MINOR_F", "MAJOR_T", "MINOR_T"] {
        ntv2_record(out, label, 6_378_137.0_f64.to_le_bytes());
    }
}

fn ntv2_subfile(
    out: &mut Vec<u8>,
    name: &str,
    parent: &str,
    grid: &GeneratedGrid,
    shift: impl Fn(usize, usize) -> (f64, f64),
) {
    let north = grid.south + grid.step * (grid.rows - 1) as f64;
    let east = grid.west + grid.step * (grid.columns - 1) as f64;
    ntv2_record(out, "SUB_NAME", ntv2_text(name));
    ntv2_record(out, "PARENT", ntv2_text(parent));
    ntv2_record(out, "CREATED", ntv2_text("20261127"));
    ntv2_record(out, "UPDATED", ntv2_text("20261127"));
    // ntv2 counts longitude positive west
    let arc_seconds = |degrees: f64| (degrees * ARC_SECONDS_PER_DEGREE).to_le_bytes();
    ntv2_record(out, "S_LAT", arc_seconds(grid.south));
    ntv2_record(out, "N_LAT", arc_seconds(north));
    ntv2_record(out, "E_LONG", arc_seconds(-east));
    ntv2_record(out, "W_LONG", arc_seconds(-grid.west));
    ntv2_record(out, "LAT_INC", arc_seconds(grid.step));
    ntv2_record(out, "LONG_INC", arc_seconds(grid.step));
    ntv2_record(
        out,
        "GS_COUNT",
        ntv2_integer((grid.columns * grid.rows) as i32),
    );
    for row in 0..grid.rows {
        // ntv2 stores each row east to west
        for column in (0..grid.columns).rev() {
            let (north_shift, east_shift) = shift(column, row);
            for value in [north_shift as f32, -east_shift as f32, 0.0, 0.0] {
                out.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
}

fn ntv2_with_shifts(grid: &GeneratedGrid, shift: impl Fn(usize, usize) -> (f64, f64)) -> Vec<u8> {
    let mut out = Vec::new();
    ntv2_overview(&mut out, 1);
    ntv2_subfile(&mut out, "ONLY", "NONE", grid, shift);
    out
}

fn generated_ntv2() -> Vec<u8> {
    ntv2_with_shifts(&GENERATED, generated_shift)
}

fn registered_transformation(
    name: &str,
    bytes: &[u8],
) -> Box<dyn DatumTransformation + Send + Sync> {
    horizontal_shift_grid::register_bytes(name, bytes).unwrap();
    grid_shift(NTV2, &[(LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE, name)]).unwrap()
}

#[test]
fn generated_ntv2_registers_and_shifts_by_its_node_values() {
    let name = "projicio-test-generated.gsb";
    assert!(!horizontal_shift_grid::is_available(name));
    let transformation = registered_transformation(name, &generated_ntv2());
    assert!(horizontal_shift_grid::is_registered(name));
    assert!(horizontal_shift_grid::registered().contains(&name.to_string()));
    assert!(horizontal_shift_grid::is_available(name));
    assert_eq!(horizontal_shift_grid::accepted_names(name), [name]);

    // f32 shifts of a few arc-seconds keep well inside 1e-10 degrees
    let tolerance = 1e-10;
    let (north_shift, east_shift) = generated_shift(1, 0);
    let node = transformation.forward(point(11.0, 50.0), None).unwrap();
    assert_degrees(
        "node",
        node,
        11.0 + east_shift / ARC_SECONDS_PER_DEGREE,
        50.0 + north_shift / ARC_SECONDS_PER_DEGREE,
        tolerance,
    );

    let corners =
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(column, row)| generated_shift(column, row));
    let mean = |shift: fn(&(f64, f64)) -> f64| corners.iter().map(shift).sum::<f64>() / 4.0;
    let centre = transformation.forward(point(10.5, 50.5), None).unwrap();
    assert_degrees(
        "cell centre",
        centre,
        10.5 + mean(|shift| shift.1) / ARC_SECONDS_PER_DEGREE,
        50.5 + mean(|shift| shift.0) / ARC_SECONDS_PER_DEGREE,
        tolerance,
    );

    let back = transformation.inverse(centre, None).unwrap();
    assert_degrees(
        "inverse of the cell centre",
        back,
        10.5,
        50.5,
        DEGREE_TOLERANCE,
    );
    assert_eq!(back.height, 0.0);
}

#[test]
fn point_outside_the_grid_raises_naming_it() {
    let name = "projicio-test-outside.gsb";
    let transformation = registered_transformation(name, &generated_ntv2());
    for result in [
        transformation.forward(point(20.0, 50.5), None),
        transformation.inverse(point(10.5, 40.0), None),
    ] {
        let error = result.unwrap_err().to_string();
        assert!(error.contains(name) && error.contains("outside"), "{error}");
    }
}

#[test]
fn missing_grid_raises_naming_every_name_that_satisfies_it() {
    let error = grid_shift(
        NTV2,
        &[(LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE, "NTv2_0.gsb")],
    )
    .err()
    .unwrap()
    .to_string();
    for name in ["ca_nrc_ntv2_0.tif", "ntv2_0.gsb", "NTv2_0.gsb"] {
        assert!(error.contains(name), "{error}");
    }
    assert_eq!(
        horizontal_shift_grid::accepted_names("NTv2_0.gsb"),
        ["ca_nrc_ntv2_0.tif", "ntv2_0.gsb", "NTv2_0.gsb"]
    );
    assert!(!horizontal_shift_grid::is_available("NTv2_0.gsb"));
}

#[test]
fn epsg_name_of_a_file_marked_inverse_direction_runs_backwards_and_proj_names_run_forward() {
    // proj.db marks ntf_r93.gsb as applying EPSG's rgf93_ntf.gsb operation in reverse
    let reversed_name = "ntf_r93.gsb";
    let plain_name = "projicio-test-plain-direction.gsb";
    horizontal_shift_grid::register_bytes(reversed_name, &generated_ntv2()).unwrap();
    let plain = registered_transformation(plain_name, &generated_ntv2());
    assert!(horizontal_shift_grid::is_available("rgf93_ntf.gsb"));
    let reversed = grid_shift(
        NTV2,
        &[(LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE, "rgf93_ntf.gsb")],
    )
    .unwrap();

    let start = point(10.7, 50.3);
    let reversed_forward = reversed.forward(start, None).unwrap();
    let plain_inverse = plain.inverse(start, None).unwrap();
    assert_eq!(reversed_forward, plain_inverse);
    assert_ne!(reversed_forward, plain.forward(start, None).unwrap());
    assert_eq!(
        reversed.inverse(start, None).unwrap(),
        plain.forward(start, None).unwrap()
    );

    for proj_name in [reversed_name, "fr_ign_ntf_r93.tif"] {
        let direct =
            grid_shift(NTV2, &[(LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE, proj_name)]).unwrap();
        assert_eq!(
            direct.forward(start, None).unwrap(),
            plain.forward(start, None).unwrap(),
            "{proj_name}"
        );
    }
}

#[test]
fn bad_bytes_raise_at_registration_naming_the_grid() {
    let garbage_name = "projicio-test-garbage.gsb";
    let error = horizontal_shift_grid::register_bytes(garbage_name, &[7; 400])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(garbage_name) && error.contains("not an NTv1, NTv2 or CTable2"),
        "{error}"
    );
    assert!(!horizontal_shift_grid::is_registered(garbage_name));

    let truncated_name = "projicio-test-truncated.gsb";
    let bytes = generated_ntv2();
    let error = horizontal_shift_grid::register_bytes(truncated_name, &bytes[..bytes.len() - 20])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(truncated_name) && error.contains("file ends"),
        "{error}"
    );

    let tiff_name = "projicio-test.tif";
    let mut tiff = b"II*\0".to_vec();
    tiff.resize(400, 0);
    let error = horizontal_shift_grid::register_bytes(tiff_name, &tiff)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(tiff_name) && error.contains("GeoTIFF"),
        "{error}"
    );
}

#[test]
fn ntv2_without_a_usable_subfile_raises_at_registration_naming_the_grid() {
    let mut empty = Vec::new();
    ntv2_overview(&mut empty, 0);

    let empty_name = "projicio-test-no-subfiles.gsb";
    let error = horizontal_shift_grid::register_bytes(empty_name, &empty)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(empty_name) && error.contains("no subfiles"),
        "{error}"
    );

    let short_name = "projicio-test-short-overview.gsb";
    let error = horizontal_shift_grid::register_bytes(short_name, &empty[..64])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(short_name) && error.contains("overview header"),
        "{error}"
    );

    let mut single_column = generated_ntv2();
    // ntv2 subfile records follow the 176 byte overview, 16 bytes each with the value 8 bytes in
    let value_offset = |record: usize| 176 + 16 * record + 8;
    let longitude_step = 5.0 * ARC_SECONDS_PER_DEGREE;
    single_column[value_offset(9)..value_offset(9) + 8]
        .copy_from_slice(&longitude_step.to_le_bytes());
    let node_count = (GENERATED.rows as i32).to_le_bytes();
    single_column[value_offset(10)..value_offset(10) + 4].copy_from_slice(&node_count);
    let single_column_name = "projicio-test-single-column.gsb";
    let error = horizontal_shift_grid::register_bytes(single_column_name, &single_column)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(single_column_name) && error.contains("no cell"),
        "{error}"
    );
    for name in [empty_name, short_name, single_column_name] {
        assert!(!horizontal_shift_grid::is_registered(name));
    }
}

#[test]
fn inverse_through_a_huge_shift_raises_outside_the_grid() {
    let name = "projicio-test-huge-shift.gsb";
    let bytes = ntv2_with_shifts(&GENERATED, |column, row| {
        (generated_shift(column, row).0, -3.0e38)
    });
    let transformation = registered_transformation(name, &bytes);
    let error = transformation
        .inverse(point(10.5, 50.5), None)
        .unwrap_err()
        .to_string();
    assert!(error.contains(name) && error.contains("outside"), "{error}");
}

#[test]
fn infinite_forward_result_raises_outside_the_grid() {
    let name = "projicio-test-infinite-shift.gsb";
    let bytes = ntv2_with_shifts(&GENERATED, |column, row| {
        (generated_shift(column, row).0, f64::INFINITY)
    });
    let transformation = registered_transformation(name, &bytes);
    let error = transformation
        .forward(point(10.5, 50.5), None)
        .unwrap_err()
        .to_string();
    assert!(error.contains(name) && error.contains("outside"), "{error}");
}

const FULL_WORLD: GeneratedGrid = GeneratedGrid {
    south: -90.0,
    west: -180.0,
    step: 90.0,
    columns: 5,
    rows: 3,
};

#[test]
fn infinite_longitude_raises_on_a_full_world_grid() {
    let name = "projicio-test-full-world.gsb";
    let transformation =
        registered_transformation(name, &ntv2_with_shifts(&FULL_WORLD, generated_shift));
    assert!(transformation.forward(point(30.0, 10.0), None).is_ok());

    let infinite = point(f64::INFINITY, 10.0);
    let error = transformation
        .inverse(infinite, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("not finite"), "{error}");
    let error = transformation
        .forward(infinite, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("out of range"), "{error}");
}

#[test]
fn deeply_nested_subgrids_resolve_to_the_deepest_and_drop() {
    const DEPTH: usize = 100_000;
    let deepest_shift = (5.0, 7.0);
    let mut bytes = Vec::new();
    ntv2_overview(&mut bytes, DEPTH as i32);
    for level in 0..DEPTH {
        let parent = match level {
            0 => "NONE".to_string(),
            _ => format!("S{}", level - 1),
        };
        let shift = if level == DEPTH - 1 {
            deepest_shift
        } else {
            (0.0, 0.0)
        };
        ntv2_subfile(
            &mut bytes,
            &format!("S{level}"),
            &parent,
            &GENERATED,
            |_, _| shift,
        );
    }
    let name = "projicio-test-deep-subgrids.gsb";
    let transformation = registered_transformation(name, &bytes);
    let shifted = transformation.forward(point(10.5, 50.5), None).unwrap();
    assert_degrees(
        "deepest subgrid",
        shifted,
        10.5 + deepest_shift.1 / ARC_SECONDS_PER_DEGREE,
        50.5 + deepest_shift.0 / ARC_SECONDS_PER_DEGREE,
        DEGREE_TOLERANCE,
    );

    let error = horizontal_shift_grid::register_bytes(name, &bytes)
        .unwrap_err()
        .to_string();
    assert!(error.contains("already registered"), "{error}");
}

#[test]
fn a_name_registers_once() {
    let name = "projicio-test-twice.gsb";
    horizontal_shift_grid::register_bytes(name, &generated_ntv2()).unwrap();
    let error = horizontal_shift_grid::register_bytes(name, &generated_ntv2())
        .unwrap_err()
        .to_string();
    assert!(error.contains("already registered"), "{error}");

    let error = horizontal_shift_grid::register_bytes("  ", &generated_ntv2())
        .unwrap_err()
        .to_string();
    assert!(error.contains("empty"), "{error}");
}

#[test]
fn missing_file_raises_naming_its_path() {
    let error =
        horizontal_shift_grid::register_file("projicio-test-missing.gsb", "/nonexistent/grid.gsb")
            .unwrap_err()
            .to_string();
    assert!(error.contains("/nonexistent/grid.gsb"), "{error}");
}

#[test]
fn non_grid_methods_and_missing_parameters_raise_naming_the_method() {
    type GridFiles = &'static [(u32, &'static str)];
    let cases: [(u32, GridFiles, &str); 2] = [
        (9603, &[], "not a horizontal grid method"),
        (
            NADCON,
            &[(LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE, "conus.las")],
            "8657",
        ),
    ];
    for (method_code, grid_files, reason) in cases {
        let error = grid_shift(method_code, grid_files)
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains(&method_code.to_string()) && error.contains(reason),
            "{error}"
        );
    }
}

#[test]
fn methods_with_a_missing_grid_raise_naming_every_name_that_satisfies_it() {
    const NADCON5_GRID_FILES: [(u32, &str); 2] = [
        (
            LATITUDE_DIFFERENCE_FILE,
            "nadcon5.nad27.nad83_1986.conus.lat.trn.20160901.b",
        ),
        (
            LONGITUDE_DIFFERENCE_FILE,
            "nadcon5.nad27.nad83_1986.conus.lon.trn.20160901.b",
        ),
    ];
    type GridFiles = &'static [(u32, &'static str)];
    let cases: [(u32, GridFiles, [&str; 2]); 2] = [
        (
            NADCON5_2D,
            &NADCON5_GRID_FILES,
            [
                "us_noaa_nadcon5_nad27_nad83_1986_conus.tif",
                "nadcon5.nad27.nad83_1986.conus.lat.trn.20160901.b",
            ],
        ),
        (
            GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN,
            &[(GEOCENTRIC_TRANSLATION_FILE, "gr3df97a.txt")],
            ["fr_ign_gr3df97a.tif", "gr3df97a.txt"],
        ),
    ];
    for (method_code, grid_files, names) in cases {
        let error = grid_transformation_from_epsg_method(
            method_code,
            grid_files,
            &CLARKE_1880_IGN,
            &Ellipsoid::GRS80,
            Some(InterpolationCrs::Target),
        )
        .err()
        .unwrap()
        .to_string();
        for name in names {
            assert!(error.contains(name), "{error}");
        }
    }
}

// EPSG:7011 Clarke 1880 (IGN), as PROJ's clrk80ign
const CLARKE_1880_IGN: Ellipsoid = Ellipsoid::new(6_378_249.2, 1.0 / 293.466_021_293_626_9);

const TIFF_ASCII: u16 = 2;
const TIFF_SHORT: u16 = 3;
const TIFF_LONG: u16 = 4;
const TIFF_DOUBLE: u16 = 12;

struct TiffGrid {
    grid: GeneratedGrid,
    // one Vec per band, row 0 at the south edge
    bands: Vec<Vec<f32>>,
    gdal_metadata: String,
}

fn tiff_grid(
    grid: GeneratedGrid,
    band_values: &[fn(usize, usize) -> f64],
    metadata_items: &[(&str, Option<usize>, &str)],
) -> TiffGrid {
    let bands = band_values
        .iter()
        .map(|value| {
            (0..grid.rows)
                .flat_map(|row| (0..grid.columns).map(move |column| value(column, row) as f32))
                .collect()
        })
        .collect();
    let items: String = metadata_items
        .iter()
        .map(|(name, band, value)| match band {
            Some(band) => format!(r#"<Item name="{name}" sample="{band}">{value}</Item>"#),
            None => format!(r#"<Item name="{name}">{value}</Item>"#),
        })
        .collect();
    TiffGrid {
        grid,
        bands,
        gdal_metadata: format!("<GDALMetadata>{items}</GDALMetadata>"),
    }
}

fn little_endian<const N: usize, T>(values: &[T], bytes: impl Fn(&T) -> [u8; N]) -> Vec<u8> {
    values.iter().flat_map(bytes).collect()
}

fn shorts(values: &[u16]) -> Vec<u8> {
    little_endian(values, |value| value.to_le_bytes())
}

fn longs(values: &[u32]) -> Vec<u8> {
    little_endian(values, |value| value.to_le_bytes())
}

fn doubles(values: &[f64]) -> Vec<u8> {
    little_endian(values, |value| value.to_le_bytes())
}

// geotiff keys: version 1.1.0, ModelTypeGeographic, RasterPixelIsPoint
const GEO_KEYS: [u16; 12] = [1, 1, 0, 2, 1024, 0, 1, 2, 1025, 0, 1, 2];

// tag, tiff type, value count and the values' bytes
type TiffEntry = (u16, u16, u32, Vec<u8>);

// classic little-endian tiff: byte order, version 42, then the offset of the first ifd
const TIFF_HEADER: &[u8] = b"II\x2a\x00\x00\x00\x00\x00";

fn append_ifd(out: &mut Vec<u8>, next_ifd_pointer: usize, entries: Vec<TiffEntry>) -> usize {
    // tiff keeps a value of four bytes or fewer in its ifd entry and the offset of a longer one
    let mut fields = Vec::new();
    for (tag, kind, count, bytes) in entries {
        let mut field = [0; 4];
        if bytes.len() <= 4 {
            field[..bytes.len()].copy_from_slice(&bytes);
        } else {
            field = (out.len() as u32).to_le_bytes();
            out.extend(bytes);
        }
        fields.push((tag, kind, count, field));
    }
    // tiff starts an ifd on a word boundary
    if out.len() % 2 == 1 {
        out.push(0);
    }
    let ifd_offset = out.len() as u32;
    out[next_ifd_pointer..next_ifd_pointer + 4].copy_from_slice(&ifd_offset.to_le_bytes());
    out.extend((fields.len() as u16).to_le_bytes());
    for (tag, kind, count, field) in fields {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(field);
    }
    let following_ifd_pointer = out.len();
    out.extend([0; 4]);
    following_ifd_pointer
}

fn geotiff(grids: &[TiffGrid]) -> Vec<u8> {
    let mut out = TIFF_HEADER.to_vec();
    let mut next_ifd_pointer = 4;
    for TiffGrid {
        grid,
        bands,
        gdal_metadata,
    } in grids
    {
        let band_count = bands.len() as u16;
        let strip_offset = out.len() as u32;
        // tiff stores the north row first, the bands of each pixel together
        for row in (0..grid.rows).rev() {
            for column in 0..grid.columns {
                for band in bands {
                    out.extend(band[row * grid.columns + column].to_le_bytes());
                }
            }
        }
        let strip_bytes = out.len() as u32 - strip_offset;
        let north = grid.south + grid.step * (grid.rows - 1) as f64;
        let mut metadata = gdal_metadata.as_bytes().to_vec();
        metadata.push(0);
        let entries = vec![
            (256, TIFF_LONG, 1, longs(&[grid.columns as u32])),
            (257, TIFF_LONG, 1, longs(&[grid.rows as u32])),
            (
                258,
                TIFF_SHORT,
                band_count.into(),
                shorts(&vec![32; band_count.into()]),
            ),
            (259, TIFF_SHORT, 1, shorts(&[1])),
            (262, TIFF_SHORT, 1, shorts(&[1])),
            (273, TIFF_LONG, 1, longs(&[strip_offset])),
            (277, TIFF_SHORT, 1, shorts(&[band_count])),
            (278, TIFF_LONG, 1, longs(&[grid.rows as u32])),
            (279, TIFF_LONG, 1, longs(&[strip_bytes])),
            (284, TIFF_SHORT, 1, shorts(&[1])),
            (
                339,
                TIFF_SHORT,
                band_count.into(),
                shorts(&vec![3; band_count.into()]),
            ),
            (33550, TIFF_DOUBLE, 3, doubles(&[grid.step, grid.step, 0.0])),
            (
                33922,
                TIFF_DOUBLE,
                6,
                doubles(&[0.0, 0.0, 0.0, grid.west, north, 0.0]),
            ),
            (34735, TIFF_SHORT, GEO_KEYS.len() as u32, shorts(&GEO_KEYS)),
            (42112, TIFF_ASCII, metadata.len() as u32, metadata),
        ];
        next_ifd_pointer = append_ifd(&mut out, next_ifd_pointer, entries);
    }
    out
}

fn horizontal_offset_items<'a>(
    interpolation_method: &'a str,
    grid_name: &'a str,
    parent_grid_name: &'a str,
) -> Vec<(&'a str, Option<usize>, &'a str)> {
    vec![
        ("TYPE", None, "HORIZONTAL_OFFSET"),
        ("interpolation_method", None, interpolation_method),
        ("grid_name", None, grid_name),
        ("parent_grid_name", None, parent_grid_name),
        ("DESCRIPTION", Some(0), "latitude_offset"),
        ("UNITTYPE", Some(0), "arc-second"),
        ("DESCRIPTION", Some(1), "longitude_offset"),
        ("UNITTYPE", Some(1), "arc-second"),
        ("positive_value", Some(1), "east"),
    ]
}

const SUBGRID: GeneratedGrid = GeneratedGrid {
    south: 50.25,
    west: 10.25,
    step: 0.25,
    columns: 3,
    rows: 3,
};
const SUBGRID_SHIFT: (f64, f64) = (5.0, 7.0);

fn geotiff_with_a_subgrid() -> Vec<u8> {
    let parent = tiff_grid(
        GENERATED,
        &[
            |column, row| generated_shift(column, row).0,
            |column, row| generated_shift(column, row).1,
        ],
        &horizontal_offset_items("bilinear", "PARENT", ""),
    );
    let child = tiff_grid(
        SUBGRID,
        &[|_, _| SUBGRID_SHIFT.0, |_, _| SUBGRID_SHIFT.1],
        &horizontal_offset_items("bilinear", "CHILD", "PARENT"),
    );
    geotiff(&[parent, child])
}

#[test]
fn geotiff_grid_with_a_subgrid_shifts_by_the_subgrid_inside_it() {
    let name = "projicio-test-subgrid.tif";
    horizontal_shift_grid::register_bytes(name, &geotiff_with_a_subgrid()).unwrap();
    let transformation =
        grid_shift(NTV2, &[(LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE, name)]).unwrap();

    // f32 shifts of a few arc-seconds keep well inside 1e-10 degrees
    let tolerance = 1e-10;
    for (column, row) in [(1, 0), (2, 1), (0, 1)] {
        let (north_shift, east_shift) = generated_shift(column, row);
        let longitude = GENERATED.west + column as f64;
        let latitude = GENERATED.south + row as f64;
        let node = transformation
            .forward(point(longitude, latitude), None)
            .unwrap();
        assert_degrees(
            &format!("parent node {column} {row}"),
            node,
            longitude + east_shift / ARC_SECONDS_PER_DEGREE,
            latitude + north_shift / ARC_SECONDS_PER_DEGREE,
            tolerance,
        );
    }

    let inside_subgrid = transformation.forward(point(10.5, 50.5), None).unwrap();
    assert_degrees(
        "inside the subgrid",
        inside_subgrid,
        10.5 + SUBGRID_SHIFT.1 / ARC_SECONDS_PER_DEGREE,
        50.5 + SUBGRID_SHIFT.0 / ARC_SECONDS_PER_DEGREE,
        tolerance,
    );
    let back = transformation.inverse(inside_subgrid, None).unwrap();
    assert_degrees(
        "inverse inside the subgrid",
        back,
        10.5,
        50.5,
        DEGREE_TOLERANCE,
    );
}

#[test]
fn biquadratic_geotiff_grid_follows_a_quadratic_field_and_inverts_without_iterating() {
    const QUADRATIC: GeneratedGrid = GeneratedGrid {
        south: 50.0,
        west: 10.0,
        step: 1.0,
        columns: 4,
        rows: 3,
    };
    let name = "projicio-test-biquadratic.tif";
    let grid = tiff_grid(
        QUADRATIC,
        &[|_, _| 0.0, |column, _| (column * column) as f64],
        &horizontal_offset_items("biquadratic", "QUADRATIC", ""),
    );
    horizontal_shift_grid::register_bytes(name, &geotiff(&[grid])).unwrap();
    let transformation = grid_shift(
        NADCON5_2D,
        &[
            (LATITUDE_DIFFERENCE_FILE, name),
            (LONGITUDE_DIFFERENCE_FILE, name),
        ],
    )
    .unwrap();

    // the field is the square of the column position in arc-seconds, which biquadratic interpolation reproduces
    let column_position = |longitude: f64| (longitude - QUADRATIC.west) / QUADRATIC.step;
    let tolerance = 1e-11;
    let forward = transformation.forward(point(11.5, 50.5), None).unwrap();
    let shifted_longitude = 11.5 + column_position(11.5).powi(2) / ARC_SECONDS_PER_DEGREE;
    assert_degrees("forward", forward, shifted_longitude, 50.5, tolerance);

    // gridshift.cpp subtracts the shift at the shifted point once, as NOAA's NCAT does
    let inverse = transformation.inverse(forward, None).unwrap();
    let once_back =
        shifted_longitude - column_position(shifted_longitude).powi(2) / ARC_SECONDS_PER_DEGREE;
    assert_degrees("inverse", inverse, once_back, 50.5, tolerance);
}

#[test]
fn constant_translation_geotiff_grid_matches_geocentric_translations() {
    const TRANSLATION: [f64; 3] = [-168.0, -60.0, 320.0];
    const FRANCE: GeneratedGrid = GeneratedGrid {
        south: 40.0,
        west: 0.0,
        step: 1.0,
        columns: 4,
        rows: 4,
    };
    let name = "projicio-test-translation.tif";
    let grid = tiff_grid(
        FRANCE,
        &[
            |_, _| TRANSLATION[0],
            |_, _| TRANSLATION[1],
            |_, _| TRANSLATION[2],
        ],
        &[
            ("TYPE", None, "GEOCENTRIC_TRANSLATION"),
            ("DESCRIPTION", Some(0), "x_translation"),
            ("UNITTYPE", Some(0), "metre"),
            ("DESCRIPTION", Some(1), "y_translation"),
            ("UNITTYPE", Some(1), "metre"),
            ("DESCRIPTION", Some(2), "z_translation"),
            ("UNITTYPE", Some(2), "metre"),
        ],
    );
    horizontal_shift_grid::register_bytes(name, &geotiff(&[grid])).unwrap();
    let geocentric_translations = transformation_from_epsg_method(
        9603,
        &[
            (8605, TRANSLATION[0]),
            (8606, TRANSLATION[1]),
            (8607, TRANSLATION[2]),
        ],
        &CLARKE_1880_IGN,
        &Ellipsoid::GRS80,
    )
    .unwrap();
    let start = point(2.0, 41.5);
    let expected_forward = geocentric_translations.forward(start, None).unwrap();
    let expected_inverse = geocentric_translations.inverse(start, None).unwrap();
    let tolerance = 1e-12;
    for interpolation_crs in [InterpolationCrs::Source, InterpolationCrs::Target] {
        let transformation = grid_transformation_from_epsg_method(
            GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN,
            &[(GEOCENTRIC_TRANSLATION_FILE, name)],
            &CLARKE_1880_IGN,
            &Ellipsoid::GRS80,
            Some(interpolation_crs),
        )
        .unwrap();
        let context = format!("{interpolation_crs:?}");
        let forward = transformation.forward(start, None).unwrap();
        assert_degrees(
            &format!("{context} forward"),
            forward,
            expected_forward.longitude.to_degrees(),
            expected_forward.latitude.to_degrees(),
            tolerance,
        );
        assert_eq!(forward.height, start.height);
        let inverse = transformation.inverse(start, None).unwrap();
        assert_degrees(
            &format!("{context} inverse"),
            inverse,
            expected_inverse.longitude.to_degrees(),
            expected_inverse.latitude.to_degrees(),
            tolerance,
        );
    }

    let outside = grid_transformation_from_epsg_method(
        GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN,
        &[(GEOCENTRIC_TRANSLATION_FILE, name)],
        &CLARKE_1880_IGN,
        &Ellipsoid::GRS80,
        Some(InterpolationCrs::Target),
    )
    .unwrap()
    .forward(point(20.0, 41.5), None)
    .unwrap_err()
    .to_string();
    assert!(
        outside.contains(name) && outside.contains("outside"),
        "{outside}"
    );

    let error = grid_transformation_from_epsg_method(
        GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN,
        &[(GEOCENTRIC_TRANSLATION_FILE, name)],
        &CLARKE_1880_IGN,
        &Ellipsoid::GRS80,
        None,
    )
    .err()
    .unwrap()
    .to_string();
    assert!(error.contains("interpolation CRS"), "{error}");
}

#[test]
fn varying_geocentric_translation_grid_reads_the_interpolation_crs_side_as_cct_does() {
    // the translations change by tens of metres a node, so reading them at the source or the target point moves the result by about 5e-6 degrees
    let name = "geocentric_translation_varying.tif";
    horizontal_shift_grid::register_file(name, data_path(name)).unwrap();
    let input = rows("geocentric_translation_varying", "input");
    let cases = [
        (InterpolationCrs::Source, "geocentric_translation_input_crs"),
        (
            InterpolationCrs::Target,
            "geocentric_translation_output_crs",
        ),
    ];
    for (interpolation_crs, fixture) in cases {
        let transformation = grid_transformation_from_epsg_method(
            GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN,
            &[(GEOCENTRIC_TRANSLATION_FILE, name)],
            &CLARKE_1880_IGN,
            &Ellipsoid::GRS80,
            Some(interpolation_crs),
        )
        .unwrap();
        let forward = rows(fixture, "cct_forward");
        let inverse = rows(fixture, "cct_inverse");
        assert!(input.len() == forward.len() && forward.len() == inverse.len());
        for (row, given) in input.iter().enumerate() {
            let given = given.unwrap();
            let got = transformation.forward(point(given[1], given[0]), None);
            assert_matches_cct(&format!("{fixture} forward row {row}"), got, forward[row]);
            let shifted = forward[row].unwrap();
            let got = transformation.inverse(point(shifted[1], shifted[0]), None);
            assert_matches_cct(&format!("{fixture} inverse row {row}"), got, inverse[row]);
        }
    }
}

#[test]
fn geotiff_grids_a_method_cannot_read_raise_naming_the_grid() {
    let translation_name = "projicio-test-translation-for-hgridshift.tif";
    let translation = tiff_grid(
        GENERATED,
        &[|_, _| 1.0, |_, _| 2.0, |_, _| 3.0],
        &[
            ("TYPE", None, "GEOCENTRIC_TRANSLATION"),
            ("DESCRIPTION", Some(0), "x_translation"),
            ("DESCRIPTION", Some(1), "y_translation"),
            ("DESCRIPTION", Some(2), "z_translation"),
        ],
    );
    horizontal_shift_grid::register_bytes(translation_name, &geotiff(&[translation])).unwrap();
    let ntv2_name = "projicio-test-ntv2-for-gridshift.gsb";
    horizontal_shift_grid::register_bytes(ntv2_name, &generated_ntv2()).unwrap();
    let cases = [
        (NTV2, translation_name, "latitude_offset"),
        (NADCON5_2D, ntv2_name, "GeoTIFF"),
    ];
    for (method_code, name, reason) in cases {
        let parameter_code = if method_code == NTV2 {
            LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE
        } else {
            LATITUDE_DIFFERENCE_FILE
        };
        let error = grid_shift(method_code, &[(parameter_code, name)])
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains(name) && error.contains(reason), "{error}");
    }

    let truncated_name = "projicio-test-truncated.tif";
    let bytes = geotiff_with_a_subgrid();
    let first_directory_offset = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    // cct with these bytes cut inside their first IFD prints "Failed to read directory at offset 614" and refuses the hgridshift step
    let cut_inside_first_directory = &bytes[..first_directory_offset + 2];
    let error = horizontal_shift_grid::register_bytes(truncated_name, cut_inside_first_directory)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(truncated_name) && error.contains("GeoTIFF"),
        "{error}"
    );
    assert!(!horizontal_shift_grid::is_registered(truncated_name));
}

#[test]
fn geotiff_registration_decodes_no_pixels() {
    // two float32 bands of 46341 by 46341 pixels decode to about 17 GB, here in one row strips that hold no bytes
    const SIDE: u32 = 46_341;
    let empty_strips = longs(&vec![0; SIDE as usize]);
    let entries = vec![
        (256, TIFF_LONG, 1, longs(&[SIDE])),
        (257, TIFF_LONG, 1, longs(&[SIDE])),
        (258, TIFF_SHORT, 2, shorts(&[32, 32])),
        (259, TIFF_SHORT, 1, shorts(&[1])),
        (262, TIFF_SHORT, 1, shorts(&[1])),
        (273, TIFF_LONG, SIDE, empty_strips.clone()),
        (277, TIFF_SHORT, 1, shorts(&[2])),
        (278, TIFF_LONG, 1, longs(&[1])),
        (279, TIFF_LONG, SIDE, empty_strips),
        (284, TIFF_SHORT, 1, shorts(&[1])),
        (339, TIFF_SHORT, 2, shorts(&[3, 3])),
        (33550, TIFF_DOUBLE, 3, doubles(&[1e-4, 1e-4, 0.0])),
        (
            33922,
            TIFF_DOUBLE,
            6,
            doubles(&[0.0, 0.0, 0.0, 10.0, 50.0, 0.0]),
        ),
        (34735, TIFF_SHORT, GEO_KEYS.len() as u32, shorts(&GEO_KEYS)),
    ];
    let mut bytes = TIFF_HEADER.to_vec();
    append_ifd(&mut bytes, 4, entries);
    let name = "projicio-test-huge-raster.tif";
    horizontal_shift_grid::register_bytes(name, &bytes).unwrap();
    assert!(horizontal_shift_grid::is_registered(name));
    assert!(grid_shift(NTV2, &[(LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE, name)]).is_ok());
}

#[test]
fn epsg_grid_operations_take_their_files_ellipsoids_and_interpolation_crs_from_the_registry() {
    // proj.db gives EPSG:9327 the interpolation CRS EPSG:4171, its target
    let ntf_to_rgf93 = horizontal_shift_grid::epsg_grid_operation(9327).unwrap();
    assert_eq!(
        ntf_to_rgf93.method_code,
        GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN
    );
    assert_eq!(ntf_to_rgf93.grid_file().unwrap(), "gr3df97a.txt");
    assert_eq!(ntf_to_rgf93.source_ellipsoid.a, CLARKE_1880_IGN.a);
    assert_eq!(ntf_to_rgf93.target_ellipsoid.a, Ellipsoid::GRS80.a);
    assert_eq!(
        ntf_to_rgf93.interpolation_crs,
        Some(InterpolationCrs::Target)
    );

    // EPSG:10322 runs to EPSG:10312 and interpolates in EPSG:10310, the same CRS with latitude first
    let rgnc = horizontal_shift_grid::epsg_grid_operation(10322).unwrap();
    assert_eq!(rgnc.interpolation_crs, Some(InterpolationCrs::Target));

    let nad27_to_nad83 = horizontal_shift_grid::epsg_grid_operation(8555).unwrap();
    assert_eq!(nad27_to_nad83.method_code, NADCON5_2D);
    assert_eq!(
        nad27_to_nad83.grid_file().unwrap(),
        "nadcon5.nad27.nad83_1986.conus.lat.trn.20160901.b"
    );
    assert_eq!(nad27_to_nad83.interpolation_crs, None);

    let error = horizontal_shift_grid::epsg_grid_operation(1188)
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("not a grid transformation"), "{error}");
}
