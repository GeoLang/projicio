#![cfg(feature = "registry")]

use projicio_core::Error;
use projicio_core::iso19111::authority_factory::{
    create_coordinate_reference_system, create_coordinate_reference_system_from_urn,
};
use projicio_core::iso19111::operation::Transformation;
use projicio_core::iso19111::{Criterion, Crs, IdentifiedCrs, WktDialect, WktLayout};
use projicio_core::operation_factory::{CandidateOperations, OperationAuthority};

fn projinfo_matches(output: &str) -> Vec<String> {
    // projinfo --identify prints "<authority>:<code>: <confidence> %" lines after its match count
    output
        .lines()
        .skip_while(|line| !line.starts_with("Identification match count:"))
        .skip(1)
        .map(|line| line.trim_end_matches(" %").replace(": ", " "))
        .collect()
}

fn identified_crs(name: &str, crs: &Crs) -> Vec<String> {
    crs.identify_in(OperationAuthority::Epsg)
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .iter()
        .map(|identified| {
            let identifier = &identified.crs.identifiers()[0];
            format!(
                "{}:{} {}",
                identifier.code_space, identifier.code, identified.confidence
            )
        })
        .collect()
}

fn identified(name: &str, projjson: &str) -> Vec<String> {
    let crs = Crs::from_projjson(projjson).unwrap_or_else(|e| panic!("{name}: {e}"));
    identified_crs(name, &crs)
}

fn confidence(identified: &str) -> u8 {
    let (_, confidence) = identified.rsplit_once(' ').unwrap();
    confidence.parse().unwrap()
}

fn projinfo_text(text: &str) -> &str {
    // projinfo ends its output with an empty line
    text.trim_end_matches('\n')
}

#[test]
fn geographic_crs_without_its_identifier_is_identified_as_projinfo_identifies_it() {
    let matches = identified(
        "ETRS89 without id",
        include_str!("data/identify/etrs89_without_id.json"),
    );
    assert_eq!(
        matches,
        projinfo_matches(include_str!("data/identify/etrs89_without_id.projinfo.txt"))
    );
    assert_eq!(confidence(&matches[0]), 100);
}

#[test]
fn renamed_geographic_crs_is_identified_at_the_lower_confidence_projinfo_gives() {
    let matches = identified(
        "ETRS89 renamed",
        include_str!("data/identify/etrs89_renamed.json"),
    );
    assert_eq!(
        matches,
        projinfo_matches(include_str!("data/identify/etrs89_renamed.projinfo.txt"))
    );
    assert!(confidence(&matches[0]) < 100);
}

#[test]
fn projected_crs_without_its_identifier_is_identified_as_projinfo_identifies_it() {
    let matches = identified(
        "Lambert-93 without id",
        include_str!("data/identify/lambert_93_without_id.json"),
    );
    assert_eq!(
        matches,
        projinfo_matches(include_str!(
            "data/identify/lambert_93_without_id.projinfo.txt"
        ))
    );
    assert_eq!(confidence(&matches[0]), 100);
}

#[test]
fn projected_crs_with_an_unregistered_conversion_matches_only_as_weakly_as_projinfo_says() {
    let matches = identified(
        "Lambert-93 with another false easting",
        include_str!("data/identify/lambert_93_shifted_false_easting.json"),
    );
    assert_eq!(
        matches,
        projinfo_matches(include_str!(
            "data/identify/lambert_93_shifted_false_easting.projinfo.txt"
        ))
    );
    assert!(matches.iter().all(|found| confidence(found) < 50));
}

#[test]
fn method_without_identifier_is_compared_by_the_epsg_code_of_its_name() {
    // EPSG:32663 without ids, whose method 9842 and the method 1028 of EPSG:4087 are both named Equidistant Cylindrical
    let matches = identified(
        "World Equidistant Cylindrical without id",
        include_str!("data/identify/world_equidistant_cylindrical_without_id.json"),
    );
    assert_eq!(
        matches,
        projinfo_matches(include_str!(
            "data/identify/world_equidistant_cylindrical_without_id.projinfo.txt"
        ))
    );
    assert_eq!(confidence(&matches[0]), 100);
}

