// adapted from GDAL frmts/gtiff/gt_wkt_srs.cpp GTIFSetFromOGISDefnEx and gt_citation.cpp (MIT), see LICENSES/GDAL-MIT.txt

use std::collections::BTreeMap;
use std::f64::consts::PI;

use geotiff_reader::{
    GEODETIC_CRS_KEY, GT_MODEL_TYPE_KEY, GeoKey, GeoKeyDirectory, GeoKeyValue,
    KEY_VALUE_USER_DEFINED, MODEL_TYPE_GEOGRAPHIC, MODEL_TYPE_PROJECTED, PROJECTED_CRS_KEY,
};

use super::coordinate_transformation as transformation;
use super::{
    ANGULAR_ARC_MINUTE, ANGULAR_ARC_SECOND, ANGULAR_DEGREE, ANGULAR_GON, ANGULAR_GRAD,
    ANGULAR_RADIAN, DATUM_NORTH_AMERICAN_1927, DATUM_NORTH_AMERICAN_1983, DATUM_WGS84,
    DEGREE_IN_RADIANS, ELLIPSOID_INVERSE_FLATTENING_KEY, ELLIPSOID_KEY,
    ELLIPSOID_SEMI_MAJOR_AXIS_KEY, ELLIPSOID_SEMI_MINOR_AXIS_KEY, GEODETIC_CITATION_KEY,
    GEODETIC_DATUM_KEY, GEOG_ANGULAR_UNIT_SIZE_KEY, GEOG_ANGULAR_UNITS_KEY,
    GEOG_LINEAR_UNIT_SIZE_KEY, GEOG_LINEAR_UNITS_KEY, GEOG_TOWGS84_KEY, GEOGRAPHIC_NAD27,
    GEOGRAPHIC_NAD83, GEOGRAPHIC_WGS84, GT_CITATION_KEY, LINEAR_FOOT, LINEAR_METRE,
    LINEAR_US_SURVEY_FOOT, MODEL_TYPE_GEOCENTRIC, PRIME_MERIDIAN_LONGITUDE_KEY,
    PROJ_AZIMUTH_ANGLE_KEY, PROJ_CENTER_LATITUDE_KEY, PROJ_CENTER_LONGITUDE_KEY,
    PROJ_FALSE_EASTING_KEY, PROJ_FALSE_NORTHING_KEY, PROJ_FALSE_ORIGIN_EASTING_KEY,
    PROJ_FALSE_ORIGIN_LATITUDE_KEY, PROJ_FALSE_ORIGIN_LONGITUDE_KEY,
    PROJ_FALSE_ORIGIN_NORTHING_KEY, PROJ_LINEAR_UNIT_SIZE_KEY,
    PROJ_LINEAR_UNITS_INTERPRETATION_CORRECT_KEY, PROJ_LINEAR_UNITS_KEY, PROJ_METHOD_KEY,
    PROJ_NATURAL_ORIGIN_LATITUDE_KEY, PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
    PROJ_RECTIFIED_GRID_ANGLE_KEY, PROJ_SCALE_AT_CENTER_KEY, PROJ_SCALE_AT_NATURAL_ORIGIN_KEY,
    PROJ_STANDARD_PARALLEL_1_KEY, PROJ_STANDARD_PARALLEL_2_KEY,
    PROJ_STRAIGHT_VERTICAL_POLE_LONGITUDE_KEY, PROJECTED_CITATION_KEY, PROJECTION_KEY,
    VERTICAL_CITATION_KEY, VERTICAL_CRS_KEY, VERTICAL_DATUM_KEY, VERTICAL_UNITS_KEY, as_short,
    axis_count, found, starts_with_ignoring_case,
};
use crate::Error;
use crate::iso19111::authority_factory::create_coordinate_reference_system;
use crate::iso19111::common::leading_integer;
use crate::iso19111::crs::Crs;
use crate::iso19111::identify::{EPSG_NAME_SEARCH, NameSearch, NameTable, objects_named};
use crate::iso19111::operation::towgs84_parameters;
use crate::iso19111::wkt::{WktDialect, WktLayout, WktNode, strip_quotes};
use crate::registry;

const USER_DEFINED: i32 = KEY_VALUE_USER_DEFINED as i32;
const DATUM_WGS84_ENSEMBLE_MEMBER: i32 = 6030;

// gt_wkt_srs.cpp papszDatumEquiv
const DATUM_EQUIVALENTS: [(&str, &str); 6] = [
    (
        "Militar_Geographische_Institut",
        "Militar_Geographische_Institute",
    ),
    ("World_Geodetic_System_1984", "WGS_1984"),
    (
        "WGS_72_Transit_Broadcast_Ephemeris",
        "WGS_1972_Transit_Broadcast_Ephemeris",
    ),
    ("World_Geodetic_System_1972", "WGS_1972"),
    (
        "European_Terrestrial_Reference_System_89",
        "European_Reference_System_1989",
    ),
    ("D_North_American_1927", "North_American_Datum_1927"),
];

struct OgrSpatialReference<'a> {
    crs: &'a Crs,
    root: WktNode,
    nodes_are_wkt2: bool,
}

fn node_named<'a>(node: &'a WktNode, name: &str) -> Option<&'a WktNode> {
    // OGR_SRSNode::GetNode, a depth first search over nodes with children
    if !node.children.is_empty() && node.value.eq_ignore_ascii_case(name) {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| node_named(child, name))
}

