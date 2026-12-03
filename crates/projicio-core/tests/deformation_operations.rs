mod compound_crs;
mod proj_data;

use std::path::Path;

use compound_crs::compound;
use proj_data::proj_data_directory;
use projicio_core::horizontal_shift_grid;
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::{CompoundCrs, CoordinateEpochs, CoordinateOperation, Crs};
use projicio_core::operation_factory::{
    CandidateOperation, CandidateOperations, CrsToCrsOptions, GridAvailabilityUse,
    crs_to_crs_operations,
};
use projicio_core::registry::OperationCode;

// cct -d 12 and cs2cs -d 12 print twelve decimals of a degree, cct -d 6 six of a metre
const DEGREE_TOLERANCE: f64 = 1e-9;
const METRE_TOLERANCE: f64 = 1e-4;

fn register_grids_of(directory: &Path, operations: &[&CandidateOperation]) {
    for operation in operations {
        for grid in operation.operation().grids_needed() {
            // grids proj-data lacks, such as NAD83v80VG.gvb, stay unregistered as cs2cs runs without them
            let present = horizontal_shift_grid::accepted_names(grid.file_name)
                .iter()
                .any(|name| directory.join(name).is_file());
            if present {
                horizontal_shift_grid::register_from_directory(directory, grid.file_name).unwrap();
            }
        }
    }
}

fn registry_operation(directory: &Path, code: u32) -> CandidateOperation {
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(code)).unwrap();
    register_grids_of(directory, &[&operation]);
    operation
}

fn crs(code: u32) -> Crs {
    create_coordinate_reference_system(code).unwrap_or_else(|e| panic!("EPSG:{code}: {e}"))
}

fn assert_angular_close(actual: [f64; 3], expected: [f64; 3]) {
    assert!(
        (actual[0] - expected[0]).abs() < DEGREE_TOLERANCE
            && (actual[1] - expected[1]).abs() < DEGREE_TOLERANCE
            && (actual[2] - expected[2]).abs() < METRE_TOLERANCE,
        "{actual:?} is not {expected:?}"
    );
}

fn assert_geocentric_close(actual: [f64; 3], expected: [f64; 3]) {
    for (value, expected_value) in actual.iter().zip(expected) {
        assert!(
            (value - expected_value).abs() < METRE_TOLERANCE,
            "{actual:?} is not {expected:?}"
        );
    }
}

#[test]
fn geographic_offset_by_velocity_grid_runs_as_cct() {
    // P=$(projinfo -k operation EPSG:10522 -o PROJ -q --single-line); printf '60 -100 100\n50 -75 20\n' | cct -d 12 $P, and cct -d 12 -I $P on the same input
    let Some(directory) = proj_data_directory(&["ca_nrc_NAD83v70VG.tif"]) else {
        return;
    };
    let operation = registry_operation(&directory, 10522);
    let inverse = operation.inverse().unwrap();
    let cases = [
        (
            [60.0, -100.0, 100.0],
            [59.999999932948, -99.999999717596, 100.042279371992],
            [60.000000067052, -100.000000282404, 99.957720628008],
        ),
        (
            [50.0, -75.0, 20.0],
            [49.999999895521, -74.999999853359, 20.045324191451],
            [50.000000104479, -75.000000146641, 19.954675808549],
        ),
    ];
    for (input, forward, backward) in cases {
        assert_angular_close(operation.convert(input).unwrap(), forward);
        assert_angular_close(inverse.convert(input).unwrap(), backward);
    }
}

#[test]
fn vertical_offset_by_velocity_grid_runs_as_cct() {
    // P=$(projinfo -k operation EPSG:10540 -o PROJ -q --single-line); printf -- '-100 60 100\n-75 50 20\n' | cct -d 12 $P, and cct -d 12 -I $P on the same input
    let Some(directory) = proj_data_directory(&["ca_nrc_NAD83v70VG.tif"]) else {
        return;
    };
    let operation = registry_operation(&directory, 10540);
    let inverse = operation.inverse().unwrap();
    let cases = [
        ([-100.0, 60.0, 100.0], 100.042279371992, 99.957720628008),
        ([-75.0, 50.0, 20.0], 20.045324191451, 19.954675808549),
    ];
    for (input, forward_height, backward_height) in cases {
        let forward = operation.convert(input).unwrap();
        assert_angular_close(forward, [input[0], input[1], forward_height]);
        let backward = inverse.convert(input).unwrap();
        assert_angular_close(backward, [input[0], input[1], backward_height]);
    }
}

