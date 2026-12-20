#![cfg(feature = "registry")]

use projicio_core::iso19111::authority_factory::create_coordinate_reference_system_of;
use projicio_core::iso19111::{Crs, WktDialect, WktLayout};
use projicio_core::registry::{Authority, AuthorityCode, CrsCode};
use projicio_core::{Coord3d, Error, ProjErrorCode, Transform};

#[test]
fn user_input_reads_the_crs_projinfo_writes() {
    let expected = [
        (
            "WGS 84",
            // projinfo "WGS 84" -o WKT2_2019 --single-line -q
            r#"GEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],USAGE[SCOPE["Horizontal component of 3D system."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",4326]]"#,
        ),
        (
            "NAD83 / UTM zone 15N",
            // projinfo "NAD83 / UTM zone 15N" -o WKT2_2019 --single-line -q
            r#"PROJCRS["NAD83 / UTM zone 15N",BASEGEOGCRS["NAD83",DATUM["North American Datum 1983",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4269]],CONVERSION["UTM zone 15N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",-93,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1]],USAGE[SCOPE["Engineering survey, topographic mapping."],AREA["North America - between 96°W and 90°W - onshore and offshore. Canada - Manitoba; Nunavut; Ontario. United States (USA) - Arkansas; Illinois; Iowa; Kansas; Louisiana; Michigan; Minnesota; Mississippi; Missouri; Nebraska; Oklahoma; Tennessee; Texas; Wisconsin."],BBOX[25.61,-96,84,-90]],ID["EPSG",26915]]"#,
        ),
        (
            "WGS 84 / UTM 15N",
            // projinfo "WGS 84 / UTM 15N" -o WKT2_2019 --single-line -q
            r#"PROJCRS["WGS 84 / UTM zone 15N",BASEGEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["UTM zone 15N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",-93,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1]],USAGE[SCOPE["Navigation and medium accuracy spatial referencing."],AREA["Between 96°W and 90°W, northern hemisphere between equator and 84°N, onshore and offshore. Canada - Manitoba; Nunavut; Ontario. Ecuador -Galapagos. Guatemala. Mexico. United States (USA)."],BBOX[0,-96,84,-90]],ID["EPSG",32615]]"#,
        ),
        (
            "RGF93 v1",
            // projinfo "RGF93 v1" -o WKT2_2019 --single-line -q
            r#"GEOGCRS["ETRS89-FRA [RGF93 v1]",DATUM["Reseau Geodesique Francais 1993 v1",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1]],ANCHOREPOCH[1993]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],USAGE[SCOPE["Horizontal component of 3D system."],AREA["France - onshore and offshore, mainland and Corsica (France métropolitaine including Corsica)."],BBOX[41.15,-9.86,51.56,10.38]],ID["EPSG",4171],REMARK["See CRS code 7084 for alternate system with axes reversed used by IGN for GIS purposes. Replaced by ETRS89-FRA [RGF93 v2] (CRS code 9777) from 2010-06-18."]]"#,
        ),
        (
            "WGS 84 + EGM96 height",
            // projinfo "WGS 84 + EGM96 height" -o WKT2_2019 --single-line -q
            r#"COMPOUNDCRS["WGS 84 + EGM96 height",GEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]]],VERTCRS["EGM96 height",VDATUM["EGM96 geoid"],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["metre",1]]],USAGE[SCOPE["Spatial referencing."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",9707]]"#,
        ),
        (
            "WGS 84 / UTM zone 15N + EGM2008 height",
            // projinfo "WGS 84 / UTM zone 15N + EGM2008 height" -o WKT2_2019 --single-line -q
            r#"COMPOUNDCRS["WGS 84 / UTM zone 15N + EGM2008 height",PROJCRS["WGS 84 / UTM zone 15N",BASEGEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["UTM zone 15N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",-93,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1]],USAGE[SCOPE["Navigation and medium accuracy spatial referencing."],AREA["Between 96°W and 90°W, northern hemisphere between equator and 84°N, onshore and offshore. Canada - Manitoba; Nunavut; Ontario. Ecuador -Galapagos. Guatemala. Mexico. United States (USA)."],BBOX[0,-96,84,-90]],ID["EPSG",32615]],VERTCRS["EGM2008 height",VDATUM["EGM2008 geoid"],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["metre",1]],USAGE[SCOPE["Geodesy."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",3855]]]"#,
        ),
        (
            "ESRI:102100",
            // projinfo "ESRI:102100" -o WKT2_2019 --single-line -q
            r#"PROJCRS["WGS_1984_Web_Mercator_Auxiliary_Sphere",BASEGEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["unknown",METHOD["Popular Visualisation Pseudo Mercator",ID["EPSG",1024]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["False easting",0,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1]],USAGE[SCOPE["Not known."],AREA["World between 85.06°S and 85.06°N."],BBOX[-85.06,-180,85.06,180]],ID["ESRI",102100]]"#,
        ),
        (
            "EPSG:102100",
            // projinfo "EPSG:102100" -o WKT2_2019 --single-line -q
            r#"PROJCRS["WGS_1984_Web_Mercator_Auxiliary_Sphere",BASEGEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["unknown",METHOD["Popular Visualisation Pseudo Mercator",ID["EPSG",1024]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["False easting",0,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1]],USAGE[SCOPE["Not known."],AREA["World between 85.06°S and 85.06°N."],BBOX[-85.06,-180,85.06,180]],ID["ESRI",102100]]"#,
        ),
        (
            "epsg:4326",
            // projinfo "epsg:4326" -o WKT2_2019 --single-line -q
            r#"GEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],USAGE[SCOPE["Horizontal component of 3D system."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",4326]]"#,
        ),
        (
            "IGNF:LAMB93",
            // projinfo "IGNF:LAMB93" -o WKT2_2019 --single-line -q
            r#"PROJCRS["RGF93 Lambert 93",BASEGEOGCRS["RGF93 geographiques (dms)",DATUM["Reseau Geodesique Francais 1993 v1",ELLIPSOID["GRS 1980",6378137,298.257222101,LENGTHUNIT["metre",1]],ANCHOREPOCH[1993]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["IGNF","RGF93G"]],CONVERSION["LAMBERT-93",METHOD["Lambert Conic Conformal (2SP)",ID["EPSG",9802]],PARAMETER["Latitude of false origin",46.5,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8821]],PARAMETER["Longitude of false origin",3,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8822]],PARAMETER["Latitude of 1st standard parallel",44,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8823]],PARAMETER["Latitude of 2nd standard parallel",49,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8824]],PARAMETER["Easting at false origin",700000,LENGTHUNIT["metre",1],ID["EPSG",8826]],PARAMETER["Northing at false origin",6600000,LENGTHUNIT["metre",1],ID["EPSG",8827]]],CS[Cartesian,2],AXIS["easting (X)",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["northing (Y)",north,ORDER[2],LENGTHUNIT["metre",1]],USAGE[SCOPE["NATIONALE A CARACTERE LEGAL"],AREA["FRANCE METROPOLITAINE (CORSE COMPRISE)"],BBOX[41,-5.5,52,10]],ID["IGNF","LAMB93"]]"#,
        ),
        (
            "EPSG:4326+3855",
            // projinfo "EPSG:4326+3855" -o WKT2_2019 --single-line -q
            r#"COMPOUNDCRS["WGS 84 + EGM2008 height",GEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],USAGE[SCOPE["Horizontal component of 3D system."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",4326]],VERTCRS["EGM2008 height",VDATUM["EGM2008 geoid"],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["metre",1]],USAGE[SCOPE["Geodesy."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",3855]]]"#,
        ),
        (
            "ESRI:103668+EPSG:5703",
            // projinfo "ESRI:103668+EPSG:5703" -o WKT2_2019 --single-line -q
            r#"COMPOUNDCRS["NAD_1983_HARN_Adj_MN_Ramsey_Meters + NAVD88 height",PROJCRS["NAD_1983_HARN_Adj_MN_Ramsey_Meters",BASEGEOGCRS["GCS_NAD_1983_HARN_Adj_MN_Ramsey",DATUM["D_NAD_1983_HARN_Adj_MN_Ramsey",ELLIPSOID["S_GRS_1980_Adj_MN_Ramsey",6378418.941,298.257222100883,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["ESRI",104760]],CONVERSION["NAD_1983_HARN_Adj_MN_Ramsey_Meters",METHOD["Lambert Conic Conformal (2SP)",ID["EPSG",9802]],PARAMETER["Latitude of false origin",44.7911111111111,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8821]],PARAMETER["Longitude of false origin",-93.3833333333333,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8822]],PARAMETER["Latitude of 1st standard parallel",44.8833333333333,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8823]],PARAMETER["Latitude of 2nd standard parallel",45.1333333333333,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8824]],PARAMETER["Easting at false origin",152400.30480061,LENGTHUNIT["metre",1],ID["EPSG",8826]],PARAMETER["Northing at false origin",30480.0609601219,LENGTHUNIT["metre",1],ID["EPSG",8827]]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1]],USAGE[SCOPE["Not known."],AREA["United States (USA) - Minnesota."],BBOX[43.49,-97.24,49.39,-89.48]],ID["ESRI",103668]],VERTCRS["NAVD88 height",VDATUM["North American Vertical Datum 1988"],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["metre",1]],USAGE[SCOPE["Geodesy, engineering survey, topographic mapping."],AREA["Mexico - onshore. United States (USA) - onshore - United States (USA) - Alaska, conterminous (contiguous) lower 48 states (CONUS)."],BBOX[14.51,172.42,71.4,-66.91]],ID["EPSG",5703]]]"#,
        ),
        (
            "http://www.opengis.net/def/crs/EPSG/0/4326",
            // projinfo "http://www.opengis.net/def/crs/EPSG/0/4326" -o WKT2_2019 --single-line -q
            r#"GEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],USAGE[SCOPE["Horizontal component of 3D system."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",4326]]"#,
        ),
        (
            "http://www.opengis.net/def/crs-compound?1=http://www.opengis.net/def/crs/EPSG/0/4326&2=http://www.opengis.net/def/crs/EPSG/0/3855",
            // projinfo "http://www.opengis.net/def/crs-compound?1=http://www.opengis.net/def/crs/EPSG/0/4326&2=http://www.opengis.net/def/crs/EPSG/0/3855" -o WKT2_2019 --single-line -q
            r#"COMPOUNDCRS["WGS 84 + EGM2008 height",GEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],USAGE[SCOPE["Horizontal component of 3D system."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",4326]],VERTCRS["EGM2008 height",VDATUM["EGM2008 geoid"],CS[vertical,1],AXIS["gravity-related height (H)",up,LENGTHUNIT["metre",1]],USAGE[SCOPE["Geodesy."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",3855]]]"#,
        ),
        (
            "AUTO:42001,-117,33",
            // projinfo "AUTO:42001,-117,33" -o WKT2_2019 --single-line -q
            r#"PROJCRS["unknown",BASEGEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],ID["EPSG",4326]],CONVERSION["UTM zone 11N",METHOD["Transverse Mercator",ID["EPSG",9807]],PARAMETER["Latitude of natural origin",0,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8801]],PARAMETER["Longitude of natural origin",-117,ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",8802]],PARAMETER["Scale factor at natural origin",0.9996,SCALEUNIT["unity",1],ID["EPSG",8805]],PARAMETER["False easting",500000,LENGTHUNIT["metre",1],ID["EPSG",8806]],PARAMETER["False northing",0,LENGTHUNIT["metre",1],ID["EPSG",8807]],ID["EPSG",16011]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1,ID["EPSG",9001]]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1,ID["EPSG",9001]]]]"#,
        ),
        (
            "  urn:ogc:def:crs:EPSG::4326",
            // projinfo "  urn:ogc:def:crs:EPSG::4326" -o WKT2_2019 --single-line -q
            r#"GEOGCRS["WGS 84",ENSEMBLE["World Geodetic System 1984 ensemble",MEMBER["World Geodetic System 1984 (Transit)"],MEMBER["World Geodetic System 1984 (G730)"],MEMBER["World Geodetic System 1984 (G873)"],MEMBER["World Geodetic System 1984 (G1150)"],MEMBER["World Geodetic System 1984 (G1674)"],MEMBER["World Geodetic System 1984 (G1762)"],MEMBER["World Geodetic System 1984 (G2139)"],MEMBER["World Geodetic System 1984 (G2296)"],ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]],ENSEMBLEACCURACY[2.0]],PRIMEM["Greenwich",0,ANGLEUNIT["degree",0.0174532925199433]],CS[ellipsoidal,2],AXIS["geodetic latitude (Lat)",north,ORDER[1],ANGLEUNIT["degree",0.0174532925199433]],AXIS["geodetic longitude (Lon)",east,ORDER[2],ANGLEUNIT["degree",0.0174532925199433]],USAGE[SCOPE["Horizontal component of 3D system."],AREA["World."],BBOX[-90,-180,90,180]],ID["EPSG",4326]]"#,
        ),
    ];
    for (text, wkt) in expected {
        let crs = Crs::from_user_input(text).unwrap_or_else(|error| panic!("{text}: {error}"));
        assert_eq!(
            crs.to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
                .unwrap(),
            wkt,
            "{text}"
        );
    }
}