impl OgrSpatialReference<'_> {
    fn node(&self, path: &str) -> Option<&WktNode> {
        // OGRSpatialReference::GetAttrNode
        let tokens: Vec<&str> = path.split('|').collect();
        if let [single] = tokens.as_slice() {
            return node_named(&self.root, single);
        }
        if !self.root.value.eq_ignore_ascii_case(tokens[0]) {
            return None;
        }
        tokens[1..].iter().try_fold(&self.root, |node, token| {
            node.children
                .iter()
                .find(|child| child.value.eq_ignore_ascii_case(token))
        })
    }

    fn value(&self, path: &str) -> Option<&str> {
        // OGRSpatialReference::GetAttrValue
        let node = match self.node(path) {
            Some(node) => node,
            // GetAttrValue reads PROJECTION from the METHOD node of a WKT2 tree
            None if self.nodes_are_wkt2 && path.eq_ignore_ascii_case("PROJECTION") => {
                self.node("METHOD")?
            }
            None => return None,
        };
        node.children
            .first()
            .map(|child| strip_quotes(&child.value))
    }

    fn authority(&self, path: &str) -> Option<(&str, &str)> {
        // OGRSpatialReference::GetAuthorityName and GetAuthorityCode
        let demoted = match self.crs {
            Crs::Bound(bound) => &*bound.source_crs,
            other => other,
        };
        // nullifyTargetKeyIfPossible reads the key of the CRS's own type from the CRS's first identifier, not the node tree
        let is_own_type_key = match demoted {
            Crs::Geographic(_) => path.eq_ignore_ascii_case("GEOGCS"),
            Crs::Projected(_) => path.eq_ignore_ascii_case("PROJCS"),
            _ => false,
        };
        if is_own_type_key {
            let identifier = demoted.identifiers().first()?;
            return Some((identifier.code_space.as_str(), identifier.code.as_str()));
        }
        let authority = self.node(path)?.look_for_child(&["AUTHORITY"])?;
        let [name, code] = authority.children.as_slice() else {
            return None;
        };
        Some((strip_quotes(&name.value), strip_quotes(&code.value)))
    }

    fn epsg_code(&self, path: &str) -> Option<i32> {
        // gt_wkt_srs.cpp keeps an authority code only when the authority is EPSG, read by atoi
        let (name, code) = self.authority(path)?;
        name.eq_ignore_ascii_case("EPSG")
            .then(|| leading_integer(code).unwrap_or(0))
    }

    fn projection_parameter(&self, name: &str) -> Option<f64> {
        // OGRSpatialReference::FindProjParm on WKT1, with its similar names
        let projected = self.node("PROJCS")?;
        let find = |name: &str| {
            projected.children.iter().find_map(|child| {
                let [parameter_name, value] = child.children.as_slice() else {
                    return None;
                };
                (child.value.eq_ignore_ascii_case("PARAMETER")
                    && strip_quotes(&parameter_name.value).eq_ignore_ascii_case(name))
                .then(|| leading_float(strip_quotes(&value.value)))
            })
        };
        find(name).or_else(|| match name {
            "latitude_of_origin" => find("latitude_of_center"),
            "central_meridian" => {
                find("longitude_of_center").or_else(|| find("longitude_of_origin"))
            }
            _ => None,
        })
    }

    fn extension(&self, name: &str) -> Option<&str> {
        // OGRSpatialReference::GetExtension("PROJCS", name)
        let projected = self.node("PROJCS")?;
        projected.children.iter().find_map(|child| {
            let [extension_name, value] = child.children.as_slice() else {
                return None;
            };
            (child.value.eq_ignore_ascii_case("EXTENSION")
                && strip_quotes(&extension_name.value).eq_ignore_ascii_case(name))
            .then(|| strip_quotes(&value.value))
        })
    }
}

fn leading_float(text: &str) -> f64 {
    // CPLAtof reads the longest number at the start and gives 0 for none
    let text = text.trim_start();
    (1..=text.len())
        .rev()
        .filter(|end| text.is_char_boundary(*end))
        .find_map(|end| text[..end].parse::<f64>().ok())
        .unwrap_or(0.0)
}

fn horizontal_of(crs: &Crs) -> &Crs {
    // OGR answers IsGeographic and IsProjected for the horizontal part of a compound or bound CRS
    match crs {
        Crs::Compound(compound) => horizontal_of(&compound.components[0]),
        Crs::Bound(bound) => horizontal_of(&bound.source_crs),
        other => other,
    }
}

fn method_name(crs: &Crs) -> String {
    match horizontal_of(crs) {
        Crs::Projected(projected) => projected.conversion.method.name.clone(),
        other => other.name().to_string(),
    }
}

fn no_geokey_form(crs: &Crs, reason: &str) -> Error {
    Error::UnsupportedCrs(format!(
        "{} has no GeoTIFF geokey form: {reason}",
        method_name(crs)
    ))
}

fn geotiff_view(crs: &Crs) -> Result<OgrSpatialReference<'_>, Error> {
    // IsSRSCompatibleOfGeoTIFF, then the nodes OGR reads the geokeys from
    let horizontal = horizontal_of(crs);
    let is_compound = matches!(crs, Crs::Compound(_));
    if matches!(horizontal, Crs::Projected(_)) && !is_compound && axis_count(crs) == 3 {
        return Err(no_geokey_form(
            crs,
            "GDAL keeps a projected 3D CRS out of the geokeys",
        ));
    }
    let has_epsg_code = !is_compound
        && matches!(horizontal, Crs::Geographic(_) | Crs::Projected(_))
        && horizontal
            .identifiers()
            .first()
            .is_some_and(|identifier| identifier.code_space.eq_ignore_ascii_case("EPSG"));
    // IsSRSCompatibleOfGeoTIFF exports a geographic CRS in exportToWkt's default format, which falls back to WKT2
    if !has_epsg_code && !matches!(horizontal, Crs::Geographic(_)) {
        let wkt = crs
            .to_wkt_with_axes(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
            .map_err(|error| no_geokey_form(crs, &format!("it has no WKT1 form ({error})")))?;
        if wkt.contains("custom_proj4") {
            return Err(no_geokey_form(
                crs,
                "WKT1 holds it only as a custom_proj4 PROJ string",
            ));
        }
    }
    // OGRSpatialReference::Private::refreshRootFromProjObj builds the tree from WKT2 when proj_as_wkt gives no WKT1
    let (wkt, nodes_are_wkt2) = match crs.to_non_strict_wkt_with_axes(WktDialect::Wkt1Gdal) {
        Ok(wkt) => (wkt, false),
        Err(Error::UnsupportedWkt(_)) => (
            crs.to_non_strict_wkt_with_axes(WktDialect::Wkt2_2019)?,
            true,
        ),
        Err(error) => return Err(error),
    };
    Ok(OgrSpatialReference {
        crs,
        root: WktNode::parse(&wkt)?,
        nodes_are_wkt2,
    })
}

