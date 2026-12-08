use projicio_core::iso19111::authority_factory::create_coordinate_reference_system_of;
use projicio_core::iso19111::{Criterion, Crs, GeodeticBaseCrs, WktDialect, WktLayout};
use projicio_core::operation_factory::{
    OperationAuthority, OperationContext, create_operations, proj_string_text,
};
use projicio_core::registry::{Authority, AuthorityCode, CrsCode};
use projicio_core::{Coord3d, Transform};

fn data(name: &str) -> String {
    let path = format!(
        "{}/tests/data/spherical_planetocentric/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn projinfo_text(name: &str) -> String {
    // projinfo ends its output with an empty line
    data(name).trim_end_matches('\n').to_string()
}

fn iau_crs(code: &str) -> Crs {
    create_coordinate_reference_system_of(CrsCode::Authority(AuthorityCode {
        authority: Authority::Iau2015,
        code,
    }))
    .unwrap()
}

fn identified(crs: &Crs) -> Vec<String> {
    crs.identify_in(OperationAuthority::Any)
        .unwrap()
        .iter()
        .map(|found| {
            let identifier = &found.crs.identifiers()[0];
            format!(
                "{}:{}: {} %",
                identifier.code_space, identifier.code, found.confidence
            )
        })
        .collect()
}

fn operations(source: &Crs, target: &Crs) -> Vec<(String, String)> {
    // projinfo -s -t searches every authority
    create_operations(
        source,
        target,
        &OperationContext::new(OperationAuthority::Any),
    )
    .unwrap()
    .iter()
    .map(|operation| {
        (
            operation.name().to_string(),
            proj_string_text(operation.operation()).unwrap(),
        )
    })
    .collect()
}

#[test]
fn spherical_planetocentric_crs_writes_as_projinfo_writes_it() {
    let crs = iau_crs("49902");
    // projinfo IAU_2015:49902 -o WKT2_2019 -q > mars_ocentric.projinfo.wkt
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::MultiLine)
            .unwrap(),
        projinfo_text("mars_ocentric.projinfo.wkt")
    );
    // projinfo IAU_2015:49902 -o PROJJSON -q > mars_ocentric.projinfo.json
    assert_eq!(
        crs.to_projjson(),
        projinfo_text("mars_ocentric.projinfo.json")
    );
}

#[test]
fn projected_crs_on_a_spherical_planetocentric_base_writes_as_projinfo_writes_it() {
    let crs = iau_crs("49912");
    // projinfo IAU_2015:49912 -o WKT2_2019 -q > mars_ocentric_equirectangular.projinfo.wkt
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::MultiLine)
            .unwrap(),
        projinfo_text("mars_ocentric_equirectangular.projinfo.wkt")
    );
    // projinfo IAU_2015:49912 -o WKT1_GDAL -q > mars_ocentric_equirectangular_wkt1_gdal.projinfo.wkt
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt1Gdal, WktLayout::MultiLine)
            .unwrap(),
        projinfo_text("mars_ocentric_equirectangular_wkt1_gdal.projinfo.wkt")
    );
    // projinfo IAU_2015:49912 -o PROJJSON -q > mars_ocentric_equirectangular.projinfo.json
    assert_eq!(
        crs.to_projjson(),
        projinfo_text("mars_ocentric_equirectangular.projinfo.json")
    );
}

#[test]
fn iau_identifiers_read_back_as_iau_2015_codes() {
    let registered = iau_crs("49912");
    for text in [
        data("mars_ocentric_equirectangular.projinfo.wkt"),
        data("mars_ocentric_equirectangular.projinfo.json"),
    ] {
        let read = Crs::from_user_input(&text).unwrap();
        let Crs::Projected(projected) = &read else {
            panic!("IAU_2015:49912 is projected");
        };
        assert_eq!(read.identifiers()[0].code_space, "IAU_2015");
        assert_eq!(read.identifiers()[0].version, None);
        // projinfo "$(cat mars_ocentric_equirectangular.projinfo.wkt)" -o PROJJSON -q writes the base CRS as a GeodeticCRS on a spherical coordinate system
        assert!(matches!(
            &*projected.base_crs,
            GeodeticBaseCrs::Geodetic(base) if base.is_spherical_planetocentric()
        ));
        assert!(read.is_equivalent_to(&registered, Criterion::Equivalent));
    }
}