#[test]
fn ogc_temporal_codes_read_as_projinfo_reads_them() {
    for (text, expected) in [
        (
            "OGC:AnsiDate",
            include_str!("data/wkt/projjson/temporal_crs_ogc_ansi_date.json"),
        ),
        (
            "ogc:JulianDate",
            include_str!("data/wkt/projjson/temporal_crs_ogc_julian_date.json"),
        ),
        (
            "urn:ogc:def:crs:OGC::UnixTime",
            include_str!("data/wkt/projjson/temporal_crs_ogc_unix_time.json"),
        ),
    ] {
        assert_eq!(
            Crs::from_user_input(text).unwrap().to_projjson(),
            expected.trim_end(),
            "{text}"
        );
    }
    // projinfo 9.9.0 OGC:ansidate prints "crs not found"
    assert!(Crs::from_user_input("OGC:ansidate").is_err());
    assert_eq!(
        Crs::from_user_input("EPSG:4326+OGC:UnixTime")
            .unwrap()
            .name(),
        "WGS 84 + Unix Time"
    );
    assert_eq!(
        Crs::from_user_input("OGC:84").unwrap(),
        Crs::from_user_input("OGC:CRS84").unwrap()
    );
}

#[test]
fn a_versioned_authority_reads_as_its_versioned_name() {
    // projinfo "IAU:49900" -o WKT2_2019 --single-line -q writes the CRS of "IAU_2015:49900", proj.db's versioned_auth_name_mapping giving IAU version 2015 the name IAU_2015
    let iau_2015 = create_coordinate_reference_system_of(CrsCode::Authority(AuthorityCode {
        authority: Authority::Iau2015,
        code: "49900",
    }))
    .unwrap();
    for text in [
        "IAU:49900",
        "iau_2015:49900",
        "http://www.opengis.net/def/crs/IAU/0/49900",
        "http://www.opengis.net/def/crs/IAU/2015/49900",
    ] {
        assert_eq!(Crs::from_user_input(text).unwrap(), iau_2015, "{text}");
    }
}