fn between_epochs_with_grids(
    directory: &Path,
    (source_crs, source_epoch): (Crs, f64),
    (target_crs, target_epoch): (Crs, f64),
) -> CandidateOperations {
    let listed = crs_to_crs_operations(
        &source_crs,
        &target_crs,
        Some(source_epoch),
        Some(CoordinateEpochs {
            source: source_epoch,
            target: target_epoch,
        }),
        CrsToCrsOptions::default(),
        GridAvailabilityUse::KnownAvailable,
    )
    .unwrap();
    register_grids_of(directory, &listed.iter().collect::<Vec<_>>());
    CandidateOperations::between_epochs(&source_crs, source_epoch, &target_crs, target_epoch)
        .unwrap()
}

#[test]
fn time_dependent_operations_run_at_the_source_epoch_between_epochs() {
    // printf '50 10 0\n' | PROJ_NETWORK=OFF cs2cs -d 12 --s_epoch 2025 --t_epoch 2025 EPSG:9000 EPSG:8999, which projinfo writes with +proj=set +v_4=2025 before the time-dependent helmert
    let operations =
        CandidateOperations::between_epochs(&crs(9000), 2025.0, &crs(8999), 2025.0).unwrap();
    let [latitude, longitude, _] = operations.convert([50.0, 10.0, 0.0]).unwrap();
    assert!(
        (latitude - 49.999999991995).abs() < DEGREE_TOLERANCE
            && (longitude - 10.000000022223).abs() < DEGREE_TOLERANCE,
        "{latitude} {longitude}"
    );
}

#[test]
fn epoch_change_inside_a_datum_pivot_matches_cs2cs() {
    // printf '60 -100 100\n50 -75 20\n' | PROJ_NETWORK=OFF cs2cs -d 12 --s_epoch 2010 --t_epoch 2020 EPSG:8254 EPSG:7912
    let Some(directory) = proj_data_directory(&["ca_nrc_NAD83v70VG.tif"]) else {
        return;
    };
    let operations =
        between_epochs_with_grids(&directory, (crs(8254), 2010.0), (crs(7912), 2020.0));
    assert!(
        operations.operations().any(|operation| operation
            .name()
            .starts_with("Canada velocity grid v7 from epoch 2010 to epoch 2020 + ")),
        "{:?}",
        operations
            .operations()
            .map(CandidateOperation::name)
            .collect::<Vec<_>>()
    );
    assert_angular_close(
        operations.convert([60.0, -100.0, 100.0]).unwrap(),
        [60.000007786278, -100.000021867465, 99.710637202486],
    );
    assert_angular_close(
        operations.convert([50.0, -75.0, 20.0]).unwrap(),
        [50.000010768602, -75.000008424465, 19.158598420210],
    );
}

#[test]
fn coordinate_epoch_on_a_static_crs_raises() {
    // printf -- '-41.3 174.8 100\n' | cs2cs "EPSG:7907@2020" "EPSG:4959@2020" prints "Coordinate epoch should not be provided for a static CRS"
    let error = CandidateOperations::between_epochs(&crs(7907), 2020.0, &crs(4959), 2020.0)
        .err()
        .expect("NZGD2000 is static");
    assert!(error.to_string().contains("static CRS"), "{error}");
}