#[test]
fn parameter_missing_from_the_other_method_with_a_nonzero_value_stays_not_equivalent() {
    // EPSG:4087 has no Latitude of natural origin parameter
    let matches = identified(
        "World Equidistant Cylindrical with latitude of origin 10",
        include_str!("data/identify/world_equidistant_cylindrical_latitude_of_origin_10.json"),
    );
    assert_eq!(
        matches,
        projinfo_matches(include_str!(
            "data/identify/world_equidistant_cylindrical_latitude_of_origin_10.projinfo.txt"
        ))
    );
    assert!(matches.iter().all(|found| confidence(found) < 50));
}

#[test]
fn deprecated_crs_whose_name_only_deprecated_crs_carry_is_identified_at_100() {
    let matches = identified(
        "Cote d'Ivoire without id",
        include_str!("data/identify/cote_d_ivoire_without_id.json"),
    );
    assert_eq!(
        matches,
        projinfo_matches(include_str!(
            "data/identify/cote_d_ivoire_without_id.projinfo.txt"
        ))
    );
    assert_eq!(matches, ["EPSG:4226 100"]);
}

#[test]
fn current_crs_with_the_same_name_hides_a_deprecated_one_from_the_name_search() {
    // proj.db gives three current CRSs the alias NAD83(CSRS98), the name of the deprecated EPSG:4140
    let matches = identified(
        "NAD83(CSRS98) without id",
        include_str!("data/identify/nad83_csrs98_without_id.json"),
    );
    assert_eq!(
        matches,
        projinfo_matches(include_str!(
            "data/identify/nad83_csrs98_without_id.projinfo.txt"
        ))
    );
    assert!(!matches.iter().any(|found| found.starts_with("EPSG:4140 ")));
}

#[test]
fn deprecated_crs_with_its_identifier_is_identified_at_100() {
    // projinfo --identify --authority EPSG EPSG:4140 prints EPSG:4140: 100 %
    let crs = create_coordinate_reference_system(4140).unwrap();
    assert_eq!(identified_crs("EPSG:4140", &crs), ["EPSG:4140 100"]);
}

#[test]
fn esri_projected_crs_without_axes_matches_through_its_implicit_coordinate_system() {
    let wkt = include_str!("data/identify/sweref99_tm_esri.wkt").trim_end();
    let crs = Crs::from_wkt(wkt).unwrap();
    let matches = identified_crs("SWEREF99 TM from ESRI WKT", &crs);
    assert_eq!(
        matches,
        projinfo_matches(include_str!("data/identify/sweref99_tm_esri.projinfo.txt"))
    );
    assert_eq!(confidence(&matches[0]), 100);
}

#[test]
fn geographic_crs_named_by_an_old_datum_alias_matches_the_crs_whose_datum_has_that_alias() {
    let matches = identified(
        "ETRS89 named EUREF89",
        include_str!("data/identify/etrs89_named_euref89.json"),
    );
    assert_eq!(
        matches,
        projinfo_matches(include_str!(
            "data/identify/etrs89_named_euref89.projinfo.txt"
        ))
    );
    assert_eq!(confidence(&matches[0]), 70);
}

#[test]
fn projected_crs_named_by_its_epsg_alias_is_identified_at_90() {
    for (name, projjson, projinfo) in [
        (
            "British National Grid",
            include_str!("data/identify/british_national_grid_by_alias.json"),
            include_str!("data/identify/british_national_grid_by_alias.projinfo.txt"),
        ),
        (
            "DHDN / Gauss-Kruger zone 3",
            include_str!("data/identify/gauss_kruger_zone_3_by_alias.json"),
            include_str!("data/identify/gauss_kruger_zone_3_by_alias.projinfo.txt"),
        ),
    ] {
        let matches = identified(name, projjson);
        assert_eq!(matches, projinfo_matches(projinfo), "{name}");
        assert_eq!(confidence(&matches[0]), 90, "{name}");
    }
}

#[test]
fn utm_31n_plus_wgs84_compd_cs_writes_back_with_its_authority() {
    // the input is the COMPD_CS of projinfo's WKT1 GDAL for EPSG:32631 and EPSG:4326
    let wkt = include_str!("data/identify/utm_31n_plus_wgs84_compd_cs.wkt").trim_end();
    let crs = Crs::from_wkt(wkt).unwrap();
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt1Gdal, WktLayout::MultiLine)
            .unwrap(),
        projinfo_text(include_str!(
            "data/identify/utm_31n_plus_wgs84_compd_cs.projinfo.wkt"
        ))
    );
}

