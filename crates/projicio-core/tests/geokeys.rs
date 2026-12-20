#![cfg(feature = "registry")]

use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::coordinate_system::AxisDirection;
use projicio_core::iso19111::{
    Criterion, Crs, GeoKey, GeoKeyDirectory, GeoKeyValue, WktDialect, WktLayout,
};

fn short(id: u16, value: u16) -> GeoKey {
    GeoKey {
        id,
        value: GeoKeyValue::Short(value),
    }
}

fn double(id: u16, value: f64) -> GeoKey {
    GeoKey {
        id,
        value: GeoKeyValue::Doubles(vec![value]),
    }
}

fn ascii(id: u16, text: &str) -> GeoKey {
    GeoKey {
        id,
        value: GeoKeyValue::Ascii(text.to_string()),
    }
}

fn codeless_lambert_93_keys() -> Vec<GeoKey> {
    // listgeo of gdal_translate -a_srs with EPSG:2154's WKT2 stripped of its ids, GDAL 3.12.4, without GTRasterTypeGeoKey
    vec![
        short(1024, 1),
        ascii(1026, "RGF93 v1 / Lambert-93"),
        short(2048, 32767),
        ascii(
            2049,
            "GCS Name = RGF93 v1|Ellipsoid = GRS 1980|Primem = Greenwich|",
        ),
        short(2050, 6171),
        short(2054, 9102),
        double(2057, 6378137.0),
        double(2059, 298.257222101),
        double(2061, 0.0),
        short(3072, 32767),
        short(3074, 32767),
        short(3075, 8),
        short(3076, 9001),
        double(3078, 49.0),
        double(3079, 44.0),
        double(3084, 3.0),
        double(3085, 46.5),
        double(3086, 700000.0),
        double(3087, 6600000.0),
    ]
}

const CODELESS_LAMBERT_93: &str = r#"PROJCRS["RGF93 v1 / Lambert-93",BASEGEOGCRS["RGF93 v1",DATUM["Reseau Geodesique Francais 1993 v1",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]]],CONVERSION["Lambert-93",METHOD["Lambert Conic Conformal (2SP)"],PARAMETER["Latitude of false origin",46.5,ANGLEUNIT["degree",0.0174532925199433]],PARAMETER["Longitude of false origin",3,ANGLEUNIT["degree",0.0174532925199433]],PARAMETER["Latitude of 1st standard parallel",49,ANGLEUNIT["degree",0.0174532925199433]],PARAMETER["Latitude of 2nd standard parallel",44,ANGLEUNIT["degree",0.0174532925199433]],PARAMETER["Easting at false origin",700000,LENGTHUNIT["metre",1]],PARAMETER["Northing at false origin",6600000,LENGTHUNIT["metre",1]]],CS[Cartesian,2],AXIS["easting (X)",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["northing (Y)",north,ORDER[2],LENGTHUNIT["metre",1]]]"#;

#[test]
fn codeless_crs_writes_the_user_defined_keys_gdal_writes() {
    let crs = Crs::from_wkt(CODELESS_LAMBERT_93).unwrap();
    let keys = crs.to_geokeys().unwrap().unwrap();
    assert_eq!(keys.keys, codeless_lambert_93_keys());
}

#[test]
fn geographic_3d_crs_code_writes_the_keys_gdal_writes() {
    // listgeo of gdal_translate -a_srs EPSG:4979, GDAL 3.13.3, without GTRasterTypeGeoKey
    let keys = create_coordinate_reference_system(4979)
        .unwrap()
        .to_geokeys()
        .unwrap()
        .unwrap();
    assert_eq!(
        keys.keys,
        vec![short(1024, 2), short(2048, 4326), short(4096, 4979)]
    );
}

const CODELESS_TWD97_3D: &str = r#"GEOGCRS["TWD97",DATUM["Taiwan Datum 1997",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1,ID["EPSG",9001]]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]],CS[ellipsoidal,3],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],AXIS["ellipsoidal height (h)",up,ORDER[3],LENGTHUNIT["metre",1,ID["EPSG",9001]]],USAGE[SCOPE["Geodesy."],AREA["Taiwan, Republic of China - onshore and offshore - Taiwan Island, Penghu (Pescadores) Islands."],BBOX[17.36,114.32,26.96,123.61]]]"#;

