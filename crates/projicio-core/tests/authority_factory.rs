use projicio_core::iso19111::authority_factory::{
    OperationOrConversion, create_coordinate_operation, create_coordinate_operation_from_urn,
    create_coordinate_reference_system, create_coordinate_reference_system_from_urn,
    create_coordinate_reference_system_of, create_coordinate_system, create_datum_ensemble,
    create_ellipsoid, create_engineering_datum, create_geodetic_datum, create_prime_meridian,
    create_unit_of_measure, create_vertical_datum, create_vertical_datum_ensemble,
};
use projicio_core::iso19111::common::UnitType;
use projicio_core::iso19111::coordinate_system::{AxisDirection, CoordinateSystem};
use projicio_core::iso19111::datum::{EllipsoidShape, GeodeticDatum, VerticalDatum};
use projicio_core::iso19111::operation::ParameterValue;
use projicio_core::iso19111::{CoordinateOperation, Crs, WktDialect, WktLayout};
use projicio_core::operation_factory::{ProjPipeline, proj_string_text};
use projicio_core::registry::{self, CrsCode, OperationCode};
use projicio_core::{Error, ProjErrorCode};

// projinfo -q -o PROJJSON EPSG:<code>, with the code in the file name
const CRS_FIXTURES: [(u32, &str); 23] = [
    (4326, include_str!("data/projjson/epsg_4326.json")),
    (4269, include_str!("data/projjson/epsg_4269.json")),
    (4807, include_str!("data/projjson/epsg_4807.json")),
    (4979, include_str!("data/projjson/epsg_4979.json")),
    (4978, include_str!("data/projjson/epsg_4978.json")),
    (32632, include_str!("data/projjson/epsg_32632.json")),
    (2154, include_str!("data/projjson/epsg_2154.json")),
    (6318, include_str!("data/projjson/epsg_6318.json")),
    (5703, include_str!("data/projjson/epsg_5703.json")),
    (5773, include_str!("data/projjson/epsg_5773.json")),
    (3855, include_str!("data/projjson/epsg_3855.json")),
    (6360, include_str!("data/projjson/epsg_6360.json")),
    (5831, include_str!("data/projjson/epsg_5831.json")),
    (9451, include_str!("data/projjson/epsg_9451.json")),
    (5613, include_str!("data/projjson/epsg_5613.json")),
    (9245, include_str!("data/projjson/epsg_9245.json")),
    (5498, include_str!("data/projjson/epsg_5498.json")),
    (7405, include_str!("data/projjson/epsg_7405.json")),
    (9518, include_str!("data/projjson/epsg_9518.json")),
    (5800, include_str!("data/projjson/epsg_5800.json")),
    // proj.db flags these two deprecated, which projinfo's PROJJSON does not show
    (4140, include_str!("data/projjson/epsg_4140.json")),
    (3349, include_str!("data/projjson/epsg_3349.json")),
    // proj.db records the extent of this one with no bounding box
    (4296, include_str!("data/projjson/epsg_4296.json")),
];