#[test]
fn point_motion_between_epochs_matches_cs2cs() {
    // printf '60 -100 100\n50 -75 20\n' | cs2cs -d 12 --s_epoch 2010 --t_epoch 2020 EPSG:8254 EPSG:8254
    // printf '60 -100 100\n' | cs2cs -d 12 --s_epoch 2020 --t_epoch 2010 EPSG:8254 EPSG:8254
    // printf '60 -100\n' | cs2cs -d 12 --s_epoch 2010 --t_epoch 2020 EPSG:8255 EPSG:8255
    let Some(directory) = proj_data_directory(&["ca_nrc_NAD83v70VG.tif"]) else {
        return;
    };
    let forward = between_epochs_with_grids(&directory, (crs(8254), 2010.0), (crs(8254), 2020.0));
    assert!(
        forward
            .operations()
            .any(|operation| operation.name()
                == "Canada velocity grid v7 from epoch 2010 to epoch 2020"),
        "{:?}",
        forward
            .operations()
            .map(CandidateOperation::name)
            .collect::<Vec<_>>()
    );
    assert_angular_close(
        forward.convert([60.0, -100.0, 100.0]).unwrap(),
        [59.999999865895, -99.999999435193, 100.084558744915],
    );
    assert_angular_close(
        forward.convert([50.0, -75.0, 20.0]).unwrap(),
        [49.999999791042, -74.999999706719, 20.090648383833],
    );
    let backward = between_epochs_with_grids(&directory, (crs(8254), 2020.0), (crs(8254), 2010.0));
    assert_angular_close(
        backward.convert([60.0, -100.0, 100.0]).unwrap(),
        [60.000000134105, -100.000000564807, 99.915441256948],
    );
    let two_dimensional =
        between_epochs_with_grids(&directory, (crs(8255), 2010.0), (crs(8255), 2020.0));
    assert_angular_close(
        two_dimensional.convert([60.0, -100.0, 0.0]).unwrap(),
        [59.999999865893, -99.999999435184, 0.084558744915],
    );
}

fn candidate_names(operations: &CandidateOperations) -> Vec<&str> {
    operations
        .operations()
        .map(CandidateOperation::name)
        .collect()
}

#[test]
fn compound_crs_between_epochs_moves_its_points_in_the_geographic_3d_crs_as_cs2cs() {
    // projinfo -s EPSG:8255+9245 --s_epoch 2010 -t EPSG:8255+9245 --t_epoch 2020 --spatial-test intersects --grid-check discard_missing --summary
    // printf '60 -100 100\n50 -75 20\n' | PROJ_NETWORK=OFF cs2cs -d 12 --s_epoch 2010 --t_epoch 2020 EPSG:8255+9245 EPSG:8255+9245
    // printf '60 -100 100.084559104452\n' | PROJ_NETWORK=OFF cs2cs -d 12 --s_epoch 2020 --t_epoch 2010 EPSG:8255+9245 EPSG:8255+9245
    let Some(directory) = proj_data_directory(&["ca_nrc_NAD83v70VG.tif", "ca_nrc_CGG2013an83.tif"])
    else {
        return;
    };
    let forward = between_epochs_with_grids(
        &directory,
        (compound(8255, 9245), 2010.0),
        (compound(8255, 9245), 2020.0),
    );
    assert_eq!(
        candidate_names(&forward),
        [
            "Inverse of NAD83(CSRS)v7 to CGVD2013a(2010) height (1) + Canada velocity grid v7 from epoch 2010 to epoch 2020 + NAD83(CSRS)v7 to CGVD2013a(2010) height (1)"
        ]
    );
    assert_angular_close(
        forward.convert([60.0, -100.0, 100.0]).unwrap(),
        [59.999999865894, -99.999999435189, 100.084559104452],
    );
    assert_angular_close(
        forward.convert([50.0, -75.0, 20.0]).unwrap(),
        [49.999999791040, -74.999999706717, 20.090648120913],
    );
    let backward = between_epochs_with_grids(
        &directory,
        (compound(8255, 9245), 2020.0),
        (compound(8255, 9245), 2010.0),
    );
    assert_angular_close(
        backward.convert([60.0, -100.0, 100.084559104452]).unwrap(),
        [60.000000134106, -100.000000564811, 100.000000002747],
    );
}