#[test]
fn codeless_geographic_3d_crs_writes_the_user_defined_keys_gdal_writes() {
    // listgeo of gdal_translate -a_srs with EPSG:3823's WKT2 stripped of its ids, GDAL 3.13.3, without GTRasterTypeGeoKey
    let keys = Crs::from_wkt(CODELESS_TWD97_3D)
        .unwrap()
        .to_geokeys()
        .unwrap()
        .unwrap();
    assert_eq!(
        keys.keys,
        vec![
            short(1024, 2),
            short(2048, 32767),
            ascii(
                2049,
                "GCS Name = TWD97|Ellipsoid = GRS 1980|Primem = Greenwich|"
            ),
            short(2050, 1026),
            short(2054, 9102),
            double(2057, 6378137.0),
            double(2059, 298.257222101),
            double(2061, 0.0),
        ]
    );
}

#[test]
fn projected_crs_code_without_a_wkt1_form_writes_the_keys_gdal_writes() {
    // listgeo of gdal_translate -a_srs EPSG:6244, GDAL 3.13.3, without GTRasterTypeGeoKey
    let keys = create_coordinate_reference_system(6244)
        .unwrap()
        .to_geokeys()
        .unwrap()
        .unwrap();
    assert_eq!(
        keys.keys,
        vec![
            short(1024, 1),
            ascii(1026, "MAGNA-SIRGAS / Arauca urban grid"),
            short(2054, 9102),
            short(3072, 6244),
            short(3076, 9001),
        ]
    );
}

#[test]
fn codeless_pseudo_mercator_writes_its_esri_pe_string_with_a_user_defined_model_type() {
    let wkt = create_coordinate_reference_system(3857)
        .unwrap()
        .to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
        .unwrap()
        .replace(",ID[\"EPSG\",3857]", "");
    assert!(!wkt.contains("3857"));
    let keys = Crs::from_wkt(&wkt).unwrap().to_geokeys().unwrap().unwrap();
    // listgeo of gdal_translate -a_srs with EPSG:3857's WKT2 stripped of its ids shows GTModelTypeGeoKey User-Defined, GDAL 3.13.3
    assert!(keys.keys.contains(&short(1024, 32767)));
    assert!(keys.keys.iter().any(|key| key.id == 3073
        && matches!(&key.value, GeoKeyValue::Ascii(text) if text.starts_with("ESRI PE String = "))));
}

#[test]
fn user_defined_keys_read_as_the_epsg_crs_gdal_finds_by_name() {
    let crs = Crs::from_geokeys(&GeoKeyDirectory {
        keys: codeless_lambert_93_keys(),
    })
    .unwrap();
    let epsg = create_coordinate_reference_system(2154).unwrap();
    assert_eq!(crs.identifiers(), epsg.identifiers());
    assert!(crs.is_equivalent_to(&epsg, Criterion::Equivalent));
}

#[test]
fn projected_crs_code_alone_reads_as_the_registry_crs() {
    // listgeo of gdal_translate -a_srs EPSG:32631, GDAL 3.12.4
    let keys = GeoKeyDirectory {
        keys: vec![
            short(1024, 1),
            short(1025, 1),
            ascii(1026, "WGS 84 / UTM zone 31N"),
            ascii(2049, "WGS 84"),
            short(2054, 9102),
            short(3072, 32631),
            short(3076, 9001),
        ],
    };
    let crs = Crs::from_geokeys(&keys).unwrap();
    assert_eq!(crs, create_coordinate_reference_system(32631).unwrap());
}