// projinfo -q -k operation -o PROJJSON <authority>:<code>, with the code in the file name
const OPERATION_FIXTURES: [(OperationCode<'static>, &str); 13] = [
    (
        OperationCode::Epsg(1188),
        include_str!("data/projjson/operation_epsg_1188.json"),
    ),
    (
        OperationCode::Epsg(1149),
        include_str!("data/projjson/operation_epsg_1149.json"),
    ),
    (
        OperationCode::Epsg(8366),
        include_str!("data/projjson/operation_epsg_8366.json"),
    ),
    (
        OperationCode::Epsg(1313),
        include_str!("data/projjson/operation_epsg_1313.json"),
    ),
    (
        OperationCode::Epsg(10778),
        include_str!("data/projjson/operation_epsg_10778.json"),
    ),
    (
        OperationCode::Epsg(4837),
        include_str!("data/projjson/operation_epsg_4837.json"),
    ),
    (
        OperationCode::Epsg(8443),
        include_str!("data/projjson/operation_epsg_8443.json"),
    ),
    (
        OperationCode::Epsg(9091),
        include_str!("data/projjson/operation_epsg_9091.json"),
    ),
    (
        OperationCode::Epsg(9890),
        include_str!("data/projjson/operation_epsg_9890.json"),
    ),
    (
        OperationCode::Epsg(7811),
        include_str!("data/projjson/operation_epsg_7811.json"),
    ),
    (
        OperationCode::Proj("KKJ_TO_EUREF_FIN"),
        include_str!("data/projjson/operation_proj_kkj_to_euref_fin.json"),
    ),
    (
        OperationCode::Proj("WGS84_TO_WGS84_G1762"),
        include_str!("data/projjson/operation_proj_wgs84_to_wgs84_g1762.json"),
    ),
    (
        OperationCode::Proj("S_JTSK_GEOG_TO_S_JTSK05_GEOG"),
        include_str!("data/projjson/operation_proj_s_jtsk_geog_to_s_jtsk05_geog.json"),
    ),
];

// projinfo -q -o PROJJSON NKG:<code>, with the code in the file name
const NKG_CRS_FIXTURES: [(&str, &str); 2] = [
    ("ETRF00", include_str!("data/projjson/nkg_etrf00.json")),
    ("ETRF14", include_str!("data/projjson/nkg_etrf14.json")),
];

// projinfo -q -k operation -o PROJJSON NKG:<code>, with the code in the file name
const NKG_OPERATION_FIXTURES: [(OperationCode<'static>, &str); 5] = [
    (
        OperationCode::Nkg("P1_2008_DK"),
        include_str!("data/projjson/operation_nkg_p1_2008_dk.json"),
    ),
    (
        OperationCode::Nkg("NKG_ETRF14_ETRF93_2000"),
        include_str!("data/projjson/operation_nkg_nkg_etrf14_etrf93_2000.json"),
    ),
    (
        OperationCode::Nkg("ITRF2014_TO_NO"),
        include_str!("data/projjson/operation_nkg_itrf2014_to_no.json"),
    ),
    (
        OperationCode::Nkg("ITRF2000_TO_NKG_ETRF00"),
        include_str!("data/projjson/operation_nkg_itrf2000_to_nkg_etrf00.json"),
    ),
    (
        OperationCode::Nkg("ETRF14_TO_NO"),
        include_str!("data/projjson/operation_nkg_etrf14_to_no.json"),
    ),
];

// projinfo -q -k operation -o PROJJSON <authority>:<code> for operations whose source or target CRS is not geodetic
const NON_GEODETIC_OPERATION_FIXTURES: [(OperationCode<'static>, &str); 18] = [
    (
        OperationCode::Epsg(10084),
        include_str!("data/projjson/operation_epsg_10084.json"),
    ),
    (
        OperationCode::Epsg(9229),
        include_str!("data/projjson/operation_epsg_9229.json"),
    ),
    (
        OperationCode::Epsg(9312),
        include_str!("data/projjson/operation_epsg_9312.json"),
    ),
    (
        OperationCode::Epsg(10518),
        include_str!("data/projjson/operation_epsg_10518.json"),
    ),
    (
        OperationCode::Epsg(12217),
        include_str!("data/projjson/operation_epsg_12217.json"),
    ),
    (
        OperationCode::Epsg(7980),
        include_str!("data/projjson/operation_epsg_7980.json"),
    ),
    (
        OperationCode::Epsg(15596),
        include_str!("data/projjson/operation_epsg_15596.json"),
    ),
    (
        OperationCode::Epsg(4651),
        include_str!("data/projjson/operation_epsg_4651.json"),
    ),
    (
        OperationCode::Epsg(10905),
        include_str!("data/projjson/operation_epsg_10905.json"),
    ),
    (
        OperationCode::Epsg(7973),
        include_str!("data/projjson/operation_epsg_7973.json"),
    ),
    (
        OperationCode::Epsg(7987),
        include_str!("data/projjson/operation_epsg_7987.json"),
    ),
    (
        OperationCode::Epsg(11523),
        include_str!("data/projjson/operation_epsg_11523.json"),
    ),
    (
        OperationCode::Epsg(12091),
        include_str!("data/projjson/operation_epsg_12091.json"),
    ),
    (
        OperationCode::Proj("WGS_84_G1762_TO_EGM2008"),
        include_str!("data/projjson/operation_proj_wgs_84_g1762_to_egm2008.json"),
    ),
    (
        OperationCode::Proj("BI_HEIGHT_TO_ODN_HEIGHT"),
        include_str!("data/projjson/operation_proj_bi_height_to_odn_height.json"),
    ),
    (
        OperationCode::Proj("S_JTSK_TO_S_JTSK05"),
        include_str!("data/projjson/operation_proj_s_jtsk_to_s_jtsk05.json"),
    ),
    (
        OperationCode::Proj("ETRS89_3D_TO_S_JTSK_E_N_BALTIC_HEIGHT"),
        include_str!("data/projjson/operation_proj_etrs89_3d_to_s_jtsk_e_n_baltic_height.json"),
    ),
    (
        OperationCode::Proj("ETRS89_TO_S_JTSK_E_N"),
        include_str!("data/projjson/operation_proj_etrs89_to_s_jtsk_e_n.json"),
    ),
];

// the registry leaves out proj.db's scope text, and keeps remarks for coordinate operations only
const STORED_REMARKS_TYPES: [&str; 3] = [
    "\"Transformation\"",
    "\"ConcatenatedOperation\"",
    "\"PointMotionOperation\"",
];

fn without_unstored_text(projjson: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    // the "type" of each enclosing object, innermost last
    let mut object_types: Vec<Option<&str>> = Vec::new();
    for line in projjson.trim_end_matches('\n').lines() {
        let member = line.trim_start();
        if member.starts_with('}') {
            object_types.pop();
        }
        if let (Some(object_type), Some(value)) =
            (object_types.last_mut(), member.strip_prefix("\"type\": "))
        {
            *object_type = Some(value.trim_end_matches(','));
        }
        let remarks_stored = object_types
            .last()
            .copied()
            .flatten()
            .is_some_and(|object_type| STORED_REMARKS_TYPES.contains(&object_type));
        let unstored = member.starts_with("\"scope\": ")
            || (member.starts_with("\"remarks\": ") && !remarks_stored);
        if member.ends_with('{') {
            object_types.push(None);
        }
        if !unstored {
            lines.push(line.to_string());
            continue;
        }
        // a dropped last member leaves a trailing comma on the line before it
        let previous_needs_no_comma = !line.ends_with(',');
        if let Some(previous) = lines.last_mut() {
            if previous_needs_no_comma && previous.ends_with(',') {
                previous.pop();
            }
        }
    }
    lines.join("\n")
}

#[test]
fn unstored_text_is_dropped_with_its_comma() {
    let projjson = "{\n  \"type\": \"GeographicCRS\",\n  \"scope\": \"S\",\n  \"id\": 1,\n  \"remarks\": \"R\"\n}\n";
    assert_eq!(
        without_unstored_text(projjson),
        "{\n  \"type\": \"GeographicCRS\",\n  \"id\": 1\n}"
    );
}

#[test]
fn operation_remarks_are_kept_and_nested_crs_remarks_dropped() {
    let projjson = "{\n  \"type\": \"Transformation\",\n  \"source_crs\": {\n    \"type\": \"GeographicCRS\",\n    \"remarks\": \"C\"\n  },\n  \"remarks\": \"O\"\n}\n";
    assert_eq!(
        without_unstored_text(projjson),
        "{\n  \"type\": \"Transformation\",\n  \"source_crs\": {\n    \"type\": \"GeographicCRS\"\n  },\n  \"remarks\": \"O\"\n}"
    );
}

#[test]
fn factory_crs_write_the_projjson_projinfo_writes() {
    for (code, projjson) in CRS_FIXTURES {
        let crs = create_coordinate_reference_system(code)
            .unwrap_or_else(|error| panic!("EPSG:{code}: {error}"));
        assert_eq!(
            without_unstored_text(&crs.to_projjson()),
            without_unstored_text(projjson),
            "EPSG:{code}"
        );
    }
}

#[test]
fn factory_nkg_crs_write_the_projjson_projinfo_writes_remarks_included() {
    let remarks = |projjson: &str| {
        serde_json::from_str::<serde_json::Value>(projjson).unwrap()["remarks"].clone()
    };
    for (code, projjson) in NKG_CRS_FIXTURES {
        let written = create_coordinate_reference_system_of(CrsCode::Nkg(code))
            .unwrap_or_else(|error| panic!("NKG:{code}: {error}"))
            .to_projjson();
        assert_eq!(
            without_unstored_text(&written),
            without_unstored_text(projjson),
            "NKG:{code}"
        );
        // the registry keeps the remarks of NKG CRSs, which without_unstored_text drops for every CRS
        assert!(remarks(projjson).is_string());
        assert_eq!(remarks(&written), remarks(projjson), "NKG:{code}");
    }
    assert_eq!(
        create_coordinate_reference_system_of(CrsCode::Nkg("NO_SUCH_CRS"))
            .unwrap_err()
            .to_string(),
        "CRS NKG:NO_SUCH_CRS is not in the registry"
    );
}

#[test]
fn factory_nkg_operations_write_the_projjson_projinfo_writes() {
    for (code, projjson) in NKG_OPERATION_FIXTURES {
        assert_factory_writes_projinfo_projjson(code, projjson);
    }
}

#[test]
fn factory_datums_write_the_projjson_projinfo_writes() {
    // projinfo -q -k datum -o PROJJSON EPSG:<code>, 6296 with an area proj.db gives no bounding box
    let cases = [
        (
            "EPSG:6296",
            create_geodetic_datum(6296).map(|datum| datum.to_projjson()),
            include_str!("data/projjson/datum_epsg_6296.json"),
        ),
        (
            "EPSG:5103",
            create_vertical_datum(5103).map(|datum| datum.to_projjson()),
            include_str!("data/projjson/datum_epsg_5103.json"),
        ),
        (
            "EPSG:9300",
            create_engineering_datum(9300).map(|datum| datum.to_projjson()),
            include_str!("data/projjson/datum_epsg_9300.json"),
        ),
    ];
    for (name, written, projjson) in cases {
        let written = written.unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            without_unstored_text(&written),
            without_unstored_text(projjson),
            "{name}"
        );
    }
}

fn assert_factory_writes_projinfo_projjson(code: OperationCode<'_>, projjson: &str) {
    let operation =
        create_coordinate_operation(code).unwrap_or_else(|error| panic!("{code}: {error}"));
    assert_eq!(
        without_unstored_text(&operation.to_projjson().unwrap()),
        without_unstored_text(projjson),
        "{code}"
    );
}

#[test]
fn factory_operations_write_the_projjson_projinfo_writes() {
    for (code, projjson) in OPERATION_FIXTURES {
        assert_factory_writes_projinfo_projjson(code, projjson);
    }
}

#[test]
fn proj_axis_order_reversals_filed_as_transformations_write_what_projinfo_writes() {
    for (code, projjson) in [
        (
            "CRS84_TO_EPSG_4326",
            include_str!("data/projjson/operation_proj_crs84_to_epsg_4326.json"),
        ),
        (
            "CRS83_TO_EPSG_4269",
            include_str!("data/projjson/operation_proj_crs83_to_epsg_4269.json"),
        ),
        (
            "CRS27_TO_EPSG_4267",
            include_str!("data/projjson/operation_proj_crs27_to_epsg_4267.json"),
        ),
    ] {
        // projinfo -q -k operation -o PROJJSON PROJ:<code>, with the code in the file name
        assert_factory_writes_projinfo_projjson(OperationCode::Proj(code), projjson);
        let operation = create_coordinate_operation(OperationCode::Proj(code)).unwrap();
        // projinfo -q -k operation -o PROJ PROJ:<code> prints +proj=axisswap +order=2,1
        assert_eq!(
            proj_string_text(&operation).unwrap(),
            "+proj=axisswap +order=2,1"
        );
    }
}

#[test]
fn factory_operations_between_non_geodetic_crs_write_the_projjson_projinfo_writes() {
    for (code, projjson) in NON_GEODETIC_OPERATION_FIXTURES {
        assert_factory_writes_projinfo_projjson(code, projjson);
    }
}

#[test]
fn factory_builds_every_operation_touching_a_non_geodetic_crs() {
    // sqlite3 <PROJ 9.9.0 proj.db> < data/non_geodetic_operation_count.sql > data/non_geodetic_operation_count.txt
    let proj_db_count: usize = include_str!("data/non_geodetic_operation_count.txt")
        .trim()
        .parse()
        .unwrap();
    let records = registry::non_geodetic_operations();
    assert_eq!(records.len(), proj_db_count);
    let failures: Vec<String> = records
        .iter()
        .filter_map(|record| {
            create_coordinate_operation(record.code)
                .err()
                .map(|error| format!("{}: {error}", record.code))
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn projinfo_operation_projjson_reads_back_byte_for_byte() {
    for (code, projjson) in OPERATION_FIXTURES {
        let operation = CoordinateOperation::from_projjson(projjson)
            .unwrap_or_else(|error| panic!("{code}: {error}"));
        assert_eq!(
            operation.to_projjson().unwrap(),
            projjson.trim_end_matches('\n'),
            "{code}"
        );
    }
}

#[test]
fn metre_is_the_si_length_unit() {
    let metre = create_unit_of_measure(9001).unwrap();
    assert_eq!(metre.name, "metre");
    assert_eq!(metre.conversion_to_si, 1.0);
    assert_eq!(metre.unit_type, UnitType::Linear);
    assert_eq!(
        (metre.code_space.as_str(), metre.code.as_str()),
        ("EPSG", "9001")
    );
}

#[test]
fn degree_takes_proj_name_and_exact_factor() {
    let degree = create_unit_of_measure(9122).unwrap();
    assert_eq!(degree.name, "degree");
    assert_eq!(degree.conversion_to_si, std::f64::consts::PI / 180.0);
    assert_eq!(degree.unit_type, UnitType::Angular);
}

#[test]
fn grs_1980_is_defined_by_inverse_flattening() {
    let grs_1980 = create_ellipsoid(7019).unwrap();
    assert_eq!(grs_1980.name, "GRS 1980");
    assert_eq!(grs_1980.semi_major_axis.value, 6_378_137.0);
    assert_eq!(grs_1980.semi_major_axis.unit.name, "metre");
    assert_eq!(
        grs_1980.shape,
        EllipsoidShape::InverseFlattening(298.257_222_101)
    );
    assert_eq!(grs_1980.identifiers[0].code, "7019");
}

#[test]
fn paris_meridian_is_in_grads() {
    let paris = create_prime_meridian(8903).unwrap();
    assert_eq!(paris.name, "Paris");
    assert_eq!(paris.longitude.value, 2.596_921_3);
    assert_eq!(paris.longitude.unit.name, "grad");
    assert_eq!(
        paris.longitude.unit.conversion_to_si,
        0.015_707_963_267_948_95
    );

    let Crs::Geographic(ntf_paris) = create_coordinate_reference_system(4807).unwrap() else {
        panic!("EPSG:4807 is geographic");
    };
    let GeodeticDatum::ReferenceFrame(datum) = &ntf_paris.datum else {
        panic!("EPSG:4807 has a datum, not an ensemble");
    };
    assert_eq!(datum.name, "Nouvelle Triangulation Francaise (Paris)");
    assert_eq!(datum.prime_meridian, paris);
}

#[test]
fn wgs84_is_an_ensemble_of_eight_realizations() {
    let Crs::Geographic(wgs84) = create_coordinate_reference_system(4326).unwrap() else {
        panic!("EPSG:4326 is geographic");
    };
    let GeodeticDatum::Ensemble(ensemble) = &wgs84.datum else {
        panic!("EPSG:4326 has a datum ensemble");
    };
    assert_eq!(ensemble.name, "World Geodetic System 1984 ensemble");
    assert_eq!(ensemble.accuracy, "2.0");
    let member_codes: Vec<&str> = ensemble
        .members
        .iter()
        .map(|member| member.identifiers[0].code.as_str())
        .collect();
    assert_eq!(
        member_codes,
        [
            "1166", "1152", "1153", "1154", "1155", "1156", "1309", "1383"
        ]
    );
    assert_eq!(
        ensemble.members[6]
            .dynamic
            .as_ref()
            .map(|dynamic| dynamic.frame_reference_epoch),
        Some(2016.0)
    );
    assert_eq!(create_datum_ensemble(6326).unwrap(), **ensemble);
    assert_eq!(
        create_geodetic_datum(6326).unwrap().name,
        "World Geodetic System 1984"
    );
}

#[test]
fn geodetic_datum_used_by_no_crs_matches_the_projjson_projinfo_writes() {
    // projinfo -q -k datum -o PROJJSON EPSG:6747, Greenland 1996
    let projjson: serde_json::Value =
        serde_json::from_str(include_str!("data/projjson/datum_epsg_6747.json")).unwrap();
    let datum = create_geodetic_datum(6747).unwrap();
    assert_eq!(projjson["type"], "GeodeticReferenceFrame");
    assert!(datum.dynamic.is_none());
    assert_eq!(datum.name, projjson["name"].as_str().unwrap());
    assert_eq!(
        (
            datum.identifiers[0].code_space.as_str(),
            datum.identifiers[0].code.as_str()
        ),
        (
            projjson["id"]["authority"].as_str().unwrap(),
            projjson["id"]["code"].to_string().as_str()
        )
    );
    let ellipsoid = &projjson["ellipsoid"];
    assert_eq!(datum.ellipsoid.name, ellipsoid["name"].as_str().unwrap());
    assert_eq!(
        datum.ellipsoid.semi_major_axis.value,
        ellipsoid["semi_major_axis"].as_f64().unwrap()
    );
    assert_eq!(
        datum.ellipsoid.shape,
        EllipsoidShape::InverseFlattening(ellipsoid["inverse_flattening"].as_f64().unwrap())
    );
    // proj's PROJJSON writer leaves out a metre semi-major axis unit and a Greenwich prime meridian
    assert!(projjson.get("prime_meridian").is_none());
    assert_eq!(datum.ellipsoid.semi_major_axis.unit.name, "metre");
    assert_eq!(datum.prime_meridian.name, "Greenwich");
}

#[test]
fn geocentric_crs_has_three_geocentric_axes() {
    let Crs::Geodetic(wgs84) = create_coordinate_reference_system(4978).unwrap() else {
        panic!("EPSG:4978 is geocentric");
    };
    let directions: Vec<AxisDirection> = wgs84
        .coordinate_system
        .axes()
        .iter()
        .map(|axis| axis.direction)
        .collect();
    assert_eq!(
        directions,
        [
            AxisDirection::GeocentricX,
            AxisDirection::GeocentricY,
            AxisDirection::GeocentricZ
        ]
    );
    let Ok(CoordinateSystem::Ellipsoidal(geographic_3d)) = create_coordinate_system(6423) else {
        panic!("EPSG:6423 is ellipsoidal");
    };
    assert_eq!(geographic_3d.axes.len(), 3);
}

#[test]
fn ntv2_operation_carries_proj_grid_and_its_alternative() {
    let CoordinateOperation::Transformation(nad27_to_nad83) =
        create_coordinate_operation(OperationCode::Epsg(1313)).unwrap()
    else {
        panic!("EPSG:1313 is a transformation");
    };
    assert_eq!(nad27_to_nad83.method.name, "HORIZONTAL_SHIFT_GTIFF");
    assert_eq!(
        nad27_to_nad83.parameter_values[0].value,
        ParameterValue::Filename("ca_nrc_ntv2_0.tif".to_string())
    );
    assert_eq!(nad27_to_nad83.accuracies, ["1.5"]);
    assert_eq!(
        nad27_to_nad83.identifiers[0].code_space,
        "DERIVED_FROM(EPSG)"
    );

    let operation = CoordinateOperation::Transformation(nad27_to_nad83);
    let grids = operation.grids_needed();
    assert_eq!(grids.len(), 1);
    assert_eq!(grids[0].file_name, "ca_nrc_ntv2_0.tif");
    assert_eq!(grids[0].alternative.unwrap().original_name, "NTv2_0.gsb");
}

#[test]
fn reversed_grid_file_inverts_an_inverse() {
    let CoordinateOperation::Transformation(rgf93_to_ntf) =
        create_coordinate_operation(OperationCode::Epsg(9890)).unwrap()
    else {
        panic!("EPSG:9890 is a transformation");
    };
    assert_eq!(rgf93_to_ntf.name, "ETRS89-FRA [RGF93 v2] to NTF (2)");
    assert_eq!(
        rgf93_to_ntf.method.name,
        "Inverse of HORIZONTAL_SHIFT_GTIFF"
    );
    assert_eq!(rgf93_to_ntf.source_crs.name(), "ETRS89-FRA [RGF93 v2]");
    assert_eq!(
        rgf93_to_ntf.parameter_values[0].value,
        ParameterValue::Filename("fr_ign_ntf_r93.tif".to_string())
    );

    let CoordinateOperation::Concatenated(ntf_paris_to_rgf93) =
        create_coordinate_operation(OperationCode::Epsg(7811)).unwrap()
    else {
        panic!("EPSG:7811 is concatenated");
    };
    let CoordinateOperation::Transformation(reversed_step) = &ntf_paris_to_rgf93.steps[1] else {
        panic!("the second step of EPSG:7811 is a transformation");
    };
    assert_eq!(
        reversed_step.name,
        "Inverse of ETRS89-FRA [RGF93 v1] to NTF (2)"
    );
    assert_eq!(reversed_step.method.name, "HORIZONTAL_SHIFT_GTIFF");
    assert_eq!(
        reversed_step.identifiers[0].code_space,
        "INVERSE(DERIVED_FROM(EPSG))"
    );
}

#[test]
fn time_dependent_helmert_keeps_rates_and_epoch() {
    let CoordinateOperation::Transformation(itrf2014_to_etrf2014) =
        create_coordinate_operation(OperationCode::Epsg(8366)).unwrap()
    else {
        panic!("EPSG:8366 is a transformation");
    };
    let codes: Vec<&str> = itrf2014_to_etrf2014
        .parameter_values
        .iter()
        .map(|value| value.parameter.identifiers[0].code.as_str())
        .collect();
    assert_eq!(
        codes,
        [
            "8605", "8606", "8607", "8608", "8609", "8610", "8611", "1040", "1041", "1042", "1043",
            "1044", "1045", "1046", "1047"
        ]
    );
    let ParameterValue::Measure(epoch) = &itrf2014_to_etrf2014.parameter_values[14].value else {
        panic!("the reference epoch is a measure");
    };
    assert_eq!((epoch.value, epoch.unit.name.as_str()), (1989.0, "year"));
    assert_eq!(itrf2014_to_etrf2014.accuracies, ["0.0"]);
}

#[test]
fn concatenated_operation_inverts_its_last_conversion() {
    let CoordinateOperation::Concatenated(kkj_to_euref_fin) =
        create_coordinate_operation(OperationCode::Epsg(10778)).unwrap()
    else {
        panic!("EPSG:10778 is concatenated");
    };
    let names: Vec<&str> = kkj_to_euref_fin
        .steps
        .iter()
        .map(CoordinateOperation::name)
        .collect();
    assert_eq!(
        names,
        [
            "Finland Uniform Coordinate System",
            "YKJ to ETRS89-FIN [EUREF-FIN] / TM35FIN(E,N) (1)",
            "Inverse of TM35FIN"
        ]
    );
    let CoordinateOperation::Conversion { source_crs, .. } = &kkj_to_euref_fin.steps[2] else {
        panic!("the last step is a conversion");
    };
    assert_eq!(source_crs.name(), "ETRS89-FIN [EUREF-FIN] / TM35FIN(E,N)");
}

#[test]
fn proj_authority_concatenation_sums_step_accuracies() {
    let CoordinateOperation::Concatenated(kkj_to_euref_fin) =
        create_coordinate_operation(OperationCode::Proj("KKJ_TO_EUREF_FIN")).unwrap()
    else {
        panic!("PROJ:KKJ_TO_EUREF_FIN is concatenated");
    };
    assert_eq!(kkj_to_euref_fin.accuracies, ["0.03"]);
    assert_eq!(kkj_to_euref_fin.identifiers[0].code_space, "PROJ");
    assert_eq!(kkj_to_euref_fin.identifiers[0].code, "KKJ_TO_EUREF_FIN");
}

#[test]
fn unknown_codes_name_the_code_and_kind() {
    let message = |error: Error| error.to_string();
    assert_eq!(
        message(create_ellipsoid(1).unwrap_err()),
        "ellipsoid EPSG:1 is not in the registry"
    );
    assert_eq!(
        message(create_coordinate_reference_system(999_999).unwrap_err()),
        "CRS EPSG:999999 is not in the registry"
    );
    assert_eq!(
        message(create_coordinate_operation(OperationCode::Proj("NO_SUCH_OPERATION")).unwrap_err()),
        "coordinate operation PROJ:NO_SUCH_OPERATION is not in the registry"
    );
    assert_eq!(
        message(create_datum_ensemble(6269).unwrap_err()),
        "datum ensemble EPSG:6269 is not in the registry"
    );
}

#[test]
fn vertical_datums_build_as_frames_ensembles_and_dynamic_frames() {
    let navd88 = create_vertical_datum(5103).unwrap();
    assert_eq!(navd88.name, "North American Vertical Datum 1988");
    assert_eq!(navd88.identifiers[0].code, "5103");
    assert_eq!(navd88.wkt1_datum_type, "2005");
    assert!(navd88.dynamic.is_none());

    let rh2000 = create_vertical_datum(5208).unwrap();
    assert_eq!(
        rh2000.dynamic.map(|dynamic| dynamic.frame_reference_epoch),
        Some(2000.0)
    );
    assert_eq!(
        create_vertical_datum(1256).unwrap().anchor_epoch,
        Some(2010.0)
    );

    let ensemble = create_vertical_datum_ensemble(1288).unwrap();
    assert_eq!(ensemble.name, "British Isles height ensemble");
    assert_eq!(ensemble.accuracy, "0.4");
    let member_codes: Vec<&str> = ensemble
        .members
        .iter()
        .map(|member| member.identifiers[0].code.as_str())
        .collect();
    assert_eq!(
        member_codes,
        [
            "5130", "5131", "5101", "1164", "5138", "5140", "5144", "5148", "5147"
        ]
    );
    // proj's createVerticalDatum turns an ensemble into a datum of the ensemble's name
    assert_eq!(
        create_vertical_datum(1288).unwrap().name,
        "British Isles height ensemble"
    );
    let Crs::Vertical(bi_height) = create_coordinate_reference_system(9451).unwrap() else {
        panic!("EPSG:9451 is vertical");
    };
    assert_eq!(bi_height.datum, VerticalDatum::Ensemble(ensemble));
}

#[test]
fn engineering_datum_and_vertical_coordinate_system_build_by_code() {
    assert_eq!(create_engineering_datum(9309).unwrap().name, "El Mene");
    let Ok(CoordinateSystem::Vertical(height)) = create_coordinate_system(6499) else {
        panic!("EPSG:6499 is vertical");
    };
    assert_eq!(height.axes.len(), 1);
    assert_eq!(height.axes[0].name, "Gravity-related height");
    assert_eq!(height.axes[0].direction, AxisDirection::Up);
}

#[test]
fn compound_crs_builds_from_its_horizontal_and_vertical_codes() {
    let Crs::Compound(compound) = create_coordinate_reference_system(5498).unwrap() else {
        panic!("EPSG:5498 is compound");
    };
    assert_eq!(compound.name, "NAD83 + NAVD88 height");
    assert_eq!(
        compound.components,
        [
            create_coordinate_reference_system(4269).unwrap(),
            create_coordinate_reference_system(5703).unwrap()
        ]
    );
}

#[test]
fn geoid_grid_takes_proj_file_name_unless_proj_leaves_out_the_method() {
    let CoordinateOperation::Transformation(wgs84_to_egm96) =
        create_coordinate_operation(OperationCode::Epsg(10084)).unwrap()
    else {
        panic!("EPSG:10084 is a transformation");
    };
    assert_eq!(
        wgs84_to_egm96.parameter_values[0].value,
        ParameterValue::Filename("us_nga_egm96_15.tif".to_string())
    );
    assert_eq!(
        wgs84_to_egm96.identifiers[0].code_space,
        "DERIVED_FROM(EPSG)"
    );

    // proj's isGeographic3DToGravityRelatedHeight leaves out Geographic3D to Depth (gtx)
    let CoordinateOperation::Transformation(etrs89_to_lat_nl_depth) =
        create_coordinate_operation(OperationCode::Epsg(12217)).unwrap()
    else {
        panic!("EPSG:12217 is a transformation");
    };
    assert_eq!(
        etrs89_to_lat_nl_depth.parameter_values[0].value,
        ParameterValue::Filename("nllat2018.gtx".to_string())
    );
    assert_eq!(etrs89_to_lat_nl_depth.identifiers[0].code_space, "EPSG");
}

#[test]
fn height_depth_reversal_step_leads_to_a_depth_crs() {
    let CoordinateOperation::Concatenated(koc_cd_to_koc_wd_depth) =
        create_coordinate_operation(OperationCode::Epsg(7987)).unwrap()
    else {
        panic!("EPSG:7987 is concatenated");
    };
    let CoordinateOperation::Conversion {
        source_crs,
        target_crs,
        ..
    } = &koc_cd_to_koc_wd_depth.steps[1]
    else {
        panic!("the second step of EPSG:7987 is a conversion");
    };
    assert_eq!(source_crs.name(), "KOC WD height");
    assert_eq!(target_crs.name(), "KOC WD depth");
    let Crs::Vertical(depth) = &**target_crs else {
        panic!("the depth CRS is vertical");
    };
    assert_eq!(
        depth.coordinate_system.axes[0].direction,
        AxisDirection::Down
    );
    let CoordinateOperation::Conversion { source_crs, .. } = &koc_cd_to_koc_wd_depth.steps[2]
    else {
        panic!("the last step of EPSG:7987 is a conversion");
    };
    assert_eq!(source_crs.name(), "KOC WD depth");
}

#[test]
fn compound_crs_chains_to_a_step_on_its_vertical_component() {
    let CoordinateOperation::Concatenated(svd2006_to_svd2024) =
        create_coordinate_operation(OperationCode::Epsg(12091)).unwrap()
    else {
        panic!("EPSG:12091 is concatenated");
    };
    // projinfo -k operation EPSG:12091 -o PROJJSON writes the compound CRS of the first step, not proj.db's vertical source
    assert_eq!(
        svd2006_to_svd2024.source_crs.name(),
        "ETRS89-NOR [EUREF89] + SVD2006 height"
    );
    let first_step = &svd2006_to_svd2024.steps[0];
    assert_eq!(
        first_step.name(),
        "Inverse of 'ETRS89-NOR [EUREF89] to ETRS89-NOR [EUREF89] + SVD2006 height (1)'"
    );
    assert!(matches!(first_step.source_crs(), Crs::Compound(_)));
}

#[test]
fn urn_names_the_operation_its_authority_code_names() {
    // projinfo -o PROJ -q reads each of these as EPSG:1671, and the NKG one as NKG:ITRF2014_TO_NO
    let urns = [
        (
            "urn:ogc:def:coordinateOperation:EPSG::1671",
            OperationCode::Epsg(1671),
        ),
        (
            "URN:ogc:def:coordinateOperation:EPSG:9.5:1671",
            OperationCode::Epsg(1671),
        ),
        (
            "urn:x-ogc:def:coordinateOperation:EPSG:1671",
            OperationCode::Epsg(1671),
        ),
        (
            "urn:opengis:coordinateOperation:EPSG:0:1671",
            OperationCode::Epsg(1671),
        ),
        (
            "urn:ogc:def:coordinateOperation:NKG::ITRF2014_TO_NO",
            OperationCode::Nkg("ITRF2014_TO_NO"),
        ),
    ];
    for (urn, code) in urns {
        assert_eq!(
            create_coordinate_operation_from_urn(urn).unwrap(),
            OperationOrConversion::Operation(create_coordinate_operation(code).unwrap()),
            "{urn}"
        );
    }
    // projinfo: coordinate operation not found
    assert!(matches!(
        create_coordinate_operation_from_urn("urn:ogc:def:coordinateOperation:XYZ::1"),
        Err(Error::NoSuchAuthorityCode { .. })
    ));
    assert!(matches!(
        create_coordinate_operation_from_urn("urn:ogc:def:crs:EPSG::4326"),
        Err(Error::Factory { .. })
    ));
}

#[test]
fn combined_crs_urn_builds_the_compound_crs_projinfo_writes() {
    // projinfo "urn:ogc:def:crs,crs:EPSG::4326,crs:EPSG::5773" -o PROJJSON -q
    let projjson = include_str!("data/projjson/urn_crs_epsg_4326_epsg_5773.json");
    let crs = create_coordinate_reference_system_from_urn(
        "urn:ogc:def:crs,crs:EPSG::4326,crs:EPSG::5773",
    )
    .unwrap();
    let Crs::Compound(compound) = &crs else {
        panic!("the combined URN reads as a compound CRS");
    };
    assert_eq!(compound.name, "WGS 84 + EGM96 height");
    assert!(compound.identifiers.is_empty());
    assert_eq!(
        compound.components,
        vec![
            create_coordinate_reference_system(4326).unwrap(),
            create_coordinate_reference_system(5773).unwrap(),
        ]
    );
    assert_eq!(
        without_unstored_text(&crs.to_projjson()),
        without_unstored_text(projjson)
    );
}

#[test]
fn crs_urn_names_the_crs_its_authority_code_names() {
    // projinfo -o PROJJSON -q reads each of these as EPSG:4326, and the last as NKG:ETRF14
    let urns = [
        ("urn:ogc:def:crs:EPSG::4326", CrsCode::Epsg(4326)),
        ("urn:ogc:def:CRS:EPSG:9.5:4326", CrsCode::Epsg(4326)),
        ("urn:x-ogc:def:crs:EPSG:4326", CrsCode::Epsg(4326)),
        ("urn:opengis:crs:EPSG:0:4326", CrsCode::Epsg(4326)),
        ("urn:ogc:def:crs:NKG::ETRF14", CrsCode::Nkg("ETRF14")),
    ];
    for (urn, code) in urns {
        assert_eq!(
            create_coordinate_reference_system_from_urn(urn).unwrap(),
            create_coordinate_reference_system_of(code).unwrap(),
            "{urn}"
        );
    }
}

fn wrong_syntax(result: Result<Crs, Error>) -> bool {
    matches!(
        result,
        Err(Error::Proj {
            code: ProjErrorCode::InvalidOpWrongSyntax,
            ..
        })
    )
}

#[test]
fn combined_crs_urn_refuses_what_projinfo_refuses() {
    // projinfo -o PROJ -q: "components of the compound CRS do not belong to one of the allowed combinations of http://docs.opengeospatial.org/as/18-005r5/18-005r5.html#34"
    assert!(matches!(
        create_coordinate_reference_system_from_urn(
            "urn:ogc:def:crs,crs:EPSG::4326,crs:EPSG::4326"
        ),
        Err(Error::InvalidCompoundCrs(_))
    ));
    // projinfo -o PROJ -q: "compound CRS should have at least 2 components"
    assert!(matches!(
        create_coordinate_reference_system_from_urn("urn:ogc:def:crs,crs:EPSG::4326"),
        Err(Error::InvalidCompoundCrs(_))
    ));
    // projinfo -o PROJ -q: "invalid crs component: crs:EPSG:4326"
    assert!(wrong_syntax(create_coordinate_reference_system_from_urn(
        "urn:ogc:def:crs,crs:EPSG:4326,crs:EPSG::5773"
    )));
    // projinfo -o PROJ -q: "invalid crs component: "
    assert!(wrong_syntax(create_coordinate_reference_system_from_urn(
        "urn:ogc:def:crs,"
    )));
    // projinfo -o PROJ -q: "unexpected object type: cs"
    assert!(wrong_syntax(create_coordinate_reference_system_from_urn(
        "urn:ogc:def:crs,cs:EPSG::6422,crs:EPSG::5773"
    )));
    // projinfo -o PROJ -q: "crs not found"
    for urn in [
        "urn:ogc:def:crs,crs:EPSG::4326,crs:EPSG::99999",
        "urn:ogc:def:crs,crs:FOO::4326,crs:EPSG::5773",
    ] {
        assert!(
            matches!(
                create_coordinate_reference_system_from_urn(urn),
                Err(Error::NoSuchAuthorityCode { .. })
            ),
            "{urn}"
        );
    }
}

const MGI_FERRO_TO_WGS84_URN: &str =
    "urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::3895,coordinateOperation:EPSG::1618";

#[test]
fn combined_operation_urn_concatenates_its_operations_as_projinfo() {
    // projinfo <MGI_FERRO_TO_WGS84_URN> -o PROJJSON names it "MGI (Ferro) to MGI (1) + MGI to WGS 84 (3)" with accuracy 1.5 and no id
    let OperationOrConversion::Operation(CoordinateOperation::Concatenated(concatenated)) =
        create_coordinate_operation_from_urn(MGI_FERRO_TO_WGS84_URN).unwrap()
    else {
        panic!("the combined URN reads as a concatenated operation");
    };
    assert_eq!(
        concatenated.name,
        "MGI (Ferro) to MGI (1) + MGI to WGS 84 (3)"
    );
    assert!(concatenated.identifiers.is_empty());
    assert_eq!(concatenated.accuracies, ["1.5"]);
    assert_eq!(
        concatenated.steps,
        vec![
            create_coordinate_operation(OperationCode::Epsg(3895)).unwrap(),
            create_coordinate_operation(OperationCode::Epsg(1618)).unwrap(),
        ]
    );
    // projinfo with one part gives that operation itself
    assert_eq!(
        create_coordinate_operation_from_urn(
            "urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::1618"
        )
        .unwrap(),
        OperationOrConversion::Operation(
            create_coordinate_operation(OperationCode::Epsg(1618)).unwrap()
        )
    );
}

#[test]
fn combined_operation_urn_runs_as_cct_runs_it() {
    // cct -d 9 <MGI_FERRO_TO_WGS84_URN> at 48 33.5 0, and with -I at 47.998876 15.834 0
    let pipeline = ProjPipeline::new(MGI_FERRO_TO_WGS84_URN).unwrap();
    let [latitude, longitude, height, _] =
        pipeline.forward([48.0, 33.5, 0.0, f64::INFINITY]).unwrap();
    assert!((latitude - 47.999_505_173).abs() < 1e-9, "{latitude}");
    assert!((longitude - 15.832_218_192).abs() < 1e-9, "{longitude}");
    assert!(height.abs() < 1e-6, "{height}");
    let [latitude, longitude, _, _] = pipeline
        .inverse([47.998_876, 15.834, 0.0, f64::INFINITY])
        .unwrap();
    assert!((latitude - 47.999_370_700).abs() < 1e-9, "{latitude}");
    assert!((longitude - 33.501_782_009).abs() < 1e-9, "{longitude}");
}

#[test]
fn combined_operation_urn_refuses_what_projinfo_refuses() {
    // projinfo -o PROJ -q: "Inconsistent chaining of CRS in operations"
    assert!(matches!(
        create_coordinate_operation_from_urn(
            "urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::1618,coordinateOperation:EPSG::3895"
        ),
        Err(Error::Factory { reason, .. }) if reason == "Inconsistent chaining of CRS in operations"
    ));
    // projinfo -o PROJ -q: "At least one of the operation lacks a source and/or target CRS", EPSG:16031 being the UTM zone 31N conversion
    assert!(matches!(
        create_coordinate_operation_from_urn(
            "urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::16031,coordinateOperation:EPSG::1618"
        ),
        Err(Error::Factory { reason, .. }) if reason == "At least one of the operation lacks a source and/or target CRS"
    ));
    // projinfo -o PROJ -q: "unexpected object type: crs"
    assert!(matches!(
        create_coordinate_operation_from_urn("urn:ogc:def:coordinateOperation,crs:EPSG::4326"),
        Err(Error::Proj {
            code: ProjErrorCode::InvalidOpWrongSyntax,
            ..
        })
    ));
}

#[test]
fn combined_operation_urn_parts_keep_the_epsg_grid_names() {
    // projinfo "urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::1313" -o PROJJSON names the file NTv2_0.gsb, and -o PROJ -q --single-line writes the proj-data grid
    let OperationOrConversion::Operation(operation) = create_coordinate_operation_from_urn(
        "urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::1313",
    )
    .unwrap() else {
        panic!("EPSG:1313 is a transformation");
    };
    let projjson = operation.to_projjson().unwrap();
    assert!(projjson.contains(r#""value": "NTv2_0.gsb""#), "{projjson}");
    assert_eq!(
        proj_string_text(&operation).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=hgridshift +grids=ca_nrc_ntv2_0.tif +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
}

#[test]
fn conversion_urn_builds_the_conversion_projinfo_writes() {
    let OperationOrConversion::Conversion(conversion) =
        create_coordinate_operation_from_urn("urn:ogc:def:coordinateOperation:EPSG::16031")
            .unwrap()
    else {
        panic!("EPSG:16031 is the UTM zone 31N conversion");
    };
    // projinfo urn:ogc:def:coordinateOperation:EPSG::16031 -o PROJJSON -q
    assert_eq!(
        conversion.to_projjson(),
        include_str!("data/projjson/urn_coordinate_operation_epsg_16031.json").trim_end()
    );
    // projinfo urn:ogc:def:coordinateOperation:EPSG::16031 -o PROJ -q
    assert_eq!(conversion.to_proj_string().unwrap(), "+proj=utm +zone=31");
    // projinfo "urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::16031" -o PROJ -q writes +proj=utm +zone=31 too
    assert_eq!(
        create_coordinate_operation_from_urn(
            "urn:ogc:def:coordinateOperation,coordinateOperation:EPSG::16031"
        )
        .unwrap(),
        OperationOrConversion::Conversion(conversion)
    );
}

#[test]
fn conversion_urns_write_the_proj_string_projinfo_writes() {
    let expected = [
        ("EPSG::16131", "+proj=utm +zone=31 +south"),
        (
            "EPSG::3811",
            "+proj=lcc +lat_0=50.797815 +lon_0=4.35921583333333 +lat_1=49.8333333333333 +lat_2=51.1666666666667 +x_0=649328 +y_0=665262",
        ),
        (
            "EPSG::9548",
            "+proj=lcc +lat_1=44.3791666666667 +k_0=1 +lat_0=45.1833333333333 +lon_0=6.81666666666667 +x_0=150000 +y_0=50000",
        ),
        (
            "EPSG::4101",
            "+proj=tmerc +lat_0=0 +lon_0=-177 +k=0.9996 +x_0=500000.001016002 +y_0=0",
        ),
        (
            "EPSG::17529",
            "+proj=tmerc +axis=wsu +lat_0=0 +lon_0=29 +k=1 +x_0=0 +y_0=0",
        ),
        (
            "EPSG::5509",
            "+proj=krovak +axis=swu +lat_0=49.5 +lon_0=24.8333333333333 +alpha=30.2881397527778 +k=0.9999 +x_0=0 +y_0=0",
        ),
        (
            "EPSG::3897",
            "+proj=laea +R_A +lat_0=90 +lon_0=0 +x_0=0 +y_0=0",
        ),
        (
            "EPSG::6753",
            "+proj=omerc +no_uoff +lat_0=45.9166666666667 +lonc=-123 +alpha=295 +gamma=295 +k=1 +x_0=7000000 +y_0=-3000000",
        ),
        ("EPSG::19847", "+proj=webmerc"),
        (
            "EPSG::3856",
            "+proj=webmerc +lat_0=0 +lon_0=0 +x_0=0 +y_0=0",
        ),
        (
            "EPSG::15595",
            "+proj=topocentric +X_0=3771793.97 +Y_0=140253.34 +Z_0=5124304.35",
        ),
        ("EPSG::15498", "+proj=axisswap +order=2,1"),
        ("EPSG::7812", "+proj=axisswap +order=1,2,-3"),
        ("IGNF::PRC7001567", "+proj=mill"),
        ("IAU_2015::40", "+proj=moll +lon_0=0 +x_0=0 +y_0=0"),
        (
            "ESRI::53002",
            "+proj=eqc +lat_ts=60 +lat_0=0 +lon_0=0 +x_0=0 +y_0=0",
        ),
    ];
    for (code, proj_string) in expected {
        let urn = format!("urn:ogc:def:coordinateOperation:{code}");
        let OperationOrConversion::Conversion(conversion) =
            create_coordinate_operation_from_urn(&urn).unwrap()
        else {
            panic!("{urn} names a conversion");
        };
        // projinfo -o PROJ -q --single-line urn:ogc:def:coordinateOperation:<code>
        assert_eq!(conversion.to_proj_string().unwrap(), proj_string, "{urn}");
    }
}

#[test]
fn conversion_urns_refuse_the_proj_string_projinfo_refuses() {
    let refused = [
        (
            "EPSG::15500",
            "Invalid nature of source and/or targetCRS for Geographic/Geocentric conversion",
        ),
        (
            "EPSG::7813",
            "Export of EPSG_CODE_METHOD_CHANGE_VERTICAL_UNIT_NO_CONV_FACTOR conversion to a PROJ string requires an input and output vertical CRS",
        ),
        (
            "EPSG::15594",
            "Export of Geographic/Topocentric conversion to a PROJ string requires an input geographic CRS",
        ),
        (
            "EPSG::15501",
            "Unsupported conversion method: Geographic3D to 2D conversion",
        ),
        (
            "EPSG::18421",
            "Unsupported conversion method: Lambert Conic Conformal (West Orientated)",
        ),
    ];
    for (code, expected_reason) in refused {
        let urn = format!("urn:ogc:def:coordinateOperation:{code}");
        let OperationOrConversion::Conversion(conversion) =
            create_coordinate_operation_from_urn(&urn).unwrap()
        else {
            panic!("{urn} names a conversion");
        };
        // projinfo -o PROJ -q urn:ogc:def:coordinateOperation:<code> prints "Error when exporting to PROJ string: <reason>"
        assert!(
            matches!(
                conversion.to_proj_string(),
                Err(Error::UnsupportedProjString(reason)) if reason == expected_reason
            ),
            "{urn}"
        );
    }
}

#[test]
fn conversion_urn_runs_as_cct_runs_it() {
    let pipeline = ProjPipeline::new("urn:ogc:def:coordinateOperation:EPSG::4101").unwrap();
    let [easting, northing, _, _] = pipeline
        .forward([(-176_f64).to_radians(), 45_f64.to_radians(), 0.0, 0.0])
        .unwrap();
    // echo "-176 45 0 0" | cct -d 6 urn:ogc:def:coordinateOperation:EPSG::4101 prints 578815.303933 4983436.768230
    assert!((easting - 578_815.303_933).abs() < 1e-6, "{easting}");
    assert!((northing - 4_983_436.768_230).abs() < 1e-6, "{northing}");
    // echo "1 2 3 0" | cct urn:ogc:def:coordinateOperation:EPSG::15500 fails, and projinfo -o PROJ refuses that conversion
    assert!(matches!(
        ProjPipeline::new("urn:ogc:def:coordinateOperation:EPSG::15500"),
        Err(Error::UnsupportedProjString(_))
    ));
}

#[test]
fn wms_auto_urns_build_the_crs_projinfo_writes() {
    // projinfo <urn> -o WKT2_2019 --single-line -q
    let expected = [
        (
            "urn:ogc:def:crs:OGC::AUTO42001:-117:33",
            r#"PROJCRS["unknown",BASEGEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["UTM zone 11N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",-117,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]],ID["EPSG",16011]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
        ),
        (
            "urn:ogc:def:crs:OGC::AUTO42002:9003:10:-45",
            r#"PROJCRS["unknown",BASEGEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["Transverse Mercator",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",10,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",10000000,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["US survey foot",0.304800609601219,ID["EPSG",9003]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["US survey foot",0.304800609601219,ID["EPSG",9003]]]]"#,
        ),
        (
            "urn:ogc:def:crs:OGC::AUTO42003:9001:10:45",
            r#"PROJCRS["unknown",BASEGEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["Orthographic",METHOD["Orthographic",ID["EPSG",9840]],PARAMETER["Latitude of natural origin",45,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",10,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["False easting",0,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
        ),
        (
            "urn:ogc:def:crs:OGC::AUTO42004:9001:10:45",
            r#"PROJCRS["unknown",BASEGEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["Equidistant Cylindrical",METHOD["Equidistant Cylindrical",ID["EPSG",1028]],PARAMETER["Latitude of 1st standard parallel",45,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8823]],PARAMETER["Longitude of natural origin",10,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["False easting",0,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
        ),
        (
            "urn:ogc:def:crs:OGC::AUTO42005:9002:10",
            r#"PROJCRS["unknown",BASEGEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["Mollweide",METHOD["Mollweide"],PARAMETER["Longitude of natural origin",10,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["False easting",0,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["foot",0.3048,ID["EPSG",9002]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["foot",0.3048,ID["EPSG",9002]]]]"#,
        ),
    ];
    for (urn, wkt) in expected {
        let crs = create_coordinate_reference_system_from_urn(urn).unwrap();
        assert_eq!(
            crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
                .unwrap(),
            wkt,
            "{urn}"
        );
    }
}

#[test]
fn wms_auto_urns_refuse_what_projinfo_refuses() {
    // projinfo -q fails each with "invalid WMS AUTO CRS definition": a longitude of 180, an unknown projection, and 10 read as the units of 42005
    for urn in [
        "urn:ogc:def:crs:OGC::AUTO42001:180:45",
        "urn:ogc:def:crs:OGC::AUTO42006:1:2",
        "urn:ogc:def:crs:OGC::AUTO42005:10:4",
    ] {
        let error = create_coordinate_reference_system_from_urn(urn).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("invalid WMS AUTO CRS definition"),
            "{urn}: {error}"
        );
    }
}

#[test]
fn derived_crs_urns_build_the_projected_crs_projinfo_writes() {
    // projinfo <urn> -o WKT2_2019 --single-line -q
    let expected = [
        (
            "urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::4400,coordinateOperation:EPSG::16031",
            r#"PROJCRS["WGS 84 / UTM zone 31N",BASEGEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["UTM zone 31N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",3,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]],ID["EPSG",16031]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
        ),
        (
            "urn:ogc:def:crs,crs:EPSG::32631,cs:EPSG::4400,coordinateOperation:EPSG::16031",
            r#"DERIVEDPROJCRS["WGS 84 / UTM zone 31N / UTM zone 31N",BASEPROJCRS["WGS 84 / UTM zone 31N",BASEGEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]]],CONVERSION["UTM zone 31N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",3,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],ID["EPSG",32631]],DERIVINGCONVERSION["UTM zone 31N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",3,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]],ID["EPSG",16031]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
        ),
    ];
    for (urn, wkt) in expected {
        let crs = create_coordinate_reference_system_from_urn(urn).unwrap();
        assert_eq!(
            crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
                .unwrap(),
            wkt,
            "{urn}"
        );
    }
}

#[test]
fn derived_crs_urn_with_a_transformation_is_refused() {
    // projinfo -q fails with "unsupported combination of baseCRS, CS and coordinateOperation for a DerivedCRS"
    let error = create_coordinate_reference_system_from_urn(
        "urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::4400,coordinateOperation:EPSG::1618",
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unsupported combination of baseCRS, CS and coordinateOperation"),
        "{error}"
    );
}

#[test]
fn derived_crs_urns_build_the_derived_geographic_geodetic_and_vertical_crs_projinfo_writes() {
    // projinfo <urn> -o WKT2_2019 --single-line -q, which names the vertical CRSs by unit and by height and depth
    let expected = [
        (
            "urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::6422,coordinateOperation:EPSG::16031",
            r#"GEOGCRS["WGS 84 / UTM zone 31N",BASEGEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],DERIVINGCONVERSION["UTM zone 31N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",3,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]],ID["EPSG",16031]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]]]"#,
        ),
        (
            "urn:ogc:def:crs,crs:EPSG::4978,cs:EPSG::6500,coordinateOperation:EPSG::16031",
            r#"GEODCRS["WGS 84 / UTM zone 31N",BASEGEODCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4978]],DERIVINGCONVERSION["UTM zone 31N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",3,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]],ID["EPSG",16031]],CS[Cartesian,3],AXIS["(X)",geocentricX,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(Y)",geocentricY,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(Z)",geocentricZ,ORDER[3],LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
        ),
        (
            "urn:ogc:def:crs,crs:EPSG::5714,cs:EPSG::6498,coordinateOperation:EPSG::7812",
            r#"VERTCRS["MSL depth",BASEVERTCRS["MSL height",VDATUM["Mean Sea Level"],ID["EPSG",5714]],DERIVINGCONVERSION["Height <> Depth Conversion",METHOD["Height Depth Reversal",ID["EPSG",1068]],ID["EPSG",7812]],CS[vertical,1],AXIS["depth (D)",down,LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
        ),
        (
            "urn:ogc:def:crs,crs:EPSG::5703,cs:EPSG::1030,coordinateOperation:EPSG::7813",
            r#"VERTCRS["NAVD88 height (ft)",BASEVERTCRS["NAVD88 height",VDATUM["North American Vertical Datum 1988"],ID["EPSG",5703]],DERIVINGCONVERSION["Vertical Axis Unit Conversion",METHOD["Change of Vertical Unit",ID["EPSG",1104]],ID["EPSG",7813]],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["foot",0.3048,ID["EPSG",9002]]]]"#,
        ),
    ];
    for (urn, wkt) in expected {
        let crs = create_coordinate_reference_system_from_urn(urn).unwrap();
        assert_eq!(
            crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
                .unwrap(),
            wkt,
            "{urn}"
        );
    }
}

#[test]
fn derived_crs_urns_write_the_coordinate_system_identifier_projinfo_writes() {
    // projinfo <urn> -o PROJJSON -q, which writes the EPSG identifier of the coordinate system of a CRS with no identifier
    let expected = [
        (
            "urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::4400,coordinateOperation:EPSG::16031",
            include_str!("data/wkt/projjson/urn_projected_crs.json"),
        ),
        (
            "urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::6422,coordinateOperation:EPSG::16031",
            include_str!("data/wkt/projjson/urn_derived_geographic_crs.json"),
        ),
    ];
    for (urn, projjson) in expected {
        let crs = create_coordinate_reference_system_from_urn(urn).unwrap();
        assert_eq!(crs.to_projjson(), projjson.trim_end_matches('\n'), "{urn}");
    }
}

#[test]
fn derived_crs_urn_reads_the_proj_coordinate_system_no_crs_uses() {
    let urn = "urn:ogc:def:crs,crs:EPSG::4979,cs:PROJ::ENh,coordinateOperation:EPSG::16031";
    let crs = create_coordinate_reference_system_from_urn(urn).unwrap();
    // projinfo <urn> -o WKT2_2019 --single-line -q
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
            .unwrap(),
        r#"PROJCRS["WGS 84 (3D) / UTM zone 31N",BASEGEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4979]],CONVERSION["UTM zone 31N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",3,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]],ID["EPSG",16031]],CS[Cartesian,3],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["ellipsoidal height (h)",up,ORDER[3],LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#
    );
    // projinfo <urn> -o PROJJSON -q ends with the identifier PROJ:ENh on the coordinate system
    assert!(
        crs.to_projjson().ends_with(
            "\"id\": {\n      \"authority\": \"PROJ\",\n      \"code\": \"ENh\"\n    }\n  }\n}"
        ),
        "{}",
        crs.to_projjson()
    );
}

#[test]
fn derived_crs_urn_of_a_geographic_crs_and_a_vertical_cs_is_refused() {
    // projinfo -q fails with "unsupported combination of baseCRS, CS and coordinateOperation for a DerivedCRS"
    let error = create_coordinate_reference_system_from_urn(
        "urn:ogc:def:crs,crs:EPSG::4326,cs:EPSG::6499,coordinateOperation:EPSG::16031",
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unsupported combination of baseCRS, CS and coordinateOperation"),
        "{error}"
    );
}