#[test]
fn spherical_planetocentric_crs_are_identified_as_projinfo_identifies_them() {
    let cases = [
        // projinfo --identify "$(cat mars_ocentric_without_id.wkt)" prints IAU_2015:49902: 100 %
        ("mars_ocentric_without_id.wkt", "IAU_2015:49902: 100 %"),
        // projinfo --identify "$(cat mars_ocentric_equirectangular_without_id.wkt)" prints IAU_2015:49912: 70 %
        (
            "mars_ocentric_equirectangular_without_id.wkt",
            "IAU_2015:49912: 70 %",
        ),
        // projinfo --identify "$(cat mars_ocentric_equirectangular.projinfo.wkt)" prints IAU_2015:49912: 100 %
        (
            "mars_ocentric_equirectangular.projinfo.wkt",
            "IAU_2015:49912: 100 %",
        ),
    ];
    for (name, projinfo) in cases {
        let crs = Crs::from_wkt(data(name).trim_end()).unwrap();
        assert_eq!(identified(&crs), [projinfo], "{name}");
    }
}

#[test]
fn spherical_planetocentric_crs_to_its_projected_crs_is_the_conversion_as_projinfo_finds() {
    // projinfo -s IAU_2015:49902 -t IAU_2015:49912 -o PROJ --single-line
    assert_eq!(
        operations(&iau_crs("49902"), &iau_crs("49912")),
        [(
            "Equirectangular, clon = 0".to_string(),
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=geoc +a=3396190 +b=3376200 +step +proj=eqc +lat_ts=0 +lat_0=0 +lon_0=0 +x_0=0 +y_0=0 +a=3396190 +b=3376200".to_string()
        )]
    );
}

#[test]
fn projected_crs_on_the_ocentric_sphere_go_through_a_geographic_crs_as_projinfo_finds() {
    // projinfo -s IAU_2015:49912 -t IAU_2015:49910 -o PROJ --single-line
    assert_eq!(
        operations(&iau_crs("49912"), &iau_crs("49910")),
        [(
            "Inverse of Equirectangular, clon = 0 + Conversion from Mars (2015) / Ocentric to Mars (2015) / Ocentric (geographic) + Ballpark geographic offset from Mars (2015) / Ocentric (geographic) to Mars (2015) - Sphere / Ocentric + Equirectangular, clon = 0".to_string(),
            "+proj=pipeline +step +inv +proj=eqc +lat_ts=0 +lat_0=0 +lon_0=0 +x_0=0 +y_0=0 +a=3396190 +b=3376200 +step +proj=eqc +lat_ts=0 +lat_0=0 +lon_0=0 +x_0=0 +y_0=0 +R=3396190".to_string()
        )]
    );
    // projinfo -s IAU_2015:39902 -t EPSG:4326 -o PROJ --single-line
    assert_eq!(
        operations(&iau_crs("39902"), &Crs::from_user_input("EPSG:4326").unwrap()),
        [(
            "Conversion from Earth (2015) / Ocentric to Earth (2015) / Ocentric (geographic) + Ballpark geographic offset from Earth (2015) / Ocentric (geographic) to WGS 84".to_string(),
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=geoc +a=6378136.6 +b=6356751.9 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1".to_string()
        )]
    );
}

#[test]
fn spherical_planetocentric_crs_of_another_body_raise_as_projinfo() {
    let error = create_operations(
        &iau_crs("49902"),
        &Crs::from_user_input("EPSG:4326").unwrap(),
        &OperationContext::new(OperationAuthority::Any),
    )
    .unwrap_err()
    .to_string();
    // projinfo -s IAU_2015:49902 -t EPSG:4326 fails with this reason
    assert!(
        error.ends_with(
            "Source and target ellipsoid do not belong to the same celestial body (Mars vs Earth)."
        ),
        "{error}"
    );
}

#[test]
fn planetocentric_latitudes_convert_as_cs2cs_converts_them() {
    let to_projected = Transform::new("IAU_2015:49902", "IAU_2015:49912").unwrap();
    // CRS::normalizeForVisualization leaves a spherical planetocentric CRS in latitude, longitude order
    let projected = to_projected.convert(Coord3d::new(45.0, 30.0, 0.0)).unwrap();
    // echo "45 30" | cs2cs -d 6 IAU_2015:49902 IAU_2015:49912 prints 1778240.925699 2664514.735492
    assert!(
        (projected.x - 1_778_240.925_699).abs() < 1e-6,
        "{projected:?}"
    );
    assert!(
        (projected.y - 2_664_514.735_492).abs() < 1e-6,
        "{projected:?}"
    );

    let to_sphere = Transform::new("IAU_2015:49902", "IAU_2015:49900").unwrap();
    let on_sphere = to_sphere.convert(Coord3d::new(45.0, 30.0, 0.0)).unwrap();
    // echo "45 30" | cs2cs -d 6 IAU_2015:49902 IAU_2015:49900 prints 45.338232 30.000000
    assert!((on_sphere.y - 45.338_232).abs() < 1e-6, "{on_sphere:?}");
    assert!((on_sphere.x - 30.0).abs() < 1e-9, "{on_sphere:?}");
}
