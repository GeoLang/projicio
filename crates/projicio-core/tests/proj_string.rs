use std::path::Path;

use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::{Criterion, Crs, WktDialect, WktLayout};
use projicio_core::operation_factory::{CandidateOperation, CandidateOperations, proj_string_text};
use projicio_core::{Coord3d, CrsToCrsOptions, Transform};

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
    let crs = Crs::from_proj_string("+proj=longlat +ellps=GRS80 +lat_ts=5 +k=2 +type=crs").unwrap();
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
