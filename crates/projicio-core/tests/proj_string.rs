#![cfg(feature = "registry")]

use std::path::Path;

use projicio_core::horizontal_shift_grid;
use projicio_core::iso19111::authority_factory::{
    create_coordinate_operation, create_coordinate_reference_system,
};
use projicio_core::iso19111::{CoordinateOperation, Criterion, Crs, WktDialect, WktLayout};
use projicio_core::operation_factory::{
    CandidateOperation, CandidateOperations, ProjPipeline, proj_string_text,
};
use projicio_core::registry::OperationCode;
use projicio_core::{Coord3d, CrsToCrsOptions, Error, ProjErrorCode, Transform};

#[test]
fn proj_strings_read_as_projinfo_reads_them() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/proj_string");
    let mut differing = Vec::new();
    for line in include_str!("data/proj_string/strings.tsv").lines() {
        let (name, proj_string) = line.split_once('\t').unwrap();
        let projjson = std::fs::read_to_string(fixtures.join(format!("{name}.json"))).unwrap();
        let expected = Crs::from_projjson(&projjson).unwrap();
        let read = Crs::from_proj_string(proj_string)
            .unwrap_or_else(|error| panic!("{name}: {proj_string} raised {error}"));
        if !read.is_equivalent_to(&expected, Criterion::Equivalent) {
            differing.push(name);
        }
    }
    assert!(differing.is_empty(), "differ from projinfo: {differing:?}");
}

fn converted(source: &str, target: &str, point: [f64; 3]) -> [f64; 3] {
    let converted = Transform::new(source, target)
        .and_then(|transform| transform.convert(Coord3d::new(point[0], point[1], point[2])))
        .unwrap_or_else(|error| panic!("{source} to {target}: {error}"));
    [converted.x, converted.y, converted.z]
}

fn assert_close(actual: [f64; 3], expected: [f64; 3], tolerance: f64) {
    let close = actual
        .iter()
        .zip(expected)
        .all(|(actual, expected)| (actual - expected).abs() <= tolerance);
    assert!(
        close,
        "{actual:?} is not within {tolerance} of {expected:?}"
    );
}

#[test]
fn operations_through_a_projected_proj_string_extension_run_it() {
    // proj990.sh cs2cs -d 12 prints 4.849604715365 49.578079305856 at 200000 5500000, and 4.849604715229 49.578079306339 without +algo=evenden_snyder
    let extension = "+proj=tmerc +algo=evenden_snyder +lat_0=0 +lon_0=9 +k=0.9996 +x_0=500000 +ellps=GRS80 +units=m";
    let point = converted(
        extension,
        "+proj=longlat +ellps=GRS80",
        [200_000.0, 5_500_000.0, 0.0],
    );
    assert_close(point, [4.849604715365, 49.578079305856, 0.0], 1e-12);
}

#[test]
fn operations_through_geographic_and_geocentric_proj_string_extensions_run_them() {
    // proj990.sh cs2cs -d 9 at 12 50 0 and at 1000000 2000000 3000000
    let geographic = "+proj=longlat +ellps=GRS80 +lon_0=10 +type=crs";
    let utm = converted(geographic, "EPSG:32632", [12.0, 50.0, 0.0]);
    assert_close(utm, [1430226.7801842, 5620112.89047953, 0.0], 1e-6);
    let geocentric = "+proj=geocent +ellps=GRS80 +lon_0=5 +type=crs";
    let wgs84 = converted(
        geocentric,
        "EPSG:4978",
        [1_000_000.0, 2_000_000.0, 3_000_000.0],
    );
    assert_close(wgs84, [821883.212582, 2079545.138894, 3000000.261602], 1e-6);
}

#[test]
fn the_operation_through_a_proj_string_extension_writes_projinfos_pipeline() {
    // proj990.sh projinfo -s EPSG:2263 -t "+proj=longlat +ellps=GRS80 +lon_0=10 +type=crs" -o PROJ -q --single-line
    let source = create_coordinate_reference_system(2263).unwrap();
    let target = Crs::from_proj_string("+proj=longlat +ellps=GRS80 +lon_0=10 +type=crs").unwrap();
    let operations = CandidateOperations::new(&source, &target).unwrap();
    let operations: Vec<&CandidateOperation> = operations.operations().collect();
    let [operation] = operations.as_slice() else {
        panic!("{} operations", operations.len());
    };
    assert_eq!(
        operation.name(),
        "Transformation from NAD83 / New York Long Island (ftUS) to unknown"
    );
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +inv +proj=lcc +lat_0=40.1666666666667 +lon_0=-74 +lat_1=41.0333333333333 +lat_2=40.6666666666667 +x_0=300000 +y_0=0 +ellps=GRS80 +units=us-ft +step +proj=longlat +ellps=GRS80 +lon_0=10 +step +proj=unitconvert +xy_in=rad +xy_out=deg"
    );
}

