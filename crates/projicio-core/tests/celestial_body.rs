#![cfg(feature = "registry")]

use projicio_core::iso19111::authority_factory::create_coordinate_reference_system_of;
use projicio_core::iso19111::{Crs, WktDialect, WktLayout};
use projicio_core::operation_factory::{
    CandidateOperation, OperationAuthority, OperationContext, create_operations,
};
use projicio_core::registry::{Authority, AuthorityCode, CrsCode};

fn data(name: &str) -> String {
    let path = format!(
        "{}/tests/data/celestial_body/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn wkt2(crs: &Crs) -> String {
    crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::MultiLine)
        .unwrap()
}

fn projinfo_wkt(name: &str) -> String {
    // projinfo ends its output with an empty line
    data(name).trim_end_matches('\n').to_string()
}

fn operations(source: &Crs, target: &Crs) -> Result<Vec<CandidateOperation>, String> {
    // projinfo -s -t searches every authority
    create_operations(
        source,
        target,
        &OperationContext::new(OperationAuthority::Any),
    )
    .map_err(|error| error.to_string())
}

fn operations_error(source: &Crs, target: &Crs) -> String {
    operations(source, target)
        .err()
        .unwrap_or_else(|| panic!("{} to {} built operations", source.name(), target.name()))
}

fn esri_crs(code: &str) -> Crs {
    create_coordinate_reference_system_of(CrsCode::Authority(AuthorityCode {
        authority: Authority::Esri,
        code,
    }))
    .unwrap()
}

fn geographic_crs_on_sphere(ellipsoid_name: &str, radius: f64) -> Crs {
    Crs::from_wkt(&format!(
        r#"GEOGCRS["a",DATUM["d",ELLIPSOID["{ellipsoid_name}",{radius},0,LENGTHUNIT["metre",1]]],CS[ellipsoidal,2],AXIS["lat",north,ANGLEUNIT["degree",0.0174532925199433]],AXIS["lon",east,ANGLEUNIT["degree",0.0174532925199433]]]"#
    ))
    .unwrap()
}

#[test]
fn non_earth_crs_without_a_prime_meridian_takes_the_reference_meridian_as_projinfo() {
    let wkt = Crs::from_wkt(data("mars_without_primem.wkt").trim_end()).unwrap();
    // projinfo "$(cat mars_without_primem.wkt)" -o WKT2_2019 -q > mars_without_primem.projinfo.wkt, which writes PRIMEM["Reference meridian",0,...]
    assert_eq!(wkt2(&wkt), projinfo_wkt("mars_without_primem.projinfo.wkt"));

    let proj_string = Crs::from_proj_string("+proj=longlat +R=3396190 +type=crs").unwrap();
    // projinfo "+proj=longlat +R=3396190 +type=crs" -o WKT2_2019 -q > mars_radius.projinfo.wkt
    assert_eq!(wkt2(&proj_string), projinfo_wkt("mars_radius.projinfo.wkt"));
}

#[test]
fn esri_wkt_of_a_moon_crs_reads_as_projinfo_reads_it() {
    let crs = Crs::from_wkt(data("esri_moon_2000_equidistant_cylindrical.wkt").trim_end()).unwrap();
    // projinfo "$(cat esri_moon_2000_equidistant_cylindrical.wkt)" -o WKT2_2019 -q > esri_moon_2000_equidistant_cylindrical.projinfo.wkt, the WKT being projinfo -o WKT1_ESRI -q ESRI:103881
    assert_eq!(
        wkt2(&crs),
        projinfo_wkt("esri_moon_2000_equidistant_cylindrical.projinfo.wkt")
    );
}

#[test]
fn operations_between_crs_of_two_celestial_bodies_raise_as_projinfo() {
    let wgs84 = Crs::from_user_input("EPSG:4326").unwrap();
    let cases = [
        // projinfo -s IAU_2015:49900 -t EPSG:4326 prints "createOperations() failed with: Source and target ellipsoid do not belong to the same celestial body (Mars vs Earth)."
        ("IAU_2015:49900", "(Mars vs Earth)."),
        // projinfo -s ESRI:104903 -t EPSG:4326 prints "... (Moon vs Earth)."
        ("ESRI:104903", "(Moon vs Earth)."),
        // projinfo -s "+proj=longlat +R=1000000 +type=crs" -t EPSG:4326 prints "... (Non-Earth body vs Earth)."
        (
            "+proj=longlat +R=1000000 +type=crs",
            "(Non-Earth body vs Earth).",
        ),
    ];
    for (source, bodies) in cases {
        let error = operations_error(&Crs::from_user_input(source).unwrap(), &wgs84);
        assert!(
            error.ends_with(&format!(
                "Source and target ellipsoid do not belong to the same celestial body {bodies}"
            )),
            "{source}: {error}"
        );
    }
}

#[test]
fn crs_of_one_body_in_two_authorities_have_operations_between_them() {
    let iau_mars = Crs::from_user_input("IAU_2015:49900").unwrap();
    // projinfo -s IAU_2015:49900 -t ESRI:104905 --summary lists "Ballpark geographic offset from Mars (2015) - Sphere / Ocentric to GCS_Mars_2000"
    let operations = operations(&iau_mars, &esri_crs("104905")).unwrap();
    assert_eq!(
        operations[0].name(),
        "Ballpark geographic offset from Mars (2015) - Sphere / Ocentric to GCS_Mars_2000"
    );
}

#[test]
fn ellipsoid_name_picks_the_body_where_its_radius_fits_two() {
    // proj.db's Rhea and Oberon have radii within 0.7 % of 764000 m, so only the ellipsoid name tells them apart
    let oberon = esri_crs("104953");
    let named = geographic_crs_on_sphere("Rhea_2000_IAU_IAG", 764000.0);
    // projinfo -s <named> -t ESRI:104953 prints "... (Rhea vs Oberon)."
    assert!(
        operations_error(&named, &oberon).ends_with("celestial body (Rhea vs Oberon)."),
        "{}",
        operations_error(&named, &oberon)
    );
    let unnamed = geographic_crs_on_sphere("unnamed", 764000.0);
    // projinfo -s <unnamed> -t ESRI:104953 --summary lists "Ballpark geographic offset from a to GCS_Oberon_2000"
    let operations = operations(&unnamed, &oberon).unwrap();
    assert_eq!(
        operations[0].name(),
        "Ballpark geographic offset from a to GCS_Oberon_2000"
    );
}