fn massaged_datum_name(name: &str) -> String {
    // WKTMassageDatum
    let replaced: String = name
        .chars()
        .map(|character| {
            if character == '+' || character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect();
    let mut massaged = String::with_capacity(replaced.len());
    for character in replaced.chars() {
        if character == '_' && massaged.ends_with('_') {
            continue;
        }
        massaged.push(character);
    }
    if massaged.len() > 1 && massaged.ends_with('_') {
        massaged.pop();
    }
    DATUM_EQUIVALENTS
        .iter()
        .find(|(from, _)| from.eq_ignore_ascii_case(&massaged))
        .map_or(massaged, |(_, to)| (*to).to_string())
}

fn datum_code_from_name(name: &str) -> i32 {
    // OGCDatumName2EPSGDatumCode
    let known = [
        ("NAD27", DATUM_NORTH_AMERICAN_1927),
        ("North_American_Datum_1927", DATUM_NORTH_AMERICAN_1927),
        ("NAD83", DATUM_NORTH_AMERICAN_1983),
        ("North_American_Datum_1983", DATUM_NORTH_AMERICAN_1983),
        ("WGS84", DATUM_WGS84),
        ("WGS_1984", DATUM_WGS84),
        ("WGS 84", DATUM_WGS84),
        ("WGS72", 6322),
        ("WGS_1972", 6322),
    ];
    if let Some((_, code)) = known
        .iter()
        .find(|(known_name, _)| known_name.eq_ignore_ascii_case(name))
    {
        return *code;
    }
    let search = NameSearch {
        approximate: true,
        ..EPSG_NAME_SEARCH
    };
    objects_named(NameTable::GeodeticReferenceFrame, name, search)
        .into_iter()
        .take(10)
        .find(|row| {
            registry::geodetic_datum(row.epsg_code())
                .is_some_and(|datum| massaged_datum_name(datum.name).eq_ignore_ascii_case(name))
        })
        .map_or(USER_DEFINED, |row| {
            i32::try_from(row.epsg_code()).unwrap_or(USER_DEFINED)
        })
}

#[derive(Clone, Copy)]
enum ParameterKind {
    // ConvertAngularParam(GetNormProjParm(...)), the angle in the geokeys' angular unit
    Angular,
    // GetNormProjParm(...), in degrees or metres
    Normalized,
    // GetProjParm(...), in the CRS's own units
    Raw,
}

struct KeyParameter {
    key: u16,
    wkt1_name: &'static str,
    default: f64,
    kind: ParameterKind,
}

const fn parameter(
    key: u16,
    wkt1_name: &'static str,
    default: f64,
    kind: ParameterKind,
) -> KeyParameter {
    KeyParameter {
        key,
        wkt1_name,
        default,
        kind,
    }
}

const FALSE_EASTING: KeyParameter = parameter(
    PROJ_FALSE_EASTING_KEY,
    "false_easting",
    0.0,
    ParameterKind::Raw,
);
const FALSE_NORTHING: KeyParameter = parameter(
    PROJ_FALSE_NORTHING_KEY,
    "false_northing",
    0.0,
    ParameterKind::Raw,
);

struct ProjectionKeys {
    wkt1_name: &'static str,
    coordinate_transformation: i32,
    parameters: &'static [KeyParameter],
}

const fn entry(
    wkt1_name: &'static str,
    coordinate_transformation: i32,
    parameters: &'static [KeyParameter],
) -> ProjectionKeys {
    ProjectionKeys {
        wkt1_name,
        coordinate_transformation,
        parameters,
    }
}

// the projection branches of GTIFSetFromOGISDefnEx after the UTM test
const PROJECTION_KEYS: [ProjectionKeys; 27] = {
    use ParameterKind::{Angular, Normalized};
    use transformation as t;
    const NATURAL_ORIGIN_LATITUDE: KeyParameter = parameter(
        PROJ_NATURAL_ORIGIN_LATITUDE_KEY,
        "latitude_of_origin",
        0.0,
        Angular,
    );
    const NATURAL_ORIGIN_LONGITUDE: KeyParameter = parameter(
        PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
        "central_meridian",
        0.0,
        Angular,
    );
    const NATURAL_ORIGIN_SCALE: KeyParameter = parameter(
        PROJ_SCALE_AT_NATURAL_ORIGIN_KEY,
        "scale_factor",
        1.0,
        Normalized,
    );
    const CENTER_LATITUDE_OF_ORIGIN: KeyParameter =
        parameter(PROJ_CENTER_LATITUDE_KEY, "latitude_of_origin", 0.0, Angular);
    const CENTER_CENTRAL_MERIDIAN: KeyParameter =
        parameter(PROJ_CENTER_LONGITUDE_KEY, "central_meridian", 0.0, Angular);
    const CENTER_LATITUDE: KeyParameter =
        parameter(PROJ_CENTER_LATITUDE_KEY, "latitude_of_center", 0.0, Angular);
    const CENTER_LONGITUDE: KeyParameter = parameter(
        PROJ_CENTER_LONGITUDE_KEY,
        "longitude_of_center",
        0.0,
        Angular,
    );
    const STANDARD_PARALLEL_1: KeyParameter = parameter(
        PROJ_STANDARD_PARALLEL_1_KEY,
        "standard_parallel_1",
        0.0,
        Angular,
    );
    const STANDARD_PARALLEL_2: KeyParameter = parameter(
        PROJ_STANDARD_PARALLEL_2_KEY,
        "standard_parallel_2",
        0.0,
        Angular,
    );
    const AZIMUTH: KeyParameter = parameter(PROJ_AZIMUTH_ANGLE_KEY, "azimuth", 0.0, Normalized);
    const CENTER_SCALE: KeyParameter =
        parameter(PROJ_SCALE_AT_CENTER_KEY, "scale_factor", 1.0, Normalized);
    const NATURAL_ORIGIN: [KeyParameter; 4] = [
        NATURAL_ORIGIN_LATITUDE,
        NATURAL_ORIGIN_LONGITUDE,
        FALSE_EASTING,
        FALSE_NORTHING,
    ];
    const NATURAL_ORIGIN_WITH_SCALE: [KeyParameter; 5] = [
        NATURAL_ORIGIN_LATITUDE,
        NATURAL_ORIGIN_LONGITUDE,
        NATURAL_ORIGIN_SCALE,
        FALSE_EASTING,
        FALSE_NORTHING,
    ];
    const CENTER_OF_ORIGIN: [KeyParameter; 4] = [
        CENTER_LATITUDE_OF_ORIGIN,
        CENTER_CENTRAL_MERIDIAN,
        FALSE_EASTING,
        FALSE_NORTHING,
    ];
    const CENTER: [KeyParameter; 4] = [
        CENTER_LATITUDE,
        CENTER_LONGITUDE,
        FALSE_EASTING,
        FALSE_NORTHING,
    ];
    const HOTINE: [KeyParameter; 7] = [
        CENTER_LATITUDE,
        CENTER_LONGITUDE,
        AZIMUTH,
        parameter(
            PROJ_RECTIFIED_GRID_ANGLE_KEY,
            "rectified_grid_angle",
            0.0,
            Angular,
        ),
        CENTER_SCALE,
        FALSE_EASTING,
        FALSE_NORTHING,
    ];
    const CENTER_LONGITUDE_ONLY: [KeyParameter; 3] =
        [CENTER_LONGITUDE, FALSE_EASTING, FALSE_NORTHING];
    const CONIC: [KeyParameter; 6] = [
        STANDARD_PARALLEL_1,
        STANDARD_PARALLEL_2,
        parameter(
            PROJ_NATURAL_ORIGIN_LATITUDE_KEY,
            "latitude_of_center",
            0.0,
            Angular,
        ),
        parameter(
            PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
            "longitude_of_center",
            0.0,
            Angular,
        ),
        FALSE_EASTING,
        FALSE_NORTHING,
    ];
    [
        entry("Albers_Conic_Equal_Area", t::ALBERS_EQUAL_AREA, &CONIC),
        entry(
            "Transverse_Mercator",
            t::TRANSVERSE_MERCATOR,
            &NATURAL_ORIGIN_WITH_SCALE,
        ),
        entry(
            "Transverse_Mercator_South_Orientated",
            t::TRANSVERSE_MERCATOR_SOUTH_ORIENTED,
            &NATURAL_ORIGIN_WITH_SCALE,
        ),
        entry(
            "Mercator_2SP",
            t::MERCATOR,
            &[
                NATURAL_ORIGIN_LATITUDE,
                NATURAL_ORIGIN_LONGITUDE,
                STANDARD_PARALLEL_1,
                FALSE_EASTING,
                FALSE_NORTHING,
            ],
        ),
        entry("Mercator_1SP", t::MERCATOR, &NATURAL_ORIGIN_WITH_SCALE),
        entry(
            "Oblique_Stereographic",
            t::OBLIQUE_STEREOGRAPHIC,
            &NATURAL_ORIGIN_WITH_SCALE,
        ),
        entry(
            "Stereographic",
            t::STEREOGRAPHIC,
            &[
                CENTER_LATITUDE_OF_ORIGIN,
                CENTER_CENTRAL_MERIDIAN,
                NATURAL_ORIGIN_SCALE,
                FALSE_EASTING,
                FALSE_NORTHING,
            ],
        ),
        entry(
            "Polar_Stereographic",
            t::POLAR_STEREOGRAPHIC,
            &[
                NATURAL_ORIGIN_LATITUDE,
                parameter(
                    PROJ_STRAIGHT_VERTICAL_POLE_LONGITUDE_KEY,
                    "central_meridian",
                    0.0,
                    Angular,
                ),
                NATURAL_ORIGIN_SCALE,
                FALSE_EASTING,
                FALSE_NORTHING,
            ],
        ),
        entry("Hotine_Oblique_Mercator", t::OBLIQUE_MERCATOR, &HOTINE),
        entry(
            "Hotine_Oblique_Mercator_Azimuth_Center",
            t::HOTINE_OBLIQUE_MERCATOR_AZIMUTH_CENTER,
            &HOTINE,
        ),
        entry(
            "Laborde_Oblique_Mercator",
            t::OBLIQUE_MERCATOR_LABORDE,
            &[
                CENTER_LATITUDE,
                CENTER_LONGITUDE,
                AZIMUTH,
                CENTER_SCALE,
                FALSE_EASTING,
                FALSE_NORTHING,
            ],
        ),
        entry("Cassini_Soldner", t::CASSINI_SOLDNER, &NATURAL_ORIGIN),
        entry("Equidistant_Conic", t::EQUIDISTANT_CONIC, &CONIC),
        entry(
            "Polyconic",
            t::POLYCONIC,
            &[
                parameter(
                    PROJ_NATURAL_ORIGIN_LATITUDE_KEY,
                    "latitude_of_origin",
                    0.0,
                    Normalized,
                ),
                parameter(
                    PROJ_NATURAL_ORIGIN_LONGITUDE_KEY,
                    "central_meridian",
                    0.0,
                    Normalized,
                ),
                NATURAL_ORIGIN_SCALE,
                FALSE_EASTING,
                FALSE_NORTHING,
            ],
        ),
        entry("Azimuthal_Equidistant", t::AZIMUTHAL_EQUIDISTANT, &CENTER),
        entry("Miller_Cylindrical", t::MILLER_CYLINDRICAL, &CENTER),
        entry(
            "Equirectangular",
            t::EQUIRECTANGULAR,
            &[
                CENTER_LATITUDE_OF_ORIGIN,
                CENTER_CENTRAL_MERIDIAN,
                STANDARD_PARALLEL_1,
                FALSE_EASTING,
                FALSE_NORTHING,
            ],
        ),
        entry("Gnomonic", t::GNOMONIC, &CENTER_OF_ORIGIN),
        entry(
            "Lambert_Azimuthal_Equal_Area",
            t::LAMBERT_AZIMUTHAL_EQUAL_AREA,
            &CENTER,
        ),
        entry("Orthographic", t::ORTHOGRAPHIC, &CENTER_OF_ORIGIN),
        entry(
            "New_Zealand_Map_Grid",
            t::NEW_ZEALAND_MAP_GRID,
            &NATURAL_ORIGIN,
        ),
        entry("Robinson", t::ROBINSON, &CENTER_LONGITUDE_ONLY),
        entry("Sinusoidal", t::SINUSOIDAL, &CENTER_LONGITUDE_ONLY),
        entry(
            "VanDerGrinten",
            t::VAN_DER_GRINTEN,
            &[CENTER_CENTRAL_MERIDIAN, FALSE_EASTING, FALSE_NORTHING],
        ),
        entry(
            "Lambert_Conformal_Conic_2SP",
            t::LAMBERT_CONFORMAL_CONIC_2SP,
            &[
                parameter(
                    PROJ_FALSE_ORIGIN_LATITUDE_KEY,
                    "latitude_of_origin",
                    0.0,
                    Angular,
                ),
                parameter(
                    PROJ_FALSE_ORIGIN_LONGITUDE_KEY,
                    "central_meridian",
                    0.0,
                    Angular,
                ),
                STANDARD_PARALLEL_1,
                STANDARD_PARALLEL_2,
                parameter(
                    PROJ_FALSE_ORIGIN_EASTING_KEY,
                    "false_easting",
                    0.0,
                    ParameterKind::Raw,
                ),
                parameter(
                    PROJ_FALSE_ORIGIN_NORTHING_KEY,
                    "false_northing",
                    0.0,
                    ParameterKind::Raw,
                ),
            ],
        ),
        entry(
            "Lambert_Conformal_Conic_1SP",
            t::LAMBERT_CONFORMAL_CONIC_1SP,
            &NATURAL_ORIGIN_WITH_SCALE,
        ),
        entry(
            "Cylindrical_Equal_Area",
            t::CYLINDRICAL_EQUAL_AREA,
            &[
                NATURAL_ORIGIN_LONGITUDE,
                STANDARD_PARALLEL_1,
                FALSE_EASTING,
                FALSE_NORTHING,
            ],
        ),
    ]
};

struct Units {
    linear_name: String,
    linear_in_metres: f64,
    angular_name: String,
    angular_in_radians: f64,
}

fn units_of(crs: &Crs) -> Units {
    // GetLinearUnits and GetAngularUnits of the horizontal CRS
    let horizontal = horizontal_of(crs);
    let (linear_name, linear_in_metres) = match horizontal {
        Crs::Projected(projected) => {
            let unit = &projected.coordinate_system.axes[0].unit;
            (unit.name.clone(), unit.conversion_to_si)
        }
        Crs::Geodetic(geodetic) => {
            let unit = &geodetic.coordinate_system.axes()[0].unit;
            (unit.name.clone(), unit.conversion_to_si)
        }
        _ => ("metre".to_string(), 1.0),
    };
    let (angular_name, angular_in_radians) = match horizontal.extract_geographic_crs() {
        Some(geographic) => {
            let unit = &geographic.coordinate_system().axes[0].unit;
            (unit.name.clone(), unit.conversion_to_si)
        }
        None => ("degree".to_string(), DEGREE_IN_RADIANS),
    };
    Units {
        linear_name,
        linear_in_metres,
        angular_name,
        angular_in_radians,
    }
}

fn utm_zone(
    view: &OgrSpatialReference<'_>,
    normalized: &dyn Fn(&str, f64) -> f64,
) -> Option<(i32, bool)> {
    // OGRSpatialReference::GetUTMZone
    if !view
        .value("PROJECTION")
        .is_some_and(|name| name.eq_ignore_ascii_case("Transverse_Mercator"))
    {
        return None;
    }
    if normalized("latitude_of_origin", 0.0) != 0.0 {
        return None;
    }
    if view.projection_parameter("scale_factor").unwrap_or(1.0) != 0.9996 {
        return None;
    }
    if (normalized("false_easting", 0.0) - 500000.0).abs() > 0.001 {
        return None;
    }
    let false_northing = normalized("false_northing", 0.0);
    if false_northing != 0.0 && (false_northing - 10000000.0).abs() > 0.001 {
        return None;
    }
    let north = false_northing == 0.0;
    let central_meridian = normalized("central_meridian", 0.0);
    let zone = (central_meridian + 186.0) / 6.0;
    if !(-177.00001..=177.000001).contains(&central_meridian)
        || zone.is_nan()
        || (zone - zone.trunc() - 0.5).abs() > 0.00001
    {
        return None;
    }
    Some((zone as i32, north))
}

#[derive(Default)]
struct KeyWriter {
    keys: BTreeMap<u16, GeoKeyValue>,
    ascii: BTreeMap<u16, String>,
}

impl KeyWriter {
    fn short(&mut self, id: u16, value: i32) {
        // GTIFKeySet with TYPE_SHORT keeps the low sixteen bits
        self.keys.insert(id, GeoKeyValue::Short(value as u16));
    }

    fn double(&mut self, id: u16, value: f64) {
        self.keys.insert(id, GeoKeyValue::Doubles(vec![value]));
    }

    fn double_value(&self, id: u16) -> Option<f64> {
        match self.keys.get(&id)? {
            GeoKeyValue::Doubles(values) => values.first().copied(),
            _ => None,
        }
    }

    fn into_directory(mut self) -> GeoKeyDirectory {
        for (id, text) in self.ascii {
            self.keys.insert(id, GeoKeyValue::Ascii(text));
        }
        GeoKeyDirectory {
            keys: self
                .keys
                .into_iter()
                .map(|(id, value)| GeoKey { id, value })
                .collect(),
        }
    }
}

fn towgs84_of(crs: &Crs) -> Option<[f64; 7]> {
    // OGRSpatialReference::GetTOWGS84, from a BoundCRS to WGS 84
    let bound = match crs {
        Crs::Bound(bound) => bound,
        Crs::Compound(compound) => match &compound.components[0] {
            Crs::Bound(bound) => bound,
            _ => return None,
        },
        _ => return None,
    };
    towgs84_parameters(
        &bound.transformation.method,
        &bound.transformation.parameter_values,
    )
}

#[derive(Clone, Copy)]
struct DatumCodes {
    datum: i32,
    spheroid: i32,
}

struct GeographicCitation {
    text: String,
    prime_meridian_longitude: Option<f64>,
}

fn geographic_citation(
    view: &OgrSpatialReference<'_>,
    crs: &Crs,
    citation: String,
    units: &Units,
    codes: DatumCodes,
) -> Option<GeographicCitation> {
    // SetGeogCSCitation
    let DatumCodes { datum, spheroid } = codes;
    let angular_unit_name = units.angular_name.as_str();
    let mut prime_meridian_longitude = None;
    let mut text = if starts_with_ignoring_case(&citation, "GCS Name = ") {
        citation
    } else {
        format!("GCS Name = {citation}")
    };
    let mut rewrite = false;
    if datum == USER_DEFINED
        && let Some(name) = view.value("DATUM").filter(|name| !name.is_empty())
    {
        text.push_str("|Datum = ");
        text.push_str(name);
        rewrite = true;
    }
    if spheroid == USER_DEFINED
        && let Some(name) = view.value("SPHEROID").filter(|name| !name.is_empty())
    {
        text.push_str("|Ellipsoid = ");
        text.push_str(name);
        rewrite = true;
    }
    let is_degree = angular_unit_name.eq_ignore_ascii_case("Degree");
    if let Some(name) = view.value("PRIMEM").filter(|name| !name.is_empty()) {
        text.push_str("|Primem = ");
        text.push_str(name);
        rewrite = true;
        let degrees = prime_meridian_degrees(crs);
        prime_meridian_longitude = Some(if angular_unit_name.is_empty() || is_degree {
            degrees
        } else {
            degrees * units.angular_in_radians
        });
    }
    if !angular_unit_name.is_empty() && !is_degree {
        text.push_str("|AUnits = ");
        text.push_str(angular_unit_name);
        rewrite = true;
    }
    if !text.ends_with('|') {
        text.push('|');
    }
    rewrite.then_some(GeographicCitation {
        text,
        prime_meridian_longitude,
    })
}

fn prime_meridian_degrees(crs: &Crs) -> f64 {
    let datum = match horizontal_of(crs) {
        Crs::Geodetic(geodetic) => geodetic.datum.as_reference_frame(),
        other => match other.extract_geographic_crs() {
            Some(geographic) => geographic.datum().as_reference_frame(),
            None => return 0.0,
        },
    };
    datum.prime_meridian.longitude.si_value() * 180.0 / PI
}

fn ellipsoid_parameters(crs: &Crs) -> (f64, f64) {
    // GetSemiMajor and GetInvFlattening
    let datum = match horizontal_of(crs) {
        Crs::Geodetic(geodetic) => geodetic.datum.as_reference_frame(),
        other => match other.extract_geographic_crs() {
            Some(geographic) => geographic.datum().as_reference_frame(),
            None => return (0.0, 0.0),
        },
    };
    let ellipsoid = &datum.ellipsoid;
    (
        ellipsoid.semi_major_axis.si_value(),
        ellipsoid.computed_inverse_flattening(),
    )
}

impl Crs {
    pub fn to_geokeys(&self) -> Result<GeoKeyDirectory, Error> {
        // GTIFSetFromOGISDefnEx with GDAL's defaults, the standard key flavour and version AUTO
        let view = geotiff_view(self)?;
        let horizontal = horizontal_of(self);
        let is_compound = matches!(self, Crs::Compound(_));
        let is_geographic = matches!(horizontal, Crs::Geographic(_));
        let is_projected = matches!(horizontal, Crs::Projected(_));
        let is_geocentric = matches!(horizontal, Crs::Geodetic(_));
        let is_local = matches!(self, Crs::Engineering(_));
        let version_1_0 = !(is_compound || (is_geographic && axis_count(self) == 3));
        let mut writer = KeyWriter::default();

        let spheroid = view
            .epsg_code("PROJCS|GEOGCS|DATUM|SPHEROID")
            .or_else(|| view.epsg_code("GEOGCS|DATUM|SPHEROID"))
            .map_or(USER_DEFINED, as_short);
        let has_ellipsoid = !matches!(horizontal, Crs::Engineering(_));
        let (semi_major, inverse_flattening) = if has_ellipsoid {
            ellipsoid_parameters(self)
        } else {
            (0.0, 0.0)
        };
        let datum = view
            .epsg_code("PROJCS|GEOGCS|DATUM")
            .or_else(|| view.epsg_code("GEOGCS|DATUM"))
            .or_else(|| view.value("DATUM").map(datum_code_from_name))
            .unwrap_or(USER_DEFINED);
        let mut geographic = view
            .epsg_code("PROJCS|GEOGCS")
            .or_else(|| view.epsg_code("GEOGCS"))
            .unwrap_or(USER_DEFINED);

        let mut vertical_crs_value = 0;
        let mut has_ellipsoidal_height = !is_compound && is_geographic && axis_count(self) == 3;
        if geographic == 4937 && !version_1_0 {
            // gt_wkt_srs.cpp works around PROJ 6.3.0 giving ETRS89 3D no 2D counterpart
            has_ellipsoidal_height = true;
            vertical_crs_value = geographic;
            geographic = 4258;
        } else if geographic != USER_DEFINED
            && let Ok(code) = u32::try_from(geographic)
            && let Some(Crs::Geographic(epsg_geographic)) =
                found(create_coordinate_reference_system(code))?
            && epsg_geographic.coordinate_system.axes.len() == 3
        {
            has_ellipsoidal_height = true;
            if !version_1_0 {
                let candidate = geographic;
                geographic = USER_DEFINED;
                if let Some(row) = objects_named(
                    NameTable::Geographic2dCrs,
                    &epsg_geographic.name,
                    EPSG_NAME_SEARCH,
                )
                .first()
                {
                    vertical_crs_value = candidate;
                    geographic = i32::try_from(row.epsg_code()).unwrap_or(USER_DEFINED);
                }
            }
        }
        if has_ellipsoidal_height && vertical_crs_value == 0 {
            if geographic == 4979 || datum == DATUM_WGS84 || spheroid == 7030 {
                vertical_crs_value = 5030;
                if geographic == 4979 || datum == DATUM_WGS84 {
                    geographic = GEOGRAPHIC_WGS84;
                }
            } else if (6001..=6033).contains(&datum) {
                vertical_crs_value = datum - 1000;
            } else if (7001..=7033).contains(&spheroid) {
                vertical_crs_value = spheroid - 2000;
            }
        }
        if geographic > USER_DEFINED {
            geographic = USER_DEFINED;
        }

        let units = units_of(self);
        let length_unit = if let Some(code) = view.epsg_code("PROJCS|UNIT") {
            code
        } else if units
            .linear_name
            .eq_ignore_ascii_case("Foot (International)")
            || (units.linear_in_metres - 0.3048).abs() < 0.0000001
        {
            i32::from(LINEAR_FOOT)
        } else if units.linear_name.eq_ignore_ascii_case("Foot_US")
            || (units.linear_in_metres - 0.3048006096012192).abs() < 0.0000001
        {
            i32::from(LINEAR_US_SURVEY_FOOT)
        } else if (units.linear_in_metres - 1.0).abs() > 0.00000001 {
            USER_DEFINED
        } else {
            i32::from(LINEAR_METRE)
        };

        let mut projected = view
            .epsg_code("PROJCS")
            .filter(|code| *code <= USER_DEFINED)
            .unwrap_or(USER_DEFINED);

        let to_degrees = {
            let factor = units.angular_in_radians / DEGREE_IN_RADIANS;
            if (factor - 1.0).abs() < 0.000000001 {
                1.0
            } else {
                factor
            }
        };
        let normalized = |name: &str, default: f64| -> f64 {
            // OGRSpatialReference::GetNormProjParm
            let Some(raw) = view.projection_parameter(name) else {
                return default;
            };
            let lowercase = name.to_ascii_lowercase();
            let is_angular = lowercase.starts_with("long")
                || lowercase.starts_with("lati")
                || lowercase == "central_meridian"
                || lowercase.starts_with("standard_parallel")
                || lowercase == "azimuth"
                || lowercase == "rectified_grid_angle";
            let is_linear = lowercase.starts_with("false_") || lowercase == "satellite_height";
            let mut value = raw;
            if to_degrees != 1.0 && is_angular {
                value *= to_degrees;
            }
            if units.linear_in_metres != 1.0 && is_linear {
                value *= units.linear_in_metres;
            }
            value
        };
        let angular_in_key_unit = |degrees: f64| {
            // ConvertAngularParam
            let degree_in_radians = PI / 180.0;
            if units.angular_in_radians != 0.0
                && (units.angular_in_radians - degree_in_radians).abs() > 1e-10
            {
                degrees * degree_in_radians / units.angular_in_radians
            } else {
                degrees
            }
        };

        let projection = view.value("PROJECTION").map(str::to_string);
        if projected != USER_DEFINED {
            writer.short(GT_MODEL_TYPE_KEY, i32::from(MODEL_TYPE_PROJECTED));
            writer.short(PROJECTED_CRS_KEY, projected);
        } else if is_geocentric {
            writer.short(GT_MODEL_TYPE_KEY, i32::from(MODEL_TYPE_GEOCENTRIC));
        } else if let Some(projection) = &projection {
            let albers = projection.eq_ignore_ascii_case("Albers_Conic_Equal_Area");
            let utm = (!albers).then(|| utm_zone(&view, &normalized)).flatten();
            if let Some((zone, north)) = utm {
                writer.short(GT_MODEL_TYPE_KEY, i32::from(MODEL_TYPE_PROJECTED));
                let metres = length_unit == i32::from(LINEAR_METRE);
                let utm_projected = match datum {
                    DATUM_NORTH_AMERICAN_1983 if (3..=22).contains(&zone) && north && metres => {
                        Some(26900 + zone)
                    }
                    DATUM_NORTH_AMERICAN_1927 if (3..=22).contains(&zone) && north && metres => {
                        Some(26700 + zone)
                    }
                    DATUM_WGS84 if metres => Some(if north { 32600 + zone } else { 32700 + zone }),
                    _ => None,
                };
                match utm_projected {
                    Some(code) => {
                        projected = code;
                        writer.short(PROJECTED_CRS_KEY, code);
                    }
                    None => {
                        writer.short(PROJECTED_CRS_KEY, USER_DEFINED);
                        writer.short(PROJECTION_KEY, zone + if north { 16000 } else { 16100 });
                    }
                }
            } else {
                let entry = PROJECTION_KEYS
                    .iter()
                    .find(|entry| entry.wkt1_name.eq_ignore_ascii_case(projection))
                    .ok_or_else(|| {
                        no_geokey_form(
                            self,
                            &format!(
                                "GDAL writes projection {projection} only as an ESRI PE string"
                            ),
                        )
                    })?;
                writer.short(GT_MODEL_TYPE_KEY, i32::from(MODEL_TYPE_PROJECTED));
                writer.short(PROJECTED_CRS_KEY, USER_DEFINED);
                writer.short(PROJECTION_KEY, USER_DEFINED);
                writer.short(PROJ_METHOD_KEY, entry.coordinate_transformation);
                for parameter in entry.parameters {
                    let value = match parameter.kind {
                        ParameterKind::Angular => {
                            angular_in_key_unit(normalized(parameter.wkt1_name, parameter.default))
                        }
                        ParameterKind::Normalized => {
                            normalized(parameter.wkt1_name, parameter.default)
                        }
                        ParameterKind::Raw => view
                            .projection_parameter(parameter.wkt1_name)
                            .unwrap_or(parameter.default),
                    };
                    writer.double(parameter.key, value);
                }
            }
        } else if is_geographic {
            writer.short(GT_MODEL_TYPE_KEY, i32::from(MODEL_TYPE_GEOGRAPHIC));
        }
        let write_esri_pe_string = projected == USER_DEFINED
            && view
                .extension("PROJ4")
                .is_some_and(|proj4| proj4.contains("+proj=merc +a=6378137 +b=6378137"));
        if write_esri_pe_string {
            let esri = self.to_wkt(WktDialect::Wkt1Esri, WktLayout::SingleLine)?;
            writer
                .ascii
                .insert(PROJECTED_CITATION_KEY, format!("ESRI PE String = {esri}"));
            // GTIFGetOGISDefnAsOSR reads the ESRI PE string only when GTModelTypeGeoKey is user defined
            writer.short(GT_MODEL_TYPE_KEY, USER_DEFINED);
        }

        if version_1_0 {
            let false_easting_or_northing = [
                (PROJ_FALSE_EASTING_KEY, true),
                (PROJ_FALSE_NORTHING_KEY, false),
                (PROJ_FALSE_ORIGIN_EASTING_KEY, true),
                (PROJ_FALSE_ORIGIN_NORTHING_KEY, false),
            ]
            .iter()
            .find_map(|(id, easting)| writer.double_value(*id).map(|value| (value, *easting)));
            if let Some((value, _)) = false_easting_or_northing
                && value != 0.0
                && length_unit != i32::from(LINEAR_METRE)
            {
                writer.short(PROJ_LINEAR_UNITS_INTERPRETATION_CORRECT_KEY, 1);
            }
        }

        if is_geocentric {
            writer.short(GEOG_LINEAR_UNITS_KEY, length_unit);
            if length_unit == USER_DEFINED {
                writer.double(GEOG_LINEAR_UNIT_SIZE_KEY, units.linear_in_metres);
            }
        } else if !is_geographic && (projected == USER_DEFINED || version_1_0) {
            writer.short(PROJ_LINEAR_UNITS_KEY, length_unit);
            if length_unit == USER_DEFINED {
                writer.double(PROJ_LINEAR_UNIT_SIZE_KEY, units.linear_in_metres);
                if !write_esri_pe_string && !units.linear_name.is_empty() {
                    writer.ascii.insert(
                        PROJECTED_CITATION_KEY,
                        format!("LUnits = {}", units.linear_name),
                    );
                }
            }
        }

        if has_ellipsoid && (geographic == USER_DEFINED || version_1_0) {
            let angular_codes = [
                ("Degree", ANGULAR_DEGREE),
                ("arc-second", ANGULAR_ARC_SECOND),
                ("arc-minute", ANGULAR_ARC_MINUTE),
                ("grad", ANGULAR_GRAD),
                ("gon", ANGULAR_GON),
                ("radian", ANGULAR_RADIAN),
            ];
            match angular_codes
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&units.angular_name))
            {
                Some((_, code)) => writer.short(GEOG_ANGULAR_UNITS_KEY, i32::from(*code)),
                None => {
                    writer
                        .ascii
                        .insert(GEODETIC_CITATION_KEY, units.angular_name.clone());
                    writer.double(GEOG_ANGULAR_UNIT_SIZE_KEY, units.angular_in_radians);
                }
            }
        }

        let writes_name_citation = (is_projected && (projected == USER_DEFINED || version_1_0))
            || is_compound
            || is_local
            || (is_geocentric && (geographic == USER_DEFINED || version_1_0));
        if writes_name_citation {
            writer
                .ascii
                .insert(GT_CITATION_KEY, self.name().to_string());
        }

        if (geographic == USER_DEFINED || version_1_0)
            && let Some(name) = view.value("GEOGCS")
        {
            writer.ascii.insert(GEODETIC_CITATION_KEY, name.to_string());
        }

        if projected == USER_DEFINED {
            if geographic == USER_DEFINED
                && is_geographic
                && (units.angular_in_radians - DEGREE_IN_RADIANS).abs() < 1e-9
            {
                geographic = match datum {
                    DATUM_NORTH_AMERICAN_1927 => GEOGRAPHIC_NAD27,
                    DATUM_NORTH_AMERICAN_1983 => GEOGRAPHIC_NAD83,
                    DATUM_WGS84 | DATUM_WGS84_ENSEMBLE_MEMBER => GEOGRAPHIC_WGS84,
                    _ => USER_DEFINED,
                };
            }
            if geographic != USER_DEFINED {
                writer.short(GEODETIC_CRS_KEY, geographic);
            } else if datum != USER_DEFINED {
                writer.short(GEODETIC_CRS_KEY, USER_DEFINED);
                writer.short(GEODETIC_DATUM_KEY, datum);
            } else if spheroid != USER_DEFINED {
                writer.short(GEODETIC_CRS_KEY, USER_DEFINED);
                writer.short(GEODETIC_DATUM_KEY, USER_DEFINED);
                writer.short(ELLIPSOID_KEY, spheroid);
            } else if semi_major != 0.0 {
                writer.short(GEODETIC_CRS_KEY, USER_DEFINED);
                writer.short(GEODETIC_DATUM_KEY, USER_DEFINED);
                writer.short(ELLIPSOID_KEY, USER_DEFINED);
                writer.double(ELLIPSOID_SEMI_MAJOR_AXIS_KEY, semi_major);
                if inverse_flattening == 0.0 {
                    writer.double(ELLIPSOID_SEMI_MINOR_AXIS_KEY, semi_major);
                } else {
                    writer.double(ELLIPSOID_INVERSE_FLATTENING_KEY, inverse_flattening);
                }
            }
            if geographic == USER_DEFINED || version_1_0 {
                if inverse_flattening != 0.0 {
                    writer.double(ELLIPSOID_INVERSE_FLATTENING_KEY, inverse_flattening);
                }
                if semi_major != 0.0 {
                    writer.double(ELLIPSOID_SEMI_MAJOR_AXIS_KEY, semi_major);
                }
                if geographic == USER_DEFINED
                    && let Some(citation) = writer.ascii.get(&GEODETIC_CITATION_KEY).cloned()
                    && !citation.is_empty()
                    && let Some(rewritten) = geographic_citation(
                        &view,
                        self,
                        citation,
                        &units,
                        DatumCodes { datum, spheroid },
                    )
                {
                    if let Some(longitude) = rewritten.prime_meridian_longitude {
                        writer.double(PRIME_MERIDIAN_LONGITUDE_KEY, longitude);
                    }
                    writer.ascii.insert(GEODETIC_CITATION_KEY, rewritten.text);
                }
            }
        }

        if (geographic == USER_DEFINED || version_1_0)
            && let Some(towgs84) = towgs84_of(self)
        {
            let translations_only = towgs84[3..].iter().all(|value| *value == 0.0);
            if translations_only {
                let zero_translation = towgs84[..3].iter().all(|value| *value == 0.0);
                if !(geographic == GEOGRAPHIC_WGS84 && zero_translation) {
                    writer.keys.insert(
                        GEOG_TOWGS84_KEY,
                        GeoKeyValue::Doubles(towgs84[..3].to_vec()),
                    );
                }
            } else {
                writer
                    .keys
                    .insert(GEOG_TOWGS84_KEY, GeoKeyValue::Doubles(towgs84.to_vec()));
            }
        }

        if let Some(vertical_name) = view.value("COMPD_CS|VERT_CS") {
            let vertical_code = view.epsg_code("COMPD_CS|VERT_CS").filter(|code| *code != 0);
            match vertical_code {
                Some(code) => writer.short(VERTICAL_CRS_KEY, code),
                None if !version_1_0 => writer.short(VERTICAL_CRS_KEY, USER_DEFINED),
                None => {}
            }
            if version_1_0 || vertical_code.is_none() {
                writer
                    .ascii
                    .insert(VERTICAL_CITATION_KEY, vertical_name.to_string());
                let keyed = [
                    ("COMPD_CS|VERT_CS|VERT_DATUM", VERTICAL_DATUM_KEY),
                    ("COMPD_CS|VERT_CS|UNIT", VERTICAL_UNITS_KEY),
                ];
                for (path, id) in keyed {
                    match view.epsg_code(path).filter(|code| *code != 0) {
                        Some(code) => writer.short(id, code),
                        None if !version_1_0 => writer.short(id, USER_DEFINED),
                        None => {}
                    }
                }
            }
        } else if !version_1_0 && vertical_crs_value != 0 {
            writer.short(VERTICAL_CRS_KEY, vertical_crs_value);
        }

        Ok(writer.into_directory())
    }
}
