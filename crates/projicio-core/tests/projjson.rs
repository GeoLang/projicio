#![cfg(feature = "registry")]

use projicio_core::iso19111::common::UnitOfMeasure;
use projicio_core::iso19111::coordinate_system::{AxisDirection, EllipsoidalCs};
use projicio_core::iso19111::datum::{GeodeticDatum, VerticalDatum};
use projicio_core::iso19111::operation::ParameterValue;
use projicio_core::iso19111::{Criterion, Crs, GeodeticBaseCrs};
use projicio_core::{Ellipsoid, Error};
use serde_json::Value;

// projinfo -q -o PROJJSON EPSG:<code>, with the code in the file name
const EPSG_FIXTURES: [(&str, &str); 26] = [
    ("EPSG:4326", include_str!("data/projjson/epsg_4326.json")),
    ("EPSG:4269", include_str!("data/projjson/epsg_4269.json")),
    ("EPSG:4258", include_str!("data/projjson/epsg_4258.json")),
    ("EPSG:4979", include_str!("data/projjson/epsg_4979.json")),
    ("EPSG:4978", include_str!("data/projjson/epsg_4978.json")),
    ("EPSG:4807", include_str!("data/projjson/epsg_4807.json")),
    ("EPSG:32632", include_str!("data/projjson/epsg_32632.json")),
    ("EPSG:2154", include_str!("data/projjson/epsg_2154.json")),
    ("EPSG:27700", include_str!("data/projjson/epsg_27700.json")),
    ("EPSG:3857", include_str!("data/projjson/epsg_3857.json")),
    ("EPSG:5514", include_str!("data/projjson/epsg_5514.json")),
    ("EPSG:2065", include_str!("data/projjson/epsg_2065.json")),
    ("EPSG:6318", include_str!("data/projjson/epsg_6318.json")),
    ("EPSG:7912", include_str!("data/projjson/epsg_7912.json")),
    ("EPSG:5703", include_str!("data/projjson/epsg_5703.json")),
    ("EPSG:5773", include_str!("data/projjson/epsg_5773.json")),
    ("EPSG:3855", include_str!("data/projjson/epsg_3855.json")),
    ("EPSG:6360", include_str!("data/projjson/epsg_6360.json")),
    ("EPSG:5831", include_str!("data/projjson/epsg_5831.json")),
    ("EPSG:9451", include_str!("data/projjson/epsg_9451.json")),
    ("EPSG:5613", include_str!("data/projjson/epsg_5613.json")),
    ("EPSG:9245", include_str!("data/projjson/epsg_9245.json")),
    ("EPSG:5498", include_str!("data/projjson/epsg_5498.json")),
    ("EPSG:7405", include_str!("data/projjson/epsg_7405.json")),
    ("EPSG:9518", include_str!("data/projjson/epsg_9518.json")),
    ("EPSG:5800", include_str!("data/projjson/epsg_5800.json")),
];

// projinfo -q -o PROJJSON on a VerticalCRS whose geoid_models are GEOID18 with an interpolation CRS and GEOID12B with an id
const GEOID_MODELS: &str = include_str!("data/projjson/navd88_height_geoid_models.json");

// projinfo -q -o PROJJSON of the WKT2 2019 projinfo writes for a VERT_CS whose VERT_DATUM has a PROJ4_GRIDS extension
const GEOID_GRID_BOUND_CRS: &str = include_str!("data/wkt/projjson/navd88_height_geoid_grid.json");

// projinfo -q -o PROJJSON OGC:CRS84
const OGC_CRS84: &str = include_str!("data/projjson/ogc_crs84.json");

// projinfo -q -o PROJJSON "+proj=lcc +lat_0=42.5 +lon_0=-100 +lat_1=25 +lat_2=60 +datum=WGS84 +type=crs"
const CODELESS_LCC: &str = include_str!("data/projjson/lcc_wgs84.json");

// projinfo -q -o PROJJSON "+proj=longlat +ellps=intl +towgs84=-87,-98,-121 +type=crs"
const TOWGS84_BOUND_CRS: &str = include_str!("data/projjson/longlat_intl_towgs84.json");

// projinfo -q -o PROJJSON "+proj=longlat +ellps=clrk80ign +pm=paris +towgs84=-168,-60,320 +type=crs"
const PARIS_TOWGS84_BOUND_CRS: &str = include_str!("data/projjson/longlat_paris_towgs84.json");

// projinfo -q -o PROJJSON @longlat_paris_towgs84.json
const PARIS_TOWGS84_BOUND_CRS_REREAD: &str =
    include_str!("data/projjson/longlat_paris_towgs84_reread.json");