#[test]
fn wkt1_writes_the_proj_string_a_geographic_crs_keeps() {
    // proj990.sh projinfo "+proj=longlat +ellps=GRS80 +lat_ts=5 +k=2 +type=crs" -o WKT1_GDAL keeps +k, which pj_init reads, and drops +lat_ts
    assert!(matches!(
        Crs::from_proj_string("+proj=longlat +ellps=GRS80 +lat_ts=5 +k=2 +type=crs"),
        Err(Error::UnreadProjStringParameters { parameters, .. }) if parameters == ["lat_ts"]
    ));
    let crs = Crs::from_proj_string("+proj=longlat +ellps=GRS80 +k=2 +type=crs").unwrap();
    let wkt = crs
        .to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
        .unwrap();
    assert!(
        wkt.ends_with(r#"EXTENSION["PROJ4","+proj=longlat +ellps=GRS80 +k=2"]]"#),
        "{wkt}"
    );
}

#[test]
fn tmerc_approx_runs_evenden_snyder_and_wkt1_writes_it() {
    // echo "12 47" | proj990.sh cs2cs -d 6 EPSG:4258 "proj=tmerc approx lon_0=9 ellps=GRS80 type=crs" prints 4445792.388695 1672307.202519, and 4446081.781844 1672634.354904 without approx
    let target = "+proj=tmerc +approx +lon_0=9 +ellps=GRS80 +type=crs";
    let point = converted("EPSG:4258", target, [47.0, 12.0, 0.0]);
    assert_close(point, [4445792.388695, 1672307.202519, 0.0], 1e-6);
    // proj990.sh projinfo on the same string -o WKT1_GDAL
    let wkt = Crs::from_proj_string(target)
        .unwrap()
        .to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
        .unwrap();
    assert!(
        wkt.ends_with(r#"EXTENSION["PROJ4","+proj=tmerc +approx +lat_0=0 +lon_0=9 +k=1 +x_0=0 +y_0=0 +ellps=GRS80 +units=m +no_defs"]]"#),
        "{wkt}"
    );
}

#[test]
fn tmerc_algo_auto_runs_poder_engsager_near_the_central_meridian() {
    let auto = converted(
        "EPSG:4258",
        "+proj=tmerc +algo=auto +lon_0=9 +ellps=GRS80 +type=crs",
        [10.0, 47.0, 0.0],
    );
    let exact = converted(
        "EPSG:4258",
        "+proj=tmerc +algo=poder_engsager +lon_0=9 +ellps=GRS80 +type=crs",
        [10.0, 47.0, 0.0],
    );
    assert_eq!(auto, exact);
}

#[test]
fn utm_approx_runs_its_extension_and_wkt1_writes_it() {
    // echo "12 47" | proj990.sh cs2cs -d 6 EPSG:4258 "proj=utm zone=32 approx ellps=GRS80 type=crs" prints 4944014.071739 1671638.279638, and 4944303.349132 1671965.301162 without approx
    let target = "+proj=utm +zone=32 +approx +ellps=GRS80 +type=crs";
    let point = converted("EPSG:4258", target, [47.0, 12.0, 0.0]);
    assert_close(point, [4944014.071739, 1671638.279638, 0.0], 1e-6);
    // proj990.sh projinfo on the same string -o WKT1_GDAL
    let wkt = Crs::from_proj_string(target)
        .unwrap()
        .to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
        .unwrap();
    assert!(
        wkt.ends_with(r#"EXTENSION["PROJ4","+proj=utm +zone=32 +approx +ellps=GRS80"]]"#),
        "{wkt}"
    );
}

#[test]
fn conversions_with_no_epsg_projection_run_their_proj_string() {
    // echo "12 47" | proj990.sh cs2cs -d 6 EPSG:4258 on each string without the leading +
    let expected = [
        (
            "+proj=robin +ellps=GRS80 +type=crs",
            [4411774.113519, 1283423.066989],
        ),
        (
            "+proj=moll +ellps=GRS80 +type=crs",
            [4646666.172953, 1479576.905500],
        ),
        (
            "+proj=stere +lat_0=45 +lon_0=10 +k=0.9 +ellps=GRS80 +type=crs",
            [3970014.364793, -2724633.442807],
        ),
        (
            "+proj=omerc +lat_1=40 +lon_1=10 +lat_2=45 +lon_2=15 +ellps=GRS80 +type=crs",
            [7165398.387777, 2678837.103191],
        ),
        (
            "+proj=ortho +f=0 +lat_0=45 +lon_0=10 +ellps=GRS80 +type=crs",
            [3754579.134979, -2585469.159527],
        ),
        (
            "+proj=peirce_q +ellps=GRS80 +type=crs",
            [8016436.783635, -7343293.730603],
        ),
        (
            "+proj=bertin1953 +ellps=GRS80 +type=crs",
            [2871862.356178, -2697188.338760],
        ),
        (
            "+proj=bonne +lat_1=30 +ellps=GRS80 +type=crs",
            [4988190.167402, -1002031.851863],
        ),
        (
            "+proj=eqdc +lat_1=20 +lat_2=60 +ellps=GRS80 +type=crs",
            [5139795.465670, 2685788.743649],
        ),
    ];
    for (target, [x, y]) in expected {
        let point = converted("EPSG:4258", target, [47.0, 12.0, 0.0]);
        assert_close(point, [x, y, 0.0], 1e-6);
    }
}

#[test]
fn init_registry_crs_read_as_projinfo_reads_them_under_proj4_init_rules() {
    // PROJ_USE_PROJ4_INIT_RULES=YES proj990.sh projinfo on each string -o WKT2_2019 --single-line
    let expected = [
        (
            "+init=epsg:2193",
            r#"PROJCRS["NZGD2000 / New Zealand Transverse Mercator 2000",BASEGEOGCRS["NZGD2000",DATUM["New Zealand Geodetic Datum 2000",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4167]],CONVERSION["New Zealand Transverse Mercator 2000",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",173,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",1600000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",10000000,LENGTHUNIT["metre",1],ID["EPSG",8807]],ID["EPSG",19971]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]],USAGE[SCOPE["unknown"],AREA["New Zealand - North Island, South Island, Stewart Island - onshore."],BBOX[-47.33,166.37,-34.1,178.63]]]"#,
        ),
        (
            "+init=epsg:4326 +lon_0=10",
            r#"GEOGCRS["unknown",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ID["EPSG",6326]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]],CS[ellipsoidal,2],AXIS["longitude",east,ORDER[1],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],AXIS["latitude",north,ORDER[2],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],REMARK["PROJ CRS string: +proj=longlat +lon_0=10 +datum=WGS84 +no_defs"]]"#,
        ),
        (
            "+title=mine +init=IGNF:LAMB93",
            r#"PROJCRS["mine",BASEGEOGCRS["RGF93 geographiques (dms)",DATUM["Reseau Geodesique Francais 1993 v1",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1]],ANCHOREPOCH[1993]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["IGNF","RGF93G"]],CONVERSION["LAMBERT-93",METHOD["Lambert Conic Conformal (2SP)",ID["EPSG",9802]],PARAMETER["Latitude of false origin",46.5,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8821]],PARAMETER["Longitude of false origin",3,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8822]],PARAMETER["Latitude of 1st standard parallel",44,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8823]],PARAMETER["Latitude of 2nd standard parallel",49,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8824]],PARAMETER["Easting at false origin",700000,LENGTHUNIT["metre",1],ID["EPSG",8826]],PARAMETER["Northing at false origin",6600000,LENGTHUNIT["metre",1],ID["EPSG",8827]],ID["IGNF","PRC014052"]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]],USAGE[SCOPE["unknown"],AREA["FRANCE METROPOLITAINE (CORSE COMPRISE)"],BBOX[41,-5.5,52,10]]]"#,
        ),
    ];
    for (proj_string, wkt) in expected {
        let crs = Crs::from_proj_string_with_proj4_init_rules(proj_string).unwrap();
        assert_eq!(
            crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
                .unwrap(),
            wkt,
            "{proj_string}"
        );
    }
}

#[test]
fn init_registry_crs_raise_without_proj4_init_rules() {
    // proj990.sh projinfo "+init=epsg:4326" fails with this message
    let error = Crs::from_proj_string("+init=epsg:4326").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("init=epsg:/init=IGNF: syntax not supported in non-PROJ4 emulation mode"),
        "{error}"
    );
}

#[test]
fn init_file_sections_read_as_projinfo_reads_them() {
    // proj990.sh projinfo "+init=nad27:3501 +type=crs" -o WKT1_GDAL --single-line
    let crs = Crs::from_proj_string("+init=nad27:3501 +type=crs").unwrap();
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
            .unwrap(),
        r#"PROJCS["unknown",GEOGCS["unknown",DATUM["North_American_Datum_1927",SPHEROID["Clarke 1866",6378206.4,294.978698213898,AUTHORITY["EPSG","7008"]],AUTHORITY["EPSG","6267"]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]]],PROJECTION["Lambert_Conformal_Conic_2SP"],PARAMETER["latitude_of_origin",35],PARAMETER["central_meridian",-98],PARAMETER["standard_parallel_1",36.7666666666667],PARAMETER["standard_parallel_2",35.5666666666667],PARAMETER["false_easting",609601.219202438],PARAMETER["false_northing",0],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AXIS["Easting",EAST],AXIS["Northing",NORTH]]"#
    );
}

#[test]
fn transforms_read_init_registry_crs_with_the_proj4_init_rules_option() {
    // echo "10 50" | proj990.sh cs2cs -d 6 "init=epsg:4326" "init=epsg:32632" prints 571666.447503 5539109.815299, cs2cs turning the rules on
    let options = CrsToCrsOptions {
        proj4_init_rules: true,
        ..CrsToCrsOptions::default()
    };
    let point = Transform::with_options("+init=epsg:4326", "+init=epsg:32632", options)
        .and_then(|transform| transform.convert(Coord3d::new(10.0, 50.0, 0.0)))
        .unwrap();
    assert_close(
        [point.x, point.y, point.z],
        [571666.447503, 5539109.815299, 0.0],
        1e-6,
    );
    assert!(Transform::new("+init=epsg:4326", "+init=epsg:32632").is_err());
}

#[test]
fn longlat_geoc_runs_through_the_geographic_crs_on_its_datum_as_cs2cs() {
    let source = Crs::from_proj_string("+proj=longlat +geoc +ellps=WGS84 +type=crs").unwrap();
    let operations =
        CandidateOperations::new(&source, &create_coordinate_reference_system(4326).unwrap())
            .unwrap();
    let operations: Vec<&CandidateOperation> = operations.operations().collect();
    let [operation] = operations.as_slice() else {
        panic!("{} operations", operations.len());
    };
    // proj990.sh projinfo -s "+proj=longlat +geoc +ellps=WGS84 +type=crs" -t EPSG:4326 -o PROJ --single-line
    assert_eq!(
        operation.name(),
        "Conversion from unknown to unknown (geographic) + Ballpark geographic offset from unknown (geographic) to WGS 84"
    );
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=geoc +ellps=WGS84 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // echo 10 20 | proj990.sh cs2cs -f %.9f "+proj=longlat +geoc +ellps=WGS84 +type=crs" EPSG:4326 prints 20.124006564 10.000000000
    assert_close(
        operation.convert([10.0, 20.0, 0.0]).unwrap(),
        [20.124_006_564, 10.0, 0.0],
        1e-9,
    );
}

#[test]
fn longlat_geoc_with_towgs84_runs_its_helmert_from_the_geographic_crs_on_its_datum_as_cs2cs() {
    let source =
        Crs::from_proj_string("+proj=longlat +geoc +ellps=intl +towgs84=-87,-98,-121 +type=crs")
            .unwrap();
    let operations =
        CandidateOperations::new(&source, &create_coordinate_reference_system(4326).unwrap())
            .unwrap();
    let operations: Vec<&CandidateOperation> = operations.operations().collect();
    let [operation] = operations.as_slice() else {
        panic!("{} operations", operations.len());
    };
    // proj990.sh projinfo -s "+proj=longlat +geoc +ellps=intl +towgs84=-87,-98,-121 +type=crs" -t EPSG:4326 -o PROJ --single-line
    assert_eq!(
        operation.name(),
        "Conversion from unknown to unknown (geographic) + Transformation from unknown to WGS84"
    );
    assert_eq!(
        proj_string_text(operation.operation()).unwrap(),
        "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=geoc +ellps=intl +step +proj=push +v_3 +step +proj=cart +ellps=intl +step +proj=helmert +x=-87 +y=-98 +z=-121 +step +inv +proj=cart +ellps=WGS84 +step +proj=pop +v_3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
    );
    // echo 10 20 | proj990.sh cs2cs -f %.9f "+proj=longlat +geoc +ellps=intl +towgs84=-87,-98,-121 +type=crs" EPSG:4326 prints 20.123294776 9.999221516
    assert_close(
        operation.convert([10.0, 20.0, 0.0]).unwrap(),
        [20.123_294_776, 9.999_221_516, 0.0],
        1e-9,
    );
}

#[test]
fn projected_geoc_runs_its_projection_on_the_spherical_planetocentric_base_as_cs2cs() {
    let geoc = "+proj=tmerc +lat_0=0 +lon_0=3 +k=0.9996 +x_0=500000 +y_0=0 +ellps=GRS80 +geoc +units=m +type=crs";
    let projected = Crs::from_proj_string(geoc).unwrap();
    let wgs84 = create_coordinate_reference_system(4326).unwrap();
    // proj990.sh projinfo -s "<geoc>" -t EPSG:4326 and -s EPSG:4326 -t "<geoc>", --summary and -o PROJ --single-line -q
    let cases = [
        (
            &projected,
            &wgs84,
            "Inverse of unknown + Conversion from unknown to unknown (geographic) + Ballpark geographic offset from unknown (geographic) to WGS 84",
            "+proj=pipeline +step +inv +proj=utm +zone=31 +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            // echo 500000 5000000 | proj990.sh cs2cs -f %.9f <geoc> +to EPSG:4326
            [500_000.0, 5_000_000.0, 0.0],
            [45.153_477_184, 3.0, 0.0],
        ),
        (
            &wgs84,
            &projected,
            "Ballpark geographic offset from WGS 84 to unknown (geographic) + Conversion from unknown (geographic) to unknown + unknown",
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=utm +zone=31 +ellps=GRS80",
            // echo 45 3 | proj990.sh cs2cs -f %.9f EPSG:4326 +to <geoc>
            [45.0, 3.0, 0.0],
            [500_000.000_000_001, 4_982_950.400_106_853, 0.0],
        ),
    ];
    for (source, target, name, proj_string, point, expected) in cases {
        let operations = CandidateOperations::new(source, target).unwrap();
        let operations: Vec<&CandidateOperation> = operations.operations().collect();
        let [operation] = operations.as_slice() else {
            panic!("{} operations", operations.len());
        };
        assert_eq!(operation.name(), name);
        assert_eq!(
            proj_string_text(operation.operation()).unwrap(),
            proj_string
        );
        assert_close(operation.convert(point).unwrap(), expected, 1e-9);
    }
}

const TOPOCENTRIC: &str =
    "+proj=topocentric +datum=WGS84 +X_0=-3982059.42 +Y_0=3331314.88 +Z_0=3692463.58";

#[test]
fn topocentric_reads_as_projinfo_reads_it() {
    // proj990.sh projinfo "<string> +units=us-ft +type=crs" -o WKT2_2019 -q --single-line
    let crs = Crs::from_proj_string(&format!("{TOPOCENTRIC} +units=us-ft +type=crs")).unwrap();
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
            .unwrap(),
        r#"PROJCRS["unknown",BASEGEODCRS["unknown",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ID["EPSG",6326]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]]],CONVERSION["unknown",METHOD["Geocentric/topocentric conversions",ID["EPSG",9836]],PARAMETER["Geocentric X of topocentric origin",-13064473.28045,LENGTHUNIT["US survey foot",0.304800609601219],ID["EPSG",8837]],PARAMETER["Geocentric Y of topocentric origin",10929488.9021333,LENGTHUNIT["US survey foot",0.304800609601219],ID["EPSG",8838]],PARAMETER["Geocentric Z of topocentric origin",12114357.5953833,LENGTHUNIT["US survey foot",0.304800609601219],ID["EPSG",8839]]],CS[Cartesian,3],AXIS["topocentric East (U)",east,ORDER[1],LENGTHUNIT["US survey foot",0.304800609601219,ID["EPSG",9003]]],AXIS["topocentric North (V)",north,ORDER[2],LENGTHUNIT["US survey foot",0.304800609601219,ID["EPSG",9003]]],AXIS["topocentric Up (W)",up,ORDER[3],LENGTHUNIT["US survey foot",0.304800609601219,ID["EPSG",9003]]]]"#
    );
}