#[test]
fn custom_lambert_in_us_survey_feet_reads_as_gdal_reads_it() {
    // listgeo and gdalsrsinfo -o wkt2_2019 of gdal_create -a_srs "+proj=lcc ... +units=us-ft", GDAL 3.12.4
    let keys = GeoKeyDirectory {
        keys: vec![
            short(1024, 1),
            short(1025, 1),
            ascii(1026, "unknown"),
            short(2048, 32767),
            ascii(2049, "GCS Name = unknown|Primem = Greenwich|"),
            short(2050, 6326),
            short(2054, 9102),
            double(2057, 6378137.0),
            double(2059, 298.257223563),
            double(2061, 0.0),
            short(3072, 32767),
            short(3074, 32767),
            short(3075, 8),
            short(3076, 9003),
            double(3078, 25.0),
            double(3079, 60.0),
            double(3084, -100.0),
            double(3085, 42.5),
            double(3086, 0.0),
            double(3087, 0.0),
        ],
    };
    let gdal = Crs::from_wkt(
        r#"PROJCRS["unknown",BASEGEOGCRS["unknown",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ID["EPSG",6326]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]]],CONVERSION["Lambert Conic Conformal (2SP)",METHOD["Lambert Conic Conformal (2SP)",ID["EPSG",9802]],PARAMETER["Latitude of false origin",42.5,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8821]],PARAMETER["Longitude of false origin",-100,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8822]],PARAMETER["Latitude of 1st standard parallel",25,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8823]],PARAMETER["Latitude of 2nd standard parallel",60,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8824]],PARAMETER["Easting at false origin",0,LENGTHUNIT["metre",1],ID["EPSG",8826]],PARAMETER["Northing at false origin",0,LENGTHUNIT["metre",1],ID["EPSG",8827]]],CS[Cartesian,2],AXIS["easting",east,ORDER[1],LENGTHUNIT["US survey foot",0.304800609601219,ID["EPSG",9003]]],AXIS["northing",north,ORDER[2],LENGTHUNIT["US survey foot",0.304800609601219,ID["EPSG",9003]]]]"#,
    )
    .unwrap();
    let crs = Crs::from_geokeys(&keys).unwrap();
    assert_eq!(crs.name(), "unknown");
    assert!(crs.is_equivalent_to(&gdal, Criterion::Equivalent));
}

const MOLLWEIDE_ESRI_WKT: &str = r#"PROJCS["World_Mollweide",GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Mollweide"],PARAMETER["False_Easting",0.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",0.0],UNIT["Meter",1.0]]"#;

#[test]
fn projection_without_a_geotiff_code_writes_the_esri_pe_string_gdal_writes() {
    // listgeo of gdal_create -a_srs with this WKT, GDAL 3.13.3, without GTRasterTypeGeoKey
    let keys = Crs::from_wkt(MOLLWEIDE_ESRI_WKT)
        .unwrap()
        .to_geokeys()
        .unwrap()
        .unwrap();
    assert_eq!(
        keys.keys,
        vec![
            short(1024, 32767),
            ascii(1026, "World_Mollweide"),
            short(2048, 32767),
            ascii(2049, "GCS Name = WGS 84|Primem = Greenwich|"),
            short(2050, 6326),
            short(2054, 9102),
            double(2057, 6378137.0),
            double(2059, 298.257223563),
            double(2061, 0.0),
            ascii(3073, &format!("ESRI PE String = {MOLLWEIDE_ESRI_WKT}")),
            short(3076, 9001),
        ]
    );
}

#[test]
fn crs_without_a_wkt1_form_has_no_geokeys() {
    // gdal_create -a_srs "+proj=eqearth +datum=WGS84" writes no geokeys and the CRS to the .aux.xml, GDAL 3.13.3
    let crs = Crs::from_user_input("+proj=eqearth +datum=WGS84 +type=crs").unwrap();
    assert!(crs.to_geokeys().unwrap().is_none());
}

#[test]
fn geographic_crs_code_reads_its_datum_name_in_the_wkt1_form_gdal_reads() {
    // listgeo and the WKT2 GDAL reads of gdal_translate -a_srs EPSG:4266, GDAL 3.13.3, without GTRasterTypeGeoKey
    let keys = GeoKeyDirectory {
        keys: vec![
            short(1024, 2),
            short(2048, 4266),
            ascii(2049, "M'poraloko"),
            short(2054, 9102),
            double(2057, 6378249.2),
            double(2059, 293.466021293627),
        ],
    };
    let crs = Crs::from_geokeys(&keys).unwrap();
    let geographic = crs.extract_geographic_crs().unwrap();
    assert_eq!(geographic.datum().as_reference_frame().name, "M_poraloko");
    let codes: Vec<&str> = crs
        .identifiers()
        .iter()
        .map(|identifier| identifier.code.as_str())
        .collect();
    assert_eq!(codes, ["4266"]);
}