#[test]
fn nad83_csrs_v7_and_cgvd2013a_2002_height_at_2002_go_through_nad83_csrs_v4_as_cs2cs() {
    // projinfo -s EPSG:8255+20034 --s_epoch 2002 -t EPSG:8254 --t_epoch 2002 --spatial-test intersects --grid-check discard_missing --summary
    // printf '60 -100 100\n50 -75 20\n' | PROJ_NETWORK=OFF cs2cs -d 12 --s_epoch 2002 --t_epoch 2002 EPSG:8255+20034 EPSG:8254
    // printf '60 -100 58.433000564575\n' | PROJ_NETWORK=OFF cs2cs -d 12 --s_epoch 2002 --t_epoch 2002 EPSG:8254 EPSG:8255+20034
    let Some(directory) = proj_data_directory(&["ca_nrc_CGG2013an83.tif"]) else {
        return;
    };
    let forward = between_epochs_with_grids(
        &directory,
        (compound(8255, 20034), 2002.0),
        (crs(8254), 2002.0),
    );
    assert_eq!(
        candidate_names(&forward),
        [
            "Inverse of NAD83(CSRS)v4 to CGVD2013a(2002) height (1)",
            "Transformation from CGVD2013a(2002) height to NAD83(CSRS)v4 (ballpark vertical transformation, without ellipsoid height to vertical height correction)",
        ]
    );
    assert_angular_close(
        forward.convert([60.0, -100.0, 100.0]).unwrap(),
        [60.0, -100.0, 58.433000564575],
    );
    assert_angular_close(
        forward.convert([50.0, -75.0, 20.0]).unwrap(),
        [50.0, -75.0, -14.722249984741],
    );
    let backward = between_epochs_with_grids(
        &directory,
        (crs(8254), 2002.0),
        (compound(8255, 20034), 2002.0),
    );
    assert_angular_close(
        backward.convert([60.0, -100.0, 58.433000564575]).unwrap(),
        [60.0, -100.0, 100.0],
    );
}

#[test]
fn nad83_csrs_v7_and_cgvd2013a_1997_height_at_1997_go_through_nad83_csrs_v3_as_projinfo() {
    // projinfo -s EPSG:8255+20035 --s_epoch 1997 -t EPSG:8254 --t_epoch 1997 --spatial-test intersects --grid-check discard_missing --summary
    let Some(directory) = proj_data_directory(&["ca_nrc_CGG2013an83.tif"]) else {
        return;
    };
    let operations = between_epochs_with_grids(
        &directory,
        (compound(8255, 20035), 1997.0),
        (crs(8254), 1997.0),
    );
    assert_eq!(
        candidate_names(&operations),
        [
            "Inverse of NAD83(CSRS)v3 to CGVD2013a(1997) height (1)",
            "Transformation from CGVD2013a(1997) height to NAD83(CSRS)v3 (ballpark vertical transformation, without ellipsoid height to vertical height correction)",
        ]
    );
}

fn wgs84_with_egm96_height() -> Crs {
    // getResolvedCRS takes the name WGS 84 + EGM96 height to EPSG:9707, which adds the EPSG:9708 chains projinfo drops as duplicates of the EPSG:10084 ones
    Crs::Compound(CompoundCrs {
        name: "WGS 84 with EGM96 height".to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components: vec![crs(4326), crs(5773)],
    })
}

#[test]
fn compound_crs_chain_through_geographic_3d_runs_each_half_at_its_own_epoch_as_cs2cs() {
    // W=$(projinfo -o WKT2_2019 --single-line -q EPSG:4326+5773 | sed 's/WGS 84 + EGM96 height/WGS 84 with EGM96 height/')
    // PROJ_NETWORK=OFF projinfo -s EPSG:8255+20035 --s_epoch 1997 -t "$W" --t_epoch 2010 --spatial-test intersects --grid-check discard_missing --summary
    // printf '60 -100 100\n50 -75 20\n' | PROJ_NETWORK=OFF cs2cs -d 12 --s_epoch 1997 --t_epoch 2010 EPSG:8255+20035 "$W"
    // printf '60 -100 100.585432052612\n' | PROJ_NETWORK=OFF cs2cs -d 12 --s_epoch 2010 --t_epoch 1997 "$W" EPSG:8255+20035
    // createOperationsCompoundToCompound searches the half to NAD83(CSRS)v7 3D at 1997 alone, where createOperationsCompoundToGeog goes through NAD83(CSRS)v3
    let Some(directory) = proj_data_directory(&["ca_nrc_CGG2013an83.tif", "us_nga_egm96_15.tif"])
    else {
        return;
    };
    let forward = between_epochs_with_grids(
        &directory,
        (compound(8255, 20035), 1997.0),
        (wgs84_with_egm96_height(), 2010.0),
    );
    assert_eq!(
        candidate_names(&forward),
        [
            "Inverse of NAD83(CSRS)v3 to CGVD2013a(1997) height (1) + Conversion from NAD83(CSRS)v7 (geog3D) to NAD83(CSRS)v7 (geocentric) + NAD83(CSRS)v7 to NAD83(2011) (1) + Conversion from NAD83(2011) (geocentric) to NAD83(2011) (geog2D) + NAD83(2011) to WGS 84 (1) + Null geographic offset from WGS 84 (geog2D) to WGS 84 (geog3D) + WGS 84 to EGM96 height (1)",
            "Inverse of NAD83(CSRS)v3 to CGVD2013a(1997) height (1) + Ballpark geographic offset from NAD83(CSRS)v7 to WGS 84 + WGS 84 to EGM96 height (1)",
        ]
    );
    assert_angular_close(
        forward.convert([60.0, -100.0, 100.0]).unwrap(),
        [60.0, -100.0, 100.585432052612],
    );
    assert_angular_close(
        forward.convert([50.0, -75.0, 20.0]).unwrap(),
        [50.0, -75.0, 21.012273788452],
    );
    let backward = between_epochs_with_grids(
        &directory,
        (wgs84_with_egm96_height(), 2010.0),
        (compound(8255, 20035), 1997.0),
    );
    assert_angular_close(
        backward.convert([60.0, -100.0, 100.585432052612]).unwrap(),
        [60.0, -100.0, 100.0],
    );
}