#[test]
fn topocentric_runs_from_and_to_geographic_and_geocentric_crs_as_cct() {
    // proj990.sh cct -d 9 +proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=cart +ellps=WGS84 +step +proj=topocentric with the string's origin
    let topocentric = format!("{TOPOCENTRIC} +type=crs");
    let local = [-53057.643348325, -11267.908873238, -130.421227086];
    let geographic = [139.5, 35.5, 100.0];
    assert_close(
        converted("EPSG:4979", &topocentric, geographic),
        local,
        1e-6,
    );
    assert_close(
        converted(&topocentric, "EPSG:4979", local),
        geographic,
        1e-6,
    );
    assert_close(
        converted(
            "EPSG:4978",
            &topocentric,
            [-3982000.0, 3331400.0, 3692500.0],
        ),
        [-103.413638121, 24.347688279, 28.554802153],
        1e-6,
    );
}

#[test]
fn topocentric_in_feet_is_the_metre_result_in_feet() {
    // proj990.sh cs2cs prints -571105.435495 -272694.554490 47672238.351242, as it converts the geocentric coordinates to feet before the topocentric step
    let feet = converted(
        "EPSG:4979",
        &format!("{TOPOCENTRIC} +units=us-ft +type=crs"),
        [139.5, 35.5, 100.0],
    );
    let metres = [-53057.643348325, -11267.908873238, -130.421227086];
    assert_close(feet, metres.map(|value| value * 3937.0 / 1200.0), 1e-5);
}

