#![cfg(feature = "registry")]

use std::sync::Arc;

use projicio_core::iso19111::authority_factory::{
    create_coordinate_operation, create_coordinate_reference_system,
};
use projicio_core::iso19111::common::UnitOfMeasure;
use projicio_core::iso19111::coordinate_system::AxisDirection;
use projicio_core::iso19111::datum::{EllipsoidShape, GeodeticDatum, VerticalDatum};
use projicio_core::iso19111::operation::ParameterValue;
use projicio_core::iso19111::{
    BoundCrs, CoordinateOperation, Criterion, Crs, DerivedGeodeticBaseCrs, GeodeticBaseCrs,
    ProjectedCrs, WktDialect, WktLayout,
};
use projicio_core::registry::OperationCode;
use projicio_core::{Coord3d, Error, Transform};

struct Fixture {
    code: &'static str,
    projjson: &'static str,
    wkt2_2019: &'static str,
    wkt2_2015: &'static str,
    wkt1_gdal: Option<&'static str>,
    wkt1_esri: Option<&'static str>,
}

// projinfo EPSG:<code> -o <dialect> -q, saved with a shell redirect
macro_rules! fixture {
    ($code:literal) => {
        fixture!(
            $code,
            Some(include_str!(concat!(
                "data/wkt/wkt1_gdal/epsg_",
                $code,
                ".wkt"
            ))),
            Some(include_str!(concat!(
                "data/wkt/wkt1_esri/epsg_",
                $code,
                ".wkt"
            )))
        )
    };
    ($code:literal, $wkt1_gdal:expr, $wkt1_esri:expr) => {
        Fixture {
            code: $code,
            projjson: include_str!(concat!("data/wkt/projjson/epsg_", $code, ".json")),
            wkt2_2019: include_str!(concat!("data/wkt/wkt2_2019/epsg_", $code, ".wkt")),
            wkt2_2015: include_str!(concat!("data/wkt/wkt2_2015/epsg_", $code, ".wkt")),
            wkt1_gdal: $wkt1_gdal,
            wkt1_esri: $wkt1_esri,
        }
    };
}

fn fixtures() -> Vec<Fixture> {
    vec![
        fixture!("4326"),
        fixture!("4269"),
        fixture!("4807"),
        // projinfo refuses WKT1:GDAL for a geographic 3D CRS
        fixture!(
            "4979",
            None,
            Some(include_str!("data/wkt/wkt1_esri/epsg_4979.wkt"))
        ),
        // projinfo refuses WKT1:ESRI for a geocentric CRS
        fixture!(
            "4978",
            Some(include_str!("data/wkt/wkt1_gdal/epsg_4978.wkt")),
            None
        ),
        fixture!("32632"),
        fixture!("2154"),
        fixture!("3857"),
        fixture!("27700"),
        fixture!("5514"),
        fixture!("3035"),
        fixture!("2193"),
        fixture!("2065"),
    ]
}

fn projinfo_text(text: &str) -> &str {
    // projinfo ends its output with an empty line
    text.trim_end_matches('\n')
}

fn parse_projjson(fixture: &Fixture) -> Crs {
    Crs::from_projjson(fixture.projjson).unwrap_or_else(|e| panic!("EPSG:{}: {e}", fixture.code))
}

fn parse_wkt(name: &str, wkt: &str) -> Crs {
    Crs::from_wkt(wkt).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn written(name: &str, crs: &Crs, dialect: WktDialect, layout: WktLayout) -> String {
    crs.to_wkt(dialect, layout)
        .unwrap_or_else(|e| panic!("{name} {dialect:?}: {e}"))
}

#[test]
fn wkt2_writer_matches_projinfo_byte_for_byte() {
    for fixture in fixtures() {
        let crs = parse_projjson(&fixture);
        for (dialect, expected) in [
            (WktDialect::Wkt2_2019, fixture.wkt2_2019),
            (WktDialect::Wkt2_2015, fixture.wkt2_2015),
        ] {
            let wkt = written(fixture.code, &crs, dialect, WktLayout::MultiLine);
            assert_eq!(
                wkt,
                projinfo_text(expected),
                "EPSG:{} {dialect:?}",
                fixture.code
            );
        }
    }
}

#[test]
fn wkt1_esri_writer_matches_projinfo_byte_for_byte() {
    for fixture in fixtures() {
        let Some(expected) = fixture.wkt1_esri else {
            continue;
        };
        let wkt = written(
            fixture.code,
            &parse_projjson(&fixture),
            WktDialect::Wkt1Esri,
            WktLayout::SingleLine,
        );
        let reread = projinfo_reread(fixture.code, WktDialect::Wkt1Esri).unwrap_or(expected);
        assert_eq!(wkt, projinfo_text(reread), "EPSG:{}", fixture.code);
    }
}

#[test]
fn wkt1_gdal_written_from_its_own_parse_matches_projinfo() {
    for fixture in fixtures() {
        let Some(expected) = fixture.wkt1_gdal else {
            continue;
        };
        let crs = parse_wkt(fixture.code, expected);
        let wkt = written(
            fixture.code,
            &crs,
            WktDialect::Wkt1Gdal,
            WktLayout::MultiLine,
        );
        let reread = projinfo_reread(fixture.code, WktDialect::Wkt1Gdal).unwrap_or(expected);
        assert_eq!(wkt, projinfo_text(reread), "EPSG:{}", fixture.code);
    }
}

#[test]
fn dialects_projinfo_refuses_are_refused() {
    let fixtures = fixtures();
    let crs_of = |code: &str| {
        let fixture = fixtures
            .iter()
            .find(|fixture| fixture.code == code)
            .expect("fixture");
        parse_projjson(fixture)
    };
    let geographic_3d = crs_of("4979").to_wkt(WktDialect::Wkt1Gdal, WktLayout::MultiLine);
    assert!(
        matches!(&geographic_3d, Err(Error::UnsupportedWkt(message)) if message == "WKT1 does not support Geographic 3D CRS."),
        "{geographic_3d:?}"
    );
    let geocentric = crs_of("4978").to_wkt(WktDialect::Wkt1Esri, WktLayout::SingleLine);
    assert!(
        matches!(&geocentric, Err(Error::UnsupportedWkt(message)) if message == "Geocentric CRS not supported in WKT1_ESRI"),
        "{geocentric:?}"
    );
}

#[test]
fn wkt2_reads_back_equivalent_to_projjson() {
    for fixture in fixtures() {
        let projjson = parse_projjson(&fixture);
        for (dialect, wkt) in [
            (WktDialect::Wkt2_2019, fixture.wkt2_2019),
            (WktDialect::Wkt2_2015, fixture.wkt2_2015),
        ] {
            let crs = parse_wkt(fixture.code, wkt);
            assert!(
                crs.is_equivalent_to(&projjson, Criterion::Equivalent),
                "EPSG:{} {dialect:?}: {crs:?}",
                fixture.code
            );
            let rewritten = written(fixture.code, &crs, dialect, WktLayout::MultiLine);
            let reread = projinfo_reread(fixture.code, dialect).unwrap_or(wkt);
            assert_eq!(
                rewritten,
                projinfo_text(reread),
                "EPSG:{} {dialect:?} round trip",
                fixture.code
            );
        }
    }
}

fn projinfo_reread(code: &str, dialect: WktDialect) -> Option<&'static str> {
    // projinfo given the PROJJSON fixture for ESRI, or the same dialect's fixture, writes these instead
    match (code, dialect) {
        // proj.db keeps the grad to 16 digits, the PROJJSON and WKT1 grad to 15, so the Paris meridian rounds differently
        ("4807", WktDialect::Wkt1Esri) => {
            Some(include_str!("data/wkt/wkt1_esri/epsg_4807_reread.wkt"))
        }
        ("4807", WktDialect::Wkt1Gdal) => {
            Some(include_str!("data/wkt/wkt1_gdal/epsg_4807_reread.wkt"))
        }
        // WKT1 GDAL leaves out axes that are not east, north, and PROJ reads them back as easting, northing
        ("3035", WktDialect::Wkt1Gdal) => {
            Some(include_str!("data/wkt/wkt1_gdal/epsg_3035_reread.wkt"))
        }
        ("2193", WktDialect::Wkt1Gdal) => {
            Some(include_str!("data/wkt/wkt1_gdal/epsg_2193_reread.wkt"))
        }
        ("2065", WktDialect::Wkt1Gdal) => {
            Some(include_str!("data/wkt/wkt1_gdal/epsg_2065_reread.wkt"))
        }
        // PROJ reads a projected CRS named like "WGS 84 / Pseudo-Mercator" as its built-in web mercator on the WGS 84 datum
        ("3857", WktDialect::Wkt2_2019) => {
            Some(include_str!("data/wkt/wkt2_2019/epsg_3857_reread.wkt"))
        }
        ("3857", WktDialect::Wkt2_2015) => {
            Some(include_str!("data/wkt/wkt2_2015/epsg_3857_reread.wkt"))
        }
        _ => None,
    }
}

#[test]
fn wkt1_reads_back_equivalent_to_projjson_up_to_geographic_axis_order() {
    for fixture in fixtures() {
        let projjson = parse_projjson(&fixture);
        let dialects = [
            (WktDialect::Wkt1Gdal, fixture.wkt1_gdal),
            (WktDialect::Wkt1Esri, fixture.wkt1_esri),
        ];
        for (dialect, wkt) in dialects {
            let Some(wkt) = wkt else {
                continue;
            };
            let crs = parse_wkt(fixture.code, wkt);
            if fixture.code == "2065" && dialect == WktDialect::Wkt1Gdal {
                // WKT1 writes both Krovak variants as PROJECTION["Krovak"] and PROJ reads it back as the north oriented one
                let Crs::Projected(projected) = &crs else {
                    panic!("EPSG:2065 is projected");
                };
                assert_eq!(projected.conversion.method.identifiers[0].code, "1041");
                continue;
            }
            let expected = with_axes_wkt1_carries(&projjson, &crs);
            assert!(
                crs.is_equivalent_to(&expected, Criterion::EquivalentExceptAxisOrderGeogcrs),
                "EPSG:{} {dialect:?}: {crs:?}",
                fixture.code
            );
        }
    }
}

fn with_axes_wkt1_carries(projjson: &Crs, wkt1: &Crs) -> Crs {
    // WKT1 GDAL writes projected axes only when they are easting, northing, and WKT1 ESRI never
    let (Crs::Projected(projected), Crs::Projected(from_wkt1)) = (projjson, wkt1) else {
        return projjson.clone();
    };
    let directions: Vec<AxisDirection> = projected
        .coordinate_system
        .axes
        .iter()
        .map(|axis| axis.direction)
        .collect();
    if directions == [AxisDirection::East, AxisDirection::North] {
        return projjson.clone();
    }
    Crs::Projected(ProjectedCrs {
        coordinate_system: from_wkt1.coordinate_system.clone(),
        ..projected.clone()
    })
}

#[test]
fn wkt1_gdal_geographic_crs_takes_its_axes_from_the_registry() {
    let fixture = &fixtures()[0];
    let crs = parse_wkt("4326", fixture.wkt1_gdal.expect("WKT1 of 4326"));
    let Crs::Geographic(geographic) = &crs else {
        panic!("EPSG:4326 is geographic");
    };
    assert_eq!(geographic.identifiers[0].code, "4326");
    let axes = &geographic.coordinate_system.axes;
    assert_eq!(axes[0].name, "Geodetic latitude");
    assert_eq!(axes[0].abbreviation, "Lat");
    assert_eq!(axes[0].direction, AxisDirection::North);
    assert!(geographic.coordinate_system_is_implicit);
    assert!(crs.is_equivalent_to(&parse_projjson(fixture), Criterion::Equivalent));
}

#[test]
fn wkt2_2019_base_crs_takes_the_registry_coordinate_system_as_projjson_gives_it() {
    let fixture = fixtures()
        .into_iter()
        .find(|fixture| fixture.code == "27700")
        .expect("27700");
    let (Crs::Projected(read), Crs::Projected(projjson)) = (
        parse_wkt("27700", fixture.wkt2_2019),
        parse_projjson(&fixture),
    ) else {
        panic!("EPSG:27700 is projected");
    };
    // proj.db names unit 9122 "degree (supplier to define representation)" and PROJ's createUnitOfMeasure calls it "degree"
    assert_eq!(read.base_crs.axes(), projjson.base_crs.axes());
}

#[test]
fn projected_crs_ignores_the_axis_order_of_an_implicit_base() {
    let fixture = fixtures()
        .into_iter()
        .find(|fixture| fixture.code == "2154")
        .expect("2154");
    let projjson = parse_projjson(&fixture);
    let Crs::Projected(mut from_esri) = parse_wkt("2154", fixture.wkt1_esri.expect("ESRI of 2154"))
    else {
        panic!("EPSG:2154 is projected");
    };
    assert!(from_esri.base_crs.coordinate_system_is_implicit());
    assert_eq!(from_esri.base_crs.axes()[0].direction, AxisDirection::East);
    let implicit = Crs::Projected(from_esri.clone());
    assert!(implicit.is_equivalent_to(&projjson, Criterion::Equivalent));

    let GeodeticBaseCrs::Geographic(base) = &mut *from_esri.base_crs else {
        panic!("the base of EPSG:2154 is geographic");
    };
    base.coordinate_system_is_implicit = false;
    assert!(!Crs::Projected(from_esri).is_equivalent_to(&projjson, Criterion::Equivalent));
}

#[test]
fn esri_names_read_back_to_official_names() {
    let fixture = fixtures()
        .into_iter()
        .find(|fixture| fixture.code == "2154")
        .expect("2154");
    let Crs::Projected(projected) = parse_wkt("2154", fixture.wkt1_esri.expect("ESRI of 2154"))
    else {
        panic!("EPSG:2154 is projected");
    };
    assert_eq!(projected.name, "ETRS89-FRA [RGF93 v1] / Lambert-93");
    assert_eq!(projected.base_crs.name(), "ETRS89-FRA [RGF93 v1]");
    let GeodeticDatum::ReferenceFrame(datum) = projected.base_crs.datum() else {
        panic!("RGF93 v1 has one datum");
    };
    assert_eq!(datum.name, "Reseau Geodesique Francais 1993 v1");
    assert_eq!(datum.ellipsoid.name, "GRS 1980");
}

// projinfo ESRI:102003 -o WKT1:ESRI -q and -o PROJJSON -q
const ESRI_102003_WKT: &str = include_str!("data/wkt/wkt1_esri/esri_102003.wkt");
const ESRI_102003_PROJJSON: &str = include_str!("data/wkt/projjson/esri_102003.json");

#[test]
fn esri_only_names_read_and_write_back() {
    let crs = parse_wkt("ESRI:102003", ESRI_102003_WKT);
    let projjson = Crs::from_projjson(ESRI_102003_PROJJSON).expect("PROJJSON of ESRI:102003");
    assert_eq!(crs.name(), "USA_Contiguous_Albers_Equal_Area_Conic");
    assert!(crs.is_equivalent_to(&projjson, Criterion::EquivalentExceptAxisOrderGeogcrs));
    let wkt = written(
        "ESRI:102003",
        &crs,
        WktDialect::Wkt1Esri,
        WktLayout::SingleLine,
    );
    assert_eq!(wkt, projinfo_text(ESRI_102003_WKT));
}

// projinfo "+proj=longlat +ellps=intl +towgs84=-87,-98,-121 +type=crs" -o WKT1:GDAL -q, then that WKT -o WKT2:2019 -q
const TOWGS84_WKT1: &str = include_str!("data/wkt/wkt1_gdal/longlat_intl_towgs84.wkt");
const TOWGS84_WKT2: &str = include_str!("data/wkt/wkt2_2019/longlat_intl_towgs84.wkt");