const PARIS_GRAD_CITATION: &str =
    "GCS Name = NTF (Paris)|Ellipsoid = Clarke 1880 (IGN)|Primem = Paris|AUnits = grad|";

fn paris_grad_geographic_keys() -> Vec<GeoKey> {
    vec![
        short(2048, 32767),
        ascii(2049, PARIS_GRAD_CITATION),
        short(2050, 6807),
        short(2054, 9105),
        double(2057, 6378249.2),
        double(2059, 293.466021293627),
        double(2061, 0.0367131099511385),
    ]
}

fn prime_meridian_in_grad(crs: &Crs) -> f64 {
    let prime_meridian = crs
        .extract_geographic_crs()
        .unwrap()
        .datum()
        .as_reference_frame()
        .prime_meridian;
    assert_eq!(prime_meridian.name, "Paris");
    assert_eq!(prime_meridian.longitude.unit.name, "grad");
    prime_meridian.longitude.value
}

#[test]
fn codeless_paris_grad_geographic_crs_reads_its_prime_meridian_as_gdal_does() {
    // listgeo and the WKT2 GDAL reads of gdal_translate -a_srs with EPSG:4807's WKT2 stripped of its ids, GDAL 3.13.3, without GTRasterTypeGeoKey
    let mut keys = vec![short(1024, 2)];
    keys.extend(paris_grad_geographic_keys());
    let crs = Crs::from_geokeys(&GeoKeyDirectory { keys }).unwrap();
    let gdal = Crs::from_wkt(
        r#"GEOGCRS["NTF (Paris)",DATUM["Nouvelle Triangulation Francaise (Paris)",ELLIPSOID["Clarke 1880 (IGN)",6378249.2,293.466021293627,LENGTHUNIT["metre",1]],ID["EPSG",6807]],PRIMEM["Paris",0.0330417989560247,ANGLEUNIT["grad",0.015707963267949,ID["EPSG",9105]]],CS[ellipsoidal,2],AXIS["latitude",north,ORDER[1],ANGLEUNIT["grad",0.015707963267949,ID["EPSG",9105]]],AXIS["longitude",east,ORDER[2],ANGLEUNIT["grad",0.015707963267949,ID["EPSG",9105]]]]"#,
    )
    .unwrap();
    assert!((prime_meridian_in_grad(&crs) - 0.0330417989560247).abs() < 1e-15);
    assert!(crs.is_equivalent_to(&gdal, Criterion::Equivalent));
}

#[test]
fn codeless_paris_grad_projected_crs_reads_its_prime_meridian_as_gdal_does() {
    // listgeo and the WKT2 GDAL reads of gdal_translate -a_srs with EPSG:27572's WKT2 stripped of its ids, GDAL 3.13.3, without GTRasterTypeGeoKey
    let mut keys = vec![short(1024, 1), ascii(1026, "NTF (Paris) / Lambert zone II")];
    keys.extend(paris_grad_geographic_keys());
    keys.extend([
        short(3072, 32767),
        short(3074, 32767),
        short(3075, 9),
        short(3076, 9001),
        double(3080, 0.0),
        double(3081, 52.0),
        double(3082, 600000.0),
        double(3083, 2200000.0),
        double(3092, 0.99987742),
    ]);
    let crs = Crs::from_geokeys(&GeoKeyDirectory { keys }).unwrap();
    let gdal = Crs::from_wkt(
        r#"PROJCRS["NTF (Paris) / Lambert zone II",BASEGEOGCRS["NTF (Paris)",DATUM["Nouvelle Triangulation Francaise (Paris)",ELLIPSOID["Clarke 1880 (IGN)",6378249.2,293.466021293627,LENGTHUNIT["metre",1]],ID["EPSG",6807]],PRIMEM["Paris",0.0330417989560247,ANGLEUNIT["grad",0.015707963267949,ID["EPSG",9105]]]],CONVERSION["unnamed",METHOD["Lambert Conic Conformal (1SP)",ID["EPSG",9801]],PARAMETER["Latitude of natural origin",52,ANGLEUNIT["grad",0.015707963267949],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",0,ANGLEUNIT["grad",0.015707963267949],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.99987742,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",600000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",2200000,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["easting",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["northing",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
    )
    .unwrap();
    assert!((prime_meridian_in_grad(&crs) - 0.0330417989560247).abs() < 1e-15);
    assert!(crs.is_equivalent_to(&gdal, Criterion::Equivalent));
}