#[test]
fn topocentric_origin_in_longitude_and_latitude_runs_from_a_geographic_crs() {
    // proj990.sh cct -d 9 with a cart step before +proj=topocentric, where cs2cs fails with "Mismatched units between step 2 and 3"
    let local = converted(
        "EPSG:4979",
        "+proj=topocentric +ellps=WGS84 +lon_0=5 +lat_0=55 +h_0=200 +type=crs",
        [5.01, 55.01, 250.0],
    );
    assert_close(local, [639.807142487, 1113.325586419, 49.870823079], 1e-6);
}

#[test]
fn topocentric_without_one_whole_origin_is_refused_as_projinfo_refuses_it() {
    // proj990.sh projinfo fails with errors 1026, 1026 and 1028
    for (origin, expected) in [
        ("", ProjErrorCode::InvalidOpMissingArg),
        ("+X_0=1", ProjErrorCode::InvalidOpMissingArg),
        (
            "+X_0=1 +lon_0=2",
            ProjErrorCode::InvalidOpMutuallyExclusiveArgs,
        ),
    ] {
        let text = format!("+proj=topocentric +datum=WGS84 {origin} +type=crs");
        let error = Crs::from_proj_string(&text).unwrap_err();
        assert!(
            matches!(&error, Error::Proj { code, .. } if *code == expected),
            "{text}: {error}"
        );
    }
}