#[test]
fn renamed_geographic_crs_is_equivalent_but_not_strictly_equivalent() {
    let wgs84 = Crs::from_projjson(include_str!("data/wkt/projjson/epsg_4326.json")).unwrap();
    let mut renamed = wgs84.clone();
    if let Crs::Geographic(geographic) = &mut renamed {
        geographic.name.push_str(" renamed");
    }
    assert!(wgs84.is_equivalent_to(&wgs84.clone(), Criterion::Strict));
    assert!(wgs84.is_equivalent_to(&renamed, Criterion::Equivalent));
    assert!(!wgs84.is_equivalent_to(&renamed, Criterion::Strict));
}

#[test]
fn compd_cs_whose_geographic_crs_differs_only_in_name_is_refused_as_projinfo_refuses_it() {
    // CompoundCRS::createLax compares the two geographic CRSs under STRICT
    let wkt = include_str!("data/identify/tm_plus_renamed_wgs84_compd_cs.wkt").trim_end();
    let projinfo = include_str!("data/identify/tm_plus_renamed_wgs84_compd_cs.projinfo.txt");
    let (_, expected) = projinfo.trim_end().rsplit_once("failed: ").unwrap();
    let err = Crs::from_wkt(wkt).unwrap_err();
    assert!(
        matches!(&err, Error::InvalidCompoundCrs(message) if message == expected),
        "{err}"
    );
}

#[test]
fn bound_crs_of_a_vertical_crs_reverses_its_geoid_method_as_projinfo_does() {
    let wkt = include_str!("data/identify/egm2008_height_bound_crs.wkt").trim_end();
    let crs = Crs::from_wkt(wkt).unwrap();
    let Crs::Bound(bound) = &crs else {
        panic!("a BOUNDCRS reads as a BoundCRS");
    };
    // the EPSG code for Interpolation CRS parameter becomes the interpolation CRS
    assert!(bound.transformation.interpolation_crs.is_some());
    assert_eq!(bound.transformation.parameter_values.len(), 1);
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::MultiLine)
            .unwrap(),
        projinfo_text(include_str!(
            "data/identify/egm2008_height_bound_crs.projinfo.wkt"
        ))
    );

    let crs =
        Crs::from_projjson(include_str!("data/identify/egm2008_height_bound_crs.json")).unwrap();
    assert_eq!(
        crs.to_projjson(),
        projinfo_text(include_str!(
            "data/identify/egm2008_height_bound_crs_from_json.projinfo.json"
        ))
    );
}

#[test]
fn projjson_bound_crs_with_an_explicit_source_keeps_its_interpolation_crs_code_as_projinfo_does() {
    // PROJ reads a PROJJSON transformation parameter as a measure, whose integer value is 0
    let crs = Crs::from_projjson(include_str!(
        "data/identify/egm2008_height_bound_crs_explicit_source.json"
    ))
    .unwrap();
    let Crs::Bound(bound) = &crs else {
        panic!("a PROJJSON BoundCRS reads as a BoundCRS");
    };
    assert!(bound.transformation.interpolation_crs.is_none());
    assert_eq!(bound.transformation.parameter_values.len(), 2);
    assert_eq!(
        crs.to_projjson(),
        projinfo_text(include_str!(
            "data/identify/egm2008_height_bound_crs_explicit_source.projinfo.json"
        ))
    );
}