#[test]
fn grad_projected_crs_code_keeps_its_northing_easting_axes() {
    // listgeo and the WKT2 GDAL reads of gdal_translate -a_srs EPSG:29701, GDAL 3.13.3, without GTRasterTypeGeoKey
    let keys = GeoKeyDirectory {
        keys: vec![
            short(1024, 1),
            ascii(1026, "Tananarive (Paris) / Laborde Grid"),
            ascii(2049, "Tananarive (Paris)"),
            short(2054, 9105),
            short(3072, 29701),
            short(3076, 9001),
        ],
    };
    let crs = Crs::from_geokeys(&keys).unwrap();
    let gdal = Crs::from_wkt(
        r#"PROJCRS["Tananarive (Paris) / Laborde Grid",BASEGEOGCRS["Tananarive (Paris)",DATUM["Tananarive 1925 (Paris)",ELLIPSOID["International 1924",6378388,297,LENGTHUNIT["metre",1]]],PRIMEM["Paris",2.5969213,ANGLEUNIT["grad",0.0157079632679489]],ID["EPSG",4810]],CONVERSION["unnamed",METHOD["Laborde Oblique Mercator",ID["EPSG",9813]],PARAMETER["Latitude of projection centre",-21,ANGLEUNIT["grad",0.0157079632679489],ID["EPSG",8811]],PARAMETER["Longitude of projection centre",49,ANGLEUNIT["grad",0.0157079632679489],ID["EPSG",8812]],PARAMETER["Azimuth at projection centre",21,ANGLEUNIT["grad",0.0157079632679489],ID["EPSG",8813]],PARAMETER["Scale factor at projection centre",0.9995,SCALEUNIT["unity",1],ID["EPSG",8815]],PARAMETER["False easting",400000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",800000,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["northing",north,ORDER[1],LENGTHUNIT["metre",1]],AXIS["easting",east,ORDER[2],LENGTHUNIT["metre",1]],ID["EPSG",29701]]"#,
    )
    .unwrap();
    let Crs::Projected(projected) = &crs else {
        panic!("EPSG:29701 reads as {crs:?}");
    };
    let directions: Vec<AxisDirection> = projected
        .coordinate_system
        .axes
        .iter()
        .map(|axis| axis.direction)
        .collect();
    assert_eq!(directions, [AxisDirection::North, AxisDirection::East]);
    assert!(crs.is_equivalent_to(&gdal, Criterion::Equivalent));
}

#[test]
fn longitude_latitude_geographic_crs_code_reads_in_latitude_longitude_order() {
    // listgeo and the WKT2 GDAL reads of gdal_translate -a_srs EPSG:7035, GDAL 3.13.3, without GTRasterTypeGeoKey
    let keys = GeoKeyDirectory {
        keys: vec![
            short(1024, 2),
            short(2048, 7035),
            ascii(2049, "RGSPM06 (lon-lat)"),
            short(2054, 9102),
            double(2057, 6378137.0),
            double(2059, 298.257222101),
        ],
    };
    let crs = Crs::from_geokeys(&keys).unwrap();
    let geographic = crs.extract_geographic_crs().unwrap();
    let directions: Vec<AxisDirection> = geographic
        .coordinate_system()
        .axes
        .iter()
        .map(|axis| axis.direction)
        .collect();
    assert_eq!(directions, [AxisDirection::North, AxisDirection::East]);
    let codes: Vec<&str> = crs
        .identifiers()
        .iter()
        .map(|identifier| identifier.code.as_str())
        .collect();
    assert_eq!(codes, ["7035"]);
}

