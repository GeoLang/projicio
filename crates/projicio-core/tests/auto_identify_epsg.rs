#![cfg(feature = "registry")]

use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::metadata::Identifier;
use projicio_core::iso19111::{Crs, WktDialect, WktLayout};
use serde_json::Value;

fn remove_ids(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("id");
            object.remove("ids");
            object.values_mut().for_each(remove_ids);
        }
        Value::Array(items) => items.iter_mut().for_each(remove_ids),
        _ => {}
    }
}

fn projjson_without_ids(code: u32) -> Value {
    let crs = create_coordinate_reference_system(code).unwrap();
    let mut projjson: Value = serde_json::from_str(&crs.to_projjson()).unwrap();
    remove_ids(&mut projjson);
    projjson
}

fn auto_identified(projjson: &Value) -> Crs {
    Crs::from_projjson(&projjson.to_string())
        .unwrap()
        .auto_identify_epsg()
        .unwrap()
}

fn first_identifier(identifiers: &[Identifier]) -> Option<String> {
    identifiers
        .first()
        .map(|identifier| format!("{}:{}", identifier.code_space, identifier.code))
}

fn geographic_identifier(crs: &Crs) -> Option<String> {
    first_identifier(crs.extract_geographic_crs().unwrap().identifiers())
}

fn projected_identifier(crs: &Crs) -> Option<String> {
    let Crs::Projected(projected) = crs else {
        panic!("projected CRS expected, got {crs:?}");
    };
    first_identifier(&projected.identifiers)
}

#[test]
fn ch1903_plus_lv95_without_ids_gets_its_geographic_code_only() {
    let crs = auto_identified(&projjson_without_ids(2056));
    assert_eq!(geographic_identifier(&crs).as_deref(), Some("EPSG:4150"));
    assert_eq!(projected_identifier(&crs), None);
    let wkt = crs
        .to_wkt_with_axes(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
        .unwrap();
    assert!(
        wkt.contains(r#"AUTHORITY["EPSG","4150"]],PROJECTION["#),
        "{wkt}"
    );
}

#[test]
fn wgs84_utm_zone_32n_without_ids_gets_both_codes() {
    let crs = auto_identified(&projjson_without_ids(32632));
    assert_eq!(geographic_identifier(&crs).as_deref(), Some("EPSG:4326"));
    assert_eq!(projected_identifier(&crs).as_deref(), Some("EPSG:32632"));
}

#[test]
fn utm_crs_on_a_longitude_first_base_gets_no_code() {
    let mut projjson = projjson_without_ids(32632);
    projjson["base_crs"]["coordinate_system"]["axis"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let crs = auto_identified(&projjson);
    assert_eq!(geographic_identifier(&crs), None);
    assert_eq!(projected_identifier(&crs), None);
}