fn identify_data(file_name: &str) -> String {
    let path = format!(
        "{}/tests/data/identify/{file_name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn projinfo_printed(identified: &IdentifiedCrs) -> String {
    let printed = match (identified.crs.identifiers(), &identified.crs) {
        ([identifier, ..], _) => format!("{}:{}", identifier.code_space, identifier.code),
        // projinfo --identify prints a BoundCRS without identifier by the identifier of its base CRS
        ([], Crs::Bound(bound)) => {
            let base = &bound.source_crs.identifiers()[0];
            format!("BoundCRS of {}:{}", base.code_space, base.code)
        }
        // projinfo --identify prints a compound CRS without identifier by the codes of its two components
        ([], Crs::Compound(compound)) => {
            let horizontal = &compound.components[0].identifiers()[0];
            let vertical = &compound.components[1].identifiers()[0];
            format!(
                "{}:{}+{}",
                horizontal.code_space, horizontal.code, vertical.code
            )
        }
        ([], other) => panic!("{} has no identifier", other.name()),
    };
    format!("{printed} {}", identified.confidence)
}

fn projinfo_identified(name: &str) -> (Vec<String>, Vec<String>) {
    // projinfo --identify -o PROJJSON -q "$(cat <name>.json)" > <name>.projinfo.txt
    let crs = Crs::from_projjson(&identify_data(&format!("{name}.json")))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let matches = crs
        .identify_in(OperationAuthority::Epsg)
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .iter()
        .map(projinfo_printed)
        .collect();
    (
        matches,
        projinfo_matches(&identify_data(&format!("{name}.projinfo.txt"))),
    )
}

#[test]
fn vertical_crs_without_its_identifier_is_identified_as_projinfo_identifies_it() {
    let (matches, projinfo) = projinfo_identified("navd88_height_without_id");
    assert_eq!(matches, projinfo);
    assert_eq!(matches, ["EPSG:5703 100"]);
}

#[test]
fn vertical_crs_named_by_part_of_a_name_is_found_by_the_approximate_search_at_90() {
    // NAVD88 depth and NAVD88 height (ftUS) also hold the name, and are not equivalent
    let (matches, projinfo) = projinfo_identified("navd88_height_named_navd88");
    assert_eq!(matches, projinfo);
    assert_eq!(matches, ["EPSG:5703 90"]);
}

#[test]
fn vertical_crs_with_the_identifier_of_another_crs_is_identified_at_25() {
    let (matches, projinfo) =
        projinfo_identified("navd88_height_ftus_with_the_id_of_navd88_height");
    assert_eq!(matches, projinfo);
    assert_eq!(matches, ["EPSG:5703 25"]);
}

#[test]
fn renamed_compound_crs_is_found_through_its_identified_components_at_70() {
    let (matches, projinfo) = projinfo_identified("etrs89_utm_32n_nn2000_renamed");
    assert_eq!(matches, projinfo);
    assert_eq!(matches, ["EPSG:5972 70"]);
}

#[test]
fn compound_crs_named_unknown_is_found_through_its_identified_components_at_90() {
    let (matches, projinfo) = projinfo_identified("etrs89_utm_32n_nn2000_unknown");
    assert_eq!(matches, projinfo);
    assert_eq!(matches, ["EPSG:5972 90"]);
}

#[test]
fn compound_crs_whose_parts_no_registered_compound_crs_holds_is_built_from_its_identified_parts() {
    let (matches, projinfo) = projinfo_identified("utm_31n_plus_egm96_height_without_id");
    assert_eq!(matches, projinfo);
    assert_eq!(matches, ["EPSG:32631+5773 100"]);
}

#[test]
fn compound_crs_with_an_engineering_component_is_found_through_its_vertical_crs_at_25() {
    let (matches, projinfo) = projinfo_identified("site_grid_plus_odn_height");
    assert_eq!(matches, projinfo);
    assert_eq!(matches.len(), 35);
    assert!(matches.iter().all(|found| confidence(found) == 25));

    let crs =
        Crs::from_projjson(include_str!("data/identify/site_grid_plus_odn_height.json")).unwrap();
    let Crs::Compound(compound) = &crs else {
        panic!("a CompoundCRS reads as a compound CRS");
    };
    // projinfo --identify -q -o WKT2_2019 'ENGCRS["Site grid",EDATUM["Site datum"],CS[Cartesian,2],AXIS["easting (x)",east,LENGTHUNIT["metre",1]],AXIS["northing (y)",north,LENGTHUNIT["metre",1]]]' prints "Identification match count: 0"
    assert!(
        compound.components[0]
            .identify_in(OperationAuthority::Epsg)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn temporal_parametric_and_derived_engineering_crs_match_no_registered_crs() {
    // projinfo --identify -q -o WKT2_2019 "$(cat <file>)" prints "Identification match count: 0"
    for wkt in [
        include_str!("data/wkt/wkt2_2019/temporal_crs_count.wkt"),
        include_str!("data/wkt/wkt2_2019/parametric_crs.wkt"),
        include_str!("data/wkt/wkt2_2019/derived_temporal_crs.wkt"),
        include_str!("data/wkt/wkt2_2019/derived_parametric_crs.wkt"),
        include_str!("data/wkt/wkt2_2019/derived_engineering_crs.wkt"),
        include_str!("data/wkt/wkt2_2019/compound_crs_spatio_temporal.wkt"),
    ] {
        let matches = Crs::from_wkt(wkt)
            .unwrap()
            .identify_in(OperationAuthority::Any)
            .unwrap();
        assert!(matches.is_empty(), "{wkt}: {}", matches.len());
    }
}

#[test]
fn compound_crs_with_a_bound_vertical_component_is_found_through_its_horizontal_crs_at_25() {
    let (matches, projinfo) = projinfo_identified("wgs84_plus_egm96_height_with_geoid_grid");
    assert_eq!(matches, projinfo);
    assert_eq!(matches, ["EPSG:9518 25", "EPSG:9707 25", "EPSG:9705 25"]);

    // projinfo --identify -o PROJJSON -q "$(cat egm2008_height_bound_crs.json)" prints "Identification match count: 0"
    let bound =
        Crs::from_projjson(include_str!("data/identify/egm2008_height_bound_crs.json")).unwrap();
    assert!(
        bound
            .identify_in(OperationAuthority::Epsg)
            .unwrap()
            .is_empty()
    );
}

fn wkt_identified(name: &str) -> (Vec<IdentifiedCrs>, Vec<String>) {
    // projinfo --identify -q -o WKT2_2019 --single-line "$(cat <name>.wkt)" > <name>.projinfo.txt
    let wkt = identify_data(&format!("{name}.wkt"));
    let crs = Crs::from_wkt(wkt.trim_end()).unwrap_or_else(|e| panic!("{name}: {e}"));
    let identified = crs
        .identify_in(OperationAuthority::Epsg)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    (
        identified,
        projinfo_matches(&identify_data(&format!("{name}.projinfo.txt"))),
    )
}

fn printed(identified: &[IdentifiedCrs]) -> Vec<String> {
    identified.iter().map(projinfo_printed).collect()
}

fn bound_transformation(identified: &IdentifiedCrs) -> &Transformation {
    let Crs::Bound(bound) = &identified.crs else {
        panic!("{} is not a BoundCRS", identified.crs.name());
    };
    &bound.transformation
}

fn transformation_code(identified: &IdentifiedCrs) -> String {
    let identifier = &bound_transformation(identified).identifiers[0];
    format!("{}:{}", identifier.code_space, identifier.code)
}

#[test]
fn towgs84_of_a_registered_helmert_binds_the_base_crs_with_that_transformation() {
    let (identified, projinfo) = wkt_identified("dhdn_with_the_towgs84_of_epsg_1777");
    assert_eq!(printed(&identified), projinfo);
    assert_eq!(printed(&identified), ["BoundCRS of EPSG:4314 100"]);
    // PROJ_NETWORK=OFF projinfo -s EPSG:4314 -t EPSG:4326 --spatial-test intersects --grid-check none --summary lists EPSG:1777, whose projinfo -k operation EPSG:1777 -o PROJ helmert step holds the TOWGS84's seven values
    assert_eq!(transformation_code(&identified[0]), "EPSG:1777");
}

#[test]
fn projjson_bound_crs_without_any_id_finds_its_transformation_by_method_name() {
    let name = "dhdn_bound_to_wgs84_without_any_id";
    let crs = Crs::from_projjson(&identify_data(&format!("{name}.json"))).unwrap();
    let identified = crs.identify_in(OperationAuthority::Epsg).unwrap();
    assert_eq!(
        printed(&identified),
        projinfo_matches(&identify_data(&format!("{name}.projinfo.txt")))
    );
    assert_eq!(printed(&identified), ["BoundCRS of EPSG:4314 100"]);
    assert_eq!(transformation_code(&identified[0]), "EPSG:1777");
}

#[test]
fn projjson_bound_crs_holding_a_parsed_inverse_helmert_takes_the_registered_one_at_100() {
    for name in [
        "ig05_12_bound_to_wgs84_without_its_id",
        "ig05_12_bound_to_wgs84_without_any_id",
    ] {
        let crs = Crs::from_projjson(&identify_data(&format!("{name}.json"))).unwrap();
        let identified = crs.identify_in(OperationAuthority::Epsg).unwrap();
        // the parsed transformation and EPSG's inverse of EPSG:9189 both write the pipeline of PROJ_NETWORK=OFF projinfo -s EPSG:6989 -t EPSG:4326 -o PROJ, where projinfo --identify gives 70 as it writes the parsed helmert step without +inv
        assert_eq!(
            printed(&identified),
            ["BoundCRS of EPSG:6989 100"],
            "{name}"
        );
        assert_eq!(
            transformation_code(&identified[0]),
            "DERIVED_FROM(INVERSE(EPSG)):9189",
            "{name}"
        );
    }
}

#[test]
fn projjson_bound_crs_holding_a_parsed_inverse_helmert_runs_it_as_cs2cs_runs_epsg_6989() {
    let bound =
        Crs::from_projjson(&identify_data("ig05_12_bound_to_wgs84_without_its_id.json")).unwrap();
    let wgs84 = create_coordinate_reference_system(4326).unwrap();
    // echo 32 35 0 | cs2cs -f %.9f EPSG:6989 EPSG:4326, where cs2cs on "$(cat ig05_12_bound_to_wgs84_without_its_id.json)" runs the helmert forward and gives 31.999630698 34.999300502
    let [latitude, longitude, _] = CandidateOperations::new(&bound, &wgs84)
        .unwrap()
        .convert([32.0, 35.0, 0.0])
        .unwrap();
    assert!((latitude - 32.000369294).abs() < 1e-8, "{latitude}");
    assert!((longitude - 35.000699500).abs() < 1e-8, "{longitude}");
}

#[test]
fn towgs84_matching_no_registered_operation_keeps_it_at_70() {
    let (identified, projinfo) = wkt_identified("dhdn_with_an_unregistered_towgs84");
    assert_eq!(printed(&identified), projinfo);
    assert_eq!(printed(&identified), ["BoundCRS of EPSG:4314 70"]);
    let transformation = bound_transformation(&identified[0]);
    assert!(transformation.identifiers.is_empty());
    assert_eq!(transformation.name, "Transformation from DHDN to WGS84");
}

#[test]
fn zero_towgs84_matches_the_null_geographic_offset_at_the_base_confidence() {
    let (identified, projinfo) = wkt_identified("wgs84_with_a_zero_towgs84");
    assert_eq!(printed(&identified), projinfo);
    assert_eq!(printed(&identified), ["BoundCRS of EPSG:4326 100"]);
    assert_eq!(
        bound_transformation(&identified[0]).name,
        "Transformation from WGS 84 to WGS84"
    );

    // PROJ_NETWORK=OFF projinfo -s EPSG:4326 -t EPSG:4326 --spatial-test intersects --summary lists only the Null geographic offset from WGS 84 to WGS 84
    let (identified, projinfo) = wkt_identified("wgs84_with_a_nonzero_towgs84");
    assert_eq!(printed(&identified), projinfo);
    assert_eq!(printed(&identified), ["BoundCRS of EPSG:4326 70"]);
}

#[test]
fn ntf_paris_takes_the_helmert_after_the_longitude_rotation_of_epsg_8094() {
    let (identified, projinfo) = wkt_identified("ntf_paris_with_the_towgs84_of_epsg_1193");
    assert_eq!(printed(&identified), projinfo);
    assert_eq!(printed(&identified), ["BoundCRS of EPSG:4807 100"]);
    // PROJ_NETWORK=OFF projinfo -k operation EPSG:8094 -o WKT2_2019 has the steps EPSG:1763, a longitude rotation, and EPSG:1193
    assert_eq!(transformation_code(&identified[0]), "EPSG:1193");
}

#[test]
fn projected_crs_with_towgs84_is_bound_through_the_operations_of_its_base_crs() {
    let (identified, projinfo) =
        wkt_identified("british_national_grid_with_the_towgs84_of_epsg_1314");
    assert_eq!(printed(&identified), projinfo);
    assert_eq!(printed(&identified), ["BoundCRS of EPSG:27700 100"]);
    // PROJ_NETWORK=OFF projinfo -s EPSG:4277 -t EPSG:4326 --spatial-test intersects -o PROJ --single-line writes the TOWGS84's helmert step for EPSG:1314
    assert_eq!(transformation_code(&identified[0]), "EPSG:1314");
}

#[test]
fn compd_cs_with_towgs84_is_found_at_25_by_its_name_and_by_its_bound_horizontal_crs() {
    // CompoundCRS::identify finds EPSG:7405 by name, which is not equivalent with a BoundCRS horizontal component
    let (identified, projinfo) =
        wkt_identified("british_national_grid_with_towgs84_plus_odn_height");
    assert_eq!(printed(&identified), projinfo);
    assert_eq!(printed(&identified), ["EPSG:7405 25"]);

    // createCompoundCRSFromExisting looks the BoundCRS of EPSG:27700 up by its base CRS
    let (identified, projinfo) =
        wkt_identified("british_national_grid_with_towgs84_plus_odn_height_named_unknown");
    assert_eq!(printed(&identified), projinfo);
    assert_eq!(printed(&identified), ["EPSG:7405 25"]);
}

#[test]
fn bound_crs_of_a_grid_to_wgs84_is_refused_as_projinfo_refuses_it() {
    // PROJ_NETWORK=OFF projinfo --identify -q -o WKT2_2019 --single-line "$(cat clarke_1866_with_conus_nadgrids.proj) +type=crs" > clarke_1866_with_conus_nadgrids.projinfo.txt 2>&1
    let text = identify_data("clarke_1866_with_conus_nadgrids.proj");
    let crs = Crs::from_proj_string(text.trim_end()).unwrap();
    let projinfo = identify_data("clarke_1866_with_conus_nadgrids.projinfo.txt");
    let (_, expected) = projinfo
        .trim_end()
        .rsplit_once("Identification failed: ")
        .unwrap();
    let error = crs.identify_in(OperationAuthority::Epsg).unwrap_err();
    assert!(
        matches!(&error, Error::UnsupportedCrs(message) if message == expected),
        "{error}"
    );
}

fn identified_in_any_authority(name: &str, crs: &Crs) -> Vec<String> {
    crs.identify_in(OperationAuthority::Any)
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .iter()
        .map(projinfo_printed)
        .collect()
}

#[test]
fn registry_crs_of_every_authority_is_identified_by_its_code_in_any_authority() {
    let codes = [
        ("EPSG", "4326"),
        ("EPSG", "2154"),
        ("EPSG", "3857"),
        ("EPSG", "5972"),
        ("EPSG", "5703"),
        ("ESRI", "102100"),
        ("ESRI", "105700"),
        ("IGNF", "LAMB93"),
        ("IGNF", "RGF93CC42.IGN69"),
        ("OGC", "CRS84"),
        ("IAU_2015", "49900"),
        ("IAU_2015", "49910"),
        ("PROJ", "S_JTSK_BALTIC_HEIGHT"),
        ("NKG", "ETRF14"),
    ];
    for (authority, code) in codes {
        let urn = format!("urn:ogc:def:crs:{authority}::{code}");
        let crs = create_coordinate_reference_system_from_urn(&urn)
            .unwrap_or_else(|e| panic!("{urn}: {e}"));
        // projinfo --identify -q -o PROJ urn:ogc:def:crs:<authority>::<code> prints "<authority>:<code>: 100 %"
        assert_eq!(
            identified_in_any_authority(&urn, &crs),
            [format!("{authority}:{code} 100")]
        );
    }
}

#[test]
fn crs_without_identifiers_is_identified_in_any_authority_as_projinfo_identifies_it() {
    // projinfo --identify -q -o PROJ "$(cat <name>.json)" > <name>.projinfo.txt
    for name in [
        "ignf_lambert_93_without_ids",
        "ignf_lambert_93_named_unknown",
        "iau_mars_equirectangular_without_ids",
        "iau_moon_sphere_without_ids",
        "ignf_ngf_ign_1969_without_ids",
        "esri_wgs_1984_geoid_without_ids",
        "esri_gcs_fischer_1960_without_ids",
        "esri_gcs_fischer_1960_named_unknown",
        "esri_web_mercator_auxiliary_sphere_named_unknown",
        "ignf_rgf93_cc42_plus_ngf_ign_1969_named_unknown",
        "proj_s_jtsk_krovak_plus_baltic_height_named_unknown",
        "etrs89_utm_32n_nn2000_unknown",
        "navd88_height_without_id",
        "utm_31n_plus_egm96_height_without_id",
    ] {
        let crs = Crs::from_projjson(&identify_data(&format!("{name}.json")))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            identified_in_any_authority(name, &crs),
            projinfo_matches(&identify_data(&format!("{name}.projinfo.txt"))),
            "{name}"
        );
    }
}

#[test]
fn esri_projected_crs_named_unknown_is_found_through_its_text_definition_as_projinfo_finds_it() {
    // projinfo --identify -o PROJJSON -q "$(cat <name>.json)" > <name>.projinfo.txt, the JSON being projinfo -o PROJJSON -q --single-line ESRI:<code> | jq -c 'del(.id) | .name="unknown"' for ESRI:102005, 102016 and 103881
    for (name, expected) in [
        (
            "esri_usa_contiguous_equidistant_conic_named_unknown",
            &["ESRI:102005 90"][..],
        ),
        (
            "esri_north_pole_azimuthal_equidistant_named_unknown",
            &["ESRI:102016 90", "ESRI:102429 90"],
        ),
        (
            "esri_moon_2000_equidistant_cylindrical_named_unknown",
            &["ESRI:103881 90"],
        ),
    ] {
        let crs = Crs::from_projjson(&identify_data(&format!("{name}.json")))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let identified = identified_in_any_authority(name, &crs);
        assert_eq!(
            identified,
            projinfo_matches(&identify_data(&format!("{name}.projinfo.txt"))),
            "{name}"
        );
        assert_eq!(identified, expected, "{name}");
    }

    let name = "esri_usa_contiguous_equidistant_conic_named_unknown_esri_wkt";
    let crs = Crs::from_wkt(identify_data(&format!("{name}.wkt")).trim_end()).unwrap();
    // projinfo --identify -o WKT1_ESRI -q --single-line "$(cat <name>.wkt)" > <name>.projinfo.txt, the WKT being projinfo -o WKT1_ESRI -q --single-line ESRI:102005 renamed unknown
    assert_eq!(
        identified_in_any_authority(name, &crs),
        projinfo_matches(&identify_data(&format!("{name}.projinfo.txt")))
    );
}

#[test]
fn ellipsoid_alone_finds_the_geodetic_crs_of_every_authority_in_proj_db_order() {
    for (proj_string, name, count) in [
        ("+proj=longlat +ellps=GRS80 +type=crs", "longlat_grs80", 295),
        ("+proj=geocent +ellps=GRS80 +type=crs", "geocent_grs80", 226),
    ] {
        let crs = Crs::from_proj_string(proj_string).unwrap();
        let matches = identified_in_any_authority(name, &crs);
        // projinfo --identify -q -o PROJ "<proj_string>" > <name>.projinfo.txt
        assert_eq!(
            matches,
            projinfo_matches(&identify_data(&format!("{name}.projinfo.txt"))),
            "{name}"
        );
        assert_eq!(matches.len(), count, "{name}");
    }
}

#[test]
fn lambert_93_proj_string_finds_the_epsg_and_ignf_crs_with_its_conversion() {
    let crs = Crs::from_proj_string(
        "+proj=lcc +lat_0=46.5 +lon_0=3 +lat_1=49 +lat_2=44 +x_0=700000 +y_0=6600000 +ellps=GRS80 +type=crs",
    )
    .unwrap();
    // projinfo --identify -q -o PROJ "+proj=lcc +lat_0=46.5 +lon_0=3 +lat_1=49 +lat_2=44 +x_0=700000 +y_0=6600000 +ellps=GRS80 +type=crs"
    assert_eq!(
        identified_in_any_authority("Lambert-93 PROJ string", &crs),
        [
            "EPSG:2154 70",
            "EPSG:9793 70",
            "EPSG:9794 70",
            "IGNF:LAMB93 70",
            "IGNF:RGF93LAMB93 70",
        ]
    );
}

#[test]
fn wkt1_without_identifiers_and_bound_crs_are_identified_in_any_authority() {
    let wgs84 = Crs::from_wkt(r#"GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]]"#).unwrap();
    // projinfo --identify -q -o PROJ 'GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]]'
    assert_eq!(
        identified_in_any_authority("WGS 84 WKT1", &wgs84),
        ["EPSG:4326 100"]
    );

    let dhdn = identify_data("dhdn_with_the_towgs84_of_epsg_1777.wkt");
    let bound = Crs::from_wkt(dhdn.trim_end()).unwrap();
    // projinfo --identify -q -o PROJ "$(cat dhdn_with_the_towgs84_of_epsg_1777.wkt)"
    assert_eq!(
        identified_in_any_authority("DHDN with TOWGS84", &bound),
        ["BoundCRS of EPSG:4314 100"]
    );
}

#[test]
fn esri_crs_on_an_ellipsoid_of_inverse_flattening_0_is_identified_at_100_as_projinfo_identifies_it()
{
    // projinfo ESRI:104900 -o WKT1_ESRI -q > esri_gcs_mercury_2000.wkt, whose ellipsoid proj.db gives an inverse flattening of 0
    let crs = Crs::from_wkt(identify_data("esri_gcs_mercury_2000.wkt").trim_end()).unwrap();
    // projinfo --identify "$(cat esri_gcs_mercury_2000.wkt)" prints ESRI:104900: 100 %
    assert_eq!(
        identified_in_any_authority("esri_gcs_mercury_2000", &crs),
        ["ESRI:104900 100"]
    );
}