#[test]
fn gravsoft_point_motion_between_epochs_matches_cs2cs() {
    // printf '60 20 100\n' | cs2cs -d 12 --s_epoch 2000 --t_epoch 2010 EPSG:8403 EPSG:8403
    let Some(directory) = proj_data_directory(&["eur_nkg_nkgrf17vel.tif"]) else {
        return;
    };
    let operations =
        between_epochs_with_grids(&directory, (crs(8403), 2000.0), (crs(8403), 2010.0));
    assert_angular_close(
        operations.convert([60.0, 20.0, 100.0]).unwrap(),
        [59.999999914732, 20.000000002688, 100.062571998686],
    );
}

#[test]
fn point_motion_without_coordinate_epochs_has_no_proj_string() {
    // singleoperation.cpp PointMotionOperation::_exportToPROJString throws without a source coordinate epoch
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(10808)).unwrap();
    assert!(matches!(
        operation.operation(),
        CoordinateOperation::PointMotion(_)
    ));
    let error = operation
        .convert([3_000_000.0, 1_000_000.0, 5_500_000.0])
        .unwrap_err()
        .to_string();
    assert!(error.contains("coordinate epochs"), "{error}");
}

#[test]
fn point_motion_methods_proj_cannot_write_are_refused() {
    // projinfo -k operation EPSG:9375 -o PROJ and EPSG:10323 print "_exportToPROJString() unimplemented for this method"
    for code in [9375, 10323] {
        let operation = CandidateOperation::from_registry(OperationCode::Epsg(code)).unwrap();
        let error = operation
            .convert([-2_000_000.0, 5_000_000.0, -3_000_000.0])
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("unimplemented for this method"),
            "EPSG:{code}: {error}"
        );
    }
}

#[test]
fn position_vector_and_velocity_grid_runs_as_cct() {
    // P=$(projinfo -k operation EPSG:10812 -o PROJ -q --single-line); printf '3349652.256238 1491361.270286 5201465.438293\n' | cct -d 6 $P, and cct -d 6 -I $P
    let Some(directory) = proj_data_directory(&["eur_nkg_nkgrf17vel.tif"]) else {
        return;
    };
    let operation = registry_operation(&directory, 10812);
    let input = [3_349_652.256238, 1_491_361.270286, 5_201_465.438293];
    assert_geocentric_close(
        operation.convert(input).unwrap(),
        [3_349_652.333619, 1_491_361.331029, 5_201_465.435261],
    );
    assert_geocentric_close(
        operation.inverse().unwrap().convert(input).unwrap(),
        [3_349_652.178857, 1_491_361.209543, 5_201_465.441325],
    );
}

#[test]
fn translation_grid_and_velocity_grid_runs_as_cct() {
    // P=$(projinfo -k operation EPSG:10811 -o PROJ -q --single-line); printf '3148582.624820 555180.067746 5500563.736366\n' | cct -d 6 $P, and cct -d 6 -I $P
    let Some(directory) = proj_data_directory(&[
        "eur_nkg_nkgrf17vel.tif",
        "no_kv_NKGETRF14_EPSG7922_2000.tif",
    ]) else {
        return;
    };
    let operation = registry_operation(&directory, 10811);
    let input = [3_148_582.624820, 555_180.067746, 5_500_563.736366];
    assert_geocentric_close(
        operation.convert(input).unwrap(),
        [3_148_582.655577, 555_180.117850, 5_500_563.669440],
    );
    assert_geocentric_close(
        operation.inverse().unwrap().convert(input).unwrap(),
        [3_148_582.594063, 555_180.017642, 5_500_563.803292],
    );
}

