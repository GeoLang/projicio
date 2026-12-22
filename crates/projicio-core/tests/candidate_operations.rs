#![cfg(feature = "registry")]

use std::fs;
use std::path::{Path, PathBuf};

use projicio_core::Error;
use projicio_core::iso19111::authority_factory::{
    create_coordinate_reference_system, create_coordinate_reference_system_from_urn,
    create_coordinate_reference_system_of,
};
use projicio_core::iso19111::{
    CompoundCrs, CoordinateEpochs, CoordinateOperation, Criterion, Crs, WktDialect, WktLayout,
};
use projicio_core::operation_factory::{
    AreaOfUse, CandidateOperation, CandidateOperations, CrsToCrsOptions, GridAvailabilityUse,
    IntermediateCrsUse, OperationAuthority, OperationContext, SpatialCriterion, create_operations,
    proj_string_text,
};
use projicio_core::registry::{Authority, AuthorityCode, CrsCode, OperationCode};

fn data(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/candidate_operations")
        .join(file)
}

fn read(file: &str) -> String {
    fs::read_to_string(data(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn crs(code: u32) -> Crs {
    create_coordinate_reference_system(code).unwrap_or_else(|e| panic!("EPSG:{code}: {e}"))
}

fn names(operations: &[CandidateOperation]) -> Vec<String> {
    operations
        .iter()
        .map(|operation| operation.name().to_string())
        .collect()
}

fn projinfo_names(file: &str) -> Vec<String> {
    // projinfo --summary prints "id, name, accuracy, area" after a count line
    read(file)
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("Candidate operations found"))
        .map(|line| {
            line.split(", ")
                .nth(1)
                .unwrap_or_else(|| panic!("no name in {line:?}"))
                .to_string()
        })
        .collect()
}

fn assert_candidates_match_projinfo(
    source: u32,
    target: u32,
    grid_availability: GridAvailabilityUse,
) {
    // projinfo -s EPSG:a -t EPSG:b --spatial-test intersects --grid-check known_available or discard_missing --summary with PROJ_DATA holding proj.db and proj.ini
    let file = match grid_availability {
        GridAvailabilityUse::KnownAvailable => {
            format!("projinfo/epsg_{source}_to_epsg_{target}.txt")
        }
        GridAvailabilityUse::DiscardOperationIfMissingGrid => {
            format!("projinfo/epsg_{source}_to_epsg_{target}_discard_missing.txt")
        }
        other => panic!("no projinfo fixture for {other:?}"),
    };
    let context = OperationContext::crs_to_crs(grid_availability);
    let operations = create_operations(&crs(source), &crs(target), &context).unwrap();
    assert_eq!(names(&operations), projinfo_names(&file));
}

#[test]
fn nad83_to_wgs84_candidates_match_projinfo() {
    assert_candidates_match_projinfo(4269, 4326, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn nad27_to_wgs84_candidates_match_projinfo() {
    assert_candidates_match_projinfo(4267, 4326, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn ntf_paris_to_wgs84_candidates_match_projinfo() {
    assert_candidates_match_projinfo(4807, 4326, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn wgs84_to_ch1903_bern_candidates_match_projinfo() {
    assert_candidates_match_projinfo(4326, 4801, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn wgs84_3d_to_gda94_geocentric_lists_the_g1762_member_operation_first_as_projinfo() {
    assert_candidates_match_projinfo(4979, 4938, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn lambert_93_to_utm_31n_candidates_match_projinfo() {
    assert_candidates_match_projinfo(2154, 32631, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn etrs89_svn_to_etrs89_hrv_candidates_skip_the_older_datum_mgi_1901_as_projinfo() {
    assert_candidates_match_projinfo(4765, 4761, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn rgf93_v2_lon_lat_to_etrs89_candidates_skip_the_datum_ntf_of_1895_as_projinfo() {
    assert_candidates_match_projinfo(9779, 4258, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn s_jtsk_to_s_jtsk05_candidates_rank_the_proj_string_operation_first_as_projinfo() {
    assert_candidates_match_projinfo(4156, 5228, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn itrf2014_to_etrs89_candidates_list_the_nkg_operations_through_nkg_crs_as_projinfo() {
    assert_candidates_match_projinfo(7789, 4936, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn itrf2014_geocentric_to_etrs89_drops_the_round_trips_through_itrf2014_geographic_as_projinfo() {
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s EPSG:7789 -t EPSG:4258 --spatial-test intersects --grid-check discard_missing --summary lists the four ETRF chains and none starting "Conversion from ITRF2014 to ITRF2014 (geographic)", whose PROJ strings equal theirs
    assert_candidates_match_projinfo(
        7789,
        4258,
        GridAvailabilityUse::DiscardOperationIfMissingGrid,
    );
}

#[test]
fn itrf2014_to_etrf93_candidates_pivot_through_nkg_etrf14_as_projinfo() {
    // projinfo -s EPSG:7789 -t EPSG:7922 --spatial-test intersects --grid-check known_available --summary lists "ITRF2014 to ETRF2014 (1) + Inverse of NKG_ETRF14 to ETRF2014 + NKG_ETRF14 to ETRF93@2000.0 (Gridshift)" and its "(Helmert)" twin
    assert_candidates_match_projinfo(7789, 7922, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn etrf2014_to_etrf93_candidates_pivot_through_nkg_etrf14_as_projinfo() {
    // projinfo -s EPSG:8401 -t EPSG:7922 --spatial-test intersects --grid-check known_available --summary lists "Inverse of NKG_ETRF14 to ETRF2014 + NKG_ETRF14 to ETRF93@2000.0 (Gridshift)" and its "(Helmert)" twin
    assert_candidates_match_projinfo(8401, 7922, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn itrf2014_to_etrf92_candidates_pivot_through_nkg_etrf14_as_projinfo() {
    // projinfo -s EPSG:7789 -t EPSG:7920 --spatial-test intersects --grid-check known_available --summary lists "ITRF2014 to ETRF2014 (1) + Inverse of NKG_ETRF14 to ETRF2014 + NKG_ETRF14 to ETRF92@2000.0"
    assert_candidates_match_projinfo(7789, 7920, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn itrf2014_geographic_to_etrs89_candidates_share_the_nkg_etrf14_datum_as_projinfo() {
    // projinfo -s EPSG:9000 -t EPSG:4258 --spatial-test intersects --grid-check known_available --summary lists the "NKG_ETRF14 to ETRF93@2000.0 (Helmert)" chain, which joins NKG:ITRF2014_TO_NKG_ETRF14 and NKG:ETRF14_TO_NO on the NKG_ETRF14 datum
    assert_candidates_match_projinfo(9000, 4258, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn itrf2014_geocentric_to_etrs89_candidates_share_the_nkg_etrf14_datum_as_projinfo() {
    // projinfo -s EPSG:7789 -t EPSG:4258 --spatial-test intersects --grid-check known_available --summary lists the "NKG_ETRF14 to ETRF93@2000.0 (Helmert)" chain, which joins NKG:ITRF2014_TO_NKG_ETRF14 and NKG:ETRF14_TO_NO on the NKG_ETRF14 datum
    assert_candidates_match_projinfo(7789, 4258, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn nkg_crs_source_lists_its_nkg_operations_as_projinfo() {
    // projinfo -s NKG:ETRF14 -t EPSG:7922 --spatial-test intersects --grid-check known_available --summary with PROJ_DATA holding proj.db and proj.ini
    let source = create_coordinate_reference_system_of(CrsCode::Nkg("ETRF14")).unwrap();
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&source, &crs(7922), &context).unwrap();
    assert_eq!(
        names(&operations),
        projinfo_names("projinfo/nkg_etrf14_to_epsg_7922.txt")
    );
}

fn assert_registry_crs_candidates_match_projinfo(
    source: CrsCode<'_>,
    target: CrsCode<'_>,
    file: &str,
) {
    let source = create_coordinate_reference_system_of(source).unwrap();
    let target = create_coordinate_reference_system_of(target).unwrap();
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&source, &target, &context).unwrap();
    assert_eq!(names(&operations), projinfo_names(file));
}

#[test]
fn nkg_etrf14_to_etrs89_candidates_match_projinfo() {
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s NKG:ETRF14 -t EPSG:4258 --spatial-test intersects --grid-check known_available --summary
    assert_registry_crs_candidates_match_projinfo(
        CrsCode::Nkg("ETRF14"),
        CrsCode::Epsg(4258),
        "projinfo/nkg_etrf14_to_epsg_4258.txt",
    );
}

#[test]
fn nkg_etrf14_to_sweref99_candidates_pivot_through_the_nkg_datum_as_projinfo() {
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s NKG:ETRF14 -t EPSG:4619 --spatial-test intersects --grid-check known_available --summary lists NKG:ETRF14_TO_SE to SWEREF99 geocentric and the ballpark only
    assert_registry_crs_candidates_match_projinfo(
        CrsCode::Nkg("ETRF14"),
        CrsCode::Epsg(4619),
        "projinfo/nkg_etrf14_to_epsg_4619.txt",
    );
}

#[test]
fn sweref99_to_nkg_etrf14_candidates_pivot_through_the_nkg_datum_as_projinfo() {
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s EPSG:4619 -t NKG:ETRF14 --spatial-test intersects --grid-check known_available --summary
    assert_registry_crs_candidates_match_projinfo(
        CrsCode::Epsg(4619),
        CrsCode::Nkg("ETRF14"),
        "projinfo/epsg_4619_to_nkg_etrf14.txt",
    );
}

#[test]
fn nkg_etrf00_to_sweref99_candidates_pivot_through_the_nkg_datum_as_projinfo() {
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s NKG:ETRF00 -t EPSG:4619 --spatial-test intersects --grid-check known_available --summary lists NKG:ETRF00_TO_SE to SWEREF99 geocentric and the ballpark only
    assert_registry_crs_candidates_match_projinfo(
        CrsCode::Nkg("ETRF00"),
        CrsCode::Epsg(4619),
        "projinfo/nkg_etrf00_to_epsg_4619.txt",
    );
}

#[test]
fn nkg_crs_without_its_id_lists_only_the_ballpark_as_projinfo() {
    // projinfo -o PROJJSON -q NKG:ETRF14 without its id, and proj.db's NKG CRSs are geocentric, which getResolvedCRS and buildCRSIds never look up by name
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s @nkg_etrf14_without_id.json -t EPSG:4936 --spatial-test intersects --grid-check known_available --summary
    let source = Crs::from_projjson(&read("nkg_etrf14_without_id.json")).unwrap();
    assert!(source.identifiers().is_empty());
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&source, &crs(4936), &context).unwrap();
    assert_eq!(
        names(&operations),
        projinfo_names("projinfo/nkg_etrf14_without_id_to_epsg_4936.txt")
    );
}

#[test]
fn nad27_ngvd29_to_nad83_navd88_ranks_the_ballpark_vertical_candidates_after_the_other_ballpark_ones_as_projinfo()
 {
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s EPSG:7406 -t EPSG:5498 --spatial-test intersects --grid-check known_available --summary lists the three "+ Ballpark geographic offset from NAD27 to NAD83" candidates before the six ballpark vertical ones
    assert_candidates_match_projinfo(7406, 5498, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn proj_compound_crs_with_no_direct_operation_pivots_through_etrs89_3d_as_projinfo() {
    // projinfo -s PROJ:S_JTSK_BALTIC_HEIGHT -t EPSG:8360 --spatial-test intersects --grid-check known_available --summary with PROJ_DATA holding proj.db and proj.ini lists two chains through EPSG:4937
    let source =
        create_coordinate_reference_system_of(CrsCode::Proj("S_JTSK_BALTIC_HEIGHT")).unwrap();
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&source, &crs(8360), &context).unwrap();
    assert_eq!(
        names(&operations),
        projinfo_names("projinfo/proj_s_jtsk_baltic_height_to_epsg_8360.txt")
    );
}

#[test]
fn nad27_to_nad83_candidates_discarding_missing_grids_match_projinfo() {
    assert_candidates_match_projinfo(
        4267,
        4269,
        GridAvailabilityUse::DiscardOperationIfMissingGrid,
    );
}

#[test]
fn osgb_1936_to_etrs89_candidates_discarding_missing_grids_match_projinfo() {
    assert_candidates_match_projinfo(
        4277,
        4258,
        GridAvailabilityUse::DiscardOperationIfMissingGrid,
    );
}

#[test]
fn nad83_to_wgs84_candidates_discarding_missing_grids_match_projinfo() {
    assert_candidates_match_projinfo(
        4269,
        4326,
        GridAvailabilityUse::DiscardOperationIfMissingGrid,
    );
}

#[test]
fn british_national_grid_to_wgs84_candidates_discarding_missing_grids_match_projinfo() {
    assert_candidates_match_projinfo(
        27700,
        4326,
        GridAvailabilityUse::DiscardOperationIfMissingGrid,
    );
}

fn assert_vertical_wkt_to_wgs84_3d_lists_as_projinfo(wkt_file: &str) {
    // projinfo -s "$(cat <wkt_file>)" -t EPSG:4979 --spatial-test intersects --grid-check known_available --summary with PROJ_DATA holding only proj.db
    let source = Crs::from_wkt(read(wkt_file).trim_end()).unwrap();
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&source, &crs(4979), &context).unwrap();
    // projinfo --summary separates its fields with ", ", which the ballpark operation's name also holds
    let names_up_to_a_comma: Vec<String> = names(&operations)
        .iter()
        .map(|name| name.split(", ").next().unwrap().to_string())
        .collect();
    let stem = wkt_file.trim_end_matches(".wkt");
    assert_eq!(
        names_up_to_a_comma,
        projinfo_names(&format!("projinfo/{stem}_to_epsg_4979.txt"))
    );
}

#[test]
fn vertical_crs_and_datum_without_identifier_are_looked_up_by_name_as_projinfo_does() {
    assert_vertical_wkt_to_wgs84_3d_lists_as_projinfo("egm96_height_without_identifier.wkt");
}

#[test]
fn vertical_datum_named_like_a_deprecated_esri_datum_finds_the_current_one_as_projinfo_does() {
    // proj.db names EPSG:1030 and the deprecated ESRI:105293 N2000, and a deprecated row after a current one ends the search
    assert_vertical_wkt_to_wgs84_3d_lists_as_projinfo("renamed_height_on_n2000.wkt");
}

#[test]
fn vertical_crs_whose_name_finds_nothing_keeps_its_datum_operations_and_the_ballpark_as_projinfo_does()
 {
    assert_vertical_wkt_to_wgs84_3d_lists_as_projinfo("navd88_height_renamed.wkt");
}

#[test]
fn vertical_crs_named_as_an_esri_vertical_crs_it_differs_from_keeps_the_ballpark_as_projinfo_does()
{
    // HVD_height names ESRI:105601 alone in proj.db, whose datum the unknown one of the WKT does not equal
    assert_vertical_wkt_to_wgs84_3d_lists_as_projinfo("hvd_height_without_identifier.wkt");
}

#[test]
fn vertical_crs_whose_name_finds_a_deprecated_crs_alone_resolves_to_it_as_projinfo_does() {
    // proj.db gives the name Yellow Sea to the deprecated EPSG:5704 alone
    let wkt_file = "yellow_sea_without_identifier.wkt";
    assert_vertical_wkt_to_wgs84_3d_lists_as_projinfo(wkt_file);
    let source = Crs::from_wkt(read(wkt_file).trim_end()).unwrap();
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&source, &crs(4979), &context).unwrap();
    // projinfo -s "$(cat yellow_sea_without_identifier.wkt)" -t EPSG:4979 --spatial-test intersects -o PROJJSON gives source_crs the id EPSG:5704
    let identifier = &operations[0].operation().source_crs().identifiers()[0];
    assert_eq!(
        (identifier.code_space.as_str(), identifier.code.as_str()),
        ("EPSG", "5704")
    );
}

#[test]
fn vertical_datum_whose_name_finds_a_deprecated_datum_alone_lists_as_projinfo() {
    // proj.db gives the name D_Bermuda_2000 to the deprecated ESRI:from_geogdatum_ESRI_106271 alone, the datum of ESRI:115887
    assert_vertical_wkt_to_wgs84_3d_lists_as_projinfo("renamed_height_on_d_bermuda_2000.wkt");
}

fn etrs89_3d_to_compound_listed_as_projinfo(
    target: &Crs,
    projinfo_file: &str,
) -> Vec<CandidateOperation> {
    // PROJ_DATA=<proj.db and proj.ini> projinfo -s EPSG:4937 -t <target> --spatial-test intersects --grid-check known_available --summary
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&crs(4937), target, &context).unwrap();
    // projinfo --summary separates its fields with ", ", which the ballpark operation's name also holds
    let names_up_to_a_comma: Vec<String> = names(&operations)
        .iter()
        .map(|name| name.split(", ").next().unwrap().to_string())
        .collect();
    assert_eq!(names_up_to_a_comma, projinfo_names(projinfo_file));
    operations
}

#[test]
fn etrs89_3d_to_each_proj_compound_crs_lists_its_proj_string_operation_as_projinfo_does() {
    for code in [
        "S_JTSK_BALTIC_HEIGHT",
        "S_JTSK_E_N_BALTIC_HEIGHT",
        "S_JTSK05_BALTIC_HEIGHT",
        "S_JTSK05_E_N_BALTIC_HEIGHT",
    ] {
        let target = create_coordinate_reference_system_of(CrsCode::Proj(code)).unwrap();
        let projinfo_file = format!(
            "projinfo/epsg_4937_to_proj_{}.txt",
            code.to_ascii_lowercase()
        );
        let operations = etrs89_3d_to_compound_listed_as_projinfo(&target, &projinfo_file);
        let proj_string_operation = format!("ETRS89_3D_TO_{code}");
        assert!(
            operations.iter().any(|operation| matches!(
                operation.operation(),
                CoordinateOperation::ProjString(found) if found.identifiers.iter().any(|identifier| identifier.code == proj_string_operation)
            )),
            "PROJ:{proj_string_operation} is not a candidate"
        );
    }
}

#[test]
fn compound_crs_without_identifier_named_as_a_proj_compound_crs_resolves_to_it_as_projinfo_does() {
    // projinfo -o PROJJSON -q EPSG:5513+8357, whose name only PROJ:S_JTSK_BALTIC_HEIGHT holds
    let target = Crs::from_projjson(&read(
        "s_jtsk_krovak_plus_baltic_1957_height_without_identifier.json",
    ))
    .unwrap();
    assert!(target.identifiers().is_empty());
    let operations = etrs89_3d_to_compound_listed_as_projinfo(
        &target,
        "projinfo/s_jtsk_krovak_plus_baltic_1957_height_without_identifier_from_epsg_4937.txt",
    );
    assert_eq!(
        operations[0].name(),
        "ETRS89 to S-JTSK / Krovak + Baltic 1957 height"
    );
}

#[test]
fn compound_crs_named_as_an_ignf_compound_crs_it_differs_from_lists_as_projinfo() {
    let mut target = Crs::from_projjson(&read(
        "s_jtsk_krovak_plus_baltic_1957_height_without_identifier.json",
    ))
    .unwrap();
    let Crs::Compound(compound) = &mut target else {
        panic!("EPSG:5513+8357 reads as a compound CRS");
    };
    // proj.db gives this name to IGNF:ATIGBONNE.BOURD alone, which is not equivalent, so getResolvedCRS keeps the CRS and intersects the extents of its components
    compound.name = "ATIG Bonne France Etat Major et NGF-BOURDALOUE".to_string();
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s EPSG:4937 -t @<that JSON with jq '.name = "ATIG Bonne France Etat Major et NGF-BOURDALOUE"'> --spatial-test intersects --grid-check known_available --summary
    etrs89_3d_to_compound_listed_as_projinfo(
        &target,
        "projinfo/s_jtsk_krovak_plus_baltic_1957_height_named_as_ignf_atigbonne_bourd_from_epsg_4937.txt",
    );
}

#[test]
fn projected_crs_whose_name_finds_a_spherical_iau_crs_lists_as_projinfo() {
    // EPSG:23030 without ids or usage, renamed to the name proj.db gives IAU_2015:49912 alone, a projected CRS on the spherical IAU_2015:49902
    let source =
        Crs::from_projjson(&read("ed50_utm_30n_renamed_mars_equirectangular.json")).unwrap();
    assert_lists_to_wgs84_as_projinfo(
        &source,
        "projinfo/ed50_utm_30n_renamed_mars_equirectangular_to_epsg_4326.txt",
    );
}

fn assert_lists_to_wgs84_as_projinfo(source: &Crs, projinfo_file: &str) {
    // PROJ_DATA=<proj.db and proj.ini> projinfo -s <source> -t EPSG:4326 --spatial-test intersects --grid-check known_available --summary
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(source, &crs(4326), &context).unwrap();
    assert_eq!(names(&operations), projinfo_names(projinfo_file));
}

#[test]
fn geographic_crs_without_identifiers_resolves_to_the_crs_of_its_name_as_projinfo_does() {
    // projinfo -o PROJJSON -q EPSG:4267 without its ids and usage, whose name only EPSG:4267 holds
    let source = Crs::from_projjson(&read("nad27_without_identifiers_or_usage.json")).unwrap();
    assert!(source.identifiers().is_empty());
    assert_lists_to_wgs84_as_projinfo(
        &source,
        "projinfo/nad27_without_identifiers_or_usage_to_epsg_4326.txt",
    );
}

#[test]
fn projected_crs_without_identifiers_resolves_to_the_crs_of_its_name_as_projinfo_does() {
    // projinfo -o PROJJSON -q EPSG:23030 without its ids and usage, whose name only EPSG:23030 holds, lists the 13 candidates that intersect its extent
    let source =
        Crs::from_projjson(&read("ed50_utm_30n_without_identifiers_or_usage.json")).unwrap();
    assert_lists_to_wgs84_as_projinfo(
        &source,
        "projinfo/ed50_utm_30n_without_identifiers_or_usage_to_epsg_4326.txt",
    );
}

#[test]
fn base_crs_without_identifiers_is_looked_up_by_name_in_the_search_as_projinfo_does() {
    // projinfo -o PROJJSON -q EPSG:5879 without its ids and usage and renamed, so only its base CRS name finds a registry CRS, EPSG:4475
    // projinfo lists only the ballpark when the base CRS is renamed too, as proj.db gives the datum name Cadastre 1997 to EPSG:1037 and an IGNF datum
    let source = Crs::from_projjson(&read(
        "cadastre_1997_utm_38s_renamed_without_identifiers_or_usage.json",
    ))
    .unwrap();
    let Crs::Projected(projected) = &source else {
        panic!("EPSG:5879 reads as a projected CRS");
    };
    assert!(projected.base_crs.identifiers().is_empty());
    assert_lists_to_wgs84_as_projinfo(
        &source,
        "projinfo/cadastre_1997_utm_38s_renamed_without_identifiers_or_usage_to_epsg_4326.txt",
    );
}

#[test]
fn geodetic_datum_without_identifier_is_looked_up_by_name_for_the_datum_pivot_as_projinfo_does() {
    // projinfo -o PROJJSON -q EPSG:4267 without its ids and usage, with the name NAD27 renamed, so only its datum name finds a registry object, EPSG:6267
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s @nad27_renamed_without_identifiers_or_usage.json -t EPSG:4326 --spatial-test intersects --grid-check known_available --summary lists the 78 NAD27 to WGS 84 transformations and the ballpark
    let source =
        Crs::from_projjson(&read("nad27_renamed_without_identifiers_or_usage.json")).unwrap();
    assert!(source.identifiers().is_empty());
    assert_lists_to_wgs84_as_projinfo(
        &source,
        "projinfo/nad27_renamed_without_identifiers_or_usage_to_epsg_4326.txt",
    );
}

fn assert_json_lists_to_wgs84_as_projinfo(stem: &str) {
    let source = Crs::from_projjson(&read(&format!("{stem}.json"))).unwrap();
    assert!(source.identifiers().is_empty());
    assert_lists_to_wgs84_as_projinfo(&source, &format!("projinfo/{stem}_to_epsg_4326.txt"));
}

#[test]
fn crs_whose_name_finds_a_crs_on_a_datum_alias_is_not_resolved_to_it_as_projinfo() {
    // projinfo -o PROJJSON EPSG:10785 without its id and usage: proj.db gives its name to EPSG:10178 as an alias, and the datum name IGb20 to EPSG:10178's datum IGS20
    assert_json_lists_to_wgs84_as_projinfo("igb20_without_identifier");
}

#[test]
fn datum_ensemble_named_as_its_datum_is_the_same_datum_as_projinfo() {
    // projinfo -o PROJJSON EPSG:4326 without its id and usage, renamed, with the datum ensemble named World Geodetic System 1984
    assert_json_lists_to_wgs84_as_projinfo("wgs84_renamed_on_renamed_ensemble");
}

#[test]
fn inverse_axis_order_change_keeps_its_name_as_projinfo_does() {
    // the first operation inverts Georgia Geodetic Datum (3D) to EPSG:4326, whose axis order change proj names the same in both directions
    assert_json_lists_to_wgs84_as_projinfo("georgia_renamed_on_datum_alias");
}

#[test]
fn operations_with_different_proj_strings_are_not_duplicates_as_projinfo() {
    // projinfo -o PROJJSON IGNF:FATU55FG without its id and usage: two of its operations differ only by +z_in=m +z_out=m
    assert_json_lists_to_wgs84_as_projinfo("fatu_huku_without_identifier");
}

#[test]
fn operations_with_one_proj_string_and_superseded_ones_list_as_projinfo() {
    // PSAD56 to SIRGAS-Chile 2002 (3) + PSAD56 to WGS 84 (17) writes the PROJ string of another candidate, and SAD69 to WGS 84 (5) has three replacements, not all of them found
    assert_candidates_match_projinfo(5362, 4326, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn pivot_search_from_an_ogc_crs_leaves_out_esri_operations_as_projinfo() {
    // projinfo -s OGC:CRS83 -t EPSG:4326 --spatial-test intersects --grid-check known_available --summary
    let source = create_coordinate_reference_system_of(CrsCode::Authority(AuthorityCode {
        authority: Authority::Ogc,
        code: "CRS83",
    }))
    .unwrap();
    assert_lists_projinfo_rows_between(
        &source,
        &crs(4326),
        "projinfo/ogc_crs83_to_epsg_4326.txt",
        OperationAuthority::Any,
    );
}

#[test]
fn operations_of_equal_area_and_accuracy_keep_the_order_of_proj_db_as_projinfo() {
    // projinfo -s @navd88_depth_without_identifier.json -t EPSG:4979 --spatial-test intersects --grid-check known_available -o PROJJSON gives source_crs an id in its third, fifth and last operation
    let source = Crs::from_projjson(&read("navd88_depth_without_identifier.json")).unwrap();
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&source, &crs(4979), &context).unwrap();
    let with_identified_source: Vec<usize> = operations
        .iter()
        .enumerate()
        .filter(|(_, operation)| !operation.operation().source_crs().identifiers().is_empty())
        .map(|(index, _)| index)
        .collect();
    assert_eq!(operations.len(), 16);
    assert_eq!(with_identified_source, [2, 4, 15]);
}

fn assert_lists_from_2010_to_2020_as_projinfo(source_file: &str, target: u32) {
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s @<source_file> --s_epoch 2010 -t EPSG:<target> --t_epoch 2020 --spatial-test intersects --grid-check known_available --summary
    let source = Crs::from_projjson(&read(source_file)).unwrap();
    assert!(source.identifiers().is_empty());
    let context = OperationContext {
        coordinate_epochs: Some(CoordinateEpochs {
            source: 2010.0,
            target: 2020.0,
        }),
        ..OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable)
    };
    let operations = create_operations(&source, &crs(target), &context).unwrap();
    let stem = source_file.trim_end_matches(".json");
    assert_eq!(
        names(&operations),
        projinfo_names(&format!(
            "projinfo/{stem}_at_2010_to_epsg_{target}_at_2020.txt"
        ))
    );
}

#[test]
fn geodetic_datum_without_identifier_is_looked_up_by_name_for_its_point_motion_as_projinfo_does() {
    // projinfo -o PROJJSON -q EPSG:8254 without its id, with the name NAD83(CSRS)v7 renamed, whose datum name finds EPSG:1198, and EPSG:9483 is the point motion of EPSG:8254 on that datum
    // projinfo lists "Canada velocity grid v7 from epoch 2010 to epoch 2020" and the ballpark
    assert_lists_from_2010_to_2020_as_projinfo(
        "nad83_csrs_v7_renamed_without_identifiers.json",
        8254,
    );
}

#[test]
fn geocentric_to_geographic_between_two_epochs_lists_a_ballpark_proj_based_operation_as_projinfo() {
    // projinfo 9.9.0 -s EPSG:8253 --s_epoch 2010 -t EPSG:8254 --t_epoch 2020 --spatial-test intersects --grid-check known_available -o PROJ --single-line, and the two codes swapped
    for (source, target, expected_names, ballpark_proj_string) in [
        (
            8253,
            8254,
            [
                "Conversion from NAD83(CSRS)v7 (geocentric) to NAD83(CSRS)v7 (geog3D) + Canada velocity grid v7 from epoch 2010 to epoch 2020",
                "Transformation from NAD83(CSRS)v7 to NAD83(CSRS)v7",
            ],
            "+proj=pipeline +step +inv +proj=cart +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=m +step +proj=axisswap +order=2,1",
        ),
        (
            8254,
            8253,
            [
                "Canada velocity grid v7 from epoch 2010 to epoch 2020 + Conversion from NAD83(CSRS)v7 (geog3D) to NAD83(CSRS)v7 (geocentric)",
                "Transformation from NAD83(CSRS)v7 to NAD83(CSRS)v7",
            ],
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +proj=cart +ellps=GRS80",
        ),
    ] {
        let context = OperationContext {
            coordinate_epochs: Some(CoordinateEpochs {
                source: 2010.0,
                target: 2020.0,
            }),
            ..OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable)
        };
        let operations = create_operations(&crs(source), &crs(target), &context).unwrap();
        assert_eq!(names(&operations), expected_names);
        let ballpark = &operations[1];
        assert!(ballpark.has_ballpark_transformation());
        assert_eq!(ballpark.accuracy(), None);
        assert_eq!(
            proj_string_text(ballpark.operation()).unwrap(),
            ballpark_proj_string
        );
    }
}

#[test]
fn first_step_to_a_candidate_crs_of_the_source_datum_is_searched_without_epochs_as_projinfo_does() {
    // projinfo -o PROJJSON -q EPSG:8254 without its id, with the name NAD83(CSRS)v7 renamed and the datum id EPSG:1198 added
    // findsOpsInRegistryWithIntermediate goes through EPSG:8254, and the step to it is searched without the 2010 and 2020 epochs, so no EPSG:9483 point motion joins the chain projinfo lists through NAD83(2011)
    assert_lists_from_2010_to_2020_as_projinfo(
        "nad83_csrs_v7_renamed_with_datum_identifier.json",
        4979,
    );
}

#[test]
fn projected_crs_with_its_identifier_and_no_usage_takes_the_registered_extent_as_projinfo_does() {
    // projinfo -o WKT1_GDAL --single-line -q EPSG:23030 has no extent, and projinfo lists 13 candidates from it where --crs-extent-use none lists 36
    let source = Crs::from_wkt(read("ed50_utm_30n_wkt1_gdal.wkt").trim_end()).unwrap();
    assert_lists_to_wgs84_as_projinfo(&source, "projinfo/ed50_utm_30n_wkt1_gdal_to_epsg_4326.txt");
}

#[test]
fn compound_crs_without_usage_takes_the_intersection_of_its_component_extents_as_projinfo_does() {
    // projinfo -s EPSG:23030+5782 builds the compound CRS from the two registered CRSs with their usages and none of its own
    let built = Crs::Compound(CompoundCrs {
        name: "ED50 / UTM zone 30N + Alicante height".to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components: vec![crs(23030), crs(5782)],
    });
    assert_lists_to_wgs84_as_projinfo(&built, "projinfo/epsg_23030_plus_5782_to_epsg_4326.txt");
    // projinfo -o PROJJSON -q EPSG:23030+5782 writes the components without usage, so only the identifier of EPSG:23030 gives an extent
    let from_projjson =
        Crs::from_projjson(&read("ed50_utm_30n_plus_alicante_height.json")).unwrap();
    assert_lists_to_wgs84_as_projinfo(
        &from_projjson,
        "projinfo/ed50_utm_30n_plus_alicante_height_to_epsg_4326.txt",
    );
}

#[test]
fn tokyo_to_wgs84_keeps_helmerts_that_differ_by_name_only_as_projinfo_does() {
    // EPSG:1230 and EPSG:1231 have the same method and parameters, and sort next to each other
    assert_candidates_match_projinfo(4301, 4326, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn rt90_to_etrs89_searches_through_sweref99_since_its_one_direct_operation_is_replaced() {
    // EPSG:1437's remarks name the operation that replaces it
    assert_candidates_match_projinfo(4124, 4258, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn geographic_3d_to_vertical_only_crs_runs_the_ballpark_as_cs2cs_with_proj_ini() {
    let (source, target) = (crs(4979), crs(5703));
    // echo 40 -100 100 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs EPSG:4979 EPSG:5703 prints "40.00 -100.00 100.00"
    let converted = CandidateOperations::new(&source, &target)
        .unwrap()
        .convert([40.0, -100.0, 100.0])
        .unwrap();
    assert_close_to(converted, [40.0, -100.0]);
    assert!(
        (converted[2] - 100.0).abs() <= METRE_TOLERANCE,
        "{converted:?}"
    );
    // cs2cs --only-best and cs2cs --no-ballpark stop with "cannot initialize transformation"
    for options in [
        CrsToCrsOptions {
            only_best: true,
            ..CrsToCrsOptions::default()
        },
        CrsToCrsOptions {
            allow_ballpark: false,
            ..CrsToCrsOptions::default()
        },
    ] {
        assert!(
            CandidateOperations::with_options(&source, &target, options).is_err(),
            "only_best {} allow_ballpark {}",
            options.only_best,
            options.allow_ballpark
        );
    }
}

fn assert_candidates_without_grids_rank_as_projinfo(source: u32, target: u32, expected: &[&str]) {
    // PROJ_DATA=<proj.db and proj.ini> projinfo -s EPSG:a -t EPSG:b --spatial-test intersects --grid-check discard_missing --summary
    let operations = CandidateOperations::new(&crs(source), &crs(target)).unwrap();
    let names: Vec<&str> = operations
        .operations()
        .map(CandidateOperation::name)
        .collect();
    assert_eq!(names, expected);
}

#[test]
fn wgs84_3d_to_mgi_and_evrf2000_austria_height_without_grids_ranks_the_ballpark_offset_first_as_projinfo_does()
 {
    // FilterResults::sort puts the ballpark offset's +proj=noop before the nine steps of each Helmert pipeline
    assert_candidates_without_grids_rank_as_projinfo(
        4979,
        9501,
        &[
            "Inverse of Transformation from EVRF2000 Austria height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction) + Inverse of Ballpark geographic offset from MGI to WGS 84",
            "Inverse of Transformation from EVRF2000 Austria height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction) + Inverse of MGI to WGS 84 (3)",
            "Inverse of Transformation from EVRF2000 Austria height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction) + Inverse of MGI to WGS 84 (8)",
        ],
    );
}

#[test]
fn wgs84_3d_to_hd72_eov_and_eoma_1980_height_without_grids_ranks_the_ballpark_offset_first_as_projinfo_does()
 {
    assert_candidates_without_grids_rank_as_projinfo(
        4979,
        10660,
        &[
            "Inverse of Transformation from EOMA 1980 height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction) + Inverse of Ballpark geographic offset from HD72 to WGS 84 + Egyseges Orszagos Vetuleti",
            "Inverse of Transformation from EOMA 1980 height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction) + Inverse of HD72 to WGS 84 (4) + Egyseges Orszagos Vetuleti",
            "Inverse of Transformation from EOMA 1980 height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction) + Inverse of HD72 to WGS 84 (3) + Egyseges Orszagos Vetuleti",
        ],
    );
}

#[test]
fn wgs84_3d_to_hd72_eov_and_eoma_1980_height_goes_back_through_hd72_as_projinfo_does() {
    // PROJ_DATA=<proj.db and proj.ini> projinfo -s EPSG:4979 -t EPSG:10660 --spatial-test intersects --grid-check known_available --summary
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&crs(4979), &crs(10660), &context).unwrap();
    let ballpark_vertical_to_hd72 = "Inverse of Transformation from EOMA 1980 height to HD72 (ballpark vertical transformation, without ellipsoid height to vertical height correction)";
    let ballpark_vertical_to_wgs84 = "Inverse of Transformation from EOMA 1980 height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction)";
    assert_eq!(
        names(&operations),
        [
            "Inverse of ETRS89-HUN [ETRF2000] to WGS 84 (1) + ETRS89-HUN [ETRF2000] to EOMA 1980 height (2) + Inverse of HD72 to ETRS89-HUN [ETRF2000] (2) + Egyseges Orszagos Vetuleti".to_string(),
            "Inverse of ETRS89-HUN [ETRF2000] to WGS 84 (1) + ETRS89-HUN [ETRF2000] to EOMA 1980 height (2) + Inverse of Ballpark geographic offset from HD72 to ETRS89-HUN [ETRF2000] + Egyseges Orszagos Vetuleti".to_string(),
            format!("{ballpark_vertical_to_hd72} + Inverse of Ballpark geographic offset from HD72 to WGS 84 + Egyseges Orszagos Vetuleti"),
            format!("{ballpark_vertical_to_wgs84} + Inverse of Ballpark geographic offset from HD72 to WGS 84 + Egyseges Orszagos Vetuleti"),
            format!("{ballpark_vertical_to_hd72} + Inverse of HD72 to WGS 84 (4) + Egyseges Orszagos Vetuleti"),
            format!("{ballpark_vertical_to_hd72} + Inverse of HD72 to WGS 84 (3) + Egyseges Orszagos Vetuleti"),
        ]
    );
}

#[test]
fn wgs84_3d_to_gda2020_and_avws_height_ranks_the_null_transformation_first_as_projinfo_does() {
    // PROJ_DATA=<proj.db and proj.ini> projinfo -s EPSG:4979 -t EPSG:9462 --spatial-test intersects --grid-check known_available --summary
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&crs(4979), &crs(9462), &context).unwrap();
    let ballpark_vertical = "Inverse of Transformation from AVWS height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction)";
    assert_eq!(
        names(&operations),
        [
            "Inverse of GDA2020 to WGS 84 (2) + GDA2020 to AVWS height (2)".to_string(),
            "WGS 84 to GDA2020 (3) + GDA2020 to AVWS height (2)".to_string(),
            format!("{ballpark_vertical} + WGS 84 to GDA2020 (4)"),
            format!("{ballpark_vertical} + Inverse of GDA2020 to WGS 84 (2)"),
            format!(
                "{ballpark_vertical} + Inverse of Ballpark geographic offset from GDA2020 to WGS 84"
            ),
            format!("{ballpark_vertical} + WGS 84 to GDA2020 (3)"),
        ]
    );
}

#[test]
fn wgs84_3d_to_gda94_and_ahd_height_names_the_horizontal_pair_that_cancels_as_projinfo_does() {
    // PROJ_DATA=<proj.db and proj.ini> projinfo -s EPSG:4979 -t EPSG:9464 --spatial-test intersects --grid-check known_available --summary
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&crs(4979), &crs(9464), &context).unwrap();
    let ballpark_vertical = "Inverse of Transformation from AHD height to GDA94 (ballpark vertical transformation, without ellipsoid height to vertical height correction)";
    let through_gda2020 = |first: &str, last: &str| {
        format!("{first} + GDA2020 to AHD height (1) + Inverse of {last}")
    };
    let null_to_gda2020 = "Inverse of GDA2020 to WGS 84 (2)";
    let helmert_to_gda2020 = "WGS 84 to GDA2020 (3)";
    assert_eq!(
        names(&operations),
        [
            through_gda2020(null_to_gda2020, "GDA94 to GDA2020 (1)"),
            "GDA2020 to AHD height (1) using GDA94 to GDA2020 (1)".to_string(),
            through_gda2020(null_to_gda2020, "GDA94 to GDA2020 (3)"),
            through_gda2020(null_to_gda2020, "GDA94 to GDA2020 (2)"),
            through_gda2020(helmert_to_gda2020, "GDA94 to GDA2020 (3)"),
            through_gda2020(helmert_to_gda2020, "GDA94 to GDA2020 (2)"),
            "Inverse of GDA94 to WGS 84 (1) + GDA94 to AHD height (49)".to_string(),
            "Inverse of GDA94 to WGS 84 (2) + GDA94 to AHD height (49)".to_string(),
            through_gda2020(null_to_gda2020, "GDA94 to GDA2020 (5)"),
            through_gda2020(helmert_to_gda2020, "GDA94 to GDA2020 (5)"),
            through_gda2020(null_to_gda2020, "GDA94 to GDA2020 (4)"),
            through_gda2020(helmert_to_gda2020, "GDA94 to GDA2020 (4)"),
            through_gda2020(
                null_to_gda2020,
                "Ballpark geographic offset from GDA94 to GDA2020"
            ),
            through_gda2020(
                helmert_to_gda2020,
                "Ballpark geographic offset from GDA94 to GDA2020"
            ),
            format!("{ballpark_vertical} + Inverse of GDA94 to WGS 84 (3)"),
            format!("{ballpark_vertical} + Inverse of GDA94 to WGS 84 (1)"),
            format!(
                "{ballpark_vertical} + Inverse of Ballpark geographic offset from GDA94 to WGS 84"
            ),
            format!("{ballpark_vertical} + Inverse of GDA94 to WGS 84 (2)"),
        ]
    );
}

#[test]
fn wgs84_3d_to_and_from_wgs84_and_egm96_height_drops_the_geoid_model_to_the_compound_as_projinfo_does()
 {
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s EPSG:4979 -t EPSG:9707 --spatial-test intersects --grid-check known_available --summary, then with -s and -t swapped
    // projinfo -o PROJ writes the same pipeline for EPSG:9708 and EPSG:10084, so removeDuplicateOps drops EPSG:9708
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let ballpark_vertical = "Transformation from EGM96 height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction)";
    assert_eq!(
        names(&create_operations(&crs(4979), &crs(9707), &context).unwrap()),
        [
            "WGS 84 to EGM96 height (1)".to_string(),
            format!("Inverse of {ballpark_vertical}"),
        ]
    );
    assert_eq!(
        names(&create_operations(&crs(9707), &crs(4979), &context).unwrap()),
        [
            "Inverse of WGS 84 to EGM96 height (1)".to_string(),
            ballpark_vertical.to_string(),
        ]
    );
}

#[test]
fn tm35fin_n60_to_n2000_candidates_through_a_projected_interpolation_crs_rank_by_pipeline_steps_as_projinfo()
 {
    // FilterResults::sort ranks the operations of unknown accuracy by the 6, 7 and 12 steps of their PROJ strings, which read the N60 to N2000 TIN in KKJ / Finland Uniform Coordinate System
    assert_candidates_match_projinfo(3902, 3903, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn utm_15n_cgvd2013a_2010_to_cgvd2013a_2002_candidates_rank_by_velocity_grid_pipeline_steps_as_projinfo()
 {
    // FilterResults::sort ranks the second candidate, whose PROJ string has 8 steps, before the 13 step third and fourth, which share its area and unknown accuracy and have shorter names
    assert_candidates_match_projinfo(9715, 20037, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn s_jtsk_ferro_krovak_to_mgi_through_a_longitude_rotation_stores_accuracy_zero_as_projinfo() {
    // PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF projinfo -s EPSG:2065 -t EPSG:4312 --spatial-test intersects --grid-check known_available --summary prints "unknown id, Inverse of Krovak + Transformation from S-JTSK (Ferro) to MGI, 0 m, World, has ballpark transformation", and -o PROJJSON writes "accuracy": "0" on that chain and on its second step
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&crs(2065), &crs(4312), &context).unwrap();
    let chain = operations
        .iter()
        .find(|operation| {
            operation.name() == "Inverse of Krovak + Transformation from S-JTSK (Ferro) to MGI"
        })
        .unwrap_or_else(|| panic!("{:#?}", names(&operations)));
    assert_eq!(chain.operation().accuracies(), ["0"]);
    assert_eq!(chain.accuracy(), Some(0.0));
    let projjson: serde_json::Value =
        serde_json::from_str(&chain.operation().to_projjson().unwrap()).unwrap();
    assert_eq!(projjson["accuracy"], "0");
    assert_eq!(projjson["steps"][1]["accuracy"], "0");
}

#[derive(Debug, Default)]
struct Expectations {
    count: Option<usize>,
    names: Vec<(usize, String)>,
    inverse_names: Vec<(usize, String)>,
    codes: Vec<(usize, u32)>,
    accuracies: Vec<(usize, String)>,
    ballpark: Vec<usize>,
}

struct Cursor<'a> {
    text: &'a str,
}

impl<'a> Cursor<'a> {
    fn skip_space(&mut self) {
        self.text = self.text.trim_start();
    }

    fn literals(&mut self) -> String {
        // c++ joins adjacent string literals
        let mut joined = String::new();
        loop {
            self.skip_space();
            let Some(rest) = self.text.strip_prefix('"') else {
                return joined;
            };
            let end = rest.find('"').expect("string literal is closed");
            joined.push_str(&rest[..end]);
            self.text = &rest[end + 1..];
        }
    }

    fn number(&mut self) -> &'a str {
        self.skip_space();
        let end = self
            .text
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(self.text.len());
        let digits = &self.text[..end];
        self.text = &self.text[end..];
        digits
    }
}

fn index_after(text: &str, prefix: &str) -> Option<(usize, String)> {
    let rest = text.strip_prefix(prefix)?;
    let end = rest.find(']')?;
    Some((rest[..end].parse().ok()?, rest[end + 1..].to_string()))
}

fn expectations(block: &str) -> Expectations {
    // reads PROJ's EXPECT_EQ and ASSERT_EQ lines on a list of operations
    let mut found = Expectations::default();
    let mut text = block;
    while let Some(position) = text.find("list") {
        text = &text[position..];
        if let Some(rest) = text.strip_prefix("list.size(),") {
            let preceding = &block[..block.len() - text.len()];
            let mut cursor = Cursor { text: rest };
            let count = cursor.number().parse().expect("a count");
            if preceding.trim_end().ends_with("ASSERT_EQ(") {
                found.count = Some(count);
            }
            text = cursor.text;
            continue;
        }
        let Some((index, rest)) = index_after(text, "list[") else {
            text = &text["list".len()..];
            continue;
        };
        let mut cursor = Cursor { text: &rest };
        if let Some(after) = rest.strip_prefix("->nameStr(),") {
            cursor.text = after;
            found.names.push((index, cursor.literals()));
        } else if let Some(after) = rest.strip_prefix("->inverse()->nameStr(),") {
            cursor.text = after;
            found.inverse_names.push((index, cursor.literals()));
        } else if let Some(after) = rest.strip_prefix("->getEPSGCode(),") {
            cursor.text = after;
            found
                .codes
                .push((index, cursor.number().parse().expect("a code")));
        } else if let Some(after) =
            rest.strip_prefix("->coordinateOperationAccuracies()[0]->value(),")
        {
            cursor.text = after;
            found.accuracies.push((index, cursor.literals()));
        } else if rest.starts_with("->hasBallparkTransformation()") {
            found.ballpark.push(index);
        }
        let consumed = rest.len() - cursor.text.len();
        let rest_offset = text.len() - rest.len();
        text = &text[rest_offset + consumed.max(1)..];
    }
    found
}

fn proj_test_blocks(test: &str) -> Vec<Expectations> {
    // each createOperations call in a test of PROJ's test_operationfactory.cpp opens a block of assertions
    let text = read(&format!("test_operationfactory/{test}.cpp"));
    text.split("createOperations(")
        .skip(1)
        .map(expectations)
        .collect()
}

fn epsg_code(operation: &CandidateOperation) -> Option<u32> {
    operation
        .operation()
        .identifiers()
        .iter()
        .find(|identifier| identifier.code_space == "EPSG")
        .and_then(|identifier| identifier.code.parse().ok())
}

fn assert_expectations(operations: &[CandidateOperation], expected: &Expectations) {
    let listed = names(operations);
    if let Some(count) = expected.count {
        assert_eq!(operations.len(), count, "{listed:#?}");
    }
    for (index, name) in &expected.names {
        assert_eq!(&listed[*index], name, "{listed:#?}");
    }
    for (index, name) in &expected.inverse_names {
        let inverse = operations[*index].inverse().unwrap();
        assert_eq!(inverse.name(), name);
    }
    for (index, code) in &expected.codes {
        assert_eq!(epsg_code(&operations[*index]), Some(*code), "{listed:#?}");
    }
    for (index, accuracy) in &expected.accuracies {
        assert_eq!(
            operations[*index].operation().accuracies(),
            std::slice::from_ref(accuracy),
            "{listed:#?}"
        );
    }
    for index in &expected.ballpark {
        assert!(
            operations[*index].has_ballpark_transformation(),
            "{listed:#?}"
        );
    }
}

fn epsg_context() -> OperationContext {
    OperationContext::new(OperationAuthority::Epsg)
}

fn check_proj_test(test: &str, pairs_and_contexts: &[(u32, u32, OperationContext)]) {
    let blocks = proj_test_blocks(test);
    assert_eq!(blocks.len(), pairs_and_contexts.len(), "{test}");
    for ((source, target, context), expected) in pairs_and_contexts.iter().zip(&blocks) {
        let operations = create_operations(&crs(*source), &crs(*target), context)
            .unwrap_or_else(|e| panic!("{test} EPSG:{source} to EPSG:{target}: {e}"));
        assert_expectations(&operations, expected);
    }
}

#[test]
fn excerpts_parse_into_assertions() {
    let blocks = proj_test_blocks("geogCRS_to_geogCRS_context_default");
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].count, Some(3));
    assert_eq!(blocks[0].codes, [(0, 15994), (1, 1644)]);
    assert_eq!(blocks[0].names.len(), 2);
    assert_eq!(blocks[1].names[0].0, 0);
}

#[test]
fn proj_geog_to_geog_context_default() {
    let context = OperationContext {
        spatial_criterion: SpatialCriterion::PartialIntersection,
        intermediate_crs_use: IntermediateCrsUse::Never,
        ..epsg_context()
    };
    check_proj_test(
        "geogCRS_to_geogCRS_context_default",
        &[(4179, 4258, context.clone()), (4258, 4179, context)],
    );
}

#[test]
fn proj_geog_to_geog_context_filter_accuracy() {
    let within = |desired_accuracy| OperationContext {
        desired_accuracy: Some(desired_accuracy),
        spatial_criterion: SpatialCriterion::PartialIntersection,
        ..epsg_context()
    };
    check_proj_test(
        "geogCRS_to_geogCRS_context_filter_accuracy",
        &[(4179, 4258, within(1.0)), (4179, 4258, within(0.9))],
    );
}

#[test]
fn proj_geog_to_geog_context_filter_bbox() {
    let around = |margin: f64| OperationContext {
        area_of_interest: Some(
            AreaOfUse::from_bounding_box(
                20.26 - margin,
                43.44 - margin,
                31.41 + margin,
                48.27 + margin,
            )
            .unwrap(),
        ),
        ..epsg_context()
    };
    check_proj_test(
        "geogCRS_to_geogCRS_context_filter_bbox",
        &[
            (4179, 4258, around(0.0)),
            (4179, 4258, around(-0.1)),
            (4179, 4258, around(0.1)),
        ],
    );
}

#[test]
fn proj_geog_to_geog_context_incompatible_area() {
    check_proj_test(
        "geogCRS_to_geogCRS_context_incompatible_area",
        &[(4267, 4258, epsg_context())],
    );
}

#[test]
fn proj_geog_to_geog_longitude_rotation_context() {
    check_proj_test(
        "geogCRS_to_geogCRS_longitude_rotation_context",
        &[(4807, 4275, epsg_context())],
    );
}

#[test]
fn proj_geog_to_geog_context_lonlat_vs_latlon_crs() {
    let context = OperationContext {
        grid_availability: GridAvailabilityUse::IgnoreGridAvailability,
        spatial_criterion: SpatialCriterion::PartialIntersection,
        ..epsg_context()
    };
    check_proj_test(
        "geogCRS_to_geogCRS_context_lonlat_vs_latlon_crs",
        &[(4749, 10310, context)],
    );
}

#[test]
fn proj_geog_to_geog_concatenated_operation_egypt_1907_to_wgs84() {
    check_proj_test(
        "geogCRS_to_geogCRS_context_concatenated_operation_Egypt1907_to_WGS84",
        &[(4229, 4326, epsg_context())],
    );
}

#[test]
fn proj_geog_to_geog_geographic_offset_context() {
    check_proj_test(
        "geogCRS_to_geogCRS_geographic_offset_context",
        &[(4120, 4121, epsg_context())],
    );
}

#[test]
fn proj_geographic_to_geocentric_same_datum_context() {
    check_proj_test(
        "geocentricCRS_to_geogCRS_same_datum_context",
        &[(4326, 4978, epsg_context())],
    );
}

#[test]
fn proj_geocentric_to_geocentric_different_datum_context() {
    check_proj_test(
        "geocentricCRS_to_geocentricCRS_different_datum_context",
        &[(4919, 4896, epsg_context())],
    );
}

#[test]
fn proj_geocentric_to_geographic_same_datum_context() {
    check_proj_test(
        "geogCRS_geocentricCRS_same_datum_to_context",
        &[(4978, 4326, epsg_context())],
    );
}

#[test]
fn proj_projected_to_projected_context_compatible_area_bis() {
    check_proj_test(
        "projCRS_to_projCRS_context_compatible_area_bis",
        &[(3844, 32634, epsg_context())],
    );
}

#[test]
fn proj_projected_to_projected_context_incompatible_areas() {
    check_proj_test(
        "projCRS_to_projCRS_context_incompatible_areas",
        &[(32631, 32633, epsg_context())],
    );
}

#[test]
fn proj_projected_to_projected_context_incompatible_areas_ballpark() {
    check_proj_test(
        "projCRS_to_projCRS_context_incompatible_areas_ballpark",
        &[(26711, 3034, epsg_context())],
    );
}

#[test]
fn proj_amersfoort_rd_new_to_wgs84() {
    check_proj_test(
        "transform_from_amersfoort_rd_new_to_epsg_4326",
        &[(28992, 4326, epsg_context())],
    );
}

fn numbers(line: &str) -> Vec<f64> {
    line.split_whitespace()
        .map(|value| value.parse().unwrap_or_else(|e| panic!("{value:?}: {e}")))
        .collect()
}

struct Cs2csCase {
    input: [f64; 3],
    epoch: Option<f64>,
    expected: Vec<f64>,
}

fn cs2cs_cases(pair: &str) -> Vec<Cs2csCase> {
    // printf the input | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:a EPSG:b > the .cs2cs file
    let inputs = read(&format!("cs2cs/{pair}.input"));
    let outputs = read(&format!("cs2cs/{pair}.cs2cs"));
    inputs
        .lines()
        .zip(outputs.lines())
        .map(|(input, output)| {
            let input = numbers(input);
            Cs2csCase {
                input: [input[0], input[1], input.get(2).copied().unwrap_or(0.0)],
                epoch: input.get(3).copied(),
                expected: numbers(output),
            }
        })
        .collect()
}

fn assert_matches_cs2cs(operations: &CandidateOperations, pair: &str, tolerance: f64) {
    let cases = cs2cs_cases(pair);
    assert!(!cases.is_empty());
    for case in cases {
        let converted = operations
            .convert(case.input)
            .unwrap_or_else(|e| panic!("{pair} {:?}: {e}", case.input));
        for (value, expected) in converted.iter().zip(&case.expected).take(2) {
            let error = (value - expected).abs();
            assert!(
                error <= tolerance,
                "{pair} {:?}: got {converted:?}, cs2cs {:?}",
                case.input,
                case.expected
            );
        }
    }
}

// about a millimetre of latitude
const DEGREE_TOLERANCE: f64 = 1e-8;
const METRE_TOLERANCE: f64 = 1e-3;

fn epsg(source: u32, target: u32) -> CandidateOperations {
    CandidateOperations::from_epsg(source, target)
        .unwrap_or_else(|e| panic!("EPSG:{source} to EPSG:{target}: {e}"))
}

#[test]
fn nad83_to_wgs84_matches_cs2cs() {
    assert_matches_cs2cs(
        &epsg(4269, 4326),
        "epsg_4269_to_epsg_4326",
        DEGREE_TOLERANCE,
    );
}

#[test]
fn ntf_paris_in_grads_to_wgs84_matches_cs2cs() {
    assert_matches_cs2cs(
        &epsg(4807, 4326),
        "epsg_4807_to_epsg_4326",
        DEGREE_TOLERANCE,
    );
}

#[test]
fn s_jtsk_ferro_krovak_to_mgi_runs_the_longitude_rotation_chain_as_cs2cs() {
    // pj_get_suggested_operation reads the stored accuracies, and the longitude rotation chain's 0 beats the 2.5 m of the three Helmert chains
    assert_matches_cs2cs(
        &epsg(2065, 4312),
        "epsg_2065_to_epsg_4312",
        DEGREE_TOLERANCE,
    );
}

#[test]
fn etrs89_to_wgs84_matches_cs2cs() {
    assert_matches_cs2cs(
        &epsg(4258, 4326),
        "epsg_4258_to_epsg_4326",
        DEGREE_TOLERANCE,
    );
}

#[test]
fn british_national_grid_to_wgs84_matches_cs2cs() {
    assert_matches_cs2cs(
        &epsg(27700, 4326),
        "epsg_27700_to_epsg_4326",
        DEGREE_TOLERANCE,
    );
}

#[test]
fn lambert_93_to_utm_31n_matches_cs2cs() {
    assert_matches_cs2cs(
        &epsg(2154, 32631),
        "epsg_2154_to_epsg_32631",
        METRE_TOLERANCE,
    );
}

#[test]
fn ed50_to_mgi_through_a_pivot_matches_cs2cs() {
    let operations = epsg(4230, 4312);
    assert!(
        operations
            .operations()
            .all(|operation| operation.name().contains(" + ")),
        "{:?}",
        operations
            .operations()
            .map(CandidateOperation::name)
            .collect::<Vec<_>>()
    );
    assert_matches_cs2cs(&operations, "epsg_4230_to_epsg_4312", DEGREE_TOLERANCE);
}

#[test]
fn itrf2014_to_etrf2014_at_an_epoch_matches_cs2cs() {
    let (source, target) = (crs(9000), crs(9069));
    let cases = cs2cs_cases("epsg_9000_to_epsg_9069");
    let epoch = cases[0].epoch.expect("the input carries an epoch");
    let operations = CandidateOperations::at_epoch(&source, &target, epoch).unwrap();
    assert_matches_cs2cs(&operations, "epsg_9000_to_epsg_9069", DEGREE_TOLERANCE);
    assert!(
        operations
            .operations()
            .any(|operation| operation.name().contains("ITRF2014 to ETRF2014"))
    );
}

#[test]
fn itrf2014_to_gda2020_at_an_epoch_matches_cs2cs() {
    let cases = cs2cs_cases("epsg_9000_to_epsg_7844");
    let epoch = cases[0].epoch.expect("the input carries an epoch");
    let operations = CandidateOperations::at_epoch(&crs(9000), &crs(7844), epoch).unwrap();
    assert!(
        operations
            .operations()
            .any(|operation| operation.name().contains("ITRF2014 to GDA2020 (1)"))
    );
    assert_matches_cs2cs(&operations, "epsg_9000_to_epsg_7844", DEGREE_TOLERANCE);
}

#[test]
fn time_specific_helmert_refuses_another_epoch_as_cs2cs_refuses_and_runs_at_its_own() {
    // printf '-4646854.0 2553300.0 -3534542.0 2025.0\n' | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 6 EPSG:7789 EPSG:8227 prints "*\t* inf 2025.0"
    let point = [-4_646_854.0, 2_553_300.0, -3_534_542.0];
    let at_2025 = CandidateOperations::at_epoch(&crs(7789), &crs(8227), 2025.0).unwrap();
    assert_eq!(
        at_2025.operations().next().unwrap().name(),
        "ITRF2014 to IGS14 (1)"
    );
    let error = at_2025.convert(point).unwrap_err().to_string();
    assert!(error.contains("2010") && error.contains("2025"), "{error}");
    // proj.db gives EPSG:9032 the transformation reference epoch 2010.0, and projinfo -o PROJ -q --single-line on its PROJJSON under the method Position Vector transformation (geocen), EPSG:1033, without the reference epoch writes +proj=noop
    let at_2010 = CandidateOperations::at_epoch(&crs(7789), &crs(8227), 2010.0).unwrap();
    let converted = at_2010.convert(point).unwrap();
    for (value, expected) in converted.iter().zip(point) {
        assert!((value - expected).abs() <= METRE_TOLERANCE, "{converted:?}");
    }
}

#[test]
fn time_specific_helmert_leaves_another_epoch_to_the_ballpark_candidate_as_cs2cs_does() {
    // printf '-4646854.0 2553300.0 -3534542.0 2025.0\n' | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 6 EPSG:4922 EPSG:7677 prints the point unchanged from the ballpark candidate
    let point = [-4_646_854.0, 2_553_300.0, -3_534_542.0];
    let at_2025 = CandidateOperations::at_epoch(&crs(4922), &crs(7677), 2025.0).unwrap();
    let converted = at_2025.convert(point).unwrap();
    for (value, expected) in converted.iter().zip(point) {
        assert!((value - expected).abs() <= METRE_TOLERANCE, "{converted:?}");
    }
    // proj.db gives EPSG:7702 the transformation reference epoch 2002.0, and cct -d 6 +proj=helmert +x=-1.07 +y=-0.03 +z=0.02 +rx=0 +ry=0 +rz=-0.13 +s=-0.22 +convention=coordinate_frame, which projinfo -o PROJ writes for EPSG:7702's PROJJSON under the method Coordinate Frame rotation (geocen), EPSG:1032, without the reference epoch, prints this, where cs2cs at 2002.0 prints the point unchanged as EPSG:7702 raises "Unimplemented"
    let expected = [-4_646_855.656_929, 2_553_296.479_559, -3_534_541.202_401];
    let at_2002 = CandidateOperations::at_epoch(&crs(4922), &crs(7677), 2002.0).unwrap();
    assert_eq!(
        at_2002.operations().next().unwrap().name(),
        "PZ-90 to PZ-90.02 (1)"
    );
    let converted = at_2002.convert(point).unwrap();
    for (value, expected) in converted.iter().zip(expected) {
        assert!((value - expected).abs() <= METRE_TOLERANCE, "{converted:?}");
    }
}

#[test]
fn time_specific_helmert_at_another_epoch_falls_through_to_the_time_dependent_operation_as_cs2cs() {
    let point = [-4_780_000.0, 433_000.0, -4_162_000.0];
    // printf '-4780000 433000 -4162000 2025\n' | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 6 EPSG:4917 EPSG:4918, and the same with EPSG:4918 EPSG:4917, through EPSG:9079, as EPSG:9027's transformation reference epoch is 1988.0
    let cases = [
        (
            4917,
            4918,
            [-4_780_000.034_242, 433_000.017_099, -4_162_000.102_248],
        ),
        (
            4918,
            4917,
            [-4_779_999.965_758, 432_999.982_901, -4_161_999.897_752],
        ),
    ];
    for (source, target, expected) in cases {
        let operations = CandidateOperations::at_epoch(&crs(source), &crs(target), 2025.0).unwrap();
        let converted = operations.convert(point).unwrap();
        for (value, expected) in converted.iter().zip(expected) {
            assert!((value - expected).abs() <= 1e-6, "{converted:?}");
        }
    }
}

#[test]
fn time_dependent_registry_operation_runs_at_its_epoch_as_cct() {
    // printf '4027894.006 307045.600 4919474.910 2025.0\n' | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cct -d 6 $(projinfo -k operation EPSG:8366 -o PROJ -q --single-line)
    let expected = [4_027_894.503_186, 307_044.985_708, 4_919_474.541_262];
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(8366))
        .unwrap()
        .at_epoch(2025.0);
    let converted = operation
        .convert([4_027_894.006, 307_045.600, 4_919_474.910])
        .unwrap();
    for (value, expected) in converted.iter().zip(expected) {
        assert!((value - expected).abs() <= METRE_TOLERANCE, "{converted:?}");
    }
}

#[test]
fn velocity_grid_operation_without_its_grid_names_the_grid() {
    let operation = CandidateOperation::from_registry(OperationCode::Epsg(10522)).unwrap();
    let error = operation
        .convert([60.0, -100.0, 100.0])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("not registered") && error.contains("NAD83v70VG"),
        "{error}"
    );
}

#[test]
fn time_dependent_operation_without_an_epoch_runs_at_its_reference_epoch_as_cs2cs() {
    // echo "50 10 0" | cs2cs -d 9 EPSG:9000 EPSG:9069 with PROJ 9.9.0, which runs ITRF2014 to ETRF2014 (2)
    let operations = CandidateOperations::new(&crs(9000), &crs(9069)).unwrap();
    assert!(
        operations
            .operations()
            .any(|operation| operation.name().contains("ITRF2014 to ETRF2014"))
    );
    let converted = operations.convert([50.0, 10.0, 0.0]).unwrap();
    assert_close_to(converted, [49.999_997_039, 9.999_994_294]);
}

#[test]
fn point_outside_every_operation_area_gets_the_fallback_answer_as_cs2cs() {
    assert_matches_cs2cs(
        &epsg(4269, 4326),
        "epsg_4269_to_epsg_4326_outside",
        DEGREE_TOLERANCE,
    );
}

fn epsg_with_options(source: u32, target: u32, options: CrsToCrsOptions) -> CandidateOperations {
    CandidateOperations::with_options(&crs(source), &crs(target), options)
        .unwrap_or_else(|e| panic!("EPSG:{source} to EPSG:{target}: {e}"))
}

fn assert_close_to(converted: [f64; 3], expected: [f64; 2]) {
    for (value, expected) in converted.iter().zip(expected) {
        assert!(
            (value - expected).abs() <= DEGREE_TOLERANCE,
            "got {converted:?}, cs2cs {expected:?}"
        );
    }
}

// NAD27 in Montana, inside the NADCON5 grid's area, and in Germany, outside every non-ballpark NAD27 to NAD83 operation's area
const NAD27_MONTANA: [f64; 3] = [45.25919444444, -111.5, 0.0];
const NAD27_GERMANY: [f64; 3] = [50.0, 10.0, 0.0];

#[test]
fn nad27_to_nad83_without_grids_leaves_out_the_nadcon5_operation_as_cs2cs() {
    // printf '45.25919444444 -111.5\n50 10\n' | PROJ_DEBUG=2 PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4267 EPSG:4269 uses NAD27 to WGS 84 (6) + Inverse of NAD83 to WGS 84 (1) in Montana, then the ballpark offset
    // the same with PROJ_DATA=<proj.db only> first tries NAD27 to NAD83 (7), fails on its missing NADCON5 grid and retries, printing the same coordinates
    let operations = epsg(4267, 4269);
    assert!(
        operations
            .operations()
            .all(|operation| operation.name() != "NAD27 to NAD83 (7)")
    );
    assert_close_to(
        operations.convert(NAD27_MONTANA).unwrap(),
        [45.259088880479, -111.500837262785],
    );
    assert_close_to(operations.convert(NAD27_GERMANY).unwrap(), [50.0, 10.0]);
}

#[test]
fn nad27_to_nad83_without_ballpark_falls_back_on_a_helmert_operation_as_cs2cs() {
    // printf '45.25919444444 -111.5\n50 10\n' | cs2cs --no-ballpark -d 12 EPSG:4267 EPSG:4269, PROJ_DATA=<proj.db and proj.ini>
    let operations = epsg_with_options(
        4267,
        4269,
        CrsToCrsOptions {
            allow_ballpark: false,
            ..CrsToCrsOptions::default()
        },
    );
    assert!(
        operations
            .operations()
            .all(|operation| !operation.has_ballpark_transformation())
    );
    assert_close_to(
        operations.convert(NAD27_MONTANA).unwrap(),
        [45.259088880479, -111.500837262785],
    );
    assert_close_to(
        operations.convert(NAD27_GERMANY).unwrap(),
        [49.998851837716, 10.002194415578],
    );
}

#[test]
fn nad27_to_nad83_with_only_best_raises_on_the_missing_nadcon5_grid_as_cs2cs() {
    // printf '45.25919444444 -111.5\n50 10\n' | cs2cs --only-best -d 12 EPSG:4267 EPSG:4269, PROJ_DATA=<proj.db and proj.ini>, refuses Montana naming NAD27 to NAD83 (7)
    let operations = epsg_with_options(
        4267,
        4269,
        CrsToCrsOptions {
            only_best: true,
            ..CrsToCrsOptions::default()
        },
    );
    let error = operations.convert(NAD27_MONTANA).unwrap_err();
    assert!(
        matches!(&error, Error::OperationNotExecutable { operation, .. } if operation == "NAD27 to NAD83 (7)"),
        "{error}"
    );
    assert_close_to(operations.convert(NAD27_GERMANY).unwrap(), [50.0, 10.0]);
}

#[test]
fn nad27_to_etrs89_without_ballpark_raises_at_construction_as_cs2cs() {
    // echo "50 10" | cs2cs --no-ballpark -d 12 EPSG:4267 EPSG:4258, PROJ_DATA=<proj.db and proj.ini>, exits 3 with "cannot initialize transformation"
    let no_ballpark = CrsToCrsOptions {
        allow_ballpark: false,
        ..CrsToCrsOptions::default()
    };
    let error = CandidateOperations::with_options(&crs(4267), &crs(4258), no_ballpark)
        .err()
        .expect("EPSG:4267 to EPSG:4258 has only a ballpark operation");
    assert!(matches!(error, Error::NoOperation { .. }), "{error}");
}

#[test]
fn nad27_76_to_nad83_without_ballpark_or_grid_raises_at_construction_as_cs2cs() {
    // echo "45 -80" | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs --no-ballpark -d 12 EPSG:4608 EPSG:4269 exits 3 with "cannot initialize transformation"
    // the same with PROJ_DATA=<proj.db only> builds NAD27(76) to NAD83 (1) and prints "*\t* inf" for the missing ca_nrc_MAY76V20.tif
    let no_ballpark = CrsToCrsOptions {
        allow_ballpark: false,
        ..CrsToCrsOptions::default()
    };
    let error = CandidateOperations::with_options(&crs(4608), &crs(4269), no_ballpark)
        .err()
        .expect("EPSG:4608 to EPSG:4269 has only an operation whose grid is missing");
    assert!(matches!(error, Error::NoOperation { .. }), "{error}");
}

fn projinfo_id(operation: &CandidateOperation) -> String {
    // projinfo's outputOperationSummary prints the first identifier as codeSpace:code, or "unknown id"
    match operation.operation().identifiers().first() {
        Some(identifier) => format!("{}:{}", identifier.code_space, identifier.code),
        None => "unknown id".to_string(),
    }
}

fn assert_lists_projinfo_rows(source: u32, target: u32, file: &str, authority: OperationAuthority) {
    assert_lists_projinfo_rows_between(&crs(source), &crs(target), file, authority);
}

fn assert_lists_projinfo_rows_between(
    source: &Crs,
    target: &Crs,
    file: &str,
    authority: OperationAuthority,
) {
    let projinfo = read(file);
    // projinfo --summary prints "id, name, accuracy, area" after a count line
    let projinfo_rows: Vec<&str> = projinfo
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("Candidate operations found"))
        .collect();
    let context = OperationContext {
        authority,
        ..OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable)
    };
    let operations = create_operations(source, target, &context).unwrap();
    assert_eq!(
        operations.len(),
        projinfo_rows.len(),
        "{:#?}",
        names(&operations)
    );
    for (operation, row) in operations.iter().zip(&projinfo_rows) {
        let id_and_name = format!("{}, {}, ", projinfo_id(operation), operation.name());
        assert!(
            row.starts_with(&id_and_name),
            "{id_and_name:?} does not start {row:?}"
        );
    }
}

#[test]
fn vertical_to_geographic_3d_from_epsg_lists_the_operations_projinfo_lists() {
    // projinfo -s EPSG:5703 -t EPSG:4979 --spatial-test intersects --authority EPSG --summary
    assert_lists_projinfo_rows(
        5703,
        4979,
        "projinfo/epsg_5703_to_epsg_4979_authority_epsg.txt",
        OperationAuthority::Epsg,
    );
}

#[test]
fn vertical_to_geographic_3d_from_any_authority_lists_as_projinfo() {
    // projinfo -s EPSG:5703 -t EPSG:4979 --spatial-test intersects --summary
    assert_lists_projinfo_rows(
        5703,
        4979,
        "projinfo/epsg_5703_to_epsg_4979_any_authority.txt",
        OperationAuthority::Any,
    );
}

#[test]
fn proj_twin_of_a_deprecated_vertical_operation_lists_as_projinfo() {
    // projinfo -s EPSG:9245 -t EPSG:20034 --spatial-test intersects --summary, whose first row is PROJ:EPSG_10116_WITH_NAD83CSRSV7_INTERPOLATION
    assert_lists_projinfo_rows(
        9245,
        20034,
        "projinfo/epsg_9245_to_epsg_20034_any_authority.txt",
        OperationAuthority::Any,
    );
}

fn authority_crs(authority: Authority, code: &'static str) -> Crs {
    create_coordinate_reference_system_of(CrsCode::Authority(AuthorityCode { authority, code }))
        .unwrap_or_else(|e| panic!("{}:{code}: {e}", authority.name()))
}

#[test]
fn esri_crs_lists_its_esri_operations_as_projinfo() {
    // projinfo -s ESRI:37241 -t EPSG:4326 --spatial-test intersects --grid-check known_available --summary lists 14 ESRI Helmert transformations
    assert_lists_projinfo_rows_between(
        &authority_crs(Authority::Esri, "37241"),
        &crs(4326),
        "projinfo/esri_37241_to_epsg_4326.txt",
        OperationAuthority::Any,
    );
}

#[test]
fn ignf_crs_lists_its_ignf_operation_as_projinfo() {
    // projinfo -s IGNF:TAHAAG -t IGNF:RGPFG --spatial-test intersects --grid-check known_available --summary lists IGNF:TSG1004_TAHAAG_TO_RGPFG
    assert_lists_projinfo_rows_between(
        &authority_crs(Authority::Ignf, "TAHAAG"),
        &authority_crs(Authority::Ignf, "RGPFG"),
        "projinfo/ignf_tahaag_to_ignf_rgpfg.txt",
        OperationAuthority::Any,
    );
}

#[test]
fn iau_projected_crs_from_its_base_lists_its_iau_conversion_as_projinfo() {
    // projinfo -s IAU_2015:49900 -t IAU_2015:49910 --spatial-test intersects --grid-check known_available --summary lists IAU_2015:10, Equirectangular, clon = 0
    assert_lists_projinfo_rows_between(
        &authority_crs(Authority::Iau2015, "49900"),
        &authority_crs(Authority::Iau2015, "49910"),
        "projinfo/iau_2015_49900_to_iau_2015_49910.txt",
        OperationAuthority::Any,
    );
}

#[test]
fn ogc_crs84_to_wgs84_lists_the_proj_axis_order_reversal_as_projinfo() {
    // projinfo -s OGC:CRS84 -t EPSG:4326 --spatial-test intersects --grid-check known_available --summary lists PROJ:CRS84_TO_EPSG_4326, which proj.db files as a transformation and proj builds as a conversion
    let source = authority_crs(Authority::Ogc, "CRS84");
    assert_lists_projinfo_rows_between(
        &source,
        &crs(4326),
        "projinfo/ogc_crs84_to_epsg_4326.txt",
        OperationAuthority::Any,
    );
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&source, &crs(4326), &context).unwrap();
    assert!(matches!(
        operations[0].operation(),
        CoordinateOperation::Conversion { .. }
    ));
}

#[test]
fn geographic_crs_without_identifier_named_as_an_esri_crs_resolves_to_it_as_projinfo_does() {
    // PROJ_DATA=<proj.db and proj.ini> projinfo -s @esri_37241_without_identifier.json -t EPSG:4326 --spatial-test intersects --grid-check known_available --summary, the JSON being projinfo -o PROJJSON --single-line -q ESRI:37241 | jq -c 'del(.id)', whose name only ESRI:37241 holds
    let source = Crs::from_projjson(&read("esri_37241_without_identifier.json")).unwrap();
    assert!(source.identifiers().is_empty());
    assert_lists_projinfo_rows_between(
        &source,
        &crs(4326),
        "projinfo/esri_37241_without_identifier_to_epsg_4326.txt",
        OperationAuthority::Any,
    );
}

#[test]
fn renamed_crs_without_identifier_pivots_through_the_esri_crs_of_its_datum_as_projinfo_does() {
    // projinfo -s @esri_37241_renamed_without_identifier.json -t EPSG:4326 --spatial-test intersects --grid-check known_available --summary, the JSON being ESRI:37241's with jq -c 'del(.id) | .name = "Graciosa renamed"', so only its datum name D_Graciosa_Base_SW_1948 finds a registry object
    let source = Crs::from_projjson(&read("esri_37241_renamed_without_identifier.json")).unwrap();
    assert_lists_projinfo_rows_between(
        &source,
        &crs(4326),
        "projinfo/esri_37241_renamed_without_identifier_to_epsg_4326.txt",
        OperationAuthority::Any,
    );
}

#[test]
fn compound_to_geographic_3d_through_a_proj_geoid_operation_lists_as_projinfo() {
    // projinfo -s EPSG:5628 -t EPSG:4979 --spatial-test intersects --summary, whose first row runs PROJ:EPSG_4977_TO_EPSG_5613
    assert_lists_projinfo_rows(
        5628,
        4979,
        "projinfo/epsg_5628_to_epsg_4979_any_authority.txt",
        OperationAuthority::Any,
    );
}

fn projinfo_projjson_operations(file: &str) -> Vec<serde_json::Value> {
    // projinfo -o PROJJSON --single-line prints each candidate's PROJJSON on one line
    read(file)
        .lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{file}: {e}")))
        .collect()
}

fn assert_proj_based_operations_write_projinfo_projjson(source: u32, target: u32, file: &str) {
    let projinfo = projinfo_projjson_operations(file);
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&crs(source), &crs(target), &context).unwrap();
    assert_eq!(
        operations.len(),
        projinfo.len(),
        "{:#?}",
        names(&operations)
    );
    for expected in &projinfo {
        let name = expected["name"]
            .as_str()
            .expect("projinfo names every operation");
        let operation = operations
            .iter()
            .find(|operation| operation.name() == name)
            .unwrap_or_else(|| panic!("{name} is not in {:#?}", names(&operations)))
            .operation();
        assert!(
            matches!(operation, CoordinateOperation::ProjBased(_)),
            "{name} is not PROJ-based"
        );
        let written = operation
            .to_projjson()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let written_value: serde_json::Value = serde_json::from_str(&written).unwrap();
        assert_eq!(&written_value, expected, "{name}");

        // io.cpp JSONParser::buildTransformation reads a PROJ-based operation back as a transformation whose method is named after the PROJ string
        let read_back = CoordinateOperation::from_projjson(&written)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let CoordinateOperation::Transformation(transformation) = &read_back else {
            panic!("{name} reads back as {read_back:?}");
        };
        assert_eq!(transformation.name, name);
        assert_eq!(
            transformation.method.name,
            expected["method"]["name"].as_str().unwrap()
        );
        assert!(transformation.parameter_values.is_empty(), "{name}");
        assert!(
            transformation
                .source_crs
                .is_equivalent_to(operation.source_crs(), Criterion::Equivalent),
            "{name}"
        );
        assert!(
            transformation
                .target_crs
                .is_equivalent_to(operation.target_crs(), Criterion::Equivalent),
            "{name}"
        );
        assert_eq!(read_back.to_projjson().unwrap(), written, "{name}");
    }
}

#[test]
fn proj_based_operations_from_a_compound_crs_write_the_projjson_projinfo_writes() {
    // projinfo -s EPSG:5628 -t EPSG:4979 --spatial-test intersects --grid-check known_available -o PROJJSON --single-line, whose method names hold the vgridshift pipeline of the PROJ geoid operation and +proj=noop for the two ballpark ones
    assert_proj_based_operations_write_projinfo_projjson(
        5628,
        4979,
        "projinfo/epsg_5628_to_epsg_4979_projjson.txt",
    );
}

#[test]
fn inverted_proj_based_operations_write_the_projjson_projinfo_writes() {
    // projinfo -s EPSG:4979 -t EPSG:5628 --spatial-test intersects --grid-check known_available -o PROJJSON --single-line, whose first method name holds the inverted vgridshift
    assert_proj_based_operations_write_projinfo_projjson(
        4979,
        5628,
        "projinfo/epsg_4979_to_epsg_5628_projjson.txt",
    );
}

fn step_names(steps: &[CoordinateOperation]) -> Vec<String> {
    steps
        .iter()
        .flat_map(|step| match step {
            CoordinateOperation::Concatenated(concatenated) => step_names(&concatenated.steps),
            CoordinateOperation::ProjBased(proj_based) => step_names(&proj_based.steps),
            single => vec![single.name().to_string()],
        })
        .collect()
}

#[test]
fn inverted_proj_based_operation_keeps_its_forward_steps() {
    // projinfo -s EPSG:4979 -t EPSG:4326+5703 --spatial-test intersects --grid-check known_available --summary lists "NAD83(2011) to NAVD88 height (3) using NAD83(2011) to WGS 84 (1)", the inverse of the PROJ-based operation from the compound CRS whose vertical step is "Inverse of NAD83(2011) to NAVD88 height (3)"
    let target = Crs::Compound(CompoundCrs {
        name: "WGS 84 + NAVD88 height".to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components: vec![crs(4326), crs(5703)],
    });
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&crs(4979), &target, &context).unwrap();
    let proj_based_operations: Vec<_> = operations
        .iter()
        .filter_map(|operation| match operation.operation() {
            CoordinateOperation::ProjBased(proj_based) => Some(proj_based),
            _ => None,
        })
        .collect();
    let geoid18 = proj_based_operations
        .iter()
        .find(|proj_based| {
            step_names(&proj_based.steps)
                .iter()
                .any(|name| name == "Inverse of NAD83(2011) to NAVD88 height (3)")
        })
        .expect("a PROJ-based candidate runs GEOID18 inverted");
    assert!(geoid18.inverse, "{}", geoid18.name);
    // projbasedoperation.cpp PROJBasedOperation::inverse keeps the exportable of the forward operation
    for proj_based in &proj_based_operations {
        let names = step_names(&proj_based.steps);
        assert!(
            !names
                .iter()
                .any(|name| name.starts_with("Inverse of Inverse of")),
            "{}: {names:?}",
            proj_based.name
        );
    }
}

#[test]
fn geographic_3d_to_compound_through_coordinate_frame_rotation_matches_projinfo() {
    assert_candidates_match_projinfo(10283, 10904, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn bound_crs_of_a_vertical_crs_alone_and_in_a_compound_crs_lists_as_projinfo() {
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    // projinfo -q -o PROJJSON of the WKT2 2019 projinfo writes for a VERT_CS whose VERT_DATUM has a PROJ4_GRIDS extension
    let vertical_bound = Crs::from_projjson(include_str!(
        "data/wkt/projjson/navd88_height_geoid_grid.json"
    ))
    .expect("BoundCRS of NAVD88 height");
    let operations = create_operations(&vertical_bound, &crs(4979), &context).unwrap();
    assert_eq!(
        names(&operations),
        projinfo_names("projinfo/navd88_height_geoid_grid_to_epsg_4979.txt")
    );
    let compound = Crs::from_projjson(&read("nad83_navd88_height_geoid_grid.json"))
        .expect("NAD83 + NAVD88 height with its geoid grid");
    let operations = create_operations(&compound, &crs(4979), &context).unwrap();
    assert_eq!(
        names(&operations),
        projinfo_names("projinfo/nad83_navd88_height_geoid_grid_to_epsg_4979.txt")
    );
    let operations = create_operations(&compound, &crs(5498), &context).unwrap();
    assert_eq!(
        names(&operations),
        projinfo_names("projinfo/nad83_navd88_height_geoid_grid_to_epsg_5498.txt")
    );
}

#[test]
fn wgs84_to_gda2020_lists_the_null_transformation_first_as_projinfo() {
    // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4326 -t EPSG:7844 --spatial-test intersects --grid-check known_available --summary
    assert_candidates_match_projinfo(4326, 7844, GridAvailabilityUse::KnownAvailable);
}

#[test]
fn wgs84_to_mga_zone_50_runs_the_null_gda94_transformation_as_cs2cs() {
    // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4326 EPSG:28350 < epsg_4326_to_epsg_28350.input
    assert_matches_cs2cs(
        &epsg(4326, 28350),
        "epsg_4326_to_epsg_28350",
        METRE_TOLERANCE,
    );
}

#[test]
fn onshore_operation_wins_over_a_more_accurate_offshore_one_as_in_cs2cs() {
    // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4211 EPSG:4326 < epsg_4211_to_epsg_4326.input
    assert_matches_cs2cs(
        &epsg(4211, 4326),
        "epsg_4211_to_epsg_4326",
        DEGREE_TOLERANCE,
    );
}

#[test]
fn utm_grid_system_converts_as_cs2cs() {
    // printf '45 10\n' | cs2cs -d 12 EPSG:4326 EPSG:32600 with PROJ 9.9.0 prints 32578815.302916709334 4983436.768349296413
    let converted = epsg(4326, 32600).convert([45.0, 10.0, 0.0]).unwrap();
    let expected = [32_578_815.302_916_7, 4_983_436.768_349_3];
    for (value, expected) in converted.iter().zip(expected) {
        assert!((value - expected).abs() <= METRE_TOLERANCE, "{converted:?}");
    }
}

fn wkt2_2019_text(file_name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/wkt/wkt2_2019")
        .join(file_name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{file_name}: {e}"))
}

fn wkt2_2019_crs(file_name: &str) -> Crs {
    Crs::from_wkt(&wkt2_2019_text(file_name)).unwrap_or_else(|e| panic!("{file_name}: {e}"))
}

fn projjson_crs(file_name: &str) -> Crs {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/wkt/projjson")
        .join(file_name);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{file_name}: {e}"));
    Crs::from_projjson(&text).unwrap_or_else(|e| panic!("{file_name}: {e}"))
}

fn assert_within(converted: [f64; 3], expected: [f64; 3], tolerance: f64) {
    for (value, expected) in converted.iter().zip(expected) {
        assert!(
            (value - expected).abs() <= tolerance,
            "got {converted:?}, cs2cs {expected:?}"
        );
    }
}

fn only_operation(source: &Crs, target: &Crs) -> CandidateOperation {
    let operations = create_operations(
        source,
        target,
        &OperationContext::new(OperationAuthority::Any),
    )
    .unwrap();
    let [operation] = operations.as_slice() else {
        panic!("{:?}", names(&operations));
    };
    operation.clone()
}

#[test]
fn derived_projected_crs_runs_its_inverse_deriving_conversion_then_its_base_as_proj() {
    let derived = wkt2_2019_crs("derived_projected_crs.wkt");
    let operation = only_operation(&derived, &crs(4326));
    // projinfo 9.9.0 -s @derived_projected_crs.wkt -t EPSG:4326 -o PROJ --single-line
    assert_eq!(
        operation.name(),
        "Inverse of unnamed + Inverse of UTM zone 31N"
    );
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +inv +proj=affine +xoff=1.1 +s11=2.1 +s12=3.1 +yoff=4.1 +s21=5.1 +s22=6.1 +step +inv +proj=utm +zone=31 +ellps=WGS84 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // echo 13450001.1 26950004.1 | cs2cs 9.9.0 -f %.9f "$(cat derived_projected_crs.wkt)" EPSG:4326
    assert_within(
        operation
            .convert([13_450_001.1, 26_950_004.1, 0.0])
            .unwrap(),
        [36.144_718_099, 3.0, 0.0],
        DEGREE_TOLERANCE,
    );
    // echo 36.14 3 | cs2cs 9.9.0 -f %.9f EPSG:4326 "$(cat derived_projected_crs.wkt)"
    assert_within(
        only_operation(&crs(4326), &derived)
            .convert([36.14, 3.0, 0.0])
            .unwrap(),
        [13_448_378.812_402_02, 26_946_811.856_662_035, 0.0],
        METRE_TOLERANCE,
    );
}

#[test]
fn derived_projected_crs_on_a_northing_easting_base_swaps_after_its_affine_step_as_proj() {
    let derived = wkt2_2019_crs("derived_projected_crs_gauss_kruger.wkt");
    let operation = only_operation(&derived, &crs(4314));
    // projinfo 9.9.0 -s @derived_projected_crs_gauss_kruger.wkt -t EPSG:4314 -o PROJ --single-line
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +inv +proj=affine +xoff=100 +s11=1 +s12=0 +yoff=200 +s21=0 +s22=1 +step +proj=axisswap +order=2,1 +step +inv +proj=tmerc +lat_0=0 +lon_0=9 +k=1 +x_0=3500000 +y_0=0 +ellps=bessel +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // echo 5500100 3500200 | cs2cs 9.9.0 -f %.9f "$(cat derived_projected_crs_gauss_kruger.wkt)" EPSG:4314
    assert_within(
        operation.convert([5_500_100.0, 3_500_200.0, 0.0]).unwrap(),
        [49.637_816_094, 9.0, 0.0],
        DEGREE_TOLERANCE,
    );
}

#[test]
fn derived_projected_crs_places_the_areas_of_several_candidates_as_cs2cs() {
    let derived = wkt2_2019_crs("derived_projected_crs_gauss_kruger.wkt");
    let wgs84 = crs(4326);
    // PROJ_DATA=<directory holding only proj.db> cs2cs 9.9.0 -f %.9f "$(cat derived_projected_crs_gauss_kruger.wkt)" EPSG:4326, which picks DHDN to WGS 84 (2) among four candidates
    assert_within(
        CandidateOperations::new(&derived, &wgs84)
            .unwrap()
            .convert([5_500_100.0, 3_500_200.0, 0.0])
            .unwrap(),
        [49.636_710_642, 8.998_963_564, 0.0],
        DEGREE_TOLERANCE,
    );
    // the same with the two CRSs swapped, at 49.6 9.1
    assert_within(
        CandidateOperations::new(&wgs84, &derived)
            .unwrap()
            .convert([49.6, 9.1, 0.0])
            .unwrap(),
        [5_496_021.840_830_22, 3_507_503.792_679_367, 0.0],
        METRE_TOLERANCE,
    );
}

#[test]
fn derived_projected_crs_by_a_3d_affine_conversion_converts_both_crs_units_and_axes_as_proj() {
    // derived_projected_crs_gauss_kruger.wkt with a 3D Affine parametric transformation and easting, northing and height axes in US survey feet
    let derived = wkt2_2019_crs("derived_projected_crs_3d_affine.wkt");
    let operation = only_operation(&derived, &crs(4314));
    // projinfo 9.9.0 -s @derived_projected_crs_3d_affine.wkt -t EPSG:4314 -o PROJ --single-line
    assert_eq!(
        operation.name(),
        "Inverse of site grid + Inverse of 3-degree Gauss-Kruger zone 3 + Null geographic offset from DHDN (geog3D) to DHDN (geog2D)"
    );
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=unitconvert +xy_in=us-ft +z_in=us-ft +xy_out=m +z_out=m +step +inv +proj=affine +xoff=100 +s11=0.999 +s12=-0.02 +s13=0.001 +yoff=200 +s21=0.02 +s22=0.999 +s23=-0.002 +zoff=30 +s31=0.0005 +s32=0.0007 +s33=1.0001 +step +inv +proj=tmerc +lat_0=0 +lon_0=9 +k=1 +x_0=3500000 +y_0=0 +ellps=bessel +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // echo 11445187 17935659 18405 | cs2cs 9.9.0 -f %.9f "$(cat derived_projected_crs_3d_affine.wkt)" EPSG:4314
    assert_within(
        operation
            .convert([11_445_187.0, 17_935_659.0, 18_405.0])
            .unwrap(),
        [48.730_519_868, 10.359_510_015, -0.144_608_981],
        DEGREE_TOLERANCE,
    );
    // echo 48.73 10.36 0 | cs2cs 9.9.0 -f %.9f EPSG:4314 "$(cat derived_projected_crs_3d_affine.wkt)"
    assert_within(
        only_operation(&crs(4314), &derived)
            .convert([48.73, 10.36, 0.0])
            .unwrap(),
        [
            11_445_312.255_962_731,
            17_935_474.086_479_332,
            18_405.404_025_797,
        ],
        METRE_TOLERANCE,
    );
}

fn crs_of_urn(urn: &str) -> Crs {
    create_coordinate_reference_system_from_urn(urn).unwrap_or_else(|e| panic!("{urn}: {e}"))
}

#[test]
fn derived_vertical_crs_runs_the_inverse_of_its_deriving_conversion_to_its_base_as_proj() {
    let feet =
        crs_of_urn("urn:ogc:def:crs,crs:EPSG::5703,cs:EPSG::6497,coordinateOperation:EPSG::7813");
    let operation = only_operation(&feet, &crs(5703));
    // projinfo 9.9.0 -s <urn> -t EPSG:5703 -o PROJ --single-line -q
    assert_eq!(operation.name(), "Inverse of Vertical Axis Unit Conversion");
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=unitconvert +z_in=us-ft +z_out=m"
    );
    // echo 0 0 10 | cs2cs 9.9.0 -f %.9f <urn> EPSG:5703
    assert_within(
        operation.convert([0.0, 0.0, 10.0]).unwrap(),
        [0.0, 0.0, 3.048_006_096],
        METRE_TOLERANCE,
    );
    let depth =
        crs_of_urn("urn:ogc:def:crs,crs:EPSG::5714,cs:EPSG::6498,coordinateOperation:EPSG::7812");
    let operation = only_operation(&depth, &crs(5714));
    // projinfo 9.9.0 -s <urn> -t EPSG:5714 -o PROJ --single-line -q, and --summary gives the identifier
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=axisswap +order=1,2,-3"
    );
    let identifier = &operation.operation().identifiers()[0];
    assert_eq!(
        (identifier.code_space.as_str(), identifier.code.as_str()),
        ("INVERSE(EPSG)", "7812")
    );
}

#[test]
fn derived_geographic_crs_chains_the_inverse_of_its_deriving_conversion_with_its_base_operations_as_proj()
 {
    let derived =
        crs_of_urn("urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::6422,coordinateOperation:EPSG::16031");
    // projinfo 9.9.0 -s <urn> -t EPSG:4258 --summary
    assert_eq!(
        only_operation(&derived, &crs(4258)).name(),
        "Inverse of UTM zone 31N + Inverse of ETRS89 to WGS 84 (1)"
    );
    // projinfo 9.9.0 -s EPSG:4326 -t <urn> --summary
    assert_eq!(only_operation(&crs(4326), &derived).name(), "UTM zone 31N");
}

const UTM_DERIVED_GEOGRAPHIC_URN: &str =
    "urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::6422,coordinateOperation:EPSG::16031";

#[test]
fn derived_geographic_crs_by_utm_writes_proj_string_and_refuses_to_run_as_cs2cs() {
    let derived = crs_of_urn(UTM_DERIVED_GEOGRAPHIC_URN);
    let operation = only_operation(&crs(4326), &derived);
    // projinfo 9.9.0 -s EPSG:4326 -t <urn> -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=utm +zone=31 +ellps=WGS84 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // echo 50 2 | cs2cs 9.9.0 EPSG:4326 <urn> prints "pipeline: Pipeline: Mismatched units between step 3 and 4"
    let error = operation.convert([50.0, 2.0, 0.0]).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Pipeline: Mismatched units between step 3 and 4"),
        "{error}"
    );
    // projinfo 9.9.0 -s <urn> -t EPSG:4258 -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(only_operation(&derived, &crs(4258)).operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=utm +zone=31 +ellps=WGS84 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // projinfo 9.9.0 -s <urn> -t EPSG:32631 -o PROJ --single-line -q, where the two UTM steps cancel
    assert_eq!(
        proj_string_text(only_operation(&derived, &crs(32631)).operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad"
    );
}

#[test]
fn derived_geographic_crs_on_a_paris_meridian_base_writes_the_meridian_on_the_utm_step_as_proj() {
    let derived =
        crs_of_urn("urn:ogc:def:crs,crs:EPSG::4807,cs:EPSG::6422,coordinateOperation:EPSG::16031");
    // projinfo 9.9.0 -s <urn> -t EPSG:4326 -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(only_operation(&derived, &crs(4326)).operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=utm +zone=31 +ellps=clrk80ign +pm=paris +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
}

#[test]
fn derived_geodetic_crs_by_utm_runs_the_inverse_utm_step_alone_as_cs2cs() {
    let derived =
        crs_of_urn("urn:ogc:def:crs,crs:EPSG::4978,cs:EPSG::6500,coordinateOperation:EPSG::16031");
    let operation = only_operation(&derived, &crs(4978));
    // projinfo 9.9.0 -s <urn> -t EPSG:4978 -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +inv +proj=utm +zone=31 +ellps=WGS84"
    );
    // echo 400000 5000000 0 | cs2cs 9.9.0 -f %.9f <urn> EPSG:4978
    assert_within(
        operation.convert([400_000.0, 5_000_000.0, 0.0]).unwrap(),
        [0.030_158_714, 0.787_953_201, 0.0],
        DEGREE_TOLERANCE,
    );
    // echo 400000 5000000 0 | cs2cs 9.9.0 <urn> EPSG:4326 prints "pipeline: Pipeline: Mismatched units between step 1 and 2"
    let error = only_operation(&derived, &crs(4326))
        .convert([400_000.0, 5_000_000.0, 0.0])
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Pipeline: Mismatched units between step 1 and 2"),
        "{error}"
    );
}

#[test]
fn derived_geodetic_crs_by_a_helmert_appends_its_ellipsoid_to_the_helmert_step_as_proj() {
    // the Helmert of this fixture has no scale difference, which proj reads as 0
    let derived = wkt2_2019_crs("derived_geodetic_crs_geocentric_base.wkt");
    let operation = only_operation(&derived, &crs(4326));
    // projinfo 9.9.0 -s @derived_geodetic_crs_geocentric_base.wkt -t EPSG:4326 -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +inv +proj=helmert +x=10 +y=20 +z=1 +rx=0 +ry=0 +rz=0 +s=0 +convention=position_vector +ellps=WGS84 +step +inv +proj=cart +ellps=WGS84 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // echo 4000000 100000 4000000 | cs2cs 9.9.0 -f %.9f "$(cat derived_geodetic_crs_geocentric_base.wkt)" EPSG:4326
    assert_within(
        operation
            .convert([4_000_000.0, 100_000.0, 4_000_000.0])
            .unwrap(),
        [45.207_678_054, 1.431_813_462, -709_686.596_322_266],
        METRE_TOLERANCE,
    );
    let operation = only_operation(&crs(4326), &derived);
    // projinfo 9.9.0 -s EPSG:4326 -t @derived_geodetic_crs_geocentric_base.wkt -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=cart +ellps=WGS84 +step +proj=helmert +x=10 +y=20 +z=1 +rx=0 +ry=0 +rz=0 +s=0 +convention=position_vector +ellps=WGS84"
    );
    // echo 50 2 10 | cs2cs 9.9.0 -f %.9f EPSG:4326 "$(cat derived_geodetic_crs_geocentric_base.wkt)"
    assert_within(
        operation.convert([50.0, 2.0, 10.0]).unwrap(),
        [
            4_105_378.115_353_602,
            143_382.613_635_034,
            4_862_797.698_150_864,
        ],
        METRE_TOLERANCE,
    );
}

#[test]
fn derived_geographic_crs_by_a_grib_pole_rotation_runs_ob_tran_as_cs2cs() {
    let derived = wkt2_2019_crs("derived_geographic_crs_grib_pole_rotation.wkt");
    let operation = only_operation(&derived, &crs(4326));
    // projinfo 9.9.0 -s @derived_geographic_crs_grib_pole_rotation.wkt -t EPSG:4326 -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=ob_tran +o_proj=longlat +o_lon_p=0 +o_lat_p=30 +lon_0=-15 +R=6367470 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // echo 10 20 | cs2cs 9.9.0 -f %.9f "$(cat derived_geographic_crs_grib_pole_rotation.wkt)" EPSG:4326
    assert_within(
        operation.convert([10.0, 20.0, 0.0]).unwrap(),
        [62.655_201_907, 32.161_375_413, 0.0],
        DEGREE_TOLERANCE,
    );
    // echo 10 20 | cs2cs 9.9.0 -f %.9f EPSG:4326 "$(cat derived_geographic_crs_grib_pole_rotation.wkt)"
    assert_within(
        only_operation(&crs(4326), &derived)
            .convert([10.0, 20.0, 0.0])
            .unwrap(),
        [-37.720_124_628, 45.569_822_071, 0.0],
        DEGREE_TOLERANCE,
    );
}

#[test]
fn derived_geographic_crs_on_a_derived_geographic_base_writes_only_its_own_pole_rotation_as_proj() {
    // proj writes the netCDF pole rotation of the base and its inverse next to each other, and PROJStringFormatter::toString removes both
    let derived = projjson_crs("derived_geographic_crs_on_derived_geographic_base.json");
    let operation = only_operation(&derived, &crs(4326));
    // projinfo 9.9.0 -s @derived_geographic_crs_on_derived_geographic_base.json -t EPSG:4326 --summary and -o PROJ --single-line -q
    assert_eq!(
        operation.name(),
        "Inverse of Pole rotation (GRIB convention) + Inverse of Pole rotation (netCDF CF convention)"
    );
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=ob_tran +o_proj=longlat +o_lon_p=0 +o_lat_p=30 +lon_0=-15 +ellps=WGS84"
    );
    // echo 10 20 | cs2cs 9.9.0 -f %.9f "$(cat derived_geographic_crs_on_derived_geographic_base.json)" EPSG:4326
    assert_within(
        operation.convert([10.0, 20.0, 0.0]).unwrap(),
        [0.513_485_726, 1.335_495_868, 0.0],
        DEGREE_TOLERANCE,
    );
    let operation = only_operation(&crs(4326), &derived);
    // projinfo 9.9.0 -s EPSG:4326 -t @derived_geographic_crs_on_derived_geographic_base.json --summary and -o PROJ --single-line -q
    assert_eq!(
        operation.name(),
        "Pole rotation (netCDF CF convention) + Pole rotation (GRIB convention)"
    );
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=ob_tran +o_proj=longlat +o_lon_p=0 +o_lat_p=30 +lon_0=-15 +ellps=WGS84 +step +proj=unitconvert +xy_in=rad +xy_out=deg"
    );
    // echo 0.5 0.2 | cs2cs 9.9.0 -f %.9f EPSG:4326 "$(cat derived_geographic_crs_on_derived_geographic_base.json)"
    assert_within(
        operation.convert([0.5, 0.2, 0.0]).unwrap(),
        [52.098_735_886, -30.985_814_964, 0.0],
        DEGREE_TOLERANCE,
    );
    // echo 50 10 | cs2cs 9.9.0 EPSG:4326 "$(cat derived_geographic_crs_on_derived_geographic_base.json)" prints "ob_tran: Invalid latitude"
    assert!(operation.convert([50.0, 10.0, 0.0]).is_err());
}

#[test]
fn compound_crs_on_a_derived_geographic_base_of_a_derived_geographic_crs_goes_through_its_base_as_proj()
 {
    let compound = Crs::Compound(CompoundCrs {
        name: "Rotated pole GRIB on rotated pole netCDF + EGM96 height".to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components: vec![
            projjson_crs("derived_geographic_crs_on_derived_geographic_base.json"),
            crs(5773),
        ],
    });
    let context = OperationContext::new(OperationAuthority::Any);
    let operations = create_operations(&compound, &crs(4979), &context).unwrap();
    // PROJ_DATA=<directory holding only proj.db and proj.ini> projinfo 9.9.0 -s @<compound> -t EPSG:4979 -o PROJ --single-line, where <compound> is a PROJJSON CompoundCRS of derived_geographic_crs_on_derived_geographic_base.json and projinfo EPSG:5773 -o PROJJSON -q
    assert_eq!(
        names(&operations),
        [
            "Inverse of Pole rotation (GRIB convention) + Inverse of Pole rotation (netCDF CF convention) + Inverse of WGS 84 to EGM96 height (1)",
            "Inverse of Pole rotation (GRIB convention) + Inverse of Pole rotation (netCDF CF convention) + Transformation from EGM96 height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction)",
        ]
    );
    let proj_strings: Vec<String> = operations
        .iter()
        .map(|operation| proj_string_text(operation.operation()).unwrap())
        .collect();
    assert_eq!(
        proj_strings,
        [
            "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=ob_tran +o_proj=longlat +o_lon_p=0 +o_lat_p=30 +lon_0=-15 +ellps=WGS84 +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=vgridshift +grids=us_nga_egm96_15.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=ob_tran +o_proj=longlat +o_lon_p=0 +o_lat_p=30 +lon_0=-15 +ellps=WGS84",
        ]
    );
    let target = Crs::from_user_input("EPSG:4326+5773").unwrap();
    let operations = create_operations(&compound, &target, &context).unwrap();
    // the same projinfo command with -t EPSG:4326+5773 --summary
    assert_eq!(
        names(&operations),
        [
            "Inverse of Pole rotation (GRIB convention) + Inverse of Pole rotation (netCDF CF convention)"
        ]
    );
    // echo 10 20 30 | cs2cs 9.9.0 -f %.9f "$(cat <compound>)" EPSG:4326+5773
    assert_within(
        operations[0].convert([10.0, 20.0, 30.0]).unwrap(),
        [0.513_485_726, 1.335_495_868, 30.0],
        DEGREE_TOLERANCE,
    );
}

#[test]
fn derived_crs_by_geographic_geocentric_conversions_on_a_derived_base_writes_no_proj_string_as_projinfo()
 {
    // projinfo 9.9.0 -s @<file> -t EPSG:4326 and -s EPSG:4326 -t @<file>, --summary and -o PROJ -q, which prints "Error when exporting to PROJ string: <message>"
    let cases = [
        (
            "derived_geodetic_crs_on_derived_geographic_base.json",
            [
                (
                    "Inverse of Geographic/geocentric conversions + Inverse of Pole rotation (netCDF CF convention)",
                    "DerivedGeodeticCRS cannot be exported to PROJ string",
                ),
                (
                    "Pole rotation (netCDF CF convention) + Geographic/geocentric conversions",
                    "DerivedGeodeticCRS cannot be exported to PROJ string",
                ),
            ],
        ),
        (
            "derived_geographic_crs_on_derived_geodetic_base.json",
            [
                (
                    "Inverse of Geographic/geocentric conversions + Inverse of Local origin shift + Conversion from WGS 84 (geocentric) to WGS 84 (geog2D)",
                    "DerivedGeographicCRS cannot be exported to PROJ string",
                ),
                (
                    "Conversion from WGS 84 (geog2D) to WGS 84 (geocentric) + Local origin shift + Geographic/geocentric conversions",
                    "DerivedGeodeticCRS cannot be exported to PROJ string",
                ),
            ],
        ),
    ];
    for (file_name, [(to_name, to_message), (from_name, from_message)]) in cases {
        let derived = projjson_crs(file_name);
        for (operation, name, message) in [
            (only_operation(&derived, &crs(4326)), to_name, to_message),
            (
                only_operation(&crs(4326), &derived),
                from_name,
                from_message,
            ),
        ] {
            assert_eq!(operation.name(), name);
            let error = proj_string_text(operation.operation()).unwrap_err();
            assert!(error.to_string().contains(message), "{name}: {error}");
        }
    }
}

#[test]
fn derived_geographic_crs_by_a_3d_affine_conversion_converts_the_geographic_axes_and_appends_the_ellipsoid_as_proj()
 {
    let derived = wkt2_2019_crs("derived_geographic_crs_3d_affine.wkt");
    let operation = only_operation(&crs(4314), &derived);
    // projinfo 9.9.0 -s EPSG:4314 -t @derived_geographic_crs_3d_affine.wkt -o PROJ --single-line -q and --summary
    assert_eq!(
        operation.name(),
        "Null geographic offset from DHDN (geog2D) to DHDN (geog3D) + site grid"
    );
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +proj=affine +xoff=1 +s11=1 +s12=0.001 +s13=0 +yoff=2 +s21=0 +s22=1 +s23=0 +zoff=3 +s31=0 +s32=0 +s33=1 +ellps=bessel +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=m +step +proj=axisswap +order=2,1"
    );
    // echo 48.73 10.36 0 | cs2cs 9.9.0 -f %.9f EPSG:4314 "$(cat derived_geographic_crs_3d_affine.wkt)"
    assert_within(
        operation.convert([48.73, 10.36, 0.0]).unwrap(),
        [163.321_559_026, 67.704_509_513, 3.0],
        DEGREE_TOLERANCE,
    );
    let operation = only_operation(&derived, &crs(4314));
    // projinfo 9.9.0 -s @derived_geographic_crs_3d_affine.wkt -t EPSG:4314 -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +inv +proj=affine +xoff=1 +s11=1 +s12=0.001 +s13=0 +yoff=2 +s21=0 +s22=1 +s23=0 +zoff=3 +s31=0 +s32=0 +s33=1 +ellps=bessel +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // echo 163.32155902616464 67.70450951308233 3 | cs2cs 9.9.0 -f %.9f "$(cat derived_geographic_crs_3d_affine.wkt)" EPSG:4314
    assert_within(
        operation
            .convert([163.321_559_026_164_64, 67.704_509_513_082_33, 3.0])
            .unwrap(),
        [48.73, 10.36, 0.0],
        DEGREE_TOLERANCE,
    );
}

#[test]
fn derived_vertical_crs_to_a_vertical_crs_goes_through_the_vertical_crss_of_its_datum_as_proj() {
    let feet =
        crs_of_urn("urn:ogc:def:crs,crs:EPSG::5703,cs:EPSG::1030,coordinateOperation:EPSG::7813");
    let operations = create_operations(
        &feet,
        &crs(6360),
        &OperationContext::new(OperationAuthority::Any),
    )
    .unwrap();
    // projinfo 9.9.0 -s <urn> -t EPSG:6360 --summary
    assert_eq!(
        names(&operations),
        [
            "Inverse of Vertical Axis Unit Conversion + Conversion from NAVD88 height to NAVD88 height (ftUS)",
            "Inverse of Vertical Axis Unit Conversion + Conversion from NAVD88 height to NAVD88 height (ft) + Conversion from NAVD88 height (ft) to NAVD88 height (ftUS)",
            "Inverse of Vertical Axis Unit Conversion + Conversion from NAVD88 height to NAVD88 depth + Conversion from NAVD88 depth to NAVD88 height (ftUS)",
            "Inverse of Vertical Axis Unit Conversion + Conversion from NAVD88 height to NAVD88 depth (ftUS) + Conversion from NAVD88 depth (ftUS) to NAVD88 height (ftUS)",
        ]
    );
}

#[test]
fn derived_vertical_crs_by_a_vertical_offset_and_slope_runs_vertoffset_as_cs2cs() {
    let derived = wkt2_2019_crs("derived_vertical_crs_offset_and_slope.wkt");
    let operation = only_operation(&derived, &crs(5728));
    // projinfo 9.9.0 -s @derived_vertical_crs_offset_and_slope.wkt -t EPSG:5728 -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +inv +proj=vertoffset +lat_0=46.9 +lon_0=7.4 +dh=0.5 +slope_lat=0.1 +slope_lon=0.2"
    );
    // echo 0 0 10 | cs2cs 9.9.0 -f %.9f "$(cat derived_vertical_crs_offset_and_slope.wkt)" EPSG:5728
    assert_within(
        operation.convert([0.0, 0.0, 10.0]).unwrap(),
        [0.0, 0.0, 12.827_905_273],
        METRE_TOLERANCE,
    );
}

#[test]
fn derived_vertical_crs_takes_its_epsg_code_for_horizontal_crs_as_the_interpolation_crs_as_proj() {
    // CH1903+ with derived_vertical_crs_offset_and_slope.wkt, whose EPSG code for Horizontal CRS is 4326
    let compound = wkt2_2019_crs("compound_crs_derived_vertical_wgs84_horizontal_crs.wkt");
    let target = Crs::from_user_input("EPSG:4150+5728").unwrap();
    let operations = create_operations(
        &compound,
        &target,
        &OperationContext::new(OperationAuthority::Any),
    )
    .unwrap();
    // projinfo 9.9.0 -s @compound_crs_derived_vertical_wgs84_horizontal_crs.wkt -t EPSG:4150+5728 --summary
    assert_eq!(
        names(&operations),
        [
            "Inverse of local offset and slope using CH1903+ to WGS 84 (1)",
            "Inverse of local offset and slope using Ballpark geographic offset from CH1903+ to WGS 84",
        ]
    );
    // projinfo 9.9.0 -s @compound_crs_derived_vertical_wgs84_horizontal_crs.wkt -t EPSG:4150+5728 -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(operations[0].operation()).unwrap(),
        "+proj=pipeline +step +proj=push +v_1 +v_2 +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=push +v_3 +step +proj=cart +ellps=bessel +step +proj=helmert +x=674.374 +y=15.056 +z=405.346 +step +inv +proj=cart +ellps=WGS84 +step +proj=pop +v_3 +step +inv +proj=vertoffset +lat_0=46.9 +lon_0=7.4 +dh=0.5 +slope_lat=0.1 +slope_lon=0.2 +step +proj=push +v_3 +step +proj=cart +ellps=WGS84 +step +proj=helmert +x=-674.374 +y=-15.056 +z=-405.346 +step +inv +proj=cart +ellps=bessel +step +proj=pop +v_3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1 +step +proj=pop +v_1 +v_2"
    );
    // echo 46 7 10 | cs2cs 9.9.0 -f %.9f "$(cat compound_crs_derived_vertical_wgs84_horizontal_crs.wkt)" EPSG:4150+5728
    assert_within(
        operations[0].convert([46.0, 7.0, 10.0]).unwrap(),
        [46.0, 7.0, 9.578_683_585],
        METRE_TOLERANCE,
    );
}

#[test]
fn derived_geographic_crs_by_an_unknown_method_names_the_method_on_its_proj_string_as_proj() {
    // derived_geographic_crs_grib_pole_rotation.wkt with its method renamed "Pole rotation"
    let derived = wkt2_2019_crs("derived_geographic_crs_unknown_pole_rotation.wkt");
    let operation = only_operation(&derived, &crs(4326));
    // projinfo 9.9.0 -s @derived_geographic_crs_unknown_pole_rotation.wkt -t EPSG:4326 --summary
    assert_eq!(
        operation.name(),
        "Inverse of Pole rotation + Ballpark geographic offset from Coordinate System imported from GRIB file to WGS 84"
    );
    // projinfo 9.9.0 -s @derived_geographic_crs_unknown_pole_rotation.wkt -t EPSG:4326 -o PROJ prints "Error when exporting to PROJ string: Unsupported conversion method: Pole rotation"
    let error = proj_string_text(operation.operation()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Unsupported conversion method: Pole rotation"),
        "{error}"
    );
}

#[test]
fn compound_crs_on_a_rotated_pole_goes_through_the_compound_crs_on_its_base_as_proj() {
    // derived_geographic_crs_grib_pole_rotation.wkt and EPSG:5773 in a COMPOUNDCRS
    let compound = wkt2_2019_crs("compound_crs_grib_pole_rotation_egm96_height.wkt");
    let context = OperationContext::new(OperationAuthority::Any);
    let operations = create_operations(&compound, &crs(4979), &context).unwrap();
    // projinfo 9.9.0 -s @compound_crs_grib_pole_rotation_egm96_height.wkt -t EPSG:4979 -o PROJ --single-line
    assert_eq!(
        names(&operations),
        [
            "Inverse of Pole rotation (GRIB convention) + Ballpark geographic offset from Coordinate System imported from GRIB file to WGS 84 + Inverse of WGS 84 to EGM96 height (1)",
            "Inverse of Pole rotation (GRIB convention) + Ballpark geographic offset from Coordinate System imported from GRIB file to WGS 84 + Transformation from EGM96 height to WGS 84 (ballpark vertical transformation, without ellipsoid height to vertical height correction)",
        ]
    );
    assert_eq!(
        proj_string_text(operations[0].operation()).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=ob_tran +o_proj=longlat +o_lon_p=0 +o_lat_p=30 +lon_0=-15 +R=6367470 +step +proj=vgridshift +grids=us_nga_egm96_15.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    let target = Crs::from_user_input("EPSG:4326+5773").unwrap();
    let operations = create_operations(&compound, &target, &context).unwrap();
    // projinfo 9.9.0 -s @compound_crs_grib_pole_rotation_egm96_height.wkt -t EPSG:4326+5773 --summary
    assert_eq!(
        names(&operations),
        [
            "Inverse of Pole rotation (GRIB convention) + Ballpark geographic offset from Coordinate System imported from GRIB file to WGS 84"
        ]
    );
    // echo 10 20 30 | cs2cs 9.9.0 -f %.9f "$(cat compound_crs_grib_pole_rotation_egm96_height.wkt)" EPSG:4326+5773
    assert_within(
        operations[0].convert([10.0, 20.0, 30.0]).unwrap(),
        [62.655_201_907, 32.161_375_413, 30.0],
        DEGREE_TOLERANCE,
    );
}

#[test]
fn derived_geodetic_crs_places_the_areas_of_several_candidates_in_longitude_and_latitude_as_cs2cs()
{
    let derived = wkt2_2019_crs("derived_geodetic_crs_geocentric_base.wkt");
    let operations = CandidateOperations::new(&derived, &crs(4277)).unwrap();
    // echo 3934371 -68654 5002804 | PROJ_DATA=<directory holding only proj.db> cs2cs 9.9.0 -f %.9f "$(cat derived_geodetic_crs_geocentric_base.wkt)" EPSG:4277, which picks OSGB36 to WGS 84 (6) at 52 -1
    assert_within(
        operations
            .convert([3_934_371.0, -68_654.0, 5_002_804.0])
            .unwrap(),
        [51.999_559_585, -0.998_465_934, -0.372_198_215],
        DEGREE_TOLERANCE,
    );
    // echo 6281249 1107572 1 | PROJ_DATA=<directory holding only proj.db> cs2cs 9.9.0 -f %.9f "$(cat derived_geodetic_crs_geocentric_base.wkt)" EPSG:4277, which picks the ballpark at 0 10
    assert_within(
        operations.convert([6_281_249.0, 1_107_572.0, 1.0]).unwrap(),
        [0.0, 10.000_000_814, 0.252_194_014],
        DEGREE_TOLERANCE,
    );
}

#[test]
fn derived_geodetic_crs_on_a_spherical_coordinate_system_converts_its_latitude_as_proj() {
    // a pole rotation from IAU_2015:49902 to planetocentric latitude and longitude
    let derived = wkt2_2019_crs("derived_geodetic_crs_spherical.wkt");
    // projinfo 9.9.0 @derived_geodetic_crs_spherical.wkt -o WKT2_2019 -q > derived_geodetic_crs_spherical_projinfo.wkt
    assert_eq!(
        derived
            .to_wkt(WktDialect::Wkt2_2019, WktLayout::MultiLine)
            .unwrap(),
        wkt2_2019_text("derived_geodetic_crs_spherical_projinfo.wkt").trim_end_matches('\n')
    );
    let ographic = create_coordinate_reference_system_of(CrsCode::Authority(AuthorityCode {
        authority: Authority::Iau2015,
        code: "49901",
    }))
    .unwrap();
    let operation = only_operation(&derived, &ographic);
    // projinfo 9.9.0 -s @derived_geodetic_crs_spherical.wkt -t IAU_2015:49901 -o PROJ, which prints "Error when exporting to PROJ string: DerivedGeodeticCRS cannot be exported to PROJ string"
    assert_eq!(
        operation.name(),
        "Conversion from Mars (2015) / Ocentric, rotated to Mars (2015) / Ographic"
    );
    let error = proj_string_text(operation.operation()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("DerivedGeodeticCRS cannot be exported to PROJ string"),
        "{error}"
    );
}

#[test]
fn projected_crs_on_a_geocentric_base_runs_its_inverse_projection_alone_as_cs2cs() {
    // UTM zone 31N on the base CRS EPSG:4978, which projinfo 9.9.0 -o WKT2_2019 -q writes back unchanged
    let projected = wkt2_2019_crs("projected_crs_geocentric_base.wkt");
    assert_eq!(
        projected
            .to_wkt(WktDialect::Wkt2_2019, WktLayout::MultiLine)
            .unwrap(),
        wkt2_2019_text("projected_crs_geocentric_base.wkt").trim_end_matches('\n')
    );
    let operation = only_operation(&projected, &crs(4978));
    // projinfo 9.9.0 -s @projected_crs_geocentric_base.wkt -t EPSG:4978 -o PROJ --single-line -q
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +inv +proj=utm +zone=31 +ellps=WGS84"
    );
    // echo 500000 5000000 | cs2cs 9.9.0 -f %.9f "$(cat projected_crs_geocentric_base.wkt)" EPSG:4978
    assert_within(
        operation.convert([500_000.0, 5_000_000.0, 0.0]).unwrap(),
        [0.052_359_878, 0.788_076_846, 0.0],
        DEGREE_TOLERANCE,
    );
    // echo 500000 5000000 | cs2cs 9.9.0 "$(cat projected_crs_geocentric_base.wkt)" EPSG:4326 prints "pipeline: Pipeline: Mismatched units between step 1 and 2"
    let error = only_operation(&projected, &crs(4326))
        .convert([500_000.0, 5_000_000.0, 0.0])
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Pipeline: Mismatched units between step 1 and 2"),
        "{error}"
    );
}

fn clarke_1866_bound_crs(method_and_parameters: &str) -> Crs {
    Crs::from_wkt(&format!(
        r#"BOUNDCRS[SOURCECRS[GEOGCRS["my",DATUM["my datum",ELLIPSOID["Clarke 1866",6378206.4,294.978698213898,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["latitude",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["longitude",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]]]],TARGETCRS[GEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["latitude",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["longitude",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]]],ABRIDGEDTRANSFORMATION["my to WGS 84",{method_and_parameters}]]"#
    ))
    .unwrap()
}

#[test]
fn geographic_2d_bound_crs_converts_heights_to_and_from_geocentric_as_cs2cs() {
    let geocentric = crs(4978);
    let badekas_parameters = r#"PARAMETER["X-axis translation",-8,ID["EPSG",8605]],PARAMETER["Y-axis translation",160,ID["EPSG",8606]],PARAMETER["Z-axis translation",176,ID["EPSG",8607]],PARAMETER["X-axis rotation",1,ID["EPSG",8608]],PARAMETER["Y-axis rotation",2,ID["EPSG",8609]],PARAMETER["Z-axis rotation",3,ID["EPSG",8610]],PARAMETER["Scale difference",1.000004,ID["EPSG",8611]],PARAMETER["Ordinate 1 of evaluation point",-849640,ID["EPSG",8617]],PARAMETER["Ordinate 2 of evaluation point",-4818500,ID["EPSG",8618]],PARAMETER["Ordinate 3 of evaluation point",4077800,ID["EPSG",8667]]"#;
    // echo 40 -100 50 | cs2cs 9.9.0 -f %.9f "<bound>" EPSG:4978, and echo -849646.728073 -4818380.671766 4077995.881885 | cs2cs -f %.9f EPSG:4978 "<bound>"
    for (bound, to_geocentric, height_from_geocentric) in [
        (
            clarke_1866_bound_crs(
                r#"METHOD["Geocentric translations (geog2D domain)",ID["EPSG",9603]],PARAMETER["X-axis translation",-8,ID["EPSG",8605]],PARAMETER["Y-axis translation",160,ID["EPSG",8606]],PARAMETER["Z-axis translation",176,ID["EPSG",8607]]"#,
            ),
            [-849646.728073419, -4818380.671765895, 4077995.881885295],
            49.999999835,
        ),
        (
            clarke_1866_bound_crs(&format!(
                r#"METHOD["Molodensky-Badekas (CF geog3D domain)",ID["EPSG",1039]],{badekas_parameters}"#
            )),
            [-849646.728852661, -4818380.671850691, 4077995.882174339],
            49.999646415,
        ),
        (
            clarke_1866_bound_crs(&format!(
                r#"METHOD["Molodensky-Badekas (CF geog2D domain)",ID["EPSG",9636]],{badekas_parameters}"#
            )),
            [-849651.413480798, -4818407.238564719, 4078018.518222867],
            14.784213315,
        ),
    ] {
        assert_within(
            only_operation(&bound, &geocentric)
                .convert([40.0, -100.0, 50.0])
                .unwrap(),
            to_geocentric,
            METRE_TOLERANCE,
        );
        let from_geocentric = only_operation(&geocentric, &bound)
            .convert([-849646.728073, -4818380.671766, 4077995.881885])
            .unwrap();
        assert_within(
            from_geocentric,
            [40.0, -100.0, height_from_geocentric],
            METRE_TOLERANCE,
        );
    }
    // echo 40 -100 50 | cs2cs 9.9.0 -f %.9f "<bound>" EPSG:4326
    for (method, height) in [
        (
            r#"METHOD["Molodensky-Badekas (CF geog3D domain)",ID["EPSG",1039]]"#,
            14.784566906,
        ),
        (
            r#"METHOD["Molodensky-Badekas (CF geog2D domain)",ID["EPSG",9636]]"#,
            50.0,
        ),
    ] {
        let bound = clarke_1866_bound_crs(&format!("{method},{badekas_parameters}"));
        assert_within(
            only_operation(&bound, &crs(4326))
                .convert([40.0, -100.0, 50.0])
                .unwrap(),
            [40.000009483, -100.000417628, height],
            METRE_TOLERANCE,
        );
    }
}

const CLARKE_1866_GEOGRAPHIC_3D_CRS: &str = r#"GEOGCRS["my",DATUM["my datum",ELLIPSOID["Clarke 1866",6378206.4,294.978698213898,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,3],AXIS["latitude",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["longitude",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],AXIS["ellipsoidal height",up,ORDER[3],LENGTHUNIT["metre",1]]]"#;
const CLARKE_1866_UTM_ZONE_14N_CRS: &str = r#"PROJCRS["my zone 14",BASEGEOGCRS["my",DATUM["my datum",ELLIPSOID["Clarke 1866",6378206.4,294.978698213898,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]]],CONVERSION["UTM zone 14N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",-99,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["easting",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["northing",north,ORDER[2],LENGTHUNIT["metre",1]]]"#;

#[test]
fn bound_crs_with_a_geocentric_hub_runs_its_transformation() {
    let bound_to_geocentric = |source: &str| {
        Crs::from_wkt(&format!(
            r#"BOUNDCRS[SOURCECRS[{source}],TARGETCRS[{}],ABRIDGEDTRANSFORMATION["my to WGS 84",METHOD["Geocentric translations (geocentric domain)",ID["EPSG",1031]],PARAMETER["X-axis translation",-8,ID["EPSG",8605]],PARAMETER["Y-axis translation",160,ID["EPSG",8606]],PARAMETER["Z-axis translation",176,ID["EPSG",8607]]]]"#,
            crs(4978).to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine).unwrap()
        ))
        .unwrap()
    };
    let geographic_2d = CLARKE_1866_GEOGRAPHIC_3D_CRS
        .replace("CS[ellipsoidal,3]", "CS[ellipsoidal,2]")
        .replace(
            r#",AXIS["ellipsoidal height",up,ORDER[3],LENGTHUNIT["metre",1]]"#,
            "",
        );
    let on_another_meridian = CLARKE_1866_GEOGRAPHIC_3D_CRS
        .replace(r#"PRIMEM["Greenwich",0"#, r#"PRIMEM["my meridian",2.5"#);
    // cs2cs 9.9.0 "<bound>" EPSG:4979 prints the input, as proj ignores the transformation, so the numbers are of the transformation alone:
    // echo 40 -100 50 0 | cct 9.9.0 -d 9 'COORDINATEOPERATION["my to WGS 84",SOURCECRS[<source>],TARGETCRS[<EPSG:4978>],METHOD[..],PARAMETER[..]]', then cs2cs -f %.9f EPSG:4978 EPSG:4979
    // echo 400000 4400000 50 | cs2cs 9.9.0 -f %.12f "<projected source>" "<its base>" comes first for the projected CRS
    for (source, point, point_tolerance, geocentric, geographic) in [
        (
            CLARKE_1866_GEOGRAPHIC_3D_CRS,
            [40.0, -100.0, 50.0],
            DEGREE_TOLERANCE,
            [-849646.728073419, -4818380.671765895, 4077995.881885295],
            [40.000009483, -100.000417619, 14.784213480],
        ),
        (
            &geographic_2d,
            [40.0, -100.0, 50.0],
            DEGREE_TOLERANCE,
            [-849646.728073419, -4818380.671765895, 4077995.881885295],
            [40.000009483, -100.000417619, 14.784213480],
        ),
        (
            &on_another_meridian,
            [40.0, -100.0, 50.0],
            DEGREE_TOLERANCE,
            [-638656.268171438, -4850855.209547993, 4077995.881885295],
            [40.000017628, -97.500337445, 13.706421081],
        ),
        (
            CLARKE_1866_UTM_ZONE_14N_CRS,
            [400_000.0, 4_400_000.0, 50.0],
            METRE_TOLERANCE,
            [-866892.962296195, -4833682.51129952, 4056345.657872096],
            [39.745939285, -100.167574653, 14.859279205],
        ),
    ] {
        let bound = bound_to_geocentric(source);
        for (target, expected) in [(crs(4978), geocentric), (crs(4979), geographic)] {
            assert_within(
                only_operation(&bound, &target).convert(point).unwrap(),
                expected,
                1e-7,
            );
            assert_within(
                only_operation(&target, &bound).convert(expected).unwrap(),
                point,
                point_tolerance,
            );
        }
        let [latitude, longitude, _] = only_operation(&bound, &crs(4326)).convert(point).unwrap();
        assert_within(
            [latitude, longitude, 0.0],
            [geographic[0], geographic[1], 0.0],
            DEGREE_TOLERANCE,
        );
    }
}

const AFFINE_SITE_CRS: &str = r#"ENGCRS["Rotated site grid",BASEENGCRS["Site grid",EDATUM["Site datum"]],DERIVINGCONVERSION["rotation",METHOD["Affine parametric transformation",ID["EPSG",9624]],PARAMETER["A0",100,LENGTHUNIT["metre",1],ID["EPSG",8623]],PARAMETER["A1",1,SCALEUNIT["coefficient",1],ID["EPSG",8624]],PARAMETER["A2",0.5,SCALEUNIT["coefficient",1],ID["EPSG",8625]],PARAMETER["B0",200,LENGTHUNIT["metre",1],ID["EPSG",8639]],PARAMETER["B1",-0.5,SCALEUNIT["coefficient",1],ID["EPSG",8640]],PARAMETER["B2",1,SCALEUNIT["coefficient",1],ID["EPSG",8641]]],CS[Cartesian,2],AXIS["(E)",east],AXIS["(N)",north],LENGTHUNIT["metre",1]]"#;

#[test]
fn derived_engineering_crs_converts_to_and_from_its_base_as_proj() {
    let derived = Crs::from_wkt(AFFINE_SITE_CRS).unwrap();
    let base = Crs::from_wkt(
        r#"ENGCRS["Site grid",EDATUM["Site datum"],CS[Cartesian,2],AXIS["(E)",east],AXIS["(N)",north],LENGTHUNIT["metre",1]]"#,
    )
    .unwrap();
    // projinfo 9.9.0 -s "<derived>" -t "<base>" -o PROJ --single-line
    let to_base = only_operation(&derived, &base);
    assert_eq!(to_base.name(), "Inverse of rotation");
    assert_eq!(
        proj_string_text(to_base.operation()).unwrap(),
        "+proj=pipeline +step +inv +proj=affine +xoff=100 +s11=1 +s12=0.5 +yoff=200 +s21=-0.5 +s22=1"
    );
    // echo 1 2 3 | cs2cs 9.9.0 -f %.9f "<derived>" "<base>", and "<base>" "<derived>"
    assert_within(
        to_base.convert([1.0, 2.0, 3.0]).unwrap(),
        [0.0, -198.0, 3.0],
        METRE_TOLERANCE,
    );
    assert_within(
        only_operation(&base, &derived)
            .convert([1.0, 2.0, 3.0])
            .unwrap(),
        [102.0, 201.5, 3.0],
        METRE_TOLERANCE,
    );
}

#[test]
fn derived_engineering_crs_to_another_with_its_coordinate_system_runs_both_conversions() {
    // projinfo 9.9.0 takes the target for the base CRS, and gives "Inverse of rotation" alone
    let derived = Crs::from_wkt(AFFINE_SITE_CRS).unwrap();
    let to_itself = only_operation(&derived, &derived);
    assert_eq!(to_itself.name(), "Inverse of rotation + rotation");
    assert_within(
        to_itself.convert([1.0, 2.0, 3.0]).unwrap(),
        [1.0, 2.0, 3.0],
        METRE_TOLERANCE,
    );
    let shifted =
        Crs::from_wkt(&AFFINE_SITE_CRS.replace("PARAMETER[\"A0\",100,", "PARAMETER[\"A0\",107,"))
            .unwrap();
    assert_within(
        only_operation(&derived, &shifted)
            .convert([1.0, 2.0, 3.0])
            .unwrap(),
        [8.0, 2.0, 3.0],
        METRE_TOLERANCE,
    );
}

#[test]
fn conversion_to_a_shared_derived_base_cancels_with_its_inverse_as_projinfo_does() {
    let derived = |name: &str, value: u32| {
        let inner: serde_json::Value = serde_json::from_str(include_str!(
            "data/wkt/projjson/derived_parametric_crs.json"
        ))
        .unwrap();
        let mut outer = inner.clone();
        outer["base_crs"] = inner;
        outer["conversion"]["name"] = name.into();
        outer["conversion"]["parameters"][0]["value"] = value.into();
        Crs::from_projjson(&outer.to_string()).unwrap()
    };
    // projinfo 9.9.0 -s "<first>" -t "<second>" --summary
    assert_eq!(
        only_operation(&derived("first", 2), &derived("second", 3)).name(),
        "Inverse of first + second"
    );
}

#[test]
fn temporal_and_parametric_crs_have_no_operation_and_a_compound_crs_runs_without_them() {
    let context = OperationContext::new(OperationAuthority::Any);
    let wgs84 = crs(4326);
    for file in [
        "temporal_crs_count.wkt",
        "parametric_crs.wkt",
        "derived_temporal_crs.wkt",
        "derived_parametric_crs.wkt",
        "derived_engineering_crs.wkt",
    ] {
        let source = wkt2_2019_crs(file);
        // projinfo 9.9.0 -s @<file> -t EPSG:4326 --summary prints "Candidate operations found: 0"
        for (from, to) in [(&source, &wgs84), (&wgs84, &source)] {
            assert!(
                create_operations(from, to, &context).unwrap().is_empty(),
                "{file}"
            );
        }
    }
    // projinfo 9.9.0 -s @<file> -t EPSG:4326 --summary
    assert_eq!(
        names(
            &create_operations(
                &wkt2_2019_crs("compound_crs_spatio_temporal.wkt"),
                &wgs84,
                &context
            )
            .unwrap()
        ),
        ["Inverse of WGS 84 to WGS 84 (G1762)"]
    );
    assert_eq!(
        names(
            &create_operations(
                &wkt2_2019_crs("compound_crs_spatio_parametric.wkt"),
                &wgs84,
                &context
            )
            .unwrap()
        ),
        ["Null geographic offset from WGS 84 to WGS 84"]
    );
}

#[test]
fn compound_crss_on_one_vertical_datum_in_two_units_change_the_height_unit_alone_as_projinfo() {
    let source = Crs::from_user_input("EPSG:6588+6360").unwrap();
    let target = Crs::from_user_input("EPSG:4326+5703").unwrap();
    let context = OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable);
    let operations = create_operations(&source, &target, &context).unwrap();
    // PROJ_NETWORK=OFF projinfo 9.9.1 -s EPSG:6588+6360 -t EPSG:4326+5703 --spatial-test intersects --grid-check known_available --summary
    assert_eq!(
        names(&operations),
        [
            "Inverse of SPCS83 Texas South Central zone (US survey foot) + Conversion from NAVD88 height (ftUS) to NAVD88 height + NAD83(2011) to WGS 84 (1)"
        ]
    );
    // the same with -o PROJ -q --single-line
    assert_eq!(
        proj_string_text(operations[0].operation()).unwrap(),
        "+proj=pipeline +step +proj=unitconvert +xy_in=us-ft +xy_out=m +step +inv +proj=lcc +lat_0=27.8333333333333 +lon_0=-99 +lat_1=30.2833333333333 +lat_2=28.3833333333333 +x_0=600000 +y_0=3999999.9998984 +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +z_in=us-ft +xy_out=deg +z_out=m +step +proj=axisswap +order=2,1"
    );
}