#[test]
fn wkt1_towgs84_becomes_a_bound_crs_to_wgs84() {
    let crs = parse_wkt("TOWGS84", TOWGS84_WKT1);
    let Crs::Bound(bound) = &crs else {
        panic!("TOWGS84 reads as a BoundCRS");
    };
    assert_eq!(bound.target_crs.name(), "WGS 84");
    assert_eq!(bound.transformation.method.identifiers[0].code, "9606");
    let values: Vec<f64> = bound
        .transformation
        .parameter_values
        .iter()
        .map(|parameter| match &parameter.value {
            ParameterValue::Measure(measure) => measure.value,
            other => panic!("Helmert parameters are measures, got {other:?}"),
        })
        .collect();
    assert_eq!(values, [-87.0, -98.0, -121.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(
        written("TOWGS84", &crs, WktDialect::Wkt1Gdal, WktLayout::MultiLine),
        projinfo_text(TOWGS84_WKT1)
    );
    assert_eq!(
        written("TOWGS84", &crs, WktDialect::Wkt2_2019, WktLayout::MultiLine),
        projinfo_text(TOWGS84_WKT2)
    );
    let reread = parse_wkt("BOUNDCRS", TOWGS84_WKT2);
    assert!(reread.is_equivalent_to(&crs, Criterion::Equivalent));
}

#[test]
fn bound_crs_by_an_inverse_helmert_writes_the_negated_helmert() {
    let CoordinateOperation::Transformation(wgs84_to_ig05_12) =
        create_coordinate_operation(OperationCode::Epsg(9189)).unwrap()
    else {
        panic!("EPSG:9189 is a transformation");
    };
    let source_crs = create_coordinate_reference_system(6990).unwrap();
    let crs = Crs::Bound(BoundCrs {
        name: source_crs.name().to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        source_crs: Arc::new(source_crs),
        target_crs: Arc::new(create_coordinate_reference_system(4326).unwrap()),
        transformation: wgs84_to_ig05_12.inverse().unwrap(),
    });
    // projinfo EPSG:6990 --boundcrs-to-wgs84 -o WKT1_GDAL -q --single-line, with PROJ 9.9.1
    let expected_wkt1 = r#"GEOGCS["IG05/12 Intermediate CRS",DATUM["IG05_12_Intermediate_Datum",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]],TOWGS84[23.772,17.49,17.859,-0.3132,-1.85274,1.67299,-5.4262],AUTHORITY["EPSG","1144"]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]],AUTHORITY["EPSG","6990"]]"#;
    assert_eq!(
        written(
            "EPSG:6990",
            &crs,
            WktDialect::Wkt1Gdal,
            WktLayout::SingleLine
        ),
        expected_wkt1
    );
    // projinfo EPSG:6990 --boundcrs-to-wgs84 -o WKT2_2019 -q --single-line, with PROJ 9.9.1
    let expected_abridged_transformation = r#"ABRIDGEDTRANSFORMATION["Inverse of WGS 84 to IG05/12 Intermediate CRS (approx. inversion)",METHOD["Coordinate Frame rotation (geog2D domain)",ID["EPSG",9607]],PARAMETER["X-axis translation",23.772,ID["EPSG",8605]],PARAMETER["Y-axis translation",17.49,ID["EPSG",8606]],PARAMETER["Z-axis translation",17.859,ID["EPSG",8607]],PARAMETER["X-axis rotation",0.3132,ID["EPSG",8608]],PARAMETER["Y-axis rotation",1.85274,ID["EPSG",8609]],PARAMETER["Z-axis rotation",-1.67299,ID["EPSG",8610]],PARAMETER["Scale difference",0.9999945738,ID["EPSG",8611]],"#;
    let wkt2 = written(
        "EPSG:6990",
        &crs,
        WktDialect::Wkt2_2019,
        WktLayout::SingleLine,
    );
    assert!(wkt2.contains(expected_abridged_transformation), "{wkt2}");
}

fn mgi_with_towgs84(parameters: &str) -> String {
    format!(
        r#"GEOGCS["MGI",
    DATUM["Militar_Geographische_Institute",
        SPHEROID["Bessel 1841",6377397.155,299.1528128],
        TOWGS84[{parameters}]],
    PRIMEM["Greenwich",0],
    UNIT["degree",0.0174532925199433]]"#
    )
}

#[test]
fn towgs84_copied_from_a_coordinate_frame_operation_gets_position_vector_signs() {
    // EPSG:1024 has the first values as a coordinate frame rotation, and EPSG:1777 the last ones as a position vector
    for (given, expected) in [
        (
            "601.705,84.263,485.227,-4.7354,-1.3145,-5.393,-2.3887",
            "601.705,84.263,485.227,4.7354,1.3145,5.393,-2.3887",
        ),
        (
            "601.705,84.263,485.227,4.7354,1.3145,5.393,-2.3887",
            "601.705,84.263,485.227,4.7354,1.3145,5.393,-2.3887",
        ),
        (
            "598.1,73.7,418.2,0.202,0.045,-2.455,6.7",
            "598.1,73.7,418.2,0.202,0.045,-2.455,6.7",
        ),
    ] {
        let crs = parse_wkt(given, &mgi_with_towgs84(given));
        assert_eq!(
            written(given, &crs, WktDialect::Wkt1Gdal, WktLayout::MultiLine),
            mgi_with_towgs84(expected)
        );
    }
}

#[test]
fn ensemble_without_members_takes_them_from_the_registry() {
    let with_members = projinfo_text(include_str!("data/wkt/wkt2_2019/epsg_4326.wkt"));
    let without_members: String = with_members
        .lines()
        .filter(|line| !line.contains("MEMBER["))
        .collect();
    assert_eq!(
        written(
            "EPSG:4326 without members",
            &parse_wkt("EPSG:4326 without members", &without_members),
            WktDialect::Wkt2_2019,
            WktLayout::MultiLine
        ),
        with_members
    );

    let unknown =
        without_members.replace("World Geodetic System 1984 ensemble", "no such ensemble");
    assert!(Crs::from_wkt(&unknown).is_err());
}

#[test]
fn conversion_named_inverse_reads_back_as_projinfo_writes_it() {
    // projinfo rewrites the WKT of a derived CRS whose DERIVINGCONVERSION is "Inverse of pole rotation"
    let wkt = projinfo_text(include_str!(
        "data/wkt/wkt2_2019/derived_geographic_crs_inverse_offsets.wkt"
    ));
    assert_eq!(
        written(
            "inverse deriving conversion",
            &parse_wkt("inverse deriving conversion", wkt),
            WktDialect::Wkt2_2019,
            WktLayout::MultiLine
        ),
        wkt
    );
}

// projinfo "+proj=lcc +lat_1=46.5194302239869 +lat_0=46.5194302239869 +lon_0=3 +k_0=0.999051028637469
// +x_0=700000 +y_0=6602157.83881034 +ellps=GRS80 +units=m +no_defs +type=crs" -o WKT2:2019 -q
const LCC_1SP_LAMBERT_93: &str = include_str!("data/wkt/wkt2_2019/lcc_1sp_lambert_93.wkt");

#[test]
fn lcc_1sp_and_2sp_forms_of_lambert_93_are_equivalent() {
    let fixture = fixtures()
        .into_iter()
        .find(|fixture| fixture.code == "2154")
        .expect("2154");
    let Crs::Projected(lambert_93) = parse_projjson(&fixture) else {
        panic!("EPSG:2154 is projected");
    };
    let Crs::Projected(one_standard_parallel) = parse_wkt("LCC 1SP", LCC_1SP_LAMBERT_93) else {
        panic!("LCC 1SP is projected");
    };
    let with_1sp_conversion = ProjectedCrs {
        conversion: one_standard_parallel.conversion.clone(),
        ..lambert_93.clone()
    };
    let lambert_93 = Crs::Projected(lambert_93);
    let with_1sp_conversion = Crs::Projected(with_1sp_conversion);
    assert!(lambert_93.is_equivalent_to(&with_1sp_conversion, Criterion::Equivalent));
    assert!(with_1sp_conversion.is_equivalent_to(&lambert_93, Criterion::Equivalent));

    let Crs::Projected(mut shifted) = with_1sp_conversion else {
        unreachable!();
    };
    if let ParameterValue::Measure(false_northing) =
        &mut shifted.conversion.parameter_values[4].value
    {
        false_northing.value += 1.0;
    }
    assert!(!lambert_93.is_equivalent_to(&Crs::Projected(shifted), Criterion::Equivalent));
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_EPSG_4267
const WKT1_EPSG_4267: &str = concat!(
    "GEOGCS[\"NAD27\",",
    "    DATUM[\"North_American_Datum_1927\",",
    "        SPHEROID[\"Clarke 1866\",6378206.4,294.978698213898,",
    "            AUTHORITY[\"EPSG\",\"7008\"]],",
    "        AUTHORITY[\"EPSG\",\"6267\"]],",
    "    PRIMEM[\"Greenwich\",0,",
    "        AUTHORITY[\"EPSG\",\"8901\"]],",
    "    UNIT[\"degree\",0.0174532925199433,",
    "        AUTHORITY[\"EPSG\",\"9122\"]],",
    "    AUTHORITY[\"EPSG\",\"4267\"]]",
);

#[test]
fn proj_wkt1_epsg_4267_takes_the_official_datum_name() {
    let Crs::Geographic(crs) = parse_wkt("4267", WKT1_EPSG_4267) else {
        panic!("NAD27 is geographic");
    };
    let GeodeticDatum::ReferenceFrame(datum) = &crs.datum else {
        panic!("NAD27 has one datum");
    };
    assert_eq!(datum.identifiers.len(), 1);
    assert_eq!(datum.identifiers[0].code, "6267");
    assert_eq!(datum.identifiers[0].code_space, "EPSG");
    assert_eq!(datum.name, "North American Datum 1927");
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_EPSG_4807_grad_mess
const WKT1_EPSG_4807_GRAD_MESS: &str = concat!(
    "GEOGCS[\"NTF (Paris)\",\n",
    "    DATUM[\"Nouvelle_Triangulation_Francaise_Paris\",\n",
    "        SPHEROID[\"Clarke 1880 (IGN)\",6378249.2,293.466021293627,\n",
    "            AUTHORITY[\"EPSG\",\"6807\"]],\n",
    "        AUTHORITY[\"EPSG\",\"6807\"]],\n",
    "    PRIMEM[\"Paris\",2.33722917,\n",
    "        AUTHORITY[\"EPSG\",\"8903\"]],\n",
    "    UNIT[\"grad\",0.015707963267949,\n",
    "        AUTHORITY[\"EPSG\",\"9105\"]],\n",
    "    AXIS[\"latitude\",NORTH],\n",
    "    AXIS[\"longitude\",EAST],\n",
    "    AUTHORITY[\"EPSG\",\"4807\"]]",
);

#[test]
fn proj_wkt1_paris_meridian_in_degrees_under_grads_is_corrected() {
    let Crs::Geographic(crs) = parse_wkt("4807", WKT1_EPSG_4807_GRAD_MESS) else {
        panic!("NTF (Paris) is geographic");
    };
    let GeodeticDatum::ReferenceFrame(datum) = &crs.datum else {
        panic!("NTF (Paris) has one datum");
    };
    assert_eq!(datum.prime_meridian.longitude.unit.name, "grad");
    assert_eq!(datum.prime_meridian.longitude.value, 2.5969213);
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_esri_EPSG_4901_grad
const WKT1_ESRI_EPSG_4901_GRAD: &str = concat!(
    "GEOGCS[\"GCS_ATF_Paris\",DATUM[\"D_ATF\",",
    "SPHEROID[\"Plessis_1817\",6376523.0,308.64]],",
    "PRIMEM[\"Paris_RGS\",2.33720833333333],",
    "UNIT[\"Grad\",0.0157079632679489]]",
);

#[test]
fn proj_wkt1_esri_paris_rgs_meridian_is_in_degrees() {
    let Crs::Geographic(crs) = parse_wkt("4901", WKT1_ESRI_EPSG_4901_GRAD) else {
        panic!("ATF (Paris) is geographic");
    };
    let GeodeticDatum::ReferenceFrame(datum) = &crs.datum else {
        panic!("ATF (Paris) has one datum");
    };
    assert_eq!(datum.prime_meridian.name, "Paris RGS");
    assert_eq!(datum.prime_meridian.longitude.unit, UnitOfMeasure::degree());
    assert!((datum.prime_meridian.longitude.value - 2.33720833333333).abs() < 1e-14);
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_esri_LINUNIT
const WKT1_ESRI_LINUNIT: &str = concat!(
    "GEOGCS[\"WGS_1984_3D\",DATUM[\"D_WGS_1984\",",
    "SPHEROID[\"WGS_1984\",6378137.0,298.257223563]],",
    "PRIMEM[\"Greenwich\",0.0],",
    "UNIT[\"Degree\",0.0174532925199433],",
    "LINUNIT[\"Meter\",1.0]]",
);

#[test]
fn proj_wkt1_esri_linunit_adds_an_ellipsoidal_height() {
    let Crs::Geographic(crs) = parse_wkt("LINUNIT", WKT1_ESRI_LINUNIT) else {
        panic!("WGS_1984_3D is geographic");
    };
    let axes = &crs.coordinate_system.axes;
    assert_eq!(axes.len(), 3);
    assert!((axes[0].unit.conversion_to_si - 0.0174532925199433).abs() < 1e-15);
    assert!((axes[1].unit.conversion_to_si - 0.0174532925199433).abs() < 1e-15);
    assert_eq!(axes[2].unit, UnitOfMeasure::metre());
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_non_conformant_inf_inverse_flattening
const WKT1_INF_INVERSE_FLATTENING: &str = concat!(
    "GEOGCS[\"GCS_sphere\",DATUM[\"D_unknown\",",
    "SPHEROID[\"Spherical_Earth\",6370997,\"inf\"]],",
    "PRIMEM[\"Greenwich\",0],UNIT[\"Degree\",0.017453292519943295]]",
);

#[test]
fn proj_wkt1_inf_inverse_flattening_is_a_sphere() {
    let Crs::Geographic(crs) = parse_wkt("inf", WKT1_INF_INVERSE_FLATTENING) else {
        panic!("GCS_sphere is geographic");
    };
    assert_eq!(crs.datum.ellipsoid().shape, EllipsoidShape::Sphere);
    assert_eq!(crs.datum.ellipsoid().semi_major_axis.value, 6370997.0);
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_geocentric_with_z_OTHER
const WKT1_GEOCENTRIC_WITH_Z_OTHER: &str = concat!(
    "GEOCCS[\"WGS 84 (geocentric)\",\n",
    "    DATUM[\"WGS_1984\",\n",
    "        SPHEROID[\"WGS 84\",6378137,298.257223563,\n",
    "            AUTHORITY[\"EPSG\",\"7030\"]],\n",
    "        AUTHORITY[\"EPSG\",\"6326\"]],\n",
    "    PRIMEM[\"Greenwich\",0,\n",
    "        AUTHORITY[\"EPSG\",\"8901\"]],\n",
    "    UNIT[\"metre\",1,\n",
    "        AUTHORITY[\"EPSG\",\"9001\"]],\n",
    "    AXIS[\"Geocentric X\",OTHER],\n",
    "    AXIS[\"Geocentric Y\",OTHER],\n",
    "    AXIS[\"Geocentric Z\",OTHER],\n",
    "    AUTHORITY[\"EPSG\",\"4328\"]]",
);

#[test]
fn proj_wkt1_geocentric_axes_take_geocentric_directions() {
    let Crs::Geodetic(crs) = parse_wkt("4328", WKT1_GEOCENTRIC_WITH_Z_OTHER) else {
        panic!("GEOCCS is geocentric");
    };
    assert_eq!(crs.name, "WGS 84 (geocentric)");
    let names: Vec<(&str, &str, AxisDirection)> = crs
        .coordinate_system
        .axes()
        .iter()
        .map(|axis| {
            (
                axis.name.as_str(),
                axis.abbreviation.as_str(),
                axis.direction,
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("Geocentric X", "X", AxisDirection::GeocentricX),
            ("Geocentric Y", "Y", AxisDirection::GeocentricY),
            ("Geocentric Z", "Z", AxisDirection::GeocentricZ),
        ]
    );
    let GeodeticDatum::ReferenceFrame(datum) = &crs.datum else {
        panic!("one datum");
    };
    assert_eq!(datum.name, "World Geodetic System 1984");
    assert_eq!(
        datum.ellipsoid.shape,
        EllipsoidShape::InverseFlattening(298.257223563)
    );
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_projected_no_axis
const WKT1_PROJECTED_NO_AXIS: &str = concat!(
    "PROJCS[\"WGS 84 / UTM zone 31N\",\n",
    "    GEOGCS[\"WGS 84\",\n",
    "        DATUM[\"WGS_1984\",\n",
    "            SPHEROID[\"WGS 84\",6378137,298.257223563,\n",
    "                AUTHORITY[\"EPSG\",\"7030\"]],\n",
    "            AUTHORITY[\"EPSG\",\"6326\"]],\n",
    "        PRIMEM[\"Greenwich\",0,\n",
    "            AUTHORITY[\"EPSG\",\"8901\"]],\n",
    "        UNIT[\"degree\",0.0174532925199433,\n",
    "            AUTHORITY[\"EPSG\",\"9122\"]],\n",
    "        AXIS[\"latitude\",NORTH],\n",
    "        AXIS[\"longitude\",EAST],\n",
    "        AUTHORITY[\"EPSG\",\"4326\"]],\n",
    "    PROJECTION[\"Transverse_Mercator\"],\n",
    "    PARAMETER[\"latitude_of_origin\",0],\n",
    "    PARAMETER[\"central_meridian\",3],\n",
    "    PARAMETER[\"scale_factor\",0.9996],\n",
    "    PARAMETER[\"false_easting\",500000],\n",
    "    PARAMETER[\"false_northing\",0],\n",
    "    UNIT[\"metre\",1,\n",
    "        AUTHORITY[\"EPSG\",\"9001\"]],\n",
    "    AUTHORITY[\"EPSG\",\"32631\"]]",
);

#[test]
fn proj_wkt1_projected_without_axis_maps_wkt1_parameters_to_epsg() {
    let Crs::Projected(crs) = parse_wkt("32631", WKT1_PROJECTED_NO_AXIS) else {
        panic!("UTM 31N is projected");
    };
    assert_eq!(crs.name, "WGS 84 / UTM zone 31N");
    assert_eq!(crs.identifiers[0].code, "32631");
    assert_eq!(crs.conversion.method.name, "Transverse Mercator");
    let parameters: Vec<(&str, f64)> = crs
        .conversion
        .parameter_values
        .iter()
        .map(|parameter| match &parameter.value {
            ParameterValue::Measure(measure) => (parameter.parameter.name.as_str(), measure.value),
            other => panic!("measure expected, got {other:?}"),
        })
        .collect();
    assert_eq!(
        parameters,
        [
            ("Latitude of natural origin", 0.0),
            ("Longitude of natural origin", 3.0),
            ("Scale factor at natural origin", 0.9996),
            ("False easting", 500000.0),
            ("False northing", 0.0),
        ]
    );
    let axes = &crs.coordinate_system.axes;
    assert_eq!(
        (axes[0].name.as_str(), axes[0].direction),
        ("Easting", AxisDirection::East)
    );
    assert_eq!(
        (axes[1].name.as_str(), axes[1].direction),
        ("Northing", AxisDirection::North)
    );
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_polar_stereographic_latitude_of_origin_70
const WKT1_POLAR_STEREOGRAPHIC_70: &str = concat!(
    "PROJCS[\"unknown\",\n",
    "    GEOGCS[\"unknown\",\n",
    "        DATUM[\"WGS_1984\",\n",
    "            SPHEROID[\"WGS 84\",6378137,298.257223563,\n",
    "                AUTHORITY[\"EPSG\",\"7030\"]],\n",
    "            AUTHORITY[\"EPSG\",\"6326\"]],\n",
    "        PRIMEM[\"Greenwich\",0,\n",
    "            AUTHORITY[\"EPSG\",\"8901\"]],\n",
    "        UNIT[\"degree\",0.0174532925199433,\n",
    "            AUTHORITY[\"EPSG\",\"9122\"]]],\n",
    "    PROJECTION[\"Polar_Stereographic\"],\n",
    "    PARAMETER[\"latitude_of_origin\",70],\n",
    "    PARAMETER[\"central_meridian\",2],\n",
    "    PARAMETER[\"false_easting\",3],\n",
    "    PARAMETER[\"false_northing\",4],\n",
    "    UNIT[\"metre\",1,\n",
    "        AUTHORITY[\"EPSG\",\"9001\"]]]",
);

#[test]
fn proj_wkt1_polar_stereographic_70_is_variant_b_with_south_axes() {
    let Crs::Projected(crs) = parse_wkt("polar 70", WKT1_POLAR_STEREOGRAPHIC_70) else {
        panic!("polar stereographic is projected");
    };
    assert_eq!(crs.conversion.method.identifiers[0].code, "9829");
    let axes = &crs.coordinate_system.axes;
    assert_eq!(
        (axes[0].name.as_str(), axes[0].direction),
        ("Easting", AxisDirection::South)
    );
    assert_eq!(
        (axes[1].name.as_str(), axes[1].direction),
        ("Northing", AxisDirection::South)
    );
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_hotine_oblique_mercator_without_rectified_grid_angle
const WKT1_HOTINE_WITHOUT_RECTIFIED_GRID_ANGLE: &str = concat!(
    "PROJCS[\"NAD_1983_Michigan_GeoRef_Meters\",",
    "GEOGCS[\"NAD83(1986)\",",
    "DATUM[\"North_American_Datum_1983\",",
    "SPHEROID[\"GRS_1980\",6378137,298.257222101]],",
    "PRIMEM[\"Greenwich\",0],",
    "UNIT[\"Degree\",0.017453292519943295]],",
    "PROJECTION[\"Hotine_Oblique_Mercator\"],",
    "PARAMETER[\"false_easting\",2546731.496],",
    "PARAMETER[\"false_northing\",-4354009.816],",
    "PARAMETER[\"latitude_of_center\",45.30916666666666],",
    "PARAMETER[\"longitude_of_center\",-86],",
    "PARAMETER[\"azimuth\",-22.74444],",
    "PARAMETER[\"scale_factor\",0.9996],",
    "UNIT[\"Meter\",1]]",
);

#[test]
fn proj_wkt1_hotine_gains_the_rectified_grid_angle_from_the_azimuth() {
    let crs = parse_wkt("Hotine", WKT1_HOTINE_WITHOUT_RECTIFIED_GRID_ANGLE);
    let wkt = written("Hotine", &crs, WktDialect::Wkt1Gdal, WktLayout::MultiLine);
    assert!(
        wkt.contains("PARAMETER[\"rectified_grid_angle\",-22.74444]"),
        "{wkt}"
    );
}

// PROJ test/unit/test_io.cpp wkt_parse.wkt1_geographic_with_PROJ4_extension
const WKT1_GEOGRAPHIC_WITH_PROJ4_EXTENSION: &str = concat!(
    "GEOGCS[\"WGS 84\",\n",
    "    DATUM[\"unknown\",\n",
    "        SPHEROID[\"WGS84\",6378137,298.257223563]],\n",
    "    PRIMEM[\"Greenwich\",0],\n",
    "    UNIT[\"degree\",0.0174532925199433],\n",
    "    EXTENSION[\"PROJ4\",\"+proj=longlat +foo=bar +wktext\"]]",
);

#[test]
fn geographic_proj4_extension_writes_back_to_wkt1_only() {
    let crs = Crs::from_wkt(WKT1_GEOGRAPHIC_WITH_PROJ4_EXTENSION).unwrap();
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt1Gdal, WktLayout::MultiLine)
            .unwrap(),
        WKT1_GEOGRAPHIC_WITH_PROJ4_EXTENSION
    );
    for dialect in [WktDialect::Wkt2_2019, WktDialect::Wkt1Esri] {
        let wkt = crs.to_wkt(dialect, WktLayout::SingleLine).unwrap();
        assert!(!wkt.contains("EXTENSION"), "{wkt}");
    }
}

// PROJ test/unit/test_io.cpp wkt_parse.dynamic_geodetic_reference_frame_with_model
const WKT2_DYNAMIC_FRAME_WITH_MODEL: &str = concat!(
    "GEOGCRS[\"WGS 84 (G1762)\",",
    "DYNAMIC[FRAMEEPOCH[2005.0],MODEL[\"my_model\"]],",
    "TRF[\"World Geodetic System 1984 (G1762)\",",
    "    ELLIPSOID[\"WGS 84\",6378137,298.257223563],",
    "    ANCHOR[\"My anchor\"]],",
    "CS[ellipsoidal,3],",
    "    AXIS[\"(lat)\",north,ANGLEUNIT[\"degree\",0.0174532925199433]],",
    "    AXIS[\"(lon)\",east,ANGLEUNIT[\"degree\",0.0174532925199433]],",
    "    AXIS[\"ellipsoidal height (h)\",up,LENGTHUNIT[\"metre\",1.0]]",
    "]",
);

#[test]
fn proj_wkt2_dynamic_frame_keeps_epoch_model_and_anchor() {
    let Crs::Geographic(crs) = parse_wkt("G1762", WKT2_DYNAMIC_FRAME_WITH_MODEL) else {
        panic!("WGS 84 (G1762) is geographic");
    };
    let GeodeticDatum::ReferenceFrame(datum) = &crs.datum else {
        panic!("one datum");
    };
    let dynamic = datum.dynamic.as_ref().expect("a dynamic frame");
    assert_eq!(dynamic.frame_reference_epoch, 2005.0);
    assert_eq!(dynamic.deformation_model_name.as_deref(), Some("my_model"));
    assert_eq!(datum.anchor.as_deref(), Some("My anchor"));
    assert_eq!(crs.coordinate_system.axes[0].name, "Latitude");
    assert_eq!(crs.coordinate_system.axes[2].name, "Ellipsoidal height");
}

struct ProjinfoFixture {
    name: &'static str,
    wkt2_2019: &'static str,
    wkt2_2015: &'static str,
    projjson: &'static str,
}

macro_rules! projinfo_fixture {
    ($name:literal) => {
        ProjinfoFixture {
            name: $name,
            wkt2_2019: include_str!(concat!("data/wkt/wkt2_2019/", $name, ".wkt")),
            wkt2_2015: include_str!(concat!("data/wkt/wkt2_2015/", $name, ".wkt")),
            projjson: include_str!(concat!("data/wkt/projjson/", $name, ".json")),
        }
    };
}

const DERIVED_ENGINEERING_WKT2: &str =
    include_str!("data/wkt/wkt2_2019/derived_engineering_crs.wkt");
const DERIVED_ENGINEERING_PROJJSON: &str =
    include_str!("data/wkt/projjson/derived_engineering_crs.json");
const BOUND_CRS_WITH_OPERATION_VERSION: ProjinfoFixture =
    projinfo_fixture!("bound_crs_with_operation_version");

fn assert_reads_and_writes_as_projinfo(fixture: &ProjinfoFixture) {
    let name = fixture.name;
    let from_wkt = parse_wkt(name, fixture.wkt2_2019);
    let from_projjson = Crs::from_projjson(fixture.projjson).unwrap();
    assert_eq!(
        written(name, &from_wkt, WktDialect::Wkt2_2019, WktLayout::MultiLine),
        projinfo_text(fixture.wkt2_2019),
        "{name}"
    );
    for crs in [&from_wkt, &parse_wkt(name, fixture.wkt2_2015)] {
        assert_eq!(
            written(name, crs, WktDialect::Wkt2_2015, WktLayout::MultiLine),
            projinfo_text(fixture.wkt2_2015),
            "{name}"
        );
    }
    for crs in [&from_wkt, &from_projjson] {
        assert_eq!(crs.to_projjson(), projinfo_text(fixture.projjson), "{name}");
    }
    assert!(
        from_projjson.is_equivalent_to(&from_wkt, Criterion::Strict),
        "{name}"
    );
}

#[test]
fn temporal_and_parametric_crs_read_and_write_as_projinfo() {
    for fixture in [
        projinfo_fixture!("temporal_crs_date_time"),
        projinfo_fixture!("temporal_crs_count"),
        projinfo_fixture!("temporal_crs_count_without_factor"),
        projinfo_fixture!("temporal_crs_measure"),
        projinfo_fixture!("temporal_crs_with_usage"),
        projinfo_fixture!("temporal_crs_ogc_ansi_date"),
        projinfo_fixture!("temporal_crs_ogc_julian_date"),
        projinfo_fixture!("temporal_crs_ogc_unix_time"),
        projinfo_fixture!("parametric_crs"),
        projinfo_fixture!("derived_temporal_crs"),
        projinfo_fixture!("derived_parametric_crs"),
        projinfo_fixture!("compound_crs_spatio_temporal"),
        projinfo_fixture!("compound_crs_spatio_parametric"),
        BOUND_CRS_WITH_OPERATION_VERSION,
    ] {
        assert_reads_and_writes_as_projinfo(&fixture);
    }
}

#[test]
fn affine_coordinate_system_reads_and_writes_as_projinfo() {
    let fixture = projinfo_fixture!("engineering_crs_affine");
    assert_reads_and_writes_as_projinfo(&fixture);
    let crs = parse_wkt(fixture.name, fixture.wkt2_2019);
    // projinfo 9.9.0 -q @engineering_crs_affine.wkt -o WKT1:GDAL, and -o WKT1:ESRI
    for (dialect, expected) in [
        (
            WktDialect::Wkt1Gdal,
            r#"LOCAL_CS["Site grid",LOCAL_DATUM["Site datum",32767],UNIT["metre",1],AXIS["Site x",OTHER],AXIS["Site y",NORTH],AXIS["Site z",UP]]"#,
        ),
        (
            WktDialect::Wkt1Esri,
            r#"LOCAL_CS["Site grid",LOCAL_DATUM["Site datum",32767],UNIT["Meter",1.0],AXIS["Site x",OTHER],AXIS["Site y",NORTH],AXIS["Site z",UP]]"#,
        ),
    ] {
        assert_eq!(
            written(fixture.name, &crs, dialect, WktLayout::SingleLine),
            expected
        );
    }
    let cartesian = parse_wkt(
        "Cartesian site grid",
        &fixture.wkt2_2019.replace("CS[affine,3]", "CS[Cartesian,3]"),
    );
    assert!(!crs.is_equivalent_to(&cartesian, Criterion::Equivalent));
}

#[test]
fn malformed_affine_coordinate_system_raises_as_projinfo() {
    for (wkt, message) in [
        (
            r#"ENGCRS["x",EDATUM["y"],CS[affine,1],AXIS["(x)",east],LENGTHUNIT["metre",1]]"#,
            "buildCS: invalid CS axis count for affine",
        ),
        (
            r#"GEODCRS["x",DATUM["d",ELLIPSOID["WGS 84",6378137,298.257223563]],CS[affine,2],AXIS["(x)",east],AXIS["(y)",north],LENGTHUNIT["metre",1]]"#,
            "unhandled CS type: affine",
        ),
        (
            r#"GEOGCRS["x",DATUM["d",ELLIPSOID["WGS 84",6378137,298.257223563]],CS[affine,2],AXIS["(x)",east],AXIS["(y)",north],LENGTHUNIT["metre",1]]"#,
            "ellipsoidal CS expected, but found affine",
        ),
    ] {
        let error = Crs::from_wkt(wkt).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
    }
    let one_axis = r#"{"type":"EngineeringCRS","name":"x","datum":{"name":"y"},"coordinate_system":{"subtype":"affine","axis":[{"name":"","abbreviation":"x","direction":"east","unit":"metre"}]}}"#;
    let error = Crs::from_projjson(one_axis).unwrap_err().to_string();
    assert!(error.contains("Expected 2 or 3 axis"), "{error}");
}

#[test]
fn derived_engineering_crs_reads_and_writes_as_projinfo() {
    let name = "derived engineering CRS";
    let from_wkt = parse_wkt(name, DERIVED_ENGINEERING_WKT2);
    let from_projjson = Crs::from_projjson(DERIVED_ENGINEERING_PROJJSON).unwrap();
    for crs in [&from_wkt, &from_projjson] {
        assert_eq!(
            written(name, crs, WktDialect::Wkt2_2019, WktLayout::MultiLine),
            projinfo_text(DERIVED_ENGINEERING_WKT2)
        );
        assert_eq!(
            crs.to_projjson(),
            projinfo_text(DERIVED_ENGINEERING_PROJJSON)
        );
    }
}

#[test]
fn derived_temporal_crs_on_a_derived_base_writes_as_projinfo() {
    let fixture = projinfo_fixture!("derived_temporal_crs_on_derived_base");
    let crs = Crs::from_projjson(fixture.projjson).unwrap();
    assert_eq!(crs.to_projjson(), projinfo_text(fixture.projjson));
    for (dialect, expected) in [
        (WktDialect::Wkt2_2019, fixture.wkt2_2019),
        (WktDialect::Wkt2_2015, fixture.wkt2_2015),
    ] {
        assert_eq!(
            written(fixture.name, &crs, dialect, WktLayout::MultiLine),
            projinfo_text(expected)
        );
    }
}

#[test]
fn wkt2_2015_temporal_cs_is_a_measure_only_with_its_unit_outside_the_axis() {
    // projinfo -o WKT2:2019 of each, the first from PROJ's test_io.cpp temporalMeasureCRS_WKT2_2015
    for (coordinate_system, wkt2_2019_type) in [
        (
            r#"CS[temporal,1],AXIS["time",future],TIMEUNIT["day",86400.0]"#,
            "CS[TemporalMeasure,1]",
        ),
        (
            r#"CS[temporal,1],AXIS["time",future,TIMEUNIT["day",86400.0]]"#,
            "CS[TemporalDateTime,1]",
        ),
        (
            r#"CS[temporal,1],AXIS["time",future]"#,
            "CS[TemporalDateTime,1]",
        ),
    ] {
        let wkt = format!(r#"TIMECRS["GPS Time",TDATUM["Time origin"],{coordinate_system}]"#);
        let crs = parse_wkt(coordinate_system, &wkt);
        let written = written(
            coordinate_system,
            &crs,
            WktDialect::Wkt2_2019,
            WktLayout::SingleLine,
        );
        assert!(written.contains(wkt2_2019_type), "{written}");
    }
}

#[test]
fn time_origin_is_quoted_unless_it_starts_with_a_digit_and_has_no_space() {
    // projinfo -o WKT2:2019 -q --single-line of each
    for (given, expected) in [
        ("1980-01-01T00:00:00.0Z", "1980-01-01T00:00:00.0Z"),
        ("\"2013-W02\"", "2013-W02"),
        ("\"29 December 1979\"", "\"29 December 1979\""),
        ("-4714-11-24T12:00:00Z", "\"-4714-11-24T12:00:00Z\""),
    ] {
        let wkt = |origin: &str| {
            format!(
                r#"TIMECRS["x",TDATUM["d",CALENDAR["proleptic Gregorian"],TIMEORIGIN[{origin}]],CS[TemporalDateTime,1],AXIS["(T)",future]]"#
            )
        };
        assert_eq!(
            written(
                given,
                &parse_wkt(given, &wkt(given)),
                WktDialect::Wkt2_2019,
                WktLayout::SingleLine
            ),
            wkt(expected)
        );
    }
}

#[test]
fn temporal_parametric_and_derived_crs_are_refused_in_wkt1() {
    // projinfo -o WKT1:GDAL and -o WKT1:ESRI fail with these messages
    for (wkt, message) in [
        (
            projinfo_fixture!("temporal_crs_count").wkt2_2019,
            "TemporalCRS can only be exported to WKT2",
        ),
        (
            projinfo_fixture!("parametric_crs").wkt2_2019,
            "ParametricCRS can only be exported to WKT2",
        ),
        (
            projinfo_fixture!("derived_temporal_crs").wkt2_2019,
            "DerivedTemporalCRS can only be exported to WKT2",
        ),
        (
            projinfo_fixture!("derived_parametric_crs").wkt2_2019,
            "DerivedParametricCRS can only be exported to WKT2",
        ),
        (
            DERIVED_ENGINEERING_WKT2,
            "DerivedEngineeringCRS can only be exported to WKT2:2019",
        ),
        (
            projinfo_fixture!("compound_crs_spatio_temporal").wkt2_2019,
            "TemporalCRS can only be exported to WKT2",
        ),
    ] {
        let crs = parse_wkt(message, wkt);
        for dialect in [WktDialect::Wkt1Gdal, WktDialect::Wkt1Esri] {
            let refused = crs.to_wkt(dialect, WktLayout::MultiLine);
            assert!(
                matches!(&refused, Err(Error::UnsupportedWkt(refusal)) if refusal == message),
                "{dialect:?}: {refused:?}"
            );
        }
    }
    let refused = parse_wkt("derived engineering CRS", DERIVED_ENGINEERING_WKT2)
        .to_wkt(WktDialect::Wkt2_2015, WktLayout::MultiLine);
    assert!(
        matches!(&refused, Err(Error::UnsupportedWkt(refusal)) if refusal == "DerivedEngineeringCRS can only be exported to WKT2:2019"),
        "{refused:?}"
    );
}

#[test]
fn malformed_temporal_and_parametric_crs_raise_as_projinfo() {
    // the messages projinfo gives for PROJ's test_io.cpp invalid_TemporalCRS and invalid_ParametricCRS
    for (wkt, message) in [
        (
            r#"TIMECRS["x",CS[temporal,1],AXIS["time (T)",future]]"#,
            "Missing TDATUM / TIMEDATUM node",
        ),
        (r#"TIMECRS["x",TDATUM["y"]]"#, "missing CS node"),
        (
            r#"TIMECRS["x",TDATUM["y"],CS[Cartesian,2],AXIS["(X)",east],AXIS["(Y)",north],UNIT["metre",1]]"#,
            "CS node is not of type temporal",
        ),
        (
            r#"TIMECRS["x",TDATUM["y"],CS[temporal,2],AXIS["time (T)",future],AXIS["time2 (T)",future]]"#,
            "buildCS: invalid CS axis count for temporal",
        ),
        (
            r#"TIMECRS["x",TDATUM["y"],CS[TemporalCount,2],AXIS["time (T)",future],AXIS["time2 (T)",future]]"#,
            "buildCS: invalid CS axis count for TemporalCount",
        ),
        (
            r#"PARAMETRICCRS["x",CS[parametric,1],AXIS["pressure (hPa)",up,PARAMETRICUNIT["HectoPascal",100]]]"#,
            "Missing PDATUM / PARAMETRICDATUM node",
        ),
        (r#"PARAMETRICCRS["x",PDATUM["y"]]"#, "missing CS node"),
        (
            r#"PARAMETRICCRS["x",PDATUM["y"],CS[temporal,1],AXIS["time (T)",future]]"#,
            "CS node is not of type parametric",
        ),
        (
            r#"PARAMETRICCRS["x",PDATUM["y"],CS[parametric,1],AXIS["pressure (hPa)",up]]"#,
            "buildCS: missing UNIT",
        ),
    ] {
        let error = Crs::from_wkt(wkt).unwrap_err();
        assert!(
            matches!(&error, Error::InvalidWkt(refusal) if refusal == message),
            "{wkt}: {error}"
        );
    }
}

const GEOGRAPHIC_3D_COMPONENT: &str = r#"GEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563]],CS[ellipsoidal,3],AXIS["latitude",north],AXIS["longitude",east],AXIS["ellipsoidal height (h)",up,LENGTHUNIT["metre",1]],ANGLEUNIT["degree",0.0174532925199433]]"#;
const GEOCENTRIC_COMPONENT: &str = r#"GEODCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563]],CS[Cartesian,3],AXIS["(X)",geocentricX],AXIS["(Y)",geocentricY],AXIS["(Z)",geocentricZ],LENGTHUNIT["metre",1]]"#;
const VERTICAL_COMPONENT: &str = r#"VERTCRS["NAVD88",VDATUM["North American Vertical Datum 1988"],CS[vertical,1],AXIS["gravity-related height (H)",up],LENGTHUNIT["metre",1]]"#;
const TEMPORAL_COMPONENT: &str = r#"TIMECRS["DateTime",TDATUM["Gregorian Calendar"],CS[TemporalDateTime,1],AXIS["time (T)",future]]"#;
const PARAMETRIC_COMPONENT: &str = r#"PARAMETRICCRS["WMO standard atmosphere",PDATUM["Mean Sea Level"],CS[parametric,1],AXIS["pressure (P)",up],PARAMETRICUNIT["HectoPascal",100]]"#;

#[test]
fn compound_crs_takes_temporal_and_parametric_components_where_projinfo_does() {
    let derived_temporal = projinfo_fixture!("derived_temporal_crs").wkt2_2019;
    let derived_parametric = projinfo_fixture!("derived_parametric_crs").wkt2_2019;
    for (components, accepted) in [
        (vec![GEOGRAPHIC_3D_COMPONENT, TEMPORAL_COMPONENT], true),
        (vec![GEOGRAPHIC_3D_COMPONENT, derived_parametric], true),
        (vec![GEOCENTRIC_COMPONENT, PARAMETRIC_COMPONENT], true),
        (vec![VERTICAL_COMPONENT, derived_temporal], true),
        (vec![DERIVED_ENGINEERING_WKT2, VERTICAL_COMPONENT], true),
        (vec![DERIVED_ENGINEERING_WKT2, TEMPORAL_COMPONENT], true),
        (
            vec![
                GEOCENTRIC_COMPONENT,
                PARAMETRIC_COMPONENT,
                TEMPORAL_COMPONENT,
            ],
            true,
        ),
        (vec![GEOGRAPHIC_3D_COMPONENT, VERTICAL_COMPONENT], false),
        (
            vec![GEOGRAPHIC_3D_COMPONENT, DERIVED_ENGINEERING_WKT2],
            false,
        ),
        (vec![TEMPORAL_COMPONENT, PARAMETRIC_COMPONENT], false),
        (vec![TEMPORAL_COMPONENT, GEOGRAPHIC_3D_COMPONENT], false),
        (vec![PARAMETRIC_COMPONENT, VERTICAL_COMPONENT], false),
        (vec![derived_temporal, TEMPORAL_COMPONENT], false),
    ] {
        let wkt = format!(r#"COMPOUNDCRS["c",{}]"#, components.join(","));
        match Crs::from_wkt(&wkt) {
            Ok(Crs::Compound(compound)) => {
                assert!(accepted, "{wkt}");
                assert_eq!(compound.components.len(), components.len());
            }
            Err(Error::InvalidCompoundCrs(_)) => assert!(!accepted, "{wkt}"),
            other => panic!("{wkt}: {other:?}"),
        }
    }
}

#[test]
fn operation_version_is_kept_for_a_transformation_and_dropped_for_a_conversion() {
    let Crs::Bound(bound) = parse_wkt("bound", BOUND_CRS_WITH_OPERATION_VERSION.wkt2_2019) else {
        panic!("a BOUNDCRS reads as a BoundCRS");
    };
    assert_eq!(
        bound.transformation.operation_version.as_deref(),
        Some("v 7")
    );
    // projinfo -o WKT2:2019 -q writes no VERSION in a DERIVINGCONVERSION
    let conversion = DERIVED_ENGINEERING_WKT2.replace(
        "DERIVINGCONVERSION[\"unknown\",",
        "DERIVINGCONVERSION[\"unknown\",VERSION[\"v1\"],",
    );
    assert_ne!(conversion, DERIVED_ENGINEERING_WKT2);
    assert_eq!(
        written(
            "versioned conversion",
            &parse_wkt("versioned conversion", &conversion),
            WktDialect::Wkt2_2019,
            WktLayout::MultiLine
        ),
        projinfo_text(DERIVED_ENGINEERING_WKT2)
    );
    let two_versions = conversion.replace("\"v1\"", "\"v1\",\"v2\"");
    let error = Crs::from_wkt(&two_versions).unwrap_err();
    assert!(
        matches!(&error, Error::InvalidWkt(message) if message == "not required number of children in VERSION node"),
        "{error}"
    );
}

#[test]
fn string_parameter_value_is_written_quoted_in_wkt_and_left_out_of_projjson() {
    // projinfo -o WKT2:2019 -q --single-line and -o PROJJSON -q of this CRS
    let wkt = r#"ENGCRS["x",BASEENGCRS["y",EDATUM["z"]],DERIVINGCONVERSION["c",METHOD["m"],PARAMETER["foo","some ""text"""]],CS[vertical,1],AXIS["(h)",up,LENGTHUNIT["metre",1]]]"#;
    let crs = parse_wkt("string parameter", wkt);
    assert_eq!(
        written(
            "string parameter",
            &crs,
            WktDialect::Wkt2_2019,
            WktLayout::SingleLine
        ),
        wkt
    );
    let projjson: serde_json::Value = serde_json::from_str(&crs.to_projjson()).unwrap();
    assert_eq!(
        projjson["conversion"]["parameters"],
        serde_json::json!([{"name": "foo"}])
    );
}

#[test]
fn temporal_and_parametric_equivalence_follows_proj() {
    let temporal = |name: &str, datum: &str, cs_type: &str| {
        format!(
            r#"TIMECRS["{name}",TDATUM[{datum}],CS[{cs_type},1],AXIS["(T)",future,TIMEUNIT["day",86400]]]"#
        )
    };
    let derived_temporal = |offset: u32| {
        format!(
            r#"TIMECRS["a",BASETIMECRS["b",TDATUM["d",TIMEORIGIN[2000]]],DERIVINGCONVERSION["shift",METHOD["Time offset"],PARAMETER["offset",{offset},TIMEUNIT["day",86400]]],CS[TemporalCount,1],AXIS["(T)",future,TIMEUNIT["day",86400]]]"#
        )
    };
    let parametric = |datum: &str| {
        format!(
            r#"PARAMETRICCRS["a",PDATUM[{datum}],CS[parametric,1],AXIS["p (p)",up,PARAMETRICUNIT["HectoPascal",100]]]"#
        )
    };
    let days_since_2000 = temporal("a", r#""d",TIMEORIGIN[2000]"#, "TemporalCount");
    // proj_is_equivalent_to_with_ctx under PJ_COMP_STRICT and PJ_COMP_EQUIVALENT
    for (first, second, strict, equivalent) in [
        (
            days_since_2000.clone(),
            temporal("A", r#""D",TIMEORIGIN[2000]"#, "TemporalCount"),
            true,
            true,
        ),
        (
            days_since_2000.clone(),
            temporal("other", r#""d",TIMEORIGIN[2000]"#, "TemporalCount"),
            false,
            true,
        ),
        (
            days_since_2000.clone(),
            temporal("a", r#""d",TIMEORIGIN[2001]"#, "TemporalCount"),
            false,
            false,
        ),
        (
            days_since_2000.clone(),
            temporal(
                "a",
                r#""d",CALENDAR["Julian"],TIMEORIGIN[2000]"#,
                "TemporalCount",
            ),
            false,
            false,
        ),
        (
            days_since_2000.clone(),
            temporal("a", r#""d",TIMEORIGIN[2000]"#, "TemporalMeasure"),
            false,
            false,
        ),
        (days_since_2000.clone(), derived_temporal(5), true, true),
        (derived_temporal(5), days_since_2000, false, false),
        (derived_temporal(5), derived_temporal(5), true, true),
        (derived_temporal(5), derived_temporal(6), false, false),
        (
            parametric(r#""unknown""#),
            parametric(r#""unnamed",ANCHOR["z"]"#),
            false,
            true,
        ),
        (
            parametric(r#""d",ANCHOR["y"]"#),
            parametric(r#""d",ANCHOR["z"]"#),
            false,
            true,
        ),
    ] {
        let first_crs = parse_wkt(&first, &first);
        let second_crs = parse_wkt(&second, &second);
        for (criterion, expected) in [
            (Criterion::Strict, strict),
            (Criterion::Equivalent, equivalent),
        ] {
            assert_eq!(
                first_crs.is_equivalent_to(&second_crs, criterion),
                expected,
                "{criterion:?}: {first} {second}"
            );
        }
    }
}

// projinfo -o WKT2:2019 -q and -o PROJJSON -q of the CRS of PROJ's test_c_api.cpp proj_create_derived_projected_crs,
// with a DATUM in place of the WGS 84 ensemble; projinfo reads each fixture back to itself
const DERIVED_PROJECTED_WKT2: &str = include_str!("data/wkt/wkt2_2019/derived_projected_crs.wkt");
const DERIVED_PROJECTED_PROJJSON: &str =
    include_str!("data/wkt/projjson/derived_projected_crs.json");
// the same with a third axis, an ellipsoidal height, which makes projinfo promote the base CRS to 3D
const DERIVED_PROJECTED_3D_WKT2: &str =
    include_str!("data/wkt/wkt2_2019/derived_projected_crs_3d.wkt");
const DERIVED_PROJECTED_3D_PROJJSON: &str =
    include_str!("data/wkt/projjson/derived_projected_crs_3d.json");
// projinfo -o WKT2:2019 -q of a DERIVEDPROJCRS whose BASEPROJCRS has neither ID nor CS, written back as it was read
const DERIVED_PROJECTED_GAUSS_KRUGER_WKT2: &str =
    include_str!("data/wkt/wkt2_2019/derived_projected_crs_gauss_kruger.wkt");

fn derived_projected(name: &str, crs: &Crs) -> projicio_core::iso19111::DerivedProjectedCrs {
    match crs {
        Crs::DerivedProjected(derived) => derived.clone(),
        other => panic!("{name} read as {other:?}"),
    }
}

#[test]
fn derived_projected_crs_reads_and_writes_as_projinfo() {
    let name = "derived projected CRS";
    let from_wkt = parse_wkt(name, DERIVED_PROJECTED_WKT2);
    let from_projjson = Crs::from_projjson(DERIVED_PROJECTED_PROJJSON).unwrap();
    assert!(from_wkt.is_equivalent_to(&from_projjson, Criterion::Equivalent));
    let derived = derived_projected(name, &from_wkt);
    assert_eq!(derived.base_crs.name, "WGS 84 / UTM zone 31N");
    assert_eq!(
        derived.deriving_conversion.method.name,
        "Affine parametric transformation"
    );
    for crs in [&from_wkt, &from_projjson] {
        assert_eq!(
            written(name, crs, WktDialect::Wkt2_2019, WktLayout::MultiLine),
            projinfo_text(DERIVED_PROJECTED_WKT2)
        );
        assert_eq!(crs.to_projjson(), projinfo_text(DERIVED_PROJECTED_PROJJSON));
    }
}

#[test]
fn derived_projected_crs_is_written_in_wkt2_2019_only() {
    let crs = parse_wkt("derived projected CRS", DERIVED_PROJECTED_WKT2);
    for dialect in [
        WktDialect::Wkt2_2015,
        WktDialect::Wkt1Gdal,
        WktDialect::Wkt1Esri,
    ] {
        let refused = crs.to_wkt(dialect, WktLayout::MultiLine);
        assert!(
            matches!(&refused, Err(Error::UnsupportedWkt(message)) if message == "DerivedProjectedCRS can only be exported to WKT2:2019"),
            "{dialect:?}: {refused:?}"
        );
    }
}

#[test]
fn derived_projected_crs_with_three_axes_promotes_its_base_crs() {
    let name = "derived projected 3D CRS";
    let from_wkt = parse_wkt(name, DERIVED_PROJECTED_3D_WKT2);
    let from_projjson = Crs::from_projjson(DERIVED_PROJECTED_3D_PROJJSON).unwrap();
    let derived = derived_projected(name, &from_wkt);
    assert_eq!(derived.base_crs.coordinate_system.axes.len(), 3);
    assert_eq!(derived.base_crs.base_crs.axes().len(), 3);
    assert!(from_wkt.is_equivalent_to(&from_projjson, Criterion::Equivalent));
    assert_eq!(
        written(name, &from_wkt, WktDialect::Wkt2_2019, WktLayout::MultiLine),
        projinfo_text(DERIVED_PROJECTED_3D_WKT2)
    );
    assert_eq!(
        from_projjson.to_projjson(),
        projinfo_text(DERIVED_PROJECTED_3D_PROJJSON)
    );
}

#[test]
fn base_projected_crs_without_cs_takes_the_cs_of_the_registered_crs_of_its_name() {
    let name = "derived from Gauss-Kruger zone 3";
    let crs = parse_wkt(name, DERIVED_PROJECTED_GAUSS_KRUGER_WKT2);
    // projinfo -o PROJJSON gives the base CRS the northing, easting CS EPSG:4530 of EPSG:31467
    let base_axes: Vec<(String, String, AxisDirection)> = derived_projected(name, &crs)
        .base_crs
        .coordinate_system
        .axes
        .iter()
        .map(|axis| (axis.name.clone(), axis.abbreviation.clone(), axis.direction))
        .collect();
    assert_eq!(
        base_axes,
        [
            (
                "Northing".to_string(),
                "X".to_string(),
                AxisDirection::North
            ),
            ("Easting".to_string(), "Y".to_string(), AxisDirection::East),
        ]
    );
    assert_eq!(
        written(name, &crs, WktDialect::Wkt2_2019, WktLayout::MultiLine),
        projinfo_text(DERIVED_PROJECTED_GAUSS_KRUGER_WKT2)
    );
}

struct DerivedCrsFixture {
    name: &'static str,
    wkt2_2019: &'static str,
    wkt2_2015: &'static str,
    projjson: &'static str,
}

// projinfo -o WKT2:2019, -o WKT2:2015 and -o PROJJSON -q of the DerivedGeographicCRS of PROJ's test_io.cpp DerivedGeographicCRS_WKT2_2019,
// the DerivedGeodeticCRS of DerivedGeodeticCRS_where_base_is_geocentric, both read back to themselves,
// and of projinfo's WKT2:2019 of urn:ogc:def:crs,crs:EPSG::5714,cs:EPSG::6498,coordinateOperation:EPSG::7812
fn derived_crs_fixtures() -> [DerivedCrsFixture; 3] {
    [
        DerivedCrsFixture {
            name: "derived geographic CRS",
            wkt2_2019: include_str!("data/wkt/wkt2_2019/derived_geographic_crs_atlantic_pole.wkt"),
            wkt2_2015: include_str!("data/wkt/wkt2_2015/derived_geographic_crs_atlantic_pole.wkt"),
            projjson: include_str!("data/wkt/projjson/derived_geographic_crs_atlantic_pole.json"),
        },
        DerivedCrsFixture {
            name: "derived geodetic CRS",
            wkt2_2019: include_str!("data/wkt/wkt2_2019/derived_geodetic_crs_geocentric_base.wkt"),
            wkt2_2015: include_str!("data/wkt/wkt2_2015/derived_geodetic_crs_geocentric_base.wkt"),
            projjson: include_str!("data/wkt/projjson/derived_geodetic_crs_geocentric_base.json"),
        },
        DerivedCrsFixture {
            name: "derived vertical CRS",
            wkt2_2019: include_str!("data/wkt/wkt2_2019/derived_vertical_crs_msl_depth.wkt"),
            wkt2_2015: include_str!("data/wkt/wkt2_2015/derived_vertical_crs_msl_depth.wkt"),
            projjson: include_str!("data/wkt/projjson/derived_vertical_crs_msl_depth.json"),
        },
    ]
}

#[test]
fn derived_geographic_geodetic_and_vertical_crs_read_and_write_as_projinfo() {
    for fixture in derived_crs_fixtures() {
        let name = fixture.name;
        let from_wkt = parse_wkt(name, fixture.wkt2_2019);
        assert_eq!(
            written(name, &from_wkt, WktDialect::Wkt2_2019, WktLayout::MultiLine),
            projinfo_text(fixture.wkt2_2019),
            "{name}"
        );
        assert_eq!(
            written(name, &from_wkt, WktDialect::Wkt2_2015, WktLayout::MultiLine),
            projinfo_text(fixture.wkt2_2015),
            "{name}"
        );
        assert_eq!(
            from_wkt.to_projjson(),
            projinfo_text(fixture.projjson),
            "{name}"
        );
        let from_projjson = Crs::from_projjson(fixture.projjson).unwrap();
        assert!(
            from_projjson.is_equivalent_to(&from_wkt, Criterion::Strict),
            "{name}"
        );
    }
}

#[test]
fn derived_geodetic_crs_on_basegeodcrs_with_a_geocentric_method_has_a_geocentric_base() {
    let crs = parse_wkt(
        "derived geodetic CRS",
        include_str!("data/wkt/wkt2_2019/derived_geodetic_crs_geocentric_base.wkt"),
    );
    // projinfo -o PROJJSON gives the base CRS of derived_geodetic_crs_geocentric_base.wkt the type GeodeticCRS
    let Crs::DerivedGeodetic(derived) = crs else {
        panic!("{crs:?}");
    };
    assert!(matches!(
        *derived.base_crs,
        DerivedGeodeticBaseCrs::Geodetic(_)
    ));
}

// projinfo -o PROJJSON -q of a DerivedGeographicCRS by a GRIB pole rotation on a DerivedGeographicCRS by a netCDF pole rotation,
// a DerivedGeodeticCRS by Geographic/geocentric conversions on that netCDF one, and a DerivedGeographicCRS by Geographic/geocentric conversions
// on the DerivedGeodeticCRS of derived_geodetic_crs_geocentric_base.json, written by hand and read back to themselves,
// then projinfo -o WKT2:2019 and -o WKT2:2015 -q of each, which write the base as a plain BASEGEOGCRS or BASEGEODCRS
fn derived_crs_on_derived_base_fixtures() -> [DerivedCrsFixture; 3] {
    [
        DerivedCrsFixture {
            name: "derived geographic CRS on a derived geographic base",
            wkt2_2019: include_str!(
                "data/wkt/wkt2_2019/derived_geographic_crs_on_derived_geographic_base.wkt"
            ),
            wkt2_2015: include_str!(
                "data/wkt/wkt2_2015/derived_geographic_crs_on_derived_geographic_base.wkt"
            ),
            projjson: include_str!(
                "data/wkt/projjson/derived_geographic_crs_on_derived_geographic_base.json"
            ),
        },
        DerivedCrsFixture {
            name: "derived geodetic CRS on a derived geographic base",
            wkt2_2019: include_str!(
                "data/wkt/wkt2_2019/derived_geodetic_crs_on_derived_geographic_base.wkt"
            ),
            wkt2_2015: include_str!(
                "data/wkt/wkt2_2015/derived_geodetic_crs_on_derived_geographic_base.wkt"
            ),
            projjson: include_str!(
                "data/wkt/projjson/derived_geodetic_crs_on_derived_geographic_base.json"
            ),
        },
        DerivedCrsFixture {
            name: "derived geographic CRS on a derived geodetic base",
            wkt2_2019: include_str!(
                "data/wkt/wkt2_2019/derived_geographic_crs_on_derived_geodetic_base.wkt"
            ),
            wkt2_2015: include_str!(
                "data/wkt/wkt2_2015/derived_geographic_crs_on_derived_geodetic_base.wkt"
            ),
            projjson: include_str!(
                "data/wkt/projjson/derived_geographic_crs_on_derived_geodetic_base.json"
            ),
        },
    ]
}

#[test]
fn derived_crs_on_a_derived_base_reads_from_projjson_and_writes_as_projinfo() {
    for fixture in derived_crs_on_derived_base_fixtures() {
        let name = fixture.name;
        let crs = Crs::from_projjson(fixture.projjson).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(crs.to_projjson(), projinfo_text(fixture.projjson), "{name}");
        assert_eq!(
            written(name, &crs, WktDialect::Wkt2_2019, WktLayout::MultiLine),
            projinfo_text(fixture.wkt2_2019),
            "{name}"
        );
        assert_eq!(
            written(name, &crs, WktDialect::Wkt2_2015, WktLayout::MultiLine),
            projinfo_text(fixture.wkt2_2015),
            "{name}"
        );
    }
}

#[test]
fn derived_geographic_and_geodetic_crs_are_written_in_wkt2_only() {
    // projinfo -o WKT1:GDAL and -o WKT1:ESRI fail with these messages
    for (fixture, message) in derived_crs_fixtures().iter().zip([
        "DerivedGeographicCRS can only be exported to WKT2",
        "DerivedGeodeticCRS can only be exported to WKT2",
    ]) {
        let crs = parse_wkt(fixture.name, fixture.wkt2_2019);
        for dialect in [WktDialect::Wkt1Gdal, WktDialect::Wkt1Esri] {
            let refused = crs.to_wkt(dialect, WktLayout::MultiLine);
            assert!(
                matches!(&refused, Err(Error::UnsupportedWkt(refusal)) if refusal == message),
                "{dialect:?}: {refused:?}"
            );
        }
    }
}

#[test]
fn derived_vertical_crs_by_height_depth_reversal_is_written_as_a_vertical_crs_in_wkt1() {
    let crs = parse_wkt(
        "derived vertical CRS",
        include_str!("data/wkt/wkt2_2019/derived_vertical_crs_msl_depth.wkt"),
    );
    // projinfo -o WKT1:GDAL -q of derived_vertical_crs_msl_depth.wkt
    assert_eq!(
        written(
            "derived vertical CRS",
            &crs,
            WktDialect::Wkt1Gdal,
            WktLayout::MultiLine
        ),
        projinfo_text(include_str!(
            "data/wkt/wkt1_gdal/derived_vertical_crs_msl_depth.wkt"
        ))
    );
}

#[test]
fn derived_vertical_crs_by_another_method_is_written_in_wkt2_only() {
    // the DerivedVerticalCRS of PROJ's test_io.cpp DerivedVerticalCRS, which projinfo -o WKT1:GDAL refuses with this message
    let crs = parse_wkt(
        "derived vertical CRS",
        r#"VERTCRS["Derived vertCRS",BASEVERTCRS["ODN height",VDATUM["Ordnance Datum Newlyn"]],DERIVINGCONVERSION["unknown",METHOD["PROJ unimplemented"],PARAMETER["foo",1,LENGTHUNIT["metre",1,ID["EPSG",9001]]]],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
    );
    let refused = crs.to_wkt(WktDialect::Wkt1Gdal, WktLayout::MultiLine);
    assert!(
        matches!(&refused, Err(Error::UnsupportedWkt(message)) if message == "DerivedVerticalCRS can only be exported to WKT2"),
        "{refused:?}"
    );
}

#[test]
fn malformed_and_oversized_wkt_raise() {
    let deep = format!("GEOGCS[{}{}]", "A[".repeat(20), "]".repeat(20));
    assert!(matches!(Crs::from_wkt(&deep), Err(Error::InvalidWkt(_))));
    let huge = format!("GEOGCS[\"{}\"]", "x".repeat(2 << 20));
    assert!(matches!(Crs::from_wkt(&huge), Err(Error::InvalidWkt(_))));
    assert!(matches!(
        Crs::from_wkt("GEOGCS[\"x\""),
        Err(Error::InvalidWkt(_))
    ));
    assert!(matches!(
        Crs::from_wkt("DATUM[\"x\",ELLIPSOID[\"y\",6378137,298]]"),
        Err(Error::InvalidWkt(_))
    ));
}

#[test]
fn single_line_layout_joins_the_multi_line_output() {
    let fixture = &fixtures()[0];
    let crs = parse_projjson(fixture);
    let single = written("4326", &crs, WktDialect::Wkt1Gdal, WktLayout::SingleLine);
    let multi = written("4326", &crs, WktDialect::Wkt1Gdal, WktLayout::MultiLine);
    let joined: String = multi.lines().map(str::trim_start).collect();
    assert_eq!(single, joined);
    assert!(!single.contains('\n'));
}

// projinfo EPSG:5105 -o WKT1:ESRI -q and -o PROJJSON -q
const EPSG_5105_ESRI: &str = include_str!("data/wkt/wkt1_esri/epsg_5105.wkt");
const EPSG_5105_PROJJSON: &str = include_str!("data/wkt/projjson/epsg_5105.json");

#[test]
fn esri_etrs89_projected_crs_takes_the_norwegian_base_epsg_moved_it_to() {
    let crs = parse_wkt("5105", EPSG_5105_ESRI);
    let Crs::Projected(projected) = &crs else {
        panic!("EPSG:5105 is projected");
    };
    assert_eq!(projected.name, "ETRS89-NOR [EUREF89] / NTM zone 5");
    assert_eq!(projected.base_crs.name(), "ETRS89-NOR [EUREF89]");
    let projjson = Crs::from_projjson(EPSG_5105_PROJJSON).expect("PROJJSON of EPSG:5105");
    let expected = with_axes_wkt1_carries(&projjson, &crs);
    assert!(crs.is_equivalent_to(&expected, Criterion::EquivalentExceptAxisOrderGeogcrs));
}

// projinfo EPSG:11057 -o WKT1:GDAL -q, whose datum ETRS89-AUT_2002 no datum name or alias resembles
const EPSG_11057_GDAL: &str = include_str!("data/wkt/wkt1_gdal/epsg_11057.wkt");

#[test]
fn wkt1_datum_name_no_datum_resembles_takes_the_authority_name() {
    let Crs::Geographic(crs) = parse_wkt("11057", EPSG_11057_GDAL) else {
        panic!("EPSG:11057 is geographic");
    };
    let GeodeticDatum::ReferenceFrame(datum) = &crs.datum else {
        panic!("one datum");
    };
    // projinfo given this WKT names the datum "ETRS89-AUT [2002]"
    assert_eq!(datum.name, "ETRS89-AUT [2002]");
}

#[test]
fn wkt1_datum_name_of_one_character_takes_the_authority_name() {
    let fixture = fixtures()
        .into_iter()
        .find(|fixture| fixture.code == "4269")
        .expect("4269");
    let wkt = fixture
        .wkt1_gdal
        .expect("WKT1 of 4269")
        .replace("North_American_Datum_1983", "A_");
    let Crs::Geographic(crs) = parse_wkt("A_", &wkt) else {
        panic!("geographic");
    };
    let GeodeticDatum::ReferenceFrame(datum) = &crs.datum else {
        panic!("one datum");
    };
    // projinfo given this WKT names the datum "North American Datum 1983"
    assert_eq!(datum.name, "North American Datum 1983");
}

#[test]
fn wkt1_datum_name_a_datum_alias_resembles_stays_as_written() {
    let fixture = fixtures()
        .into_iter()
        .find(|fixture| fixture.code == "4269")
        .expect("4269");
    let wkt = fixture
        .wkt1_gdal
        .expect("WKT1 of 4269")
        .replace("North_American_Datum_1983", "M_poraloko")
        .replace("\"6269\"", "\"6266\"");
    let Crs::Geographic(crs) = parse_wkt("M'poraloko", &wkt) else {
        panic!("geographic");
    };
    let GeodeticDatum::ReferenceFrame(datum) = &crs.datum else {
        panic!("one datum");
    };
    // PROJ's approximate search finds M'poraloko through its ESRI alias D_Mporaloko, whose name is not equivalent
    assert_eq!(datum.name, "M_poraloko");
}

#[test]
fn wkt1_written_from_the_registry_keeps_proj_db_precision() {
    // projinfo EPSG:<code> -o <dialect> -q: the Paris meridian in grads and the Everest 1830 axes in Indian feet
    let cases = [
        (
            4807,
            WktDialect::Wkt1Gdal,
            include_str!("data/wkt/wkt1_gdal/epsg_4807.wkt"),
        ),
        (
            4807,
            WktDialect::Wkt1Esri,
            include_str!("data/wkt/wkt1_esri/epsg_4807.wkt"),
        ),
        (
            4243,
            WktDialect::Wkt1Gdal,
            include_str!("data/wkt/wkt1_gdal/epsg_4243.wkt"),
        ),
        (
            4243,
            WktDialect::Wkt1Esri,
            include_str!("data/wkt/wkt1_esri/epsg_4243.wkt"),
        ),
    ];
    for (code, dialect, expected) in cases {
        let crs =
            create_coordinate_reference_system(code).unwrap_or_else(|e| panic!("EPSG:{code}: {e}"));
        let layout = if dialect == WktDialect::Wkt1Esri {
            WktLayout::SingleLine
        } else {
            WktLayout::MultiLine
        };
        assert_eq!(
            written(&code.to_string(), &crs, dialect, layout),
            projinfo_text(expected),
            "EPSG:{code} {dialect:?}"
        );
    }
}

#[test]
fn wkt1_gdal_marks_a_deprecated_crs_name_as_projinfo_does() {
    // projinfo EPSG:<code> -o WKT1_GDAL -q, which projinfo also writes when given that WKT
    for (code, expected) in [
        (4140, include_str!("data/wkt/wkt1_gdal/epsg_4140.wkt")),
        (3349, include_str!("data/wkt/wkt1_gdal/epsg_3349.wkt")),
    ] {
        let name = format!("EPSG:{code}");
        let from_registry =
            create_coordinate_reference_system(code).unwrap_or_else(|e| panic!("{name}: {e}"));
        let read = parse_wkt(&name, expected);
        assert!(!read.name().ends_with("(deprecated)"), "{name}");
        for crs in [from_registry, read] {
            assert_eq!(
                written(&name, &crs, WktDialect::Wkt1Gdal, WktLayout::MultiLine),
                projinfo_text(expected),
                "{name}"
            );
        }
    }
}

#[test]
fn deprecated_crs_read_from_projjson_writes_wkt1_without_the_mark() {
    // projinfo -q -o WKT1_GDAL @epsg_4140.json, the PROJJSON projinfo writes for EPSG:4140, which has no deprecated member
    let crs = Crs::from_projjson(include_str!("data/projjson/epsg_4140.json")).unwrap();
    let expected = include_str!("data/wkt/wkt1_gdal/epsg_4140_from_projjson.wkt");
    assert_eq!(
        written(
            "EPSG:4140",
            &crs,
            WktDialect::Wkt1Gdal,
            WktLayout::MultiLine
        ),
        projinfo_text(expected)
    );
}

#[test]
fn wkt1_gdal_marks_each_deprecated_crs_inside_a_registry_crs_as_projinfo_does() {
    // projinfo EPSG:<code> -o WKT1_GDAL -q, for a Popular Visualisation CRS / Mercator, a geocentric and a compound CRS
    for (code, expected) in [
        (3785, include_str!("data/wkt/wkt1_gdal/epsg_3785.wkt")),
        (4328, include_str!("data/wkt/wkt1_gdal/epsg_4328.wkt")),
        (7401, include_str!("data/wkt/wkt1_gdal/epsg_7401.wkt")),
    ] {
        let name = format!("EPSG:{code}");
        let crs =
            create_coordinate_reference_system(code).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            written(&name, &crs, WktDialect::Wkt1Gdal, WktLayout::MultiLine),
            projinfo_text(expected),
            "{name}"
        );
    }
}

#[test]
fn wkt1_esri_and_wkt2_write_no_deprecated_mark() {
    let crs = create_coordinate_reference_system(3349).unwrap();
    // projinfo EPSG:3349 -o WKT1_ESRI -q
    assert_eq!(
        written(
            "EPSG:3349",
            &crs,
            WktDialect::Wkt1Esri,
            WktLayout::SingleLine
        ),
        projinfo_text(include_str!("data/wkt/wkt1_esri/epsg_3349.wkt"))
    );
    // projinfo EPSG:3349 -o WKT2_2019 -q, whose USAGE holds the scope and area text the registry leaves out
    let wkt2 = written(
        "EPSG:3349",
        &crs,
        WktDialect::Wkt2_2019,
        WktLayout::MultiLine,
    );
    assert_eq!(
        wkt2.lines().next(),
        include_str!("data/wkt/wkt2_2019/epsg_3349.wkt")
            .lines()
            .next()
    );
}

// projinfo EPSG:9895 -o WKT1:ESRI -q, and projinfo given that WKT -o PROJJSON -q
const EPSG_9895_ESRI: &str = include_str!("data/wkt/wkt1_esri/epsg_9895.wkt");
const EPSG_9895_FROM_ESRI_PROJJSON: &str =
    include_str!("data/wkt/projjson/epsg_9895_from_wkt1_esri.json");

#[test]
fn esri_projected_3d_crs_is_written_as_projcs_and_vertcs() {
    let crs = create_coordinate_reference_system(9895).expect("EPSG:9895");
    let wkt = written("9895", &crs, WktDialect::Wkt1Esri, WktLayout::SingleLine);
    assert_eq!(wkt, projinfo_text(EPSG_9895_ESRI));
}

#[test]
fn esri_projcs_and_vertcs_read_as_a_projected_3d_crs() {
    let crs = parse_wkt("9895", EPSG_9895_ESRI);
    let Crs::Projected(projected) = &crs else {
        panic!("EPSG:9895 is projected");
    };
    assert_eq!(projected.coordinate_system.axes.len(), 3);
    assert_eq!(projected.base_crs.axes().len(), 3);
    // PROJ's _exportToJSON writes measures with 15 significant digits and leaves out CRS::hasImplicitCS
    let read = Crs::from_projjson(&crs.to_projjson()).expect("PROJJSON of the read CRS");
    let expected =
        Crs::from_projjson(EPSG_9895_FROM_ESRI_PROJJSON).expect("projinfo's PROJJSON of EPSG:9895");
    assert_eq!(read, expected);
}

fn assert_reads_as_projinfo(name: &str, wkt: &str, projinfo_projjson: &str) -> Crs {
    let crs = parse_wkt(name, wkt);
    // PROJ's _exportToJSON writes measures with 15 significant digits and leaves out CRS::hasImplicitCS
    let read = Crs::from_projjson(&crs.to_projjson()).expect("PROJJSON of the read CRS");
    let expected = Crs::from_projjson(projinfo_projjson)
        .unwrap_or_else(|e| panic!("projinfo's PROJJSON of {name}: {e}"));
    assert_eq!(read, expected, "{name}");
    crs
}

#[test]
fn wkt1_utm_conversion_takes_the_epsg_utm_name_and_code() {
    // projinfo given the WKT1 ESRI of EPSG:32632 -o PROJJSON -q
    let crs = assert_reads_as_projinfo(
        "EPSG:32632 WKT1 ESRI",
        include_str!("data/wkt/wkt1_esri/epsg_32632.wkt"),
        include_str!("data/wkt/projjson/epsg_32632_from_wkt1_esri.json"),
    );
    let Crs::Projected(projected) = &crs else {
        panic!("EPSG:32632 is projected");
    };
    assert_eq!(projected.conversion.name, "UTM zone 32N");
    assert_eq!(projected.conversion.identifiers[0].code, "16032");
}

fn datum_name(crs: &Crs) -> &str {
    let datum = match crs {
        Crs::Geographic(geographic) => &geographic.datum,
        Crs::Projected(projected) => projected.base_crs.datum(),
        _ => panic!("geographic or projected"),
    };
    let GeodeticDatum::ReferenceFrame(frame) = datum else {
        panic!("one datum");
    };
    &frame.name
}

#[test]
fn wkt1_datum_takes_the_name_of_the_first_datum_proj_db_finds() {
    // projinfo EPSG:<code> -o <dialect> -q, and projinfo given that WKT -o PROJJSON -q
    let cases = [
        (
            "EPSG:4475 WKT1 GDAL",
            include_str!("data/wkt/wkt1_gdal/epsg_4475.wkt"),
            include_str!("data/wkt/projjson/epsg_4475_from_wkt1_gdal.json"),
            // IGNF's CADASTRE 1997 sorts before EPSG's Cadastre 1997
            "CADASTRE 1997",
        ),
        (
            "EPSG:10807 WKT1 ESRI",
            include_str!("data/wkt/wkt1_esri/epsg_10807.wkt"),
            include_str!("data/wkt/projjson/epsg_10807_from_wkt1_esri.json"),
            // D_Nordic_Geodetic_Commission_ETRF14 is no ESRI alias and the WKT has no AUTHORITY
            "Nordic Geodetic Commission ETRF14",
        ),
    ];
    for (name, wkt, projjson, expected_datum_name) in cases {
        let crs = assert_reads_as_projinfo(name, wkt, projjson);
        assert_eq!(datum_name(&crs), expected_datum_name, "{name}");
    }
}

#[test]
fn esri_etrs89_projected_crs_takes_the_remarks_of_its_new_base() {
    // projinfo given the WKT1 ESRI of EPSG:5105 -o PROJJSON -q
    let crs = assert_reads_as_projinfo(
        "EPSG:5105 WKT1 ESRI",
        EPSG_5105_ESRI,
        include_str!("data/wkt/projjson/epsg_5105_from_wkt1_esri.json"),
    );
    let Crs::Projected(projected) = &crs else {
        panic!("EPSG:5105 is projected");
    };
    let GeodeticBaseCrs::Geographic(base) = &*projected.base_crs else {
        panic!("the base of EPSG:5105 is geographic");
    };
    assert_eq!(
        base.remarks,
        "Horizontal component of the national realization of ETRS89 in Norway."
    );
}

#[test]
fn etrf2000_pl_cs92_reads_as_etrs89_pl_1992_on_the_base_crs_of_epsg_2180() {
    // PROJ 9.8.1's projinfo EPSG:2180 -o <dialect> -q, and PROJ 9.9.0's projinfo given that WKT -o PROJJSON -q
    let cases = [
        (
            "ETRF2000-PL / CS92 WKT2 2015",
            include_str!("data/wkt/wkt2_2015/epsg_2180_proj_9_8_1.wkt"),
            include_str!("data/wkt/projjson/epsg_2180_proj_9_8_1_from_wkt2_2015.json"),
        ),
        (
            "ETRF2000-PL / CS92 WKT1 ESRI",
            include_str!("data/wkt/wkt1_esri/epsg_2180_proj_9_8_1.wkt"),
            include_str!("data/wkt/projjson/epsg_2180_proj_9_8_1_from_wkt1_esri.json"),
        ),
    ];
    for (name, wkt, projjson) in cases {
        let crs = assert_reads_as_projinfo(name, wkt, projjson);
        let Crs::Projected(projected) = &crs else {
            panic!("{name} is projected");
        };
        assert_eq!(projected.name, "ETRS89 / PL-1992", "{name}");
        assert_eq!(projected.base_crs.identifiers()[0].code, "4258", "{name}");
    }
}

#[test]
fn deprecated_etrs89_ntm_zone_takes_the_norwegian_base_through_its_epsg_alias() {
    // projinfo EPSG:4855 -o WKT2_2019 -q, and projinfo given that WKT -o PROJJSON -q
    let crs = assert_reads_as_projinfo(
        "EPSG:4855 WKT2 2019",
        include_str!("data/wkt/wkt2_2019/epsg_4855.wkt"),
        include_str!("data/wkt/projjson/epsg_4855_from_wkt2_2019.json"),
    );
    let Crs::Projected(projected) = &crs else {
        panic!("EPSG:4855 is projected");
    };
    assert_eq!(projected.name, "ETRS89-NOR [EUREF89] / NTM zone 5");
    assert_eq!(projected.base_crs.name(), "ETRS89-NOR [EUREF89]");
}

struct VerticalCompoundOrEngineeringFixture {
    code: u32,
    projjson: &'static str,
    // (dialect, layout, projinfo's WKT, projinfo's PROJJSON of that WKT)
    dialects: [(WktDialect, WktLayout, &'static str, &'static str); 4],
}

// projinfo EPSG:<code> -o PROJJSON, projinfo writing WKT2 from that PROJJSON, projinfo EPSG:<code> -o WKT1:GDAL and
// WKT1:ESRI, and projinfo -o PROJJSON of each WKT, all -q and saved with a shell redirect
macro_rules! vertical_compound_or_engineering_fixture {
    ($code:literal) => {
        VerticalCompoundOrEngineeringFixture {
            code: $code,
            projjson: include_str!(concat!("data/wkt/projjson/epsg_", $code, ".json")),
            dialects: [
                (
                    WktDialect::Wkt2_2019,
                    WktLayout::MultiLine,
                    include_str!(concat!("data/wkt/wkt2_2019/epsg_", $code, ".wkt")),
                    include_str!(concat!(
                        "data/wkt/projjson/epsg_",
                        $code,
                        "_from_wkt2_2019.json"
                    )),
                ),
                (
                    WktDialect::Wkt2_2015,
                    WktLayout::MultiLine,
                    include_str!(concat!("data/wkt/wkt2_2015/epsg_", $code, ".wkt")),
                    include_str!(concat!(
                        "data/wkt/projjson/epsg_",
                        $code,
                        "_from_wkt2_2015.json"
                    )),
                ),
                (
                    WktDialect::Wkt1Gdal,
                    WktLayout::MultiLine,
                    include_str!(concat!("data/wkt/wkt1_gdal/epsg_", $code, ".wkt")),
                    include_str!(concat!(
                        "data/wkt/projjson/epsg_",
                        $code,
                        "_from_wkt1_gdal.json"
                    )),
                ),
                (
                    WktDialect::Wkt1Esri,
                    WktLayout::SingleLine,
                    include_str!(concat!("data/wkt/wkt1_esri/epsg_", $code, ".wkt")),
                    include_str!(concat!(
                        "data/wkt/projjson/epsg_",
                        $code,
                        "_from_wkt1_esri.json"
                    )),
                ),
            ],
        }
    };
}

fn vertical_compound_and_engineering_fixtures() -> Vec<VerticalCompoundOrEngineeringFixture> {
    vec![
        // NAVD88 height, EGM96 height, EGM2008 height
        vertical_compound_or_engineering_fixture!(5703),
        vertical_compound_or_engineering_fixture!(5773),
        vertical_compound_or_engineering_fixture!(3855),
        // a depth axis
        vertical_compound_or_engineering_fixture!(5831),
        // a datum ensemble, a dynamic datum and an anchor epoch
        vertical_compound_or_engineering_fixture!(9451),
        vertical_compound_or_engineering_fixture!(5613),
        vertical_compound_or_engineering_fixture!(9245),
        // compound CRSs on a geographic CRS, a projected CRS and the WGS 84 ensemble with EGM2008 height
        vertical_compound_or_engineering_fixture!(5498),
        vertical_compound_or_engineering_fixture!(7405),
        vertical_compound_or_engineering_fixture!(9518),
        // engineering CRSs
        vertical_compound_or_engineering_fixture!(5800),
        vertical_compound_or_engineering_fixture!(6715),
    ]
}

#[test]
fn vertical_compound_and_engineering_wkt2_matches_projinfo_byte_for_byte() {
    for fixture in vertical_compound_and_engineering_fixtures() {
        let crs = Crs::from_projjson(fixture.projjson)
            .unwrap_or_else(|e| panic!("EPSG:{}: {e}", fixture.code));
        for (dialect, layout, expected, _) in &fixture.dialects[..2] {
            let wkt = written(&fixture.code.to_string(), &crs, *dialect, *layout);
            assert_eq!(
                wkt,
                projinfo_text(expected),
                "EPSG:{} {dialect:?}",
                fixture.code
            );
        }
    }
}

#[test]
fn vertical_compound_and_engineering_wkt1_from_the_registry_matches_projinfo_byte_for_byte() {
    for fixture in vertical_compound_and_engineering_fixtures() {
        let crs = create_coordinate_reference_system(fixture.code)
            .unwrap_or_else(|e| panic!("EPSG:{}: {e}", fixture.code));
        for (dialect, layout, expected, _) in &fixture.dialects[2..] {
            let wkt = written(&fixture.code.to_string(), &crs, *dialect, *layout);
            assert_eq!(
                wkt,
                projinfo_text(expected),
                "EPSG:{} {dialect:?}",
                fixture.code
            );
        }
    }
}

#[test]
fn vertical_compound_and_engineering_wkt_reads_as_projinfo() {
    for fixture in vertical_compound_and_engineering_fixtures() {
        for (dialect, _, wkt, projinfo_projjson) in &fixture.dialects {
            assert_reads_as_projinfo(
                &format!("EPSG:{} {dialect:?}", fixture.code),
                wkt,
                projinfo_projjson,
            );
        }
    }
}

#[test]
fn esri_projcs_and_vertcs_with_a_vertical_datum_read_as_a_compound_crs() {
    let fixture = vertical_compound_or_engineering_fixture!(7405);
    let (_, _, wkt, projinfo_projjson) = fixture.dialects[3];
    let Crs::Compound(compound) =
        assert_reads_as_projinfo("EPSG:7405 ESRI", wkt, projinfo_projjson)
    else {
        panic!("EPSG:7405 in WKT1 ESRI is a compound CRS");
    };
    assert_eq!(compound.name, "OSGB36 / British National Grid + ODN height");
    let Crs::Vertical(vertical) = &compound.components[1] else {
        panic!("the second component is vertical");
    };
    // projinfo reads the ESRI names Newlyn and Ordnance_Datum_Newlyn back to the EPSG ones
    assert_eq!(vertical.name, "ODN height");
    assert_eq!(
        vertical.datum.as_reference_frame().name,
        "Ordnance Datum Newlyn"
    );
}

const EGM2008_HEIGHT_WITH_GEOID_MODEL: &str =
    include_str!("data/wkt/wkt2_2019/egm2008_height_with_geoid_model.wkt");

#[test]
fn wkt2_2019_geoid_model_reads_and_writes_back() {
    // projinfo -o WKT2:2019 of a VERTCRS with a GEOIDMODEL, and projinfo -o PROJJSON of its output
    let crs = assert_reads_as_projinfo(
        "EGM2008 height with a geoid model",
        EGM2008_HEIGHT_WITH_GEOID_MODEL,
        include_str!("data/wkt/projjson/egm2008_height_with_geoid_model.json"),
    );
    let Crs::Vertical(vertical) = &crs else {
        panic!("EGM2008 height is vertical");
    };
    assert_eq!(vertical.geoid_models.len(), 1);
    assert_eq!(
        vertical.geoid_models[0].name,
        "WGS 84 to EGM2008 height (1)"
    );
    let wkt = written(
        "EGM2008 height",
        &crs,
        WktDialect::Wkt2_2019,
        WktLayout::MultiLine,
    );
    assert_eq!(wkt, projinfo_text(EGM2008_HEIGHT_WITH_GEOID_MODEL));
    let wkt2_2015 = written(
        "EGM2008 height",
        &crs,
        WktDialect::Wkt2_2015,
        WktLayout::MultiLine,
    );
    assert!(!wkt2_2015.contains("GEOIDMODEL"), "{wkt2_2015}");
}

#[test]
fn proj_wkt1_lidar_navd88_vertical_crs_names_its_geoid_model() {
    // projinfo -o PROJJSON of a USGS Lidar COMPD_CS naming GEOID12B in its VERT_CS
    let crs = assert_reads_as_projinfo(
        "NAVD88 height - Geoid12B (m)",
        include_str!("data/wkt/wkt1_gdal/lidar_navd88_geoid12b.wkt"),
        include_str!("data/wkt/projjson/lidar_navd88_geoid12b.json"),
    );
    let Crs::Compound(compound) = &crs else {
        panic!("a COMPD_CS reads as a compound CRS");
    };
    let Crs::Vertical(vertical) = &compound.components[1] else {
        panic!("the second component is vertical");
    };
    assert_eq!(vertical.name, "NAVD88 height");
    assert_eq!(vertical.identifiers[0].code, "5703");
    assert_eq!(vertical.geoid_models[0].name, "GEOID12B");
}

#[test]
fn compound_crs_of_two_vertical_crs_is_refused() {
    let vertical = "VERTCRS[\"a\",VDATUM[\"b\"],CS[vertical,1],AXIS[\"gravity-related height (H)\",up,LENGTHUNIT[\"metre\",1]]]";
    let err = Crs::from_wkt(&format!("COMPOUNDCRS[\"x\",{vertical},{vertical}]")).unwrap_err();
    assert!(err.to_string().contains("allowed combinations"), "{err}");
}

const WGS84_GEOGCS: &str = "GEOGCS[\"WGS 84\",DATUM[\"WGS_1984\",SPHEROID[\"WGS 84\",6378137,298.257223563]],PRIMEM[\"Greenwich\",0],UNIT[\"degree\",0.0174532925199433]]";

#[test]
fn compd_cs_with_ellipsoidal_heights_writes_back_as_projinfo_writes_it() {
    // projinfo -q -o WKT1_GDAL and -o WKT1_ESRI of the COMPD_CS, saved with a shell redirect
    let wkt = format!(
        "COMPD_CS[\"WGS 84 + h\",{WGS84_GEOGCS},VERT_CS[\"ellipsoidal height\",VERT_DATUM[\"Ellipsoid\",2002],UNIT[\"metre\",1],AXIS[\"Up\",UP]]]"
    );
    let crs = parse_wkt("WGS 84 + h", &wkt);
    let Crs::Geographic(geographic) = &crs else {
        panic!("a COMPD_CS with ellipsoidal heights reads as a geographic 3D CRS");
    };
    assert_eq!(geographic.coordinate_system.axes.len(), 3);
    assert_eq!(
        written(
            "WGS 84 + h",
            &crs,
            WktDialect::Wkt1Gdal,
            WktLayout::MultiLine
        ),
        projinfo_text(include_str!(
            "data/wkt/wkt1_gdal/wgs84_ellipsoidal_height_compd_cs.wkt"
        ))
    );
    assert_eq!(
        written(
            "WGS 84 + h",
            &crs,
            WktDialect::Wkt1Esri,
            WktLayout::SingleLine
        ),
        projinfo_text(include_str!(
            "data/wkt/wkt1_esri/wgs84_ellipsoidal_height_compd_cs.wkt"
        ))
    );
}

#[test]
fn esri_projcs_and_vertcs_write_back_as_projinfo_writes_them() {
    // projinfo -q -o <dialect> of the WKT1 ESRI of EPSG:9895, saved with a shell redirect
    let crs = parse_wkt("9895", EPSG_9895_ESRI);
    let cases = [
        (
            WktDialect::Wkt1Gdal,
            WktLayout::MultiLine,
            include_str!("data/wkt/wkt1_gdal/epsg_9895_from_wkt1_esri.wkt"),
        ),
        (
            WktDialect::Wkt1Esri,
            WktLayout::SingleLine,
            include_str!("data/wkt/wkt1_esri/epsg_9895_reread.wkt"),
        ),
        (
            WktDialect::Wkt2_2015,
            WktLayout::MultiLine,
            include_str!("data/wkt/wkt2_2015/epsg_9895_from_wkt1_esri.wkt"),
        ),
    ];
    for (dialect, layout, expected) in cases {
        assert_eq!(
            written("9895", &crs, dialect, layout),
            projinfo_text(expected),
            "{dialect:?}"
        );
    }
}

#[test]
fn compd_cs_of_a_horizontal_crs_and_its_geographic_crs_reads_as_a_3d_crs() {
    // projinfo -q -o WKT1_GDAL of each COMPD_CS, saved with a shell redirect
    let transverse_mercator = format!(
        "PROJCS[\"TM 3.5\",{WGS84_GEOGCS},PROJECTION[\"Transverse_Mercator\"],PARAMETER[\"latitude_of_origin\",0],PARAMETER[\"central_meridian\",3.5],PARAMETER[\"scale_factor\",1],PARAMETER[\"false_easting\",500000],PARAMETER[\"false_northing\",0],UNIT[\"metre\",1]]"
    );
    let cases = [
        (
            format!("COMPD_CS[\"WGS 84 + WGS 84\",{WGS84_GEOGCS},{WGS84_GEOGCS}]"),
            include_str!("data/wkt/wkt1_gdal/wgs84_twice_compd_cs.wkt"),
        ),
        (
            format!("COMPD_CS[\"TM 3.5 + WGS 84\",{transverse_mercator},{WGS84_GEOGCS}]"),
            include_str!("data/wkt/wkt1_gdal/tm_plus_wgs84_compd_cs.wkt"),
        ),
    ];
    for (wkt, expected) in cases {
        let crs = parse_wkt(&wkt, &wkt);
        let axis_count = match &crs {
            Crs::Geographic(geographic) => geographic.coordinate_system.axes.len(),
            Crs::Projected(projected) => projected.coordinate_system.axes.len(),
            other => panic!("{wkt} reads as {other:?}"),
        };
        assert_eq!(axis_count, 3, "{wkt}");
        assert_eq!(
            written(&wkt, &crs, WktDialect::Wkt1Gdal, WktLayout::MultiLine),
            projinfo_text(expected)
        );
    }
}

#[test]
fn compd_cs_of_a_projected_crs_in_feet_takes_its_height_in_feet_or_raises() {
    // PROJ 9.9.0 projinfo -q -o WKT2_2019 of each COMPD_CS
    let nad83 = "GEOGCS[\"NAD83\",DATUM[\"North_American_Datum_1983\",SPHEROID[\"GRS 1980\",6378137,298.257222101]],PRIMEM[\"Greenwich\",0],UNIT[\"degree\",0.0174532925199433]]";
    let long_island = format!(
        "PROJCS[\"NAD83 / New York Long Island (ftUS)\",{nad83},PROJECTION[\"Lambert_Conformal_Conic_2SP\"],PARAMETER[\"latitude_of_origin\",40.1666666666667],PARAMETER[\"central_meridian\",-74],PARAMETER[\"standard_parallel_1\",41.0333333333333],PARAMETER[\"standard_parallel_2\",40.6666666666667],PARAMETER[\"false_easting\",984250],PARAMETER[\"false_northing\",0],UNIT[\"US survey foot\",0.304800609601219],AXIS[\"Easting\",EAST],AXIS[\"Northing\",NORTH]]"
    );
    let nad83_3d = "GEOGCS[\"NAD83\",DATUM[\"North_American_Datum_1983\",SPHEROID[\"GRS 1980\",6378137,298.257222101]],PRIMEM[\"Greenwich\",0],UNIT[\"degree\",0.0174532925199433],AXIS[\"Longitude\",EAST],AXIS[\"Latitude\",NORTH],AXIS[\"Ellipsoidal height\",UP]]";
    let Crs::Projected(projected) = parse_wkt(
        "Long Island + NAD83 3D",
        &format!("COMPD_CS[\"Long Island + NAD83 3D\",{long_island},{nad83_3d}]"),
    ) else {
        panic!("a projected CRS and its geographic 3D CRS read as a projected 3D CRS");
    };
    let axes: Vec<(&str, &str, &str)> = projected
        .coordinate_system
        .axes
        .iter()
        .map(|axis| {
            (
                axis.name.as_str(),
                axis.abbreviation.as_str(),
                axis.unit.name.as_str(),
            )
        })
        .collect();
    assert_eq!(
        axes,
        [
            ("Easting", "E", "US survey foot"),
            ("Northing", "N", "US survey foot"),
            ("Ellipsoidal height", "h", "US survey foot")
        ]
    );
    assert_eq!(projected.conversion.name, "unknown");

    let ellipsoidal_height_in_metres = "VERT_CS[\"ellipsoidal height\",VERT_DATUM[\"Ellipsoid\",2002],UNIT[\"metre\",1],AXIS[\"Up\",UP]]";
    let err = Crs::from_wkt(&format!(
        "COMPD_CS[\"Long Island + h\",{long_island},{ellipsoidal_height_in_metres}]"
    ))
    .unwrap_err();
    assert!(
        matches!(&err, Error::InvalidWkt(message) if message == "All axis of a CartesianCS must have the same unit"),
        "{err}"
    );
    // projinfo raises the same message for this COMPD_CS
    let nad27 = "GEOGCS[\"NAD27\",DATUM[\"North_American_Datum_1927\",SPHEROID[\"Clarke 1866\",6378206.4,294.978698213898]],PRIMEM[\"Greenwich\",0],UNIT[\"degree\",0.0174532925199433]]";
    let err = Crs::from_wkt(&format!(
        "COMPD_CS[\"WGS 84 + NAD27\",{WGS84_GEOGCS},{nad27}]"
    ))
    .unwrap_err();
    assert!(
        matches!(&err, Error::InvalidCompoundCrs(message) if message == "The 'vertical' geographic CRS is not equivalent to the geographic CRS of the horizontal part"),
        "{err}"
    );
}

#[test]
fn wkt1_vertical_datum_type_reads_and_writes_back() {
    // projinfo -q -o WKT1_GDAL of each VERT_CS, saved with a shell redirect
    let cases = [
        (
            "2001",
            "VERT_CS[\"Local height\",VERT_DATUM[\"Local Datum\",2001],UNIT[\"metre\",1],AXIS[\"Up\",UP]]",
            include_str!("data/wkt/wkt1_gdal/vert_datum_2001.wkt"),
        ),
        (
            "2002",
            "VERT_CS[\"ellipsoidal height\",VERT_DATUM[\"Ellipsoid\",2002],UNIT[\"metre\",1],AXIS[\"Up\",UP]]",
            include_str!("data/wkt/wkt1_gdal/vert_datum_2002.wkt"),
        ),
        (
            "2005",
            "VERT_CS[\"NAVD88 height\",VERT_DATUM[\"North American Vertical Datum 1988\",2005],UNIT[\"metre\",1],AXIS[\"Up\",UP]]",
            include_str!("data/wkt/wkt1_gdal/vert_datum_2005.wkt"),
        ),
    ];
    for (datum_type, wkt, expected) in cases {
        let crs = parse_wkt(datum_type, wkt);
        let Crs::Vertical(vertical) = &crs else {
            panic!("a VERT_CS reads as a vertical CRS");
        };
        assert_eq!(
            vertical.datum.as_reference_frame().wkt1_datum_type,
            datum_type
        );
        assert_eq!(
            written(datum_type, &crs, WktDialect::Wkt1Gdal, WktLayout::MultiLine),
            projinfo_text(expected),
            "{datum_type}"
        );
    }
}

#[test]
fn esri_writes_an_ellipsoidal_height_datum_as_the_geodetic_datum_of_that_name() {
    // projinfo -q -o WKT1_ESRI of each VERT_CS, saved with a shell redirect
    let cases = [
        (
            "VERT_CS[\"LUREF\",VERT_DATUM[\"Luxembourg Reference Frame\",2002],UNIT[\"metre\",1],AXIS[\"ellipsoidal height\",UP]]",
            include_str!("data/wkt/wkt1_esri/luref_ellipsoidal_height.wkt"),
        ),
        // proj.db has no geodetic datum named Ellipsoid
        (
            "VERT_CS[\"ellipsoidal height\",VERT_DATUM[\"Ellipsoid\",2002],UNIT[\"metre\",1],AXIS[\"Up\",UP]]",
            include_str!("data/wkt/wkt1_esri/vert_datum_2002.wkt"),
        ),
    ];
    for (wkt, expected) in cases {
        let crs = parse_wkt(wkt, wkt);
        assert_eq!(
            written(wkt, &crs, WktDialect::Wkt1Esri, WktLayout::SingleLine),
            projinfo_text(expected)
        );
    }
}

#[test]
fn bound_crs_of_a_vertical_crs_with_a_geoid_grid_reads_as_projinfo() {
    // projinfo -q -o WKT2_2019 of a VERT_CS whose VERT_DATUM has a PROJ4_GRIDS extension, and projinfo -q -o PROJJSON of that WKT
    let metres = assert_reads_as_projinfo(
        "NAVD88 height",
        include_str!("data/wkt/wkt2_2019/navd88_height_geoid_grid.wkt"),
        include_str!("data/wkt/projjson/navd88_height_geoid_grid.json"),
    );
    let Crs::Bound(bound) = &metres else {
        panic!("a vertical CRS with a geoid grid reads as a BoundCRS");
    };
    assert_eq!(bound.transformation.source_crs, bound.source_crs);

    let feet = assert_reads_as_projinfo(
        "NAVD88 height (ftUS)",
        include_str!("data/wkt/wkt2_2019/navd88_height_ftus_geoid_grid.wkt"),
        include_str!("data/wkt/projjson/navd88_height_ftus_geoid_grid.json"),
    );
    let Crs::Bound(bound) = &feet else {
        panic!("a vertical CRS with a geoid grid reads as a BoundCRS");
    };
    let Crs::Vertical(source) = &*bound.transformation.source_crs else {
        panic!("the geoid grid transformation starts from a vertical CRS");
    };
    assert_eq!(source.name, "NAVD88 height");
    let height = &source.coordinate_system.axes[0];
    assert_eq!(height.name, "Gravity-related height");
    assert_eq!(height.unit.name, "metre");
}

#[test]
fn vertical_crs_with_a_proj4_grids_extension_reads_as_projinfo() {
    // projinfo -q -o PROJJSON --single-line "$(cat <name>.wkt)"
    let cases = [
        (
            "geographic_in_grads_navd88_height_compd_cs",
            include_str!("data/wkt/proj4_grids/geographic_in_grads_navd88_height_compd_cs.wkt"),
            include_str!("data/wkt/proj4_grids/geographic_in_grads_navd88_height_compd_cs.json"),
        ),
        (
            "msl_depth_vert_cs",
            include_str!("data/wkt/proj4_grids/msl_depth_vert_cs.wkt"),
            include_str!("data/wkt/proj4_grids/msl_depth_vert_cs.json"),
        ),
        (
            "nad83_navd88_height_compd_cs",
            include_str!("data/wkt/proj4_grids/nad83_navd88_height_compd_cs.wkt"),
            include_str!("data/wkt/proj4_grids/nad83_navd88_height_compd_cs.json"),
        ),
        (
            "nad83_navd88_height_geogcs_and_vertcs",
            include_str!("data/wkt/proj4_grids/nad83_navd88_height_geogcs_and_vertcs.wkt"),
            include_str!("data/wkt/proj4_grids/nad83_navd88_height_geogcs_and_vertcs.json"),
        ),
        (
            "navd88_height_ftus_vert_cs",
            include_str!("data/wkt/proj4_grids/navd88_height_ftus_vert_cs.wkt"),
            include_str!("data/wkt/proj4_grids/navd88_height_ftus_vert_cs.json"),
        ),
        (
            "navd88_height_vertcrs",
            include_str!("data/wkt/proj4_grids/navd88_height_vertcrs.wkt"),
            include_str!("data/wkt/proj4_grids/navd88_height_vertcrs.json"),
        ),
        (
            "ntf_paris_navd88_height_compd_cs",
            include_str!("data/wkt/proj4_grids/ntf_paris_navd88_height_compd_cs.wkt"),
            include_str!("data/wkt/proj4_grids/ntf_paris_navd88_height_compd_cs.json"),
        ),
        (
            "rotated_pole_navd88_height_ftus_compd_cs",
            include_str!("data/wkt/proj4_grids/rotated_pole_navd88_height_ftus_compd_cs.wkt"),
            include_str!("data/wkt/proj4_grids/rotated_pole_navd88_height_ftus_compd_cs.json"),
        ),
        (
            "nad83_csrs_cgvd28_compd_cs",
            include_str!("data/vertical_operations/nad83_csrs_cgvd28_compd_cs.wkt"),
            include_str!("data/vertical_operations/nad83_csrs_cgvd28_compd_cs.json"),
        ),
        (
            "nad83_csrs_utm_14n_cgvd28_compd_cs",
            include_str!("data/vertical_operations/nad83_csrs_utm_14n_cgvd28_compd_cs.wkt"),
            include_str!("data/vertical_operations/nad83_csrs_utm_14n_cgvd28_compd_cs.json"),
        ),
    ];
    for (name, wkt, projjson) in cases {
        assert_reads_as_projinfo(name, wkt, projjson);
    }
}

#[test]
fn bound_crs_of_a_vertical_crs_by_a_geoid_grid_writes_wkt1_gdal_as_projinfo() {
    // projinfo -q -o WKT1_GDAL "$(cat <name>.wkt)"
    let cases = [
        (
            "geographic_in_grads_navd88_height_compd_cs",
            include_str!("data/wkt/proj4_grids/geographic_in_grads_navd88_height_compd_cs.wkt"),
            include_str!(
                "data/wkt/proj4_grids/geographic_in_grads_navd88_height_compd_cs.wkt1_gdal.wkt"
            ),
        ),
        (
            "msl_depth_vert_cs",
            include_str!("data/wkt/proj4_grids/msl_depth_vert_cs.wkt"),
            include_str!("data/wkt/proj4_grids/msl_depth_vert_cs.wkt1_gdal.wkt"),
        ),
        (
            "nad83_navd88_height_compd_cs",
            include_str!("data/wkt/proj4_grids/nad83_navd88_height_compd_cs.wkt"),
            include_str!("data/wkt/proj4_grids/nad83_navd88_height_compd_cs.wkt1_gdal.wkt"),
        ),
        (
            "nad83_navd88_height_geogcs_and_vertcs",
            include_str!("data/wkt/proj4_grids/nad83_navd88_height_geogcs_and_vertcs.wkt"),
            include_str!(
                "data/wkt/proj4_grids/nad83_navd88_height_geogcs_and_vertcs.wkt1_gdal.wkt"
            ),
        ),
        (
            "navd88_height_ftus_vert_cs",
            include_str!("data/wkt/proj4_grids/navd88_height_ftus_vert_cs.wkt"),
            include_str!("data/wkt/proj4_grids/navd88_height_ftus_vert_cs.wkt1_gdal.wkt"),
        ),
        (
            "navd88_height_vertcrs",
            include_str!("data/wkt/proj4_grids/navd88_height_vertcrs.wkt"),
            include_str!("data/wkt/proj4_grids/navd88_height_vertcrs.wkt1_gdal.wkt"),
        ),
        (
            "ntf_paris_navd88_height_compd_cs",
            include_str!("data/wkt/proj4_grids/ntf_paris_navd88_height_compd_cs.wkt"),
            include_str!("data/wkt/proj4_grids/ntf_paris_navd88_height_compd_cs.wkt1_gdal.wkt"),
        ),
    ];
    for (name, wkt, expected) in cases {
        let crs = parse_wkt(name, wkt);
        assert_eq!(
            written(name, &crs, WktDialect::Wkt1Gdal, WktLayout::MultiLine),
            projinfo_text(expected)
        );
    }
}

#[test]
fn bound_crs_by_a_geoid_grid_from_projjson_and_geoidgrids_writes_wkt1_gdal_as_projinfo() {
    // projinfo -q -o WKT1_GDAL of each, the last with EPSG's Geographic3D to GravityRelatedHeight method in its transformation
    let cases = [
        (
            Crs::from_projjson(include_str!(
                "data/wkt/proj4_grids/nad83_navd88_height_compd_cs.json"
            )),
            include_str!(
                "data/wkt/proj4_grids/nad83_navd88_height_compd_cs_from_projjson.wkt1_gdal.wkt"
            ),
        ),
        (
            Crs::from_proj_string(
                "+proj=longlat +ellps=GRS80 +geoidgrids=g.tif +geoid_crs=horizontal_crs +type=crs",
            ),
            include_str!("data/wkt/proj4_grids/grs80_geoidgrids.wkt1_gdal.wkt"),
        ),
        (
            Crs::from_projjson(include_str!(
                "data/identify/egm2008_height_bound_crs_explicit_source.json"
            )),
            include_str!(
                "data/wkt/proj4_grids/egm2008_height_bound_crs_explicit_source.wkt1_gdal.wkt"
            ),
        ),
    ];
    for (crs, expected) in cases {
        let written = crs
            .unwrap()
            .to_wkt(WktDialect::Wkt1Gdal, WktLayout::MultiLine)
            .unwrap();
        assert_eq!(written, projinfo_text(expected));
    }
}

#[test]
fn bound_crs_of_a_vertical_crs_by_a_geoid_grid_writes_wkt1_esri_without_the_grid_as_projinfo() {
    // projinfo -q -o WKT1_ESRI "$(cat <name>.wkt)"
    let cases = [
        (
            "navd88_height_ftus_vert_cs",
            include_str!("data/wkt/proj4_grids/navd88_height_ftus_vert_cs.wkt"),
            include_str!("data/wkt/proj4_grids/navd88_height_ftus_vert_cs.wkt1_esri.wkt"),
        ),
        (
            "ntf_paris_navd88_height_compd_cs",
            include_str!("data/wkt/proj4_grids/ntf_paris_navd88_height_compd_cs.wkt"),
            include_str!("data/wkt/proj4_grids/ntf_paris_navd88_height_compd_cs.wkt1_esri.wkt"),
        ),
    ];
    for (name, wkt, expected) in cases {
        let crs = parse_wkt(name, wkt);
        assert_eq!(
            written(name, &crs, WktDialect::Wkt1Esri, WktLayout::SingleLine),
            projinfo_text(expected)
        );
    }
}

#[test]
fn bound_crs_of_a_vertical_crs_by_a_geoid_grid_is_refused_in_wkt1_where_projinfo_refuses_it() {
    // projinfo -q -o <dialect> "$(cat <name>.wkt)" prints each message
    let cases = [
        (
            include_str!("data/wkt/proj4_grids/nad83_navd88_height_compd_cs.wkt"),
            WktDialect::Wkt1Esri,
            "Cannot export BoundCRS with non-WGS 84 hub CRS in WKT1",
        ),
        (
            include_str!("data/wkt/proj4_grids/rotated_pole_navd88_height_ftus_compd_cs.wkt"),
            WktDialect::Wkt1Gdal,
            "DerivedGeographicCRS can only be exported to WKT2",
        ),
    ];
    for (wkt, dialect, expected) in cases {
        let refused = parse_wkt(expected, wkt).to_wkt(dialect, WktLayout::SingleLine);
        assert!(
            matches!(&refused, Err(Error::UnsupportedWkt(message)) if message == expected),
            "{refused:?}"
        );
    }
}

#[test]
fn proj4_grids_extension_of_old_gdal_or_of_a_base_vertical_crs_is_ignored_as_projinfo_does() {
    // projinfo -q -o PROJJSON gives each WKT the CRS it gives the same WKT without its EXTENSION
    let cases = [
        (
            r#"VERT_CS["NAVD88 height",VERT_DATUM["North American Vertical Datum 1988",2005{extension}],UNIT["metre",1],AXIS["Up",UP]]"#,
            "g2003conus.gtx,g2003alaska.gtx,g2003h01.gtx,g2003p01.gtx",
        ),
        (
            r#"VERT_CS["NAVD88 height",VERT_DATUM["North American Vertical Datum 1988",2005{extension}],UNIT["metre",1],AXIS["Up",UP]]"#,
            "g2012a_conus.gtx,g2012a_alaska.gtx,g2012a_guam.gtx,g2012a_hawaii.gtx,g2012a_puertorico.gtx,g2012a_samoa.gtx",
        ),
        (
            r#"VERTCRS["x",BASEVERTCRS["NAVD88 height",VDATUM["North American Vertical Datum 1988"{extension}]],DERIVINGCONVERSION["x",METHOD["PROJ unimplemented"],PARAMETER["foo",1.0,UNIT["metre",1]]],CS[vertical,1],AXIS["up",up,LENGTHUNIT["metre",1]]]"#,
            "g.gtx",
        ),
    ];
    for (wkt, grids) in cases {
        let extension = format!(r#",EXTENSION["PROJ4_GRIDS","{grids}"]"#);
        assert_eq!(
            parse_wkt(grids, &wkt.replace("{extension}", &extension)),
            parse_wkt(grids, &wkt.replace("{extension}", ""))
        );
    }
}

#[test]
fn ensemble_members_keep_their_usage_in_both_kinds_of_ensemble() {
    // projinfo reads both, the geodetic one included
    let member = "MEMBER[\"a\",USAGE[SCOPE[\"s\"],AREA[\"r\"],BBOX[0,0,1,1]]],MEMBER[\"b\"]";
    let vertical = parse_wkt(
        "vertical ensemble",
        &format!(
            "VERTCRS[\"x\",ENSEMBLE[\"e\",{member},ENSEMBLEACCURACY[1]],CS[vertical,1],AXIS[\"up\",up,LENGTHUNIT[\"metre\",1]]]"
        ),
    );
    let Crs::Vertical(vertical) = &vertical else {
        panic!("a VERTCRS reads as a vertical CRS");
    };
    let VerticalDatum::Ensemble(vertical_ensemble) = &vertical.datum else {
        panic!("the VERTCRS has an ensemble");
    };
    let geographic = parse_wkt(
        "geodetic ensemble",
        &format!(
            "GEOGCRS[\"x\",ENSEMBLE[\"e\",{member},ELLIPSOID[\"WGS 84\",6378137,298.257223563,LENGTHUNIT[\"metre\",1]],ENSEMBLEACCURACY[2]],PRIMEM[\"Greenwich\",0,ANGLEUNIT[\"degree\",0.0174532925199433]],CS[ellipsoidal,2],AXIS[\"latitude\",north,ORDER[1],ANGLEUNIT[\"degree\",0.0174532925199433]],AXIS[\"longitude\",east,ORDER[2],ANGLEUNIT[\"degree\",0.0174532925199433]]]"
        ),
    );
    let Crs::Geographic(geographic) = &geographic else {
        panic!("a GEOGCRS reads as a geographic CRS");
    };
    let GeodeticDatum::Ensemble(geodetic_ensemble) = &geographic.datum else {
        panic!("the GEOGCRS has an ensemble");
    };
    let scopes = [
        &vertical_ensemble.members[0].domains,
        &geodetic_ensemble.members[0].domains,
    ]
    .map(|domains| domains[0].scope.as_deref());
    assert_eq!(scopes, [Some("s"), Some("s")]);
    assert_eq!(vertical_ensemble.members[1].name, "b");
    assert_eq!(geodetic_ensemble.members[1].name, "b");
}

#[test]
fn registry_crs_writes_the_area_projinfo_writes() {
    // projinfo EPSG:27391 -o WKT2_2019 -q, whose AREA doubles the quote in the description
    let crs = create_coordinate_reference_system(27391).expect("EPSG:27391");
    let wkt = written("27391", &crs, WktDialect::Wkt2_2019, WktLayout::MultiLine);
    let area = "AREA[\"Norway - west of 3°30'W of Oslo (7°13'22.5\"\"E of Greenwich).\"]";
    assert!(wkt.contains(area), "{wkt}");
}

#[test]
fn wkt1_with_axes_writes_what_gdal_writes() {
    let cases = [
        (
            4326,
            include_str!("data/wkt/wkt1_gdal_with_axes/epsg_4326.wkt"),
        ),
        (
            3006,
            include_str!("data/wkt/wkt1_gdal_with_axes/epsg_3006.wkt"),
        ),
        (
            3031,
            include_str!("data/wkt/wkt1_gdal_with_axes/epsg_3031.wkt"),
        ),
        (
            4807,
            include_str!("data/wkt/wkt1_gdal_with_axes/epsg_4807.wkt"),
        ),
    ];
    for (code, expected) in cases {
        let crs = create_coordinate_reference_system(code).expect("registry crs");
        let wkt = crs
            .to_wkt_with_axes(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
            .unwrap_or_else(|error| panic!("EPSG:{code}: {error}"));
        assert_eq!(wkt, expected, "EPSG:{code}");
    }
}

// projinfo -o WKT2:2019 -q and -o PROJJSON -q on ENGCRS["EPSG example I=J+90 local bin grid",EDATUM["Bin grid origin"],CS[ordinal,2],AXIS["bin grid I (I)",columnPositive,ORDER[1]],AXIS["bin grid J (J)",rowPositive,ORDER[2]]], WKT2:2015 prints the same text
const ORDINAL_BIN_GRID_WKT2: &str = include_str!("data/wkt/wkt2_2019/ordinal_bin_grid.wkt");
const ORDINAL_BIN_GRID_PROJJSON: &str = include_str!("data/wkt/projjson/ordinal_bin_grid.json");

#[test]
fn ordinal_coordinate_system_reads_and_writes_as_projinfo_does() {
    let name = "ordinal bin grid";
    let from_wkt = parse_wkt(name, ORDINAL_BIN_GRID_WKT2);
    let from_projjson = Crs::from_projjson(ORDINAL_BIN_GRID_PROJJSON).unwrap();
    assert!(from_wkt.is_equivalent_to(&from_projjson, Criterion::Strict));
    let Crs::Engineering(engineering) = &from_wkt else {
        panic!("{name} is an engineering CRS");
    };
    assert_eq!(engineering.coordinate_system.wkt2_type(), "ordinal");
    let directions: Vec<AxisDirection> = engineering
        .coordinate_system
        .axes()
        .iter()
        .map(|axis| axis.direction)
        .collect();
    assert_eq!(
        directions,
        [AxisDirection::ColumnPositive, AxisDirection::RowPositive]
    );
    for dialect in [WktDialect::Wkt2_2019, WktDialect::Wkt2_2015] {
        for crs in [&from_wkt, &from_projjson] {
            assert_eq!(
                written(name, crs, dialect, WktLayout::MultiLine),
                projinfo_text(ORDINAL_BIN_GRID_WKT2),
                "{dialect:?}"
            );
        }
    }
    assert_eq!(
        from_wkt.to_projjson(),
        projinfo_text(ORDINAL_BIN_GRID_PROJJSON)
    );
}

#[test]
fn wkt1_proj4_extensions_read_as_projinfo_reads_them() {
    // proj990.sh projinfo -o WKT1_GDAL on +proj=longlat +lon_wrap, +proj=geocent +lon_0, tmerc and utm +approx and lsat, then projinfo -o WKT2_2019 --single-line on each WKT1
    let expected = [
        (
            r#"GEOGCS["unknown",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563,AUTHORITY["EPSG","7030"]],AUTHORITY["EPSG","6326"]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]],EXTENSION["PROJ4","+proj=longlat +datum=WGS84 +lon_wrap=180"]]"#,
            r#"GEOGCRS["unknown",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ID["EPSG",6326]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]],CS[ellipsoidal,2],AXIS["longitude",east,ORDER[1],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],AXIS["latitude",north,ORDER[2],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],REMARK["PROJ CRS string: +proj=longlat +datum=WGS84 +lon_wrap=180"]]"#,
        ),
        (
            r#"GEOCCS["unknown",DATUM["Unknown based on GRS 1980 ellipsoid",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AXIS["Geocentric X",OTHER],AXIS["Geocentric Y",OTHER],AXIS["Geocentric Z",NORTH],EXTENSION["PROJ4","+proj=geocent +ellps=GRS80 +lon_0=5"]]"#,
            r#"GEODCRS["unknown",DATUM["Unknown based on GRS 1980 ellipsoid",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1],ID["EPSG",7019]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]],CS[Cartesian,3],AXIS["(X)",geocentricX,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(Y)",geocentricY,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(Z)",geocentricZ,ORDER[3],LENGTHUNIT["metre",1,ID["EPSG",9001]]],REMARK["PROJ CRS string: +proj=geocent +ellps=GRS80 +lon_0=5"]]"#,
        ),
        (
            r#"PROJCS["unknown",GEOGCS["unknown",DATUM["Unknown based on GRS 1980 ellipsoid",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]]],PROJECTION["Transverse_Mercator"],PARAMETER["latitude_of_origin",0],PARAMETER["central_meridian",9],PARAMETER["scale_factor",1],PARAMETER["false_easting",0],PARAMETER["false_northing",0],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AXIS["Easting",EAST],AXIS["Northing",NORTH],EXTENSION["PROJ4","+proj=tmerc +approx +lat_0=0 +lon_0=9 +k=1 +x_0=0 +y_0=0 +ellps=GRS80 +units=m +no_defs"]]"#,
            r#"PROJCRS["unknown",BASEGEOGCRS["unknown",DATUM["Unknown based on GRS 1980 ellipsoid",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1],ID["EPSG",7019]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]]],CONVERSION["unknown",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",9,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",1,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",0,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]],REMARK["PROJ CRS string: +proj=tmerc +approx +lat_0=0 +lon_0=9 +k=1 +x_0=0 +y_0=0 +ellps=GRS80 +units=m +no_defs"]]"#,
        ),
        (
            r#"PROJCS["unknown",GEOGCS["unknown",DATUM["Unknown based on GRS 1980 ellipsoid",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]]],PROJECTION["Transverse_Mercator"],PARAMETER["latitude_of_origin",0],PARAMETER["central_meridian",9],PARAMETER["scale_factor",0.9996],PARAMETER["false_easting",500000],PARAMETER["false_northing",0],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AXIS["Easting",EAST],AXIS["Northing",NORTH],EXTENSION["PROJ4","+proj=utm +zone=32 +approx +ellps=GRS80"]]"#,
            r#"PROJCRS["unknown",BASEGEOGCRS["unknown",DATUM["Unknown based on GRS 1980 ellipsoid",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1],ID["EPSG",7019]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]]],CONVERSION["UTM zone 32N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",9,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]],ID["EPSG",16032]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]],REMARK["PROJ CRS string: +proj=utm +zone=32 +approx +ellps=GRS80"]]"#,
        ),
        (
            r#"PROJCS["unknown",GEOGCS["unknown",DATUM["Unknown based on GRS 1980 ellipsoid",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]]],PROJECTION["custom_proj4"],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AXIS["Easting",EAST],AXIS["Northing",NORTH],EXTENSION["PROJ4","+proj=lsat +lsat=5 +path=10 +ellps=GRS80"]]"#,
            r#"PROJCRS["unknown",BASEGEOGCRS["unknown",DATUM["Unknown based on GRS 1980 ellipsoid",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1],ID["EPSG",7019]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]]],CONVERSION["unknown",METHOD["PROJ lsat"],PARAMETER["lsat",5,SCALEUNIT["unity",1,ID["EPSG",9201]]],PARAMETER["path",10,SCALEUNIT["unity",1,ID["EPSG",9201]]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]],REMARK["PROJ CRS string: +proj=lsat +lsat=5 +path=10 +ellps=GRS80"]]"#,
        ),
    ];
    for (wkt1, wkt2) in expected {
        let crs = Crs::from_wkt(wkt1).unwrap_or_else(|error| panic!("{wkt1}: {error}"));
        assert_eq!(
            crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
                .unwrap(),
            wkt2
        );
    }
}

#[test]
fn operations_from_wkt1_with_a_proj4_extension_run_it() {
    // echo "12 47" | proj990.sh cs2cs -d 6 EPSG:4258 "proj=tmerc approx lon_0=9 ellps=GRS80 type=crs" prints 4445792.388695 1672307.202519
    let wkt1 = r#"PROJCS["unknown",GEOGCS["unknown",DATUM["Unknown based on GRS 1980 ellipsoid",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]]],PROJECTION["Transverse_Mercator"],PARAMETER["latitude_of_origin",0],PARAMETER["central_meridian",9],PARAMETER["scale_factor",1],PARAMETER["false_easting",0],PARAMETER["false_northing",0],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AXIS["Easting",EAST],AXIS["Northing",NORTH],EXTENSION["PROJ4","+proj=tmerc +approx +lat_0=0 +lon_0=9 +k=1 +x_0=0 +y_0=0 +ellps=GRS80 +units=m +no_defs"]]"#;
    let point = Transform::new("EPSG:4258", wkt1)
        .and_then(|transform| transform.convert(Coord3d::new(47.0, 12.0, 0.0)))
        .unwrap();
    assert!((point.x - 4445792.388695).abs() < 1e-6, "{point:?}");
    assert!((point.y - 1672307.202519).abs() < 1e-6, "{point:?}");
}

#[test]
fn ob_tran_on_longlat_reads_as_the_derived_geographic_crs_projinfo_builds() {
    let expected = include_str!("data/wkt/projjson/ob_tran_longlat.json").trim_end_matches('\n');
    // projinfo 9.9.0 "+proj=ob_tran +o_proj=longlat +o_lon_p=-25 +o_lat_p=52 +lon_0=150 +ellps=WGS84 +type=crs" -o PROJJSON -q
    let from_proj_string = Crs::from_user_input(
        "+proj=ob_tran +o_proj=longlat +o_lon_p=-25 +o_lat_p=52 +lon_0=150 +ellps=WGS84 +type=crs",
    )
    .unwrap();
    assert_eq!(from_proj_string.to_projjson(), expected);
    // projinfo 9.9.0 @ob_tran_longlat_extension.wkt -o PROJJSON -q, the same CRS from a PROJCS with that EXTENSION
    let from_wkt1 = Crs::from_wkt(include_str!(
        "data/wkt/wkt1_gdal/ob_tran_longlat_extension.wkt"
    ))
    .unwrap();
    assert_eq!(from_wkt1.to_projjson(), expected);
    // echo 10 20 | cs2cs 9.9.0 -f %.9f "$(cat ob_tran_longlat_extension.wkt)" EPSG:4326
    let point = Transform::new(
        include_str!("data/wkt/wkt1_gdal/ob_tran_longlat_extension.wkt"),
        "EPSG:4326",
    )
    .and_then(|transform| transform.convert(Coord3d::new(10.0, 20.0, 0.0)))
    .unwrap();
    assert!((point.y - 48.023_710_702).abs() < 1e-8, "{point:?}");
    assert!((point.x - -156.305_474_914).abs() < 1e-8, "{point:?}");
}

#[test]
fn projcs_whose_ob_tran_extension_does_not_parse_reads_as_the_projected_crs_as_projinfo() {
    // ob_tran_longlat_extension.wkt with +towgs84=1,2, which proj refuses, in place of +ellps=WGS84
    let crs = Crs::from_wkt(include_str!(
        "data/wkt/wkt1_gdal/ob_tran_longlat_extension_unparsed.wkt"
    ))
    .unwrap();
    // projinfo 9.9.0 @ob_tran_longlat_extension_unparsed.wkt -o WKT2_2019 -q
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::MultiLine)
            .unwrap(),
        projinfo_text(include_str!(
            "data/wkt/wkt1_gdal/ob_tran_longlat_extension_unparsed_projinfo.wkt"
        ))
    );
}

#[test]
fn derived_vertical_crs_writes_its_interpolation_crs_back_as_the_epsg_code_for_horizontal_crs() {
    let wkt = include_str!("data/wkt/wkt2_2019/derived_vertical_crs_offset_and_slope.wkt");
    let crs = Crs::from_wkt(wkt).unwrap();
    let Crs::DerivedVertical(derived) = &crs else {
        panic!("{crs:?}");
    };
    assert_eq!(
        derived
            .deriving_conversion
            .interpolation_crs
            .as_ref()
            .map(|interpolation| interpolation.name()),
        Some("CH1903+")
    );
    // projinfo 9.9.0 @derived_vertical_crs_offset_and_slope.wkt -o WKT2_2019 -q, which is the file
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::MultiLine)
            .unwrap(),
        wkt.trim_end_matches('\n')
    );
}