#[test]
fn codeless_projected_crs_reads_its_base_crs_in_longitude_latitude_order() {
    // listgeo and the PROJJSON GDAL reads of gdal_translate -a_srs with EPSG:3571's WKT2 stripped of its ids, GDAL 3.13.3, without GTRasterTypeGeoKey
    let keys = GeoKeyDirectory {
        keys: vec![
            short(1024, 1),
            ascii(1026, "WGS 84 / North Pole LAEA Bering Sea"),
            short(2048, 32767),
            ascii(2049, "GCS Name = WGS 84|Primem = Greenwich|"),
            short(2050, 6326),
            short(2054, 9102),
            double(2057, 6378137.0),
            double(2059, 298.257223563),
            double(2061, 0.0),
            short(3072, 32767),
            short(3074, 32767),
            short(3075, 10),
            short(3076, 9001),
            double(3082, 0.0),
            double(3083, 0.0),
            double(3088, 180.0),
            double(3089, 90.0),
        ],
    };
    let crs = Crs::from_geokeys(&keys).unwrap();
    let gdal = Crs::from_projjson(
        r#"{"$schema":"https://proj.org/schemas/v0.7/projjson.schema.json","type":"ProjectedCRS","name":"WGS 84 / North Pole LAEA Bering Sea","base_crs":{"type":"GeographicCRS","name":"WGS 84","datum":{"type":"GeodeticReferenceFrame","name":"World Geodetic System 1984","ellipsoid":{"name":"WGS 84","semi_major_axis":6378137,"inverse_flattening":298.257223563},"id":{"authority":"EPSG","code":6326}},"coordinate_system":{"subtype":"ellipsoidal","axis":[{"name":"Longitude","abbreviation":"lon","direction":"east","unit":"degree"},{"name":"Latitude","abbreviation":"lat","direction":"north","unit":"degree"}]}},"conversion":{"name":"Lambert Azimuthal Equal Area","method":{"name":"Lambert Azimuthal Equal Area","id":{"authority":"EPSG","code":9820}},"parameters":[{"name":"Latitude of natural origin","value":90,"unit":"degree","id":{"authority":"EPSG","code":8801}},{"name":"Longitude of natural origin","value":180,"unit":"degree","id":{"authority":"EPSG","code":8802}},{"name":"False easting","value":0,"unit":"metre","id":{"authority":"EPSG","code":8806}},{"name":"False northing","value":0,"unit":"metre","id":{"authority":"EPSG","code":8807}}]},"coordinate_system":{"subtype":"Cartesian","axis":[{"name":"Easting","abbreviation":"E","direction":"east","unit":"metre"},{"name":"Northing","abbreviation":"N","direction":"north","unit":"metre"}]}}"#,
    )
    .unwrap();
    let base_directions: Vec<AxisDirection> = crs
        .extract_geographic_crs()
        .unwrap()
        .coordinate_system()
        .axes
        .iter()
        .map(|axis| axis.direction)
        .collect();
    assert_eq!(base_directions, [AxisDirection::East, AxisDirection::North]);
    assert!(crs.is_equivalent_to(&gdal, Criterion::Equivalent));
}

#[test]
fn temporal_crs_has_no_geokeys_and_a_compound_crs_writes_its_geographic_crs_as_gdal_does() {
    for wkt in [
        include_str!("data/wkt/wkt2_2019/temporal_crs_count.wkt"),
        include_str!("data/wkt/wkt2_2019/parametric_crs.wkt"),
        include_str!("data/wkt/wkt2_2019/derived_temporal_crs.wkt"),
        include_str!("data/wkt/wkt2_2019/derived_parametric_crs.wkt"),
        include_str!("data/wkt/wkt2_2019/derived_engineering_crs.wkt"),
    ] {
        assert_eq!(Crs::from_wkt(wkt).unwrap().to_geokeys().unwrap(), None);
    }
    let compound = Crs::from_wkt(include_str!(
        "data/wkt/wkt2_2019/compound_crs_spatio_temporal.wkt"
    ))
    .unwrap();
    // the GeoKeyDirectory of a GTiff GDAL 3.13.3 writes with this CRS, without GTRasterTypeGeoKey
    assert_eq!(
        compound.to_geokeys().unwrap().unwrap().keys,
        [
            short(1024, 2),
            ascii(1026, "2D GPS position with civil time in ISO 8601 format"),
            short(2048, 32767),
            short(2050, 32767),
            short(2054, 9102),
            short(2056, 32767),
            double(2057, 6378137.0),
            double(2059, 298.257223563),
        ]
    );
}

#[test]
fn empty_directory_is_refused() {
    assert!(Crs::from_geokeys(&GeoKeyDirectory::default()).is_err());
}