fn all_fixtures() -> Vec<(&'static str, &'static str)> {
    let mut fixtures = EPSG_FIXTURES.to_vec();
    fixtures.push(("OGC:CRS84", OGC_CRS84));
    fixtures.push(("codeless LCC", CODELESS_LCC));
    fixtures.push(("+towgs84 BoundCRS", TOWGS84_BOUND_CRS));
    fixtures.push(("reread Paris BoundCRS", PARIS_TOWGS84_BOUND_CRS_REREAD));
    fixtures.push(("NAVD88 height with geoid models", GEOID_MODELS));
    fixtures.push((
        "NAVD88 height BoundCRS with a geoid grid",
        GEOID_GRID_BOUND_CRS,
    ));
    fixtures
}

fn parse(name: &str, projjson: &str) -> Crs {
    Crs::from_projjson(projjson).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn fixture(name: &str) -> Crs {
    let (_, projjson) = all_fixtures()
        .into_iter()
        .find(|(fixture_name, _)| *fixture_name == name)
        .unwrap_or_else(|| panic!("no fixture named {name}"));
    parse(name, projjson)
}

fn json_value(text: &str) -> Value {
    serde_json::from_str(text).expect("valid JSON")
}

#[test]
fn every_fixture_writes_back_the_json_projinfo_wrote() {
    for (name, projjson) in all_fixtures() {
        let written = parse(name, projjson).to_projjson();
        assert_eq!(json_value(&written), json_value(projjson), "{name}");
    }
}

#[test]
fn every_fixture_writes_back_projinfo_text_byte_for_byte() {
    for (name, projjson) in all_fixtures() {
        let written = parse(name, projjson).to_projjson();
        assert_eq!(written, projjson.trim_end_matches('\n'), "{name}");
    }
}

#[test]
fn paris_bound_crs_gains_the_greenwich_source_projinfo_adds_on_reading() {
    let written = parse("Paris BoundCRS", PARIS_TOWGS84_BOUND_CRS).to_projjson();
    assert_eq!(
        json_value(&written),
        json_value(PARIS_TOWGS84_BOUND_CRS_REREAD)
    );
}

#[test]
fn nad83_is_not_wgs84() {
    let nad83 = fixture("EPSG:4269");
    let wgs84 = fixture("EPSG:4326");
    let Crs::Geographic(nad83_geographic) = &nad83 else {
        panic!("EPSG:4269 is geographic");
    };
    let Crs::Geographic(wgs84_geographic) = &wgs84 else {
        panic!("EPSG:4326 is geographic");
    };
    assert!(matches!(
        &nad83_geographic.datum,
        GeodeticDatum::ReferenceFrame(frame) if frame.name == "North American Datum 1983"
    ));
    assert!(matches!(
        &wgs84_geographic.datum,
        GeodeticDatum::Ensemble(ensemble) if ensemble.identifiers[0].code == "6326"
    ));
    assert!(!nad83.is_equivalent_to(&wgs84, Criterion::Equivalent));
    assert!(!nad83.is_equivalent_to(&wgs84, Criterion::EquivalentExceptAxisOrderGeogcrs));
}

#[test]
fn wgs84_is_equivalent_to_its_own_round_trip() {
    let wgs84 = fixture("EPSG:4326");
    let round_trip = parse("EPSG:4326 round trip", &wgs84.to_projjson());
    assert_eq!(round_trip, wgs84);
    assert!(wgs84.is_equivalent_to(&round_trip, Criterion::Equivalent));
}

#[test]
fn crs84_differs_from_4326_only_by_axis_order() {
    let wgs84 = fixture("EPSG:4326");
    let crs84 = fixture("OGC:CRS84");
    assert!(!wgs84.is_equivalent_to(&crs84, Criterion::Equivalent));
    assert!(wgs84.is_equivalent_to(&crs84, Criterion::EquivalentExceptAxisOrderGeogcrs));
}

#[test]
fn krovak_south_west_and_east_north_are_not_equivalent() {
    let krovak_ferro = fixture("EPSG:2065");
    let krovak_east_north = fixture("EPSG:5514");
    assert!(!krovak_ferro.is_equivalent_to(&krovak_east_north, Criterion::Equivalent));
    assert!(!krovak_ferro.is_equivalent_to(
        &krovak_east_north,
        Criterion::EquivalentExceptAxisOrderGeogcrs
    ));
}

#[test]
fn projected_axis_order_matters_under_both_criteria_but_base_axis_order_does_not() {
    let krovak = fixture("EPSG:2065");
    let Crs::Projected(projected) = &krovak else {
        panic!("EPSG:2065 is projected");
    };

    let mut east_north = projected.clone();
    east_north.coordinate_system.axes[0].direction = AxisDirection::East;
    east_north.coordinate_system.axes[1].direction = AxisDirection::North;
    let east_north = Crs::Projected(east_north);
    assert!(!krovak.is_equivalent_to(&east_north, Criterion::Equivalent));
    assert!(!krovak.is_equivalent_to(&east_north, Criterion::EquivalentExceptAxisOrderGeogcrs));

    let mut base_longitude_latitude = projected.clone();
    let GeodeticBaseCrs::Geographic(base) = &mut *base_longitude_latitude.base_crs else {
        panic!("the base of EPSG:5514 is geographic");
    };
    base.coordinate_system = EllipsoidalCs::longitude_latitude(&UnitOfMeasure::degree());
    let base_longitude_latitude = Crs::Projected(base_longitude_latitude);
    assert!(!krovak.is_equivalent_to(&base_longitude_latitude, Criterion::Equivalent));
    assert!(krovak.is_equivalent_to(
        &base_longitude_latitude,
        Criterion::EquivalentExceptAxisOrderGeogcrs
    ));
}

#[test]
fn towgs84_bound_crs_carries_a_geocentric_translation_to_wgs84() {
    let Crs::Bound(bound) = parse("+towgs84 BoundCRS", TOWGS84_BOUND_CRS) else {
        panic!("+towgs84 parses to a BoundCRS");
    };
    assert!(
        bound
            .target_crs
            .is_equivalent_to(&fixture("EPSG:4326"), Criterion::Equivalent)
    );
    assert_eq!(bound.transformation.method.identifiers[0].code, "9603");
    let translations: Vec<f64> = bound
        .transformation
        .parameter_values
        .iter()
        .map(|parameter_value| match &parameter_value.value {
            ParameterValue::Measure(measure) => measure.si_value(),
            other => panic!("translation is a measure, got {other:?}"),
        })
        .collect();
    assert_eq!(translations, [-87.0, -98.0, -121.0]);
}

#[test]
fn model_ellipsoid_converts_to_the_projection_ellipsoid() {
    let Crs::Geographic(wgs84) = fixture("EPSG:4326") else {
        panic!("EPSG:4326 is geographic");
    };
    assert_eq!(Ellipsoid::from(wgs84.datum.ellipsoid()), Ellipsoid::WGS84);
}

#[test]
fn malformed_temporal_and_derived_crs_raise_as_projinfo() {
    let temporal = json_value(include_str!(
        "data/wkt/projjson/temporal_crs_date_time.json"
    ));
    let derived = json_value(include_str!("data/wkt/projjson/derived_temporal_crs.json"));
    let parametric = json_value(include_str!(
        "data/wkt/projjson/derived_parametric_crs.json"
    ));
    let replaced = |projjson: &Value, pointer: &str, value: Value| {
        let mut edited = projjson.clone();
        *edited.pointer_mut(pointer).unwrap() = value;
        edited.to_string()
    };
    let mut without_calendar = temporal.clone();
    without_calendar["datum"]
        .as_object_mut()
        .unwrap()
        .remove("calendar");
    let axis = temporal["coordinate_system"]["axis"][0].clone();
    // projinfo refuses each with this message
    for (projjson, message) in [
        (without_calendar.to_string(), "Missing \"calendar\" key"),
        (
            replaced(&temporal, "/coordinate_system/subtype", "temporal".into()),
            "Unhandled value for subtype",
        ),
        (
            replaced(
                &temporal,
                "/coordinate_system/axis",
                vec![axis.clone(), axis].into(),
            ),
            "Expected 1 axis",
        ),
        (
            replaced(
                &temporal,
                "/coordinate_system",
                parametric["coordinate_system"].clone(),
            ),
            "coordinate_system not of expected type",
        ),
        (
            replaced(&derived, "/base_crs", parametric["base_crs"].clone()),
            "base_crs not of expected type",
        ),
        (
            replaced(
                &derived,
                "/coordinate_system",
                parametric["coordinate_system"].clone(),
            ),
            "coordinate_system not of expected type",
        ),
    ] {
        let error = Crs::from_projjson(&projjson).unwrap_err();
        assert!(
            matches!(&error, Error::InvalidProjJson(refusal) if refusal == message),
            "{error}"
        );
    }
}

#[test]
fn derived_projected_crs_needs_a_projected_base_crs() {
    let mut derived = json_value(include_str!("data/wkt/projjson/derived_projected_crs.json"));
    assert!(matches!(
        Crs::from_projjson(&derived.to_string()),
        Ok(Crs::DerivedProjected(_))
    ));
    let geographic_base = derived["base_crs"]["base_crs"].clone();
    derived["base_crs"] = geographic_base;
    let err = Crs::from_projjson(&derived.to_string()).unwrap_err();
    assert!(matches!(err, Error::InvalidProjJson(_)), "{err}");
    assert!(
        err.to_string().contains("base_crs not of expected type"),
        "{err}"
    );
}

#[test]
fn vertical_crs_in_feet_is_not_the_one_in_metres() {
    let metres = fixture("EPSG:5703");
    let feet = fixture("EPSG:6360");
    let Crs::Vertical(navd88) = &metres else {
        panic!("EPSG:5703 is vertical");
    };
    assert!(matches!(
        &navd88.datum,
        VerticalDatum::ReferenceFrame(frame) if frame.name == "North American Vertical Datum 1988"
    ));
    assert_eq!(
        navd88.coordinate_system.axes[0].direction,
        AxisDirection::Up
    );
    assert!(!metres.is_equivalent_to(&feet, Criterion::Equivalent));
    assert!(metres.is_equivalent_to(
        &parse("EPSG:5703 round trip", &metres.to_projjson()),
        Criterion::Equivalent
    ));
    let Crs::Vertical(depth) = fixture("EPSG:5831") else {
        panic!("EPSG:5831 is vertical");
    };
    assert_eq!(
        depth.coordinate_system.axes[0].direction,
        AxisDirection::Down
    );
}

#[test]
fn vertical_frames_keep_their_epochs_and_ensembles_their_members() {
    let Crs::Vertical(rh2000) = fixture("EPSG:5613") else {
        panic!("EPSG:5613 is vertical");
    };
    let VerticalDatum::ReferenceFrame(rh2000_frame) = &rh2000.datum else {
        panic!("EPSG:5613 has a datum");
    };
    assert_eq!(
        rh2000_frame
            .dynamic
            .as_ref()
            .map(|dynamic| dynamic.frame_reference_epoch),
        Some(2000.0)
    );
    let Crs::Vertical(cgvd2013) = fixture("EPSG:9245") else {
        panic!("EPSG:9245 is vertical");
    };
    let VerticalDatum::ReferenceFrame(cgvd2013_frame) = &cgvd2013.datum else {
        panic!("EPSG:9245 has a datum");
    };
    assert_eq!(cgvd2013_frame.anchor_epoch, Some(2010.0));
    assert!(cgvd2013_frame.dynamic.is_none());

    let Crs::Vertical(bi_height) = fixture("EPSG:9451") else {
        panic!("EPSG:9451 is vertical");
    };
    let VerticalDatum::Ensemble(ensemble) = &bi_height.datum else {
        panic!("EPSG:9451 has a datum ensemble");
    };
    assert_eq!(ensemble.name, "British Isles height ensemble");
    assert_eq!(ensemble.accuracy, "0.4");
    assert_eq!(ensemble.members.len(), 9);
    assert_eq!(ensemble.members[0].name, "Malin Head");
    assert_eq!(ensemble.as_datum().name, "British Isles height ensemble");
}

#[test]
fn compound_crs_holds_its_horizontal_then_vertical_component() {
    let nad83_navd88 = fixture("EPSG:5498");
    let Crs::Compound(compound) = &nad83_navd88 else {
        panic!("EPSG:5498 is compound");
    };
    let names: Vec<&str> = compound.components.iter().map(Crs::name).collect();
    assert_eq!(names, ["NAD83", "NAVD88 height"]);
    assert!(matches!(compound.components[0], Crs::Geographic(_)));
    assert!(matches!(compound.components[1], Crs::Vertical(_)));
    assert_eq!(
        nad83_navd88
            .extract_geographic_crs()
            .map(|geographic| geographic.name()),
        Some("NAD83")
    );
    let british_grid_odn = fixture("EPSG:7405");
    assert!(
        matches!(&british_grid_odn, Crs::Compound(compound) if matches!(compound.components[0], Crs::Projected(_)))
    );
    assert!(!nad83_navd88.is_equivalent_to(&british_grid_odn, Criterion::Equivalent));
}

#[test]
fn compound_of_two_vertical_crs_is_refused() {
    let navd88: Value = json_value(include_str!("data/projjson/epsg_5703.json"));
    let compound = serde_json::json!({
        "type": "CompoundCRS",
        "name": "NAVD88 height + NAVD88 height",
        "components": [navd88.clone(), navd88],
    });
    let err = Crs::from_projjson(&compound.to_string()).unwrap_err();
    assert!(matches!(err, Error::InvalidCompoundCrs(_)), "{err}");
}

#[test]
fn geoid_models_keep_their_interpolation_crs_or_id() {
    let Crs::Vertical(navd88) = fixture("NAVD88 height with geoid models") else {
        panic!("the geoid model fixture is vertical");
    };
    let names: Vec<&str> = navd88
        .geoid_models
        .iter()
        .map(|model| model.name.as_str())
        .collect();
    assert_eq!(names, ["GEOID18", "GEOID12B"]);
    assert_eq!(
        navd88.geoid_models[0]
            .interpolation_crs
            .as_ref()
            .map(|crs| crs.name()),
        Some("NAD83(2011)")
    );
    assert!(navd88.geoid_models[0].identifiers.is_empty());
    assert_eq!(navd88.geoid_models[1].identifiers[0].code, "6326");
    assert!(navd88.geoid_models[1].interpolation_crs.is_none());
}

#[test]
fn bound_crs_of_a_vertical_crs_in_metres_transforms_from_that_crs() {
    let Crs::Bound(bound) = fixture("NAVD88 height BoundCRS with a geoid grid") else {
        panic!("the geoid grid fixture is a BoundCRS");
    };
    assert!(matches!(*bound.source_crs, Crs::Vertical(_)));
    assert_eq!(bound.transformation.source_crs, bound.source_crs);
    assert!(matches!(
        &bound.transformation.parameter_values[0].value,
        ParameterValue::Filename(filename) if filename == "us_noaa_g2018u0.tif"
    ));
}

#[test]
fn engineering_crs_keeps_its_local_axes() {
    let Crs::Engineering(astra_minas) = fixture("EPSG:5800") else {
        panic!("EPSG:5800 is engineering");
    };
    assert_eq!(astra_minas.datum.name, "Astra Minas");
    let directions: Vec<AxisDirection> = astra_minas
        .coordinate_system
        .axes()
        .iter()
        .map(|axis| axis.direction)
        .collect();
    assert_eq!(directions, [AxisDirection::North, AxisDirection::West]);
    assert_eq!(astra_minas.coordinate_system.wkt2_type(), "Cartesian");
}

#[test]
fn datum_ensemble_members_take_the_registry_identifiers_projinfo_fills_in() {
    // projinfo -q -o PROJJSON EPSG:4326 without member ids, with the second member renamed and the third given the code 999999
    let crs = Crs::from_projjson(include_str!(
        "data/projjson/epsg_4326_ensemble_members_without_ids.json"
    ))
    .unwrap();
    // projinfo 9.9.0 @epsg_4326_ensemble_members_without_ids.json -o PROJJSON -q
    assert_eq!(
        crs.to_projjson(),
        include_str!("data/projjson/epsg_4326_ensemble_members_without_ids_projinfo.json")
            .trim_end_matches('\n')
    );
}

#[test]
fn datum_ensemble_without_members_takes_the_members_of_the_registry_ensemble_of_its_name() {
    // projinfo -q -o PROJJSON EPSG:4326 without the members of its datum ensemble
    let crs = Crs::from_projjson(include_str!(
        "data/projjson/epsg_4326_ensemble_without_members.json"
    ))
    .unwrap();
    // projinfo 9.9.0 @epsg_4326_ensemble_without_members.json -o PROJJSON -q
    assert_eq!(
        crs.to_projjson(),
        include_str!("data/projjson/epsg_4326_ensemble_without_members_projinfo.json")
            .trim_end_matches('\n')
    );
}

#[test]
fn datum_ensemble_member_named_as_a_vertical_datum_is_refused_as_projinfo_refuses_it() {
    // projinfo -q -o PROJJSON EPSG:4326 without member ids, with the second member named as the vertical datum EPSG:1027
    let error = Crs::from_projjson(include_str!(
        "data/projjson/epsg_4326_ensemble_member_named_as_vertical_datum.json"
    ))
    .unwrap_err();
    // projinfo 9.9.0 @epsg_4326_ensemble_member_named_as_vertical_datum.json prints "parsing of ... failed: ensemble should have consistent datum types"
    assert!(
        error
            .to_string()
            .contains("ensemble should have consistent datum types"),
        "{error}"
    );
}