#[test]
fn spherical_mercator_reads_as_method_1026_and_runs_as_cs2cs() {
    // proj990.sh projinfo on this string -o WKT2_2019 writes METHOD["Mercator (Spherical)",ID["EPSG",1026]], and cs2cs -f %.9f prints 729632.777065830 21078270.502920259 at 12 50
    let text =
        "+proj=merc +R_C +lat_0=0 +lon_0=10 +x_0=500 +y_0=7 +ellps=WGS84 +units=us-ft +type=crs";
    let Crs::Projected(crs) = Crs::from_proj_string(text).unwrap() else {
        panic!("not projected");
    };
    assert_eq!(crs.conversion.method.name, "Mercator (Spherical)");
    assert_close(
        converted("EPSG:4326", text, [12.0, 50.0, 0.0]),
        [729_632.777_065_83, 21_078_270.502_920_26, 0.0],
        1e-6,
    );
}

const LONGITUDE_FROM_10_EAST: &str = "+proj=longlat +ellps=GRS80 +lon_0=10 +type=crs";

#[test]
fn web_mercator_in_feet_keeps_its_unit_in_its_proj_string() {
    // proj990.sh projinfo on this string -o WKT1_GDAL ends with the extension, and cs2cs -f %.12f to the longlat CRS prints 0.952281848549 47.934784759590
    let extension = "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=us-ft +nadgrids=@null +wktext +no_defs";
    let wkt = Crs::from_proj_string(extension)
        .unwrap()
        .to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
        .unwrap();
    assert!(
        wkt.ends_with(&format!(r#"EXTENSION["PROJ4","{extension}"]]"#)),
        "{wkt}"
    );
    assert_close(
        converted(
            extension,
            LONGITUDE_FROM_10_EAST,
            [4_000_000.0, 20_000_000.0, 0.0],
        ),
        [0.952281848549, 47.934784759590, 0.0],
        1e-11,
    );
}

#[test]
fn compound_crs_run_to_a_crs_that_keeps_its_proj_string() {
    // proj990.sh cs2cs -f %.12f EPSG:7415 at 155100 463200 50
    assert_close(
        converted(
            "EPSG:7415",
            LONGITUDE_FROM_10_EAST,
            [155_100.0, 463_200.0, 50.0],
        ),
        [-4.610899579205, 52.157958342432, 50.0],
        1e-11,
    );
    // proj990.sh cct -d 12 with a unitconvert from degrees before projinfo's pipeline, which reads the degrees of NAD83 as radians
    assert_close(
        converted(
            "EPSG:4269+6360",
            LONGITUDE_FROM_10_EAST,
            [-100.0, 49.0, 100.0],
        ),
        [-110.0, 49.0, 30.480060960122],
        1e-11,
    );
}

#[test]
fn compound_crs_with_a_kept_proj_string_picks_its_operation_by_area_as_cs2cs() {
    // proj990.sh cs2cs -d 9 "$(cat utm_17_keeping_utm_18_navd88.wkt)" EPSG:4267, whose areas of use the kept zone 18 places and the zone 17 conversion does not
    let compound = include_str!("data/proj_string/utm_17_keeping_utm_18_navd88.wkt");
    for (point, [latitude, longitude, height]) in [
        (
            [500_000.0, 4_000_000.0, 10.0],
            [36.144616770, -75.000366400, 9.999963612],
        ),
        (
            [500_000.0, 5_500_000.0, 10.0],
            [49.652450992, -75.000279179, 9.999939199],
        ),
        (
            [500_000.0, 2_500_000.0, 10.0],
            [22.606856804, -75.0, 9.999984554],
        ),
    ] {
        assert_close(
            converted(compound, "EPSG:4267", point),
            [longitude, latitude, height],
            2e-9,
        );
    }
    // proj990.sh cs2cs -d 9 EPSG:4267 "$(cat utm_17_keeping_utm_18_navd88.wkt)" at 36.1447 -75 10 and 50 -75 10
    for (latitude, expected) in [
        (36.1447, [500032.963472633, 4000009.23154295, 10.000036386]),
        (50.0, [500020.152669863, 5538641.144726613, 10.000061425]),
    ] {
        assert_close(
            converted("EPSG:4267", compound, [-75.0, latitude, 10.0]),
            expected,
            1e-6,
        );
    }
}

#[test]
fn bound_and_derived_crs_run_the_proj_string_their_base_keeps_as_cs2cs() {
    let compound = include_str!("data/proj_string/utm_17_keeping_utm_18_navd88.wkt");
    let start = compound.find("PROJCRS[").unwrap();
    let end = compound.find(",\n    VERTCRS[").unwrap();
    let projected = &compound[start..end];
    let bound = format!(
        r#"{}BOUNDCRS[SOURCECRS[{projected}],TARGETCRS[GEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563]],CS[ellipsoidal,2],AXIS["latitude",north],AXIS["longitude",east],ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",4326]]],ABRIDGEDTRANSFORMATION["shift",METHOD["Geocentric translations (geog2D domain)",ID["EPSG",9603]],PARAMETER["X-axis translation",10,ID["EPSG",8605]],PARAMETER["Y-axis translation",20,ID["EPSG",8606]],PARAMETER["Z-axis translation",30,ID["EPSG",8607]]]]{}"#,
        &compound[..start],
        &compound[end..]
    );
    let derived = format!(
        r#"DERIVEDPROJCRS["derived",BASE{projected},DERIVINGCONVERSION["shift",METHOD["Affine parametric transformation",ID["EPSG",9624]],PARAMETER["A0",100,LENGTHUNIT["metre",1],ID["EPSG",8623]],PARAMETER["A1",1,SCALEUNIT["coefficient",1],ID["EPSG",8624]],PARAMETER["A2",0,SCALEUNIT["coefficient",1],ID["EPSG",8625]],PARAMETER["B0",200,LENGTHUNIT["metre",1],ID["EPSG",8639]],PARAMETER["B1",0,SCALEUNIT["coefficient",1],ID["EPSG",8640]],PARAMETER["B2",1,SCALEUNIT["coefficient",1],ID["EPSG",8641]]],CS[Cartesian,2],AXIS["(E)",east],AXIS["(N)",north],LENGTHUNIT["metre",1]]"#
    );
    // echo "500000 4000000 10" | proj990.sh cs2cs -d 9 "<source>" <target>
    for (source, target, expected) in [
        (
            bound.as_str(),
            "EPSG:4979",
            [-75.0, 36.144718099, 5.815541348],
        ),
        (
            &bound,
            "EPSG:4267",
            [-75.000366400, 36.144616770, 5.815541348],
        ),
        (
            &derived,
            "EPSG:4326",
            [-75.001111547, 36.142914948, 9.999963615],
        ),
        (compound, "EPSG:4979", [-75.0, 36.144718099, 9.999963612]),
    ] {
        assert_close(
            converted(source, target, [500_000.0, 4_000_000.0, 10.0]),
            expected,
            2e-9,
        );
    }
}

#[test]
fn conversion_step_to_a_crs_with_a_kept_proj_string_is_written_as_projinfo_writes_it() {
    // proj990.sh projinfo @concatenated_to_utm_17_keeping_utm_18.json -o PROJ -q --single-line
    let operation = CoordinateOperation::from_projjson(include_str!(
        "data/proj_string/concatenated_to_utm_17_keeping_utm_18.json"
    ))
    .unwrap();
    assert_eq!(
        proj_string_text(&operation).unwrap(),
        "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=utm +zone=17 +ellps=WGS84"
    );
}

#[test]
fn titles_of_operations_run_as_cct_and_title_words_nothing_reads_raise() {
    // echo "12 55 0 0" | proj990.sh cct -d 9 @<file with the definition>
    let without_south = [691875.632139661, 6098907.825005012, 0.0];
    for (definition, expected) in [
        ("+title=foo +proj=utm +zone=32", without_south),
        (
            "+title=several south words +proj=utm +zone=32",
            without_south,
        ),
        (
            " +title=several south words +proj=utm +zone=32",
            without_south,
        ),
        (
            "+title=\"several south words\" +proj=utm +zone=32",
            without_south,
        ),
        (
            "+title=several south words +proj=pipeline +step +proj=utm +zone=32",
            without_south,
        ),
        (
            "+title=foo +ellps=bessel +proj=pipeline +step +proj=utm +zone=32",
            [691852.081288114, 6098276.189028313, 0.0],
        ),
        (
            "+proj=pipeline +title=foo +step +proj=utm +zone=32",
            without_south,
        ),
        (
            "+proj=pipeline +step +proj=utm +zone=32 +title=\"several south words\"",
            without_south,
        ),
    ] {
        let pipeline =
            ProjPipeline::new(definition).unwrap_or_else(|error| panic!("{definition}: {error}"));
        let [x, y, z, _] = pipeline
            .forward([12_f64.to_radians(), 55_f64.to_radians(), 0.0, 0.0])
            .unwrap();
        assert_close([x, y, z], expected, 1e-6);
    }
    // proj990.sh cct reads the words after the first of these titles as parameters, and runs them as +south, which leaves +words unread
    for (definition, projection) in [
        ("+proj=utm +zone=32 +title=several south words", "utm"),
        (
            "+proj=pipeline +title=several south words +step +proj=utm +zone=32",
            "pipeline",
        ),
        (
            "+proj=pipeline +step +title=several south words +proj=utm +zone=32",
            "utm",
        ),
    ] {
        match ProjPipeline::new(definition) {
            Err(Error::UnreadProjStringParameters {
                projection: unread_in,
                parameters,
            }) => {
                assert_eq!(unread_in, projection, "{definition}");
                assert_eq!(parameters, ["words"], "{definition}");
            }
            other => panic!("{definition}: {:?}", other.err()),
        }
    }
    // echo "600000 100000 0 0" | proj990.sh cct -d 9 @<file with the definition>
    let [longitude, latitude, ..] =
        ProjPipeline::new("+title=several south words +init=nad27:2101 +inv")
            .unwrap()
            .forward([600_000.0, 100_000.0, 0.0, 0.0])
            .unwrap();
    assert_close(
        [longitude.to_degrees(), latitude.to_degrees(), 0.0],
        [-78.241648750, 42.271847535, 0.0],
        1e-9,
    );
    // cct refuses +title=foo with error 1026, "Missing proj"
    assert!(matches!(
        ProjPipeline::new("+title=foo").err(),
        Some(Error::Proj {
            code: ProjErrorCode::InvalidOpMissingArg,
            ..
        })
    ));
}

#[test]
fn title_with_a_parameter_name_among_its_words_is_one_title() {
    // proj990.sh cct refuses this definition with "Invalid value for zone", and gives this point without the title
    let [x, y, z, _] = ProjPipeline::new("+title=UTM zone 31 +proj=utm +zone=32")
        .unwrap()
        .forward([12_f64.to_radians(), 55_f64.to_radians(), 0.0, 0.0])
        .unwrap();
    assert_close([x, y, z], [691875.632139661, 6098907.825005012, 0.0], 1e-6);
    // proj990.sh cct runs +proj=noop for this definition
    assert!(ProjPipeline::new("+title=a b proj=utm +zone=32").is_err());
}

#[test]
fn rotated_pole_runs_to_a_crs_that_keeps_its_proj_string() {
    // proj990.sh cs2cs -f %.12f at 2 3 100
    assert_close(
        converted(
            "+proj=ob_tran +o_proj=longlat +o_lon_p=-162 +o_lat_p=39.25 +lon_0=180 +ellps=GRS80 +type=crs",
            LONGITUDE_FROM_10_EAST,
            [2.0, 3.0, 100.0],
        ),
        [-33.018462310214, -45.256120943242, 100.0],
        1e-11,
    );
}

#[test]
fn init_steps_of_compound_and_vertical_crs_run_as_cct() {
    // PROJ_USE_PROJ4_INIT_RULES=YES proj990.sh cct -d 9 at 5.4 52.2 100, with +init=epsg:7415 and +init=epsg:6871
    let to_radians = "+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step";
    for (init, expected) in [
        (
            "+init=epsg:7415",
            [155844.967081147, 467877.110878928, 100.0],
        ),
        (
            "+init=epsg:6871",
            [601125.250283677, 6836369.119003472, 100.0],
        ),
    ] {
        let pipeline =
            ProjPipeline::new_with_proj4_init_rules(&format!("{to_radians} {init}")).unwrap();
        let [x, y, z, _] = pipeline.forward([5.4, 52.2, 100.0, 0.0]).unwrap();
        assert_close([x, y, z], expected, 1e-6);
    }
    // cct fails with error 1026 for a vertical CRS
    let vertical =
        ProjPipeline::new_with_proj4_init_rules(&format!("{to_radians} +init=epsg:5773"));
    assert!(matches!(
        vertical.err(),
        Some(Error::Proj {
            code: ProjErrorCode::InvalidOpMissingArg,
            ..
        })
    ));
}

#[test]
fn operation_proj_cannot_write_raises_the_reason() {
    // proj990.sh projinfo -k operation EPSG:11440 -o PROJ fails with "Unimplemented", as no PROJ grid replaces this file
    let operation = create_coordinate_operation(OperationCode::Epsg(11440)).unwrap();
    let error = proj_string_text(&operation).unwrap_err();
    assert!(
        error.to_string().contains("hyokorevBM_jgd2024_h.par"),
        "{error}"
    );
}

#[test]
fn geoid_grids_of_a_string_kept_in_the_remarks_read_as_projinfo_reads_them() {
    // proj990.sh projinfo "<string>" -o WKT2_2019 -q --single-line
    let crs = Crs::from_proj_string("+proj=longlat +datum=WGS84 +lon_0=3 +geoidgrids=g.tif +geoid_crs=horizontal_crs +vunits=us-ft +type=crs").unwrap();
    assert_eq!(
        crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
            .unwrap(),
        r#"COMPOUNDCRS["unknown",GEOGCRS["unknown",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ID["EPSG",6326]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]],CS[ellipsoidal,2],AXIS["longitude",east,ORDER[1],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],AXIS["latitude",north,ORDER[2],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],REMARK["PROJ CRS string: +proj=longlat +datum=WGS84 +lon_0=3 +geoidgrids=g.tif +geoid_crs=horizontal_crs +vunits=us-ft"]],BOUNDCRS[SOURCECRS[VERTCRS["unknown",VDATUM["unknown using geoidgrids=g.tif"],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["US survey foot",0.304800609601219,ID["EPSG",9003]]]]],TARGETCRS[GEOGCRS["unknown",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ID["EPSG",6326]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8901]],CS[ellipsoidal,3],AXIS["longitude",east,ORDER[1],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],AXIS["latitude",north,ORDER[2],ANGLEUNIT["degree",0.0174532925199433,ID["EPSG",9122]]],AXIS["ellipsoidal height (h)",up,ORDER[3],LENGTHUNIT["metre",1,ID["EPSG",9001]]],REMARK["PROJ CRS string: +proj=longlat +datum=WGS84 +lon_0=3 +geoidgrids=g.tif +geoid_crs=horizontal_crs +vunits=us-ft"]]],ABRIDGEDTRANSFORMATION["unknown to unknown ellipsoidal height",METHOD["GravityRelatedHeight to Geographic3D"],PARAMETERFILE["Geoid (height correction) model file","g.tif",ID["EPSG",8666]]]]]"#
    );
}

#[test]
fn geoid_grids_run_to_wgs84_as_cs2cs() {
    let grids = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/proj-gie/tests");
    horizontal_shift_grid::register_from_directory(&grids, "egm96_15_downsampled.gtx").unwrap();
    // proj990.sh cs2cs -f %.9f <string> +to EPSG:4979, which prints latitude first, and cs2cs back from its answer
    let bessel = "+proj=longlat +ellps=bessel +towgs84=598.1,73.7,418.2,0.202,0.045,-2.455,6.7 +geoidgrids=egm96_15_downsampled.gtx";
    let utm = "+proj=utm +zone=33 +datum=WGS84 +geoidgrids=egm96_15_downsampled.gtx +vunits=us-ft";
    let degrees = [13.0, 47.0, 100.0];
    for (text, point, [latitude, longitude, height], returned) in [
        (
            bessel.to_string(),
            degrees,
            [46.999218584, 12.998432141, 147.389_314_439],
            [13.000000007, 47.000000002, 100.0],
        ),
        (
            format!("{bessel} +geoid_crs=horizontal_crs"),
            degrees,
            [46.999218589, 12.998432147, 200.316_398_838],
            [13.0, 46.999999996, 100.000_500_238],
        ),
        (
            format!("{bessel} +vunits=us-ft"),
            degrees,
            [46.999218584, 12.998432141, 77.869_375_399],
            [13.000000007, 47.000000002, 100.0],
        ),
        (
            utm.to_string(),
            [500_000.0, 5_200_000.0, 100.0],
            [46.953529202, 15.0, 77.725_847_422],
            [500_000.0, 5_200_000.0, 100.0],
        ),
    ] {
        let wgs84 = converted(&text, "EPSG:4979", point);
        assert_close(wgs84, [longitude, latitude, height], 2e-9);
        assert_close(converted("EPSG:4979", &text, wgs84), returned, 5e-8);
    }
}

#[test]
fn geoid_grids_projinfo_refuses_are_refused() {
    for text in [
        "+proj=longlat +ellps=bessel +geoidgrids=g.tif +geoid_crs=other +type=crs",
        "+proj=geocent +ellps=bessel +geoidgrids=g.tif +type=crs",
        "+proj=geocent +ellps=bessel +geoidgrids=g.tif +geoid_crs=horizontal_crs +type=crs",
    ] {
        assert!(Crs::from_proj_string(text).is_err(), "{text}");
    }
}

#[test]
fn towgs84_rotations_copied_from_a_coordinate_frame_operation_change_sign() {
    // EPSG:1024's values, and proj990.sh cct on the pipeline projinfo writes for this string to EPSG:4326, where cs2cs uses the signs given
    let text = "+proj=longlat +ellps=bessel +towgs84=601.705,84.263,485.227,-4.7354,-1.3145,-5.393,-2.3887";
    assert_close(
        converted(text, "EPSG:4326", [13.0, 47.0, 0.0]),
        [12.999345158, 46.999532475, 0.0],
        1e-9,
    );
}

const GEOCENTRIC_WITH_TOWGS84: &str =
    "+proj=geocent +ellps=GRS80 +towgs84=100,-50,30,1,-2,0.5,3 +type=crs";
const GEOCENTRIC_POINT: [f64; 3] = [4_000_000.0, 1_000_000.0, 4_800_000.0];

fn towgs84_position_vector_helmert([x, y, z]: [f64; 3]) -> [f64; 3] {
    // IOGP Geomatics Guidance Note 7 part 2, position vector transformation, EPSG method 1033
    let arc_second = (1.0_f64 / 3600.0).to_radians();
    let (rotation_x, rotation_y, rotation_z) =
        (1.0 * arc_second, -2.0 * arc_second, 0.5 * arc_second);
    let scale = 1.0 + 3.0e-6;
    [
        scale * (x - rotation_z * y + rotation_y * z) + 100.0,
        scale * (rotation_z * x + y - rotation_x * z) - 50.0,
        scale * (-rotation_y * x + rotation_x * y + z) + 30.0,
    ]
}

#[test]
fn geocentric_towgs84_runs_its_helmert_to_wgs84_geocentric() {
    assert_close(
        converted(GEOCENTRIC_WITH_TOWGS84, "EPSG:4978", GEOCENTRIC_POINT),
        towgs84_position_vector_helmert(GEOCENTRIC_POINT),
        1e-6,
    );
}

#[test]
fn geocentric_towgs84_runs_its_helmert_to_wgs84_geographic() {
    assert_close(
        converted(GEOCENTRIC_WITH_TOWGS84, "EPSG:4979", GEOCENTRIC_POINT),
        converted(
            "EPSG:4978",
            "EPSG:4979",
            towgs84_position_vector_helmert(GEOCENTRIC_POINT),
        ),
        1e-8,
    );
}

#[test]
fn wgs84_geocentric_to_geocentric_towgs84_runs_the_inverse_helmert() {
    // helmert.cpp inverts the small-angle rotation matrix with its transpose, which is off by under a millimetre here
    assert_close(
        converted(
            "EPSG:4978",
            GEOCENTRIC_WITH_TOWGS84,
            towgs84_position_vector_helmert(GEOCENTRIC_POINT),
        ),
        GEOCENTRIC_POINT,
        1e-3,
    );
}