fn parsing_error_reason(text: &str) -> String {
    match Crs::from_user_input(text) {
        Err(Error::Proj {
            code: ProjErrorCode::InvalidOpWrongSyntax,
            reason,
        }) => reason,
        other => panic!("{text}: {other:?}"),
    }
}

#[test]
fn user_input_refuses_an_unknown_name_as_projinfo_does() {
    // projinfo <text> -o PROJ -q fails each with "unrecognized format / unknown name"
    for text in ["foo", "4326", "EPSG:4326 ", "urn:ogc:def:crs:EPSG::WGS 84"] {
        let error = Crs::from_user_input(text).unwrap_err();
        assert!(
            matches!(&error, Error::UnsupportedCrs(message) if message == &format!("{text}: unrecognized format / unknown name")),
            "{text}: {error}"
        );
    }
}

#[test]
fn user_input_refuses_what_projinfo_cannot_parse() {
    let refusals = [
        // projinfo "WGS 84 / UTM zone 31" -o PROJ -q: "several objects matching this name: WGS 84 / UTM zone 31N, WGS 84 / UTM zone 31S"
        (
            "WGS 84 / UTM zone 31",
            "several objects matching this name: WGS 84 / UTM zone 31N, WGS 84 / UTM zone 31S",
        ),
        // projinfo "WGS84@abc" -o PROJ -q: "non-numeric value after @"
        ("WGS84@abc", "non-numeric value after @"),
    ];
    for (text, reason) in refusals {
        assert_eq!(parsing_error_reason(text), format!("{text}: {reason}"));
    }
}

