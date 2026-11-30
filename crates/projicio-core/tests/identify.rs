use projicio_core::Error;
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::{Criterion, Crs, WktDialect, WktLayout};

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
    crs.identify()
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

fn projinfo_identified(name: &str) -> (Vec<String>, Vec<String>) {
    // projinfo --identify -o PROJJSON -q "$(cat <name>.json)" > <name>.projinfo.txt
    let read = |extension: &str| {
        let path = format!(
            "{}/tests/data/identify/{name}.{extension}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    };
    let crs = Crs::from_projjson(&read("json")).unwrap_or_else(|e| panic!("{name}: {e}"));
    let matches = crs
        .identify()
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .iter()
        .map(|identified| {
            let printed = match (identified.crs.identifiers(), &identified.crs) {
                ([identifier, ..], _) => format!("{}:{}", identifier.code_space, identifier.code),
                // projinfo --identify prints a compound CRS without identifier by the codes of its two components
                ([], Crs::Compound(compound)) => {
                    let horizontal = &compound.components[0].identifiers()[0];
                    let vertical = &compound.components[1].identifiers()[0];
                    format!(
                        "{}:{}+{}",
                        horizontal.code_space, horizontal.code, vertical.code
                    )
                }
                ([], other) => panic!("{name}: {} has no identifier", other.name()),
            };
            format!("{printed} {}", identified.confidence)
        })
        .collect();
    (matches, projinfo_matches(&read("projinfo.txt")))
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
    assert_eq!(matches.len(), 33);
    assert!(matches.iter().all(|found| confidence(found) == 25));

    let crs =
        Crs::from_projjson(include_str!("data/identify/site_grid_plus_odn_height.json")).unwrap();
    let Crs::Compound(compound) = &crs else {
        panic!("a CompoundCRS reads as a compound CRS");
    };
    // projinfo --identify -q 'ENGCRS["Site grid",EDATUM["Site datum"],CS[Cartesian,2],AXIS["easting (x)",east,LENGTHUNIT["metre",1]],AXIS["northing (y)",north,LENGTHUNIT["metre",1]]]' prints "Identification match count: 0"
    assert!(compound.components[0].identify().unwrap().is_empty());
}

#[test]
fn compound_crs_with_a_bound_vertical_component_is_found_through_its_horizontal_crs_at_25() {
    let (matches, projinfo) = projinfo_identified("wgs84_plus_egm96_height_with_geoid_grid");
    assert_eq!(matches, projinfo);
    assert_eq!(matches, ["EPSG:9518 25", "EPSG:9707 25", "EPSG:9705 25"]);

    // projinfo --identify -o PROJJSON -q "$(cat egm2008_height_bound_crs.json)" prints "Identification match count: 0"
    let bound =
        Crs::from_projjson(include_str!("data/identify/egm2008_height_bound_crs.json")).unwrap();
    assert!(bound.identify().unwrap().is_empty());
}