#[test]
fn geocentric_translations_by_velocity_grid_count_years_from_the_coordinate_epoch() {
    // P=$(projinfo -k operation EPSG:10809 -o PROJ -q --single-line); printf '3027755.750418 1411865.693443 5415128.282786 2025.0\n' | cct -d 6 $P, cct -d 6 -I $P, and without the time cct reports "Coordinate to transform lacks time"
    let Some(directory) = proj_data_directory(&["eur_nkg_nkgrf17vel.tif"]) else {
        return;
    };
    let operation = registry_operation(&directory, 10809);
    let input = [3_027_755.750418, 1_411_865.693443, 5_415_128.282786];
    assert_geocentric_close(
        operation.clone().at_epoch(2025.0).convert(input).unwrap(),
        [3_027_755.710955, 1_411_865.679234, 5_415_128.250460],
    );
    assert_geocentric_close(
        operation
            .inverse()
            .unwrap()
            .at_epoch(2025.0)
            .convert(input)
            .unwrap(),
        [3_027_755.789881, 1_411_865.707652, 5_415_128.315112],
    );
    let error = operation.convert(input).unwrap_err().to_string();
    assert!(error.contains("coordinate epoch"), "{error}");
}

#[test]
fn new_zealand_deformation_model_runs_as_cct() {
    // P=$(projinfo -k operation EPSG:9090 -o PROJ -q --single-line); printf -- '-41.3 174.8 100 2020.0\n-43.5 172.6 50 2015.5\n-42.4 173.7 10 2017.0\n' | cct -d 12 $P, and cct -d 12 -I $P on the same input
    let Some(directory) = proj_data_directory(&["nz_linz_nzgd2000-20180701.json"]) else {
        return;
    };
    let operation = registry_operation(&directory, 9090);
    let inverse = operation.inverse().unwrap();
    let cases = [
        (
            [-41.3, 174.8, 100.0],
            2020.0,
            [-41.300006681462, 174.800004845881, 100.0],
            [-41.299993318495, 174.799995154209, 100.0],
        ),
        (
            [-43.5, 172.6, 50.0],
            2015.5,
            [-43.500004146476, 172.600006312288, 49.968329973400],
            [-43.499995853526, 172.599993687704, 50.031669999385],
        ),
        (
            [-42.4, 173.7, 10.0],
            2017.0,
            [-42.400004327986, 173.700008395596, 10.002972547627],
            [-42.399995672014, 173.699991604501, 9.997029299442],
        ),
    ];
    for (input, epoch, forward, backward) in cases {
        assert_angular_close(
            operation.clone().at_epoch(epoch).convert(input).unwrap(),
            forward,
        );
        assert_angular_close(
            inverse.clone().at_epoch(epoch).convert(input).unwrap(),
            backward,
        );
    }
}

#[test]
fn new_zealand_deformation_model_without_an_epoch_falls_back_as_cs2cs() {
    // printf -- '-41.3 174.8 100\n' | cs2cs -d 12 EPSG:7907 EPSG:4959 prints the point unchanged, and --s_epoch 2020 EPSG:7907 EPSG:4959 prints -41.300006681462 174.800004845881 100
    let Some(directory) = proj_data_directory(&["nz_linz_nzgd2000-20180701.json"]) else {
        return;
    };
    let build = |epoch: Option<f64>| match epoch {
        Some(epoch) => CandidateOperations::at_epoch(&crs(7907), &crs(4959), epoch).unwrap(),
        None => CandidateOperations::new(&crs(7907), &crs(4959)).unwrap(),
    };
    register_grids_of(&directory, &build(None).operations().collect::<Vec<_>>());
    let input = [-41.3, 174.8, 100.0];
    assert_angular_close(build(None).convert(input).unwrap(), input);
    assert_angular_close(
        build(Some(2020.0)).convert(input).unwrap(),
        [-41.300006681462, 174.800004845881, 100.0],
    );
}