#[test]
fn user_input_naming_an_object_other_than_a_crs_raises_naming_it() {
    let objects = [
        // projinfo "GRS 1980" -o WKT2_2019 --single-line -q writes ELLIPSOID["GRS 1980",...]
        ("GRS 1980", "ellipsoid GRS 1980"),
        // projinfo "Airy_1830" -o WKT2_2019 --single-line -q writes ELLIPSOID["Airy 1830",...]
        ("Airy_1830", "ellipsoid Airy 1830"),
        // projinfo "World Geodetic System 1984" -o WKT2_2019 --single-line -q writes ENSEMBLE["World Geodetic System 1984 ensemble",...]
        (
            "World Geodetic System 1984",
            "datum ensemble World Geodetic System 1984 ensemble",
        ),
        // projinfo "UTM zone 15N" -o WKT2_2019 --single-line -q writes CONVERSION["UTM zone 15N",...]
        ("UTM zone 15N", "conversion UTM zone 15N"),
    ];
    for (text, named) in objects {
        let error = Crs::from_user_input(text).unwrap_err();
        assert!(
            matches!(&error, Error::UnsupportedCrs(message) if message.contains(named) && message.contains("not a CRS")),
            "{text}: {error}"
        );
    }
}

#[test]
fn user_input_with_a_coordinate_epoch_raises_naming_coordinate_metadata() {
    // projinfo "WGS 84 @ 2020" -o WKT2_2019 --single-line -q writes COORDINATEMETADATA[GEOGCRS["WGS 84",...],EPOCH[2020]]
    let error = Crs::from_user_input("WGS 84 @ 2020").unwrap_err();
    assert!(
        matches!(&error, Error::UnsupportedCrs(message) if message.contains("CoordinateMetadata")),
        "{error}"
    );
}

#[test]
fn crs_names_convert_as_cs2cs_converts_them() {
    // echo 45 -93 | cs2cs -d 6 "WGS 84" "WGS 84 / UTM 15N" prints 500000.000000 4982950.400227 0.000000, where Transform takes longitude first
    let transform = Transform::new("WGS 84", "WGS 84 / UTM 15N").unwrap();
    let point = transform.convert(Coord3d::new(-93.0, 45.0, 0.0)).unwrap();
    assert!((point.x - 500_000.0).abs() < 1e-6, "{point:?}");
    assert!((point.y - 4_982_950.400_227).abs() < 1e-6, "{point:?}");
}
