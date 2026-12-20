// adapted from PROJ src/iso19111/io.cpp (PROJStringSyntaxParser, PROJStringParser, formatToString), src/internal.cpp (pj_shrink, pj_trim_argc), src/dmstor.cpp, src/ellps.cpp, src/datums.cpp, src/iso19111/datum.cpp (Ellipsoid::identify, Ellipsoid::_exportToPROJString, PrimeMeridian::_exportToPROJString) and src/iso19111/operation/parammappings.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::cell::Cell;
use std::sync::Arc;

use super::common::{Measure, ObjectDomain, UnitOfMeasure, UnitType, leading_integer};
use super::coordinate_system::{
    AxisDirection, CartesianCs, CoordinateSystemAxis, EllipsoidalCs, GeodeticCs, SphericalCs,
    VerticalCs,
};
use super::crs::{
    CompoundCrs, Crs, DerivedGeodeticBaseCrs, DerivedGeographicCrs, GeodeticBaseCrs, GeodeticCrs,
    GeographicCrs, ProjectedCrs, VerticalCrs,
};
use super::crs_dimensions::promote_to_3d;
use super::crs_proj_string::crs_proj4_definition;
use super::datum::{
    EARTH, Ellipsoid, EllipsoidShape, GeodeticDatum, GeodeticReferenceFrame, PrimeMeridian,
    VerticalDatum, VerticalReferenceFrame, WKT1_GEOID_MODEL_DERIVED, guess_body_name,
};
use super::metadata::{EPSG, Identifier};
use super::method_epsg_code;
use super::operation::{
    Conversion, OperationMethod, OperationParameter, OperationParameterValue, ParameterValue,
};
use super::proj_init::{Proj4InitRules, init_file_section, registry_crs, registry_crs_init};
use super::proj_pipeline::{PipelineStep, StepParameter, quoted_if_needed, step_text};
use super::proj_to_string;
use super::wkt::{
    METHOD_TRANSVERSE_MERCATOR_SOUTH_ORIENTATED, MethodMapping, PROJECTION_METHOD_MAPPINGS,
    ParamMapping, axis, bound_crs_from_geoid_grids, bound_crs_from_nadgrids,
    bound_crs_from_towgs84, conversion_from_mapping, conversion_from_method_code,
    correct_towgs84_rotation_signs, datum_with_greenwich_prime_meridian, easting_northing,
    epsg_identifier, geocentric, grad, identified, mapping_by_code, mapping_by_wkt2_name,
    wgs84_datum, wgs84_geographic_3d_crs, wgs84_geographic_crs, with_meridian,
};
use crate::datum_transformation::{GeocentricConversion, GeodeticCoord};
use crate::operation_factory::ProjPipeline;
use crate::projection::by_proj_name::{
    ProjectionParameters, SetupError, latitude_of_origin_and_scale, parameters_read_by_setup,
};
use crate::{Error, ProjErrorCode};

const UNKNOWN: &str = "unknown";
const UNKNOWN_BASED_ON: &str = "Unknown based on ";
const DEG_TO_RAD: f64 = std::f64::consts::PI / 180.0;
const RAD_TO_DEG: f64 = 180.0 / std::f64::consts::PI;
// dmstor.cpp's degree, arc minute and arc second in radians
const DMS_UNITS: [f64; 3] = [DEG_TO_RAD, 0.0002908882086657216, 4.84813681109536e-6];

fn unsupported(reason: impl std::fmt::Display) -> Error {
    Error::UnsupportedCrs(format!("PROJ string: {reason}"))
}

struct Parameter {
    key: String,
    value: String,
    used: Cell<bool>,
    // param.cpp marks the parameters the projection's setup looks up, which io.cpp keeps in the CRS
    read_by_projection: Cell<bool>,
}

struct Step {
    name: String,
    parameters: Vec<Parameter>,
}

impl Step {
    fn find(&self, key: &str) -> Option<&Parameter> {
        // PROJStringParser::Private::getParamValue, which marks what it reads as used
        let parameter = self
            .parameters
            .iter()
            .find(|parameter| parameter.key.eq_ignore_ascii_case(key))?;
        parameter.used.set(true);
        Some(parameter)
    }

    fn has(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    fn mark_used(&self, key: &str) {
        self.find(key);
    }

    fn value(&self, key: &str) -> &str {
        self.find(key)
            .map_or("", |parameter| parameter.value.as_str())
    }

    fn value_k(&self) -> &str {
        let Some(parameter) = self.parameters.iter().find(|parameter| {
            parameter.key.eq_ignore_ascii_case("k") || parameter.key.eq_ignore_ascii_case("k_0")
        }) else {
            return "";
        };
        parameter.used.set(true);
        &parameter.value
    }
}

fn merge_greedy_separators(words: Vec<String>) -> Vec<String> {
    // pj_shrink makes '=' and ',' consume the whitespace around them
    let mut merged: Vec<String> = Vec::new();
    for word in words {
        let joins_previous = merged
            .last()
            .is_some_and(|previous| previous.ends_with(['=', ',']))
            || word.starts_with(['=', ',']);
        match merged.last_mut() {
            Some(previous) if joins_previous => previous.push_str(&word),
            _ => merged.push(word),
        }
    }
    merged
}

pub(crate) fn words(text: &str) -> Result<Vec<String>, Error> {
    // pj_shrink and pj_trim_argc: whitespace and ';' separate words, a leading '+' is dropped and a value may be quoted, "" standing for a quote
    let mut words = Vec::new();
    let mut current = String::new();
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '"' && current.ends_with('=') {
            loop {
                match characters.next() {
                    None => return Err(unsupported("unterminated quoted value")),
                    Some('"') if characters.peek() == Some(&'"') => {
                        characters.next();
                        current.push('"');
                    }
                    Some('"') => break,
                    Some(other) => current.push(other),
                }
            }
            continue;
        }
        if character.is_whitespace() || character == ';' {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        if character == '+' && current.is_empty() {
            continue;
        }
        current.push(character);
    }
    if !current.is_empty() {
        words.push(current);
    }
    Ok(merge_greedy_separators(words))
}

pub(crate) fn words_with_whole_title(text: &str) -> Result<Vec<String>, Error> {
    let text = text.trim_start();
    let Some(after) = text
        .strip_prefix("+title=")
        .filter(|after| !after.starts_with('"'))
    else {
        return words(text);
    };
    match after.find(" +") {
        // io.cpp PROJStringSyntaxParser reads "+title=several words +foo=bar" as one title
        Some(plus) if after[..plus].contains(' ') => {
            let mut whole = vec![format!("title={}", &after[..plus])];
            whole.extend(words(&after[plus..])?);
            Ok(whole)
        }
        _ => words(text),
    }
}

struct Parsed {
    // io.cpp PROJStringSyntaxParser names the step by its +init= when there is one, as Step::isInit
    step: Step,
    named_by_init: bool,
    title: String,
}

fn parse_syntax(text: &str) -> Result<Parsed, Error> {
    // PROJStringSyntaxParser for a string with no pipeline, which holds at most one step
    let words = words_with_whole_title(text)?;
    let named_by_init = words.iter().any(|word| word.starts_with("init="));
    let mut title = String::new();
    let mut name: Option<String> = None;
    let mut parameters = Vec::new();
    for word in words {
        if word == "proj=pipeline" || word == "step" {
            return Err(unsupported(
                "a pipeline is a coordinate operation, not a CRS",
            ));
        }
        if let Some(init) = word.strip_prefix("init=") {
            name = Some(init.to_string());
            continue;
        }
        if word == "inv" {
            return Err(unsupported("+inv makes an inverse operation, not a CRS"));
        }
        if let Some(value) = word.strip_prefix("title=") {
            title = value.to_string();
            continue;
        }
        // PROJStringSyntaxParser keeps a +proj= as a parameter of a step an +init= names
        if let (None, false, Some(step_name)) = (&name, named_by_init, word.strip_prefix("proj=")) {
            name = Some(step_name.to_string());
            continue;
        }
        let (key, value) = word.split_once('=').unwrap_or((word.as_str(), ""));
        parameters.push(Parameter {
            key: key.to_string(),
            value: value.to_string(),
            used: Cell::new(false),
            read_by_projection: Cell::new(false),
        });
    }
    let name = name.ok_or_else(|| unsupported("no +proj= names a CRS"))?;
    Ok(Parsed {
        step: Step { name, parameters },
        named_by_init,
        title,
    })
}

fn scanned_number_length(text: &[u8]) -> usize {
    // strtod over decimal digits, stopping at the 'd' or 'D' that proj_strtod cuts off
    let digits = |from: usize| {
        text[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let integer = digits(0);
    let mut length = integer;
    let mut fraction = 0;
    if text.get(length) == Some(&b'.') {
        fraction = digits(length + 1);
        length += 1 + fraction;
    }
    if integer + fraction == 0 {
        return 0;
    }
    if matches!(text.get(length), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(text.get(length + 1), Some(b'+' | b'-')));
        let exponent = digits(length + 1 + sign);
        if exponent > 0 {
            length += 1 + sign + exponent;
        }
    }
    length
}

pub(crate) fn dmstor(text: &str) -> Option<(f64, usize)> {
    // dmstor.cpp: radians and the count of bytes read, None where dmstor answers HUGE_VAL
    let bytes = text.as_bytes();
    let leading = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_whitespace())
        .count();
    let work: Vec<u8> = bytes[leading..]
        .iter()
        .copied()
        .take_while(|&byte| byte.is_ascii_graphic() || byte == 0xC2 || byte == 0xB0)
        .take(63)
        .collect();
    let mut position = 0;
    let mut sign = b'+';
    if let Some(&first @ (b'+' | b'-')) = work.first() {
        sign = first;
        position = 1;
    }
    let mut value = 0.0;
    let mut next_unit = 0;
    while next_unit < 3 {
        let Some(&byte) = work.get(position) else {
            break;
        };
        if !(byte.is_ascii_digit() || byte == b'.') {
            break;
        }
        let length = scanned_number_length(&work[position..]);
        let number: f64 = std::str::from_utf8(&work[position..position + length])
            .ok()?
            .parse()
            .unwrap_or(0.0);
        position += length;
        let mut advance = 1;
        let unit = match work.get(position) {
            Some(b'D' | b'd' | 0xB0) => 0,
            Some(b'\'') => 1,
            Some(b'"') => 2,
            Some(0xC2) if work.get(position + 1) == Some(&0xB0) => {
                advance = 2;
                0
            }
            Some(b'r' | b'R') => {
                if next_unit != 0 {
                    return None;
                }
                position += 1;
                value = number;
                break;
            }
            _ => {
                value += number * DMS_UNITS[next_unit];
                break;
            }
        };
        if unit < next_unit {
            return None;
        }
        value += number * DMS_UNITS[unit];
        position += advance;
        next_unit = unit + 1;
    }
    if let Some(index) = work
        .get(position)
        .and_then(|byte| b"NnEeSsWw".iter().position(|letter| letter == byte))
    {
        sign = if index >= 4 { b'-' } else { b'+' };
        position += 1;
    }
    if sign == b'-' {
        value = -value;
    }
    Some((value, leading + position))
}

fn angular_degrees(text: &str) -> Option<f64> {
    // io.cpp getAngularValue, which wants the whole value read
    let (radians, length) = dmstor(text)?;
    (length == text.len()).then_some(radians * RAD_TO_DEG)
}

fn angular_degrees_or_zero(text: &str) -> f64 {
    angular_degrees(text).unwrap_or(0.0)
}

fn numeric_or_zero(text: &str) -> f64 {
    // io.cpp getNumericValue, where c_locale_stod gives 0 for what it cannot read
    text.parse().unwrap_or(0.0)
}

fn parsed_number(key: &str, text: &str) -> Result<f64, Error> {
    text.parse()
        .map_err(|_| unsupported(format!("invalid value for {key}")))
}

struct LinearUnit {
    proj_name: &'static str,
    metres: f64,
    name: &'static str,
    epsg_code: i32,
}

// io.cpp linearUnitDescs, a zero code for units EPSG does not have
static LINEAR_UNITS: [LinearUnit; 23] = [
    LinearUnit {
        proj_name: "mm",
        metres: 0.001,
        name: "millimetre",
        epsg_code: 1025,
    },
    LinearUnit {
        proj_name: "cm",
        metres: 0.01,
        name: "centimetre",
        epsg_code: 1033,
    },
    LinearUnit {
        proj_name: "m",
        metres: 1.0,
        name: "metre",
        epsg_code: 9001,
    },
    LinearUnit {
        proj_name: "meter",
        metres: 1.0,
        name: "metre",
        epsg_code: 9001,
    },
    LinearUnit {
        proj_name: "metre",
        metres: 1.0,
        name: "metre",
        epsg_code: 9001,
    },
    LinearUnit {
        proj_name: "ft",
        metres: 0.3048,
        name: "foot",
        epsg_code: 9002,
    },
    LinearUnit {
        proj_name: "us-ft",
        metres: 0.3048006096012192,
        name: "US survey foot",
        epsg_code: 9003,
    },
    LinearUnit {
        proj_name: "fath",
        metres: 1.8288,
        name: "fathom",
        epsg_code: 9014,
    },
    LinearUnit {
        proj_name: "kmi",
        metres: 1852.0,
        name: "nautical mile",
        epsg_code: 9030,
    },
    LinearUnit {
        proj_name: "us-ch",
        metres: 20.11684023368047,
        name: "US survey chain",
        epsg_code: 9033,
    },
    LinearUnit {
        proj_name: "us-mi",
        metres: 1609.347218694437,
        name: "US survey mile",
        epsg_code: 9035,
    },
    LinearUnit {
        proj_name: "km",
        metres: 1000.0,
        name: "kilometre",
        epsg_code: 9036,
    },
    LinearUnit {
        proj_name: "ind-ft",
        metres: 0.30479841,
        name: "Indian foot (1937)",
        epsg_code: 9081,
    },
    LinearUnit {
        proj_name: "ind-yd",
        metres: 0.91439523,
        name: "Indian yard (1937)",
        epsg_code: 9085,
    },
    LinearUnit {
        proj_name: "mi",
        metres: 1609.344,
        name: "Statute mile",
        epsg_code: 9093,
    },
    LinearUnit {
        proj_name: "yd",
        metres: 0.9144,
        name: "yard",
        epsg_code: 9096,
    },
    LinearUnit {
        proj_name: "ch",
        metres: 20.1168,
        name: "chain",
        epsg_code: 9097,
    },
    LinearUnit {
        proj_name: "link",
        metres: 0.201168,
        name: "link",
        epsg_code: 9098,
    },
    LinearUnit {
        proj_name: "dm",
        metres: 0.1,
        name: "decimetre",
        epsg_code: 0,
    },
    LinearUnit {
        proj_name: "in",
        metres: 0.0254,
        name: "inch",
        epsg_code: 0,
    },
    LinearUnit {
        proj_name: "us-in",
        metres: 0.025400050800101,
        name: "US survey inch",
        epsg_code: 0,
    },
    LinearUnit {
        proj_name: "us-yd",
        metres: 0.914401828803658,
        name: "US survey yard",
        epsg_code: 0,
    },
    LinearUnit {
        proj_name: "ind-ch",
        metres: 20.11669506,
        name: "Indian chain",
        epsg_code: 0,
    },
];

impl LinearUnit {
    fn unit(&self) -> UnitOfMeasure {
        let (code_space, code) = if self.epsg_code == 0 {
            (String::new(), String::new())
        } else {
            (EPSG.to_string(), self.epsg_code.to_string())
        };
        UnitOfMeasure {
            name: self.name.to_string(),
            conversion_to_si: self.metres,
            unit_type: UnitType::Linear,
            code_space,
            code,
        }
    }
}

fn proj_linear_unit(metres: f64) -> Option<&'static LinearUnit> {
    // common.cpp UnitOfMeasure::exportToPROJString names a linear unit within a relative 1e-10 of a units.cpp pj_units factor, which are linearUnitDescs' factors
    LINEAR_UNITS
        .iter()
        .find(|linear| (linear.metres - metres).abs() < 1e-10 * metres)
}

pub(crate) fn proj_linear_unit_metres(metres: f64) -> Option<f64> {
    proj_linear_unit(metres).map(|linear| linear.metres)
}

pub(crate) fn proj_linear_unit_name(metres: f64) -> Option<&'static str> {
    proj_linear_unit(metres).map(|linear| linear.proj_name)
}

fn build_unit(step: &Step, units_key: &str, to_metre_key: &str) -> Result<UnitOfMeasure, Error> {
    // PROJStringParser::Private::buildUnit
    let mut unit = UnitOfMeasure::metre();
    let mut matched = None;
    let units = step.value(units_key);
    if !units.is_empty() {
        matched = Some(
            LINEAR_UNITS
                .iter()
                .find(|linear| linear.proj_name == units)
                .ok_or_else(|| unsupported(format!("unhandled {units_key}={units}")))?,
        );
    }
    let to_metre = if to_metre_key.is_empty() {
        ""
    } else {
        step.value(to_metre_key)
    };
    if !to_metre.is_empty() {
        let metres = parsed_number(to_metre_key, to_metre)?;
        matched = LINEAR_UNITS
            .iter()
            .find(|linear| (linear.metres - metres).abs() < 1e-10 * metres);
        if matched.is_none() {
            if metres == 0.0 {
                return Err(unsupported("invalid unit value"));
            }
            unit = UnitOfMeasure {
                name: UNKNOWN.to_string(),
                conversion_to_si: metres,
                unit_type: UnitType::Linear,
                code_space: String::new(),
                code: String::new(),
            };
        }
    }
    Ok(matched.map_or(unit, LinearUnit::unit))
}

enum ProjEllipsoidShape {
    InverseFlattening(f64),
    SemiMinorAxis(f64),
}

pub(super) struct ProjEllipsoid {
    semi_major_axis: f64,
    shape: ProjEllipsoidShape,
    name: &'static str,
    pub(super) proj_name: &'static str,
}

const fn by_inverse_flattening(
    proj_name: &'static str,
    semi_major_axis: f64,
    inverse_flattening: f64,
    name: &'static str,
) -> ProjEllipsoid {
    ProjEllipsoid {
        semi_major_axis,
        shape: ProjEllipsoidShape::InverseFlattening(inverse_flattening),
        name,
        proj_name,
    }
}

const fn by_semi_minor_axis(
    proj_name: &'static str,
    semi_major_axis: f64,
    semi_minor_axis: f64,
    name: &'static str,
) -> ProjEllipsoid {
    ProjEllipsoid {
        semi_major_axis,
        shape: ProjEllipsoidShape::SemiMinorAxis(semi_minor_axis),
        name,
        proj_name,
    }
}

// ellps.cpp pj_ellps, in its order
static PROJ_ELLIPSOIDS: [ProjEllipsoid; 46] = [
    by_inverse_flattening("MERIT", 6378137.0, 298.257, "MERIT 1983"),
    by_inverse_flattening("SGS85", 6378136.0, 298.257, "Soviet Geodetic System 85"),
    by_inverse_flattening("GRS80", 6378137.0, 298.257222101, "GRS 1980(IUGG, 1980)"),
    by_inverse_flattening("IAU76", 6378140.0, 298.257, "IAU 1976"),
    by_inverse_flattening("airy", 6377563.396, 299.3249646, "Airy 1830"),
    by_inverse_flattening("APL4.9", 6378137.0, 298.25, "Appl. Physics. 1965"),
    by_inverse_flattening("NWL9D", 6378145.0, 298.25, "Naval Weapons Lab., 1965"),
    by_semi_minor_axis("mod_airy", 6377340.189, 6356034.446, "Modified Airy"),
    by_inverse_flattening("andrae", 6377104.43, 300.0, "Andrae 1876 (Den., Iclnd.)"),
    by_inverse_flattening(
        "danish",
        6377019.2563,
        300.0,
        "Andrae 1876 (Denmark, Iceland)",
    ),
    by_inverse_flattening(
        "aust_SA",
        6378160.0,
        298.25,
        "Australian Natl & S. Amer. 1969",
    ),
    by_inverse_flattening("GRS67", 6378160.0, 298.247167427, "GRS 67(IUGG 1967)"),
    by_inverse_flattening("GSK2011", 6378136.5, 298.2564151, "GSK-2011"),
    by_inverse_flattening("bessel", 6377397.155, 299.1528128, "Bessel 1841"),
    by_inverse_flattening(
        "bess_nam",
        6377483.865,
        299.1528128,
        "Bessel 1841 (Namibia)",
    ),
    by_semi_minor_axis("clrk66", 6378206.4, 6356583.8, "Clarke 1866"),
    by_inverse_flattening("clrk80", 6378249.145, 293.4663, "Clarke 1880 mod."),
    by_inverse_flattening(
        "clrk80ign",
        6378249.2,
        293.4660212936269,
        "Clarke 1880 (IGN).",
    ),
    by_inverse_flattening("CPM", 6375738.7, 334.29, "Comm. des Poids et Mesures 1799"),
    by_inverse_flattening("delmbr", 6376428.0, 311.5, "Delambre 1810 (Belgium)"),
    by_inverse_flattening("engelis", 6378136.05, 298.2566, "Engelis 1985"),
    by_inverse_flattening("evrst30", 6377276.345, 300.8017, "Everest 1830"),
    by_inverse_flattening("evrst48", 6377304.063, 300.8017, "Everest 1948"),
    by_inverse_flattening("evrst56", 6377301.243, 300.8017, "Everest 1956"),
    by_inverse_flattening("evrst69", 6377295.664, 300.8017, "Everest 1969"),
    by_inverse_flattening(
        "evrstSS",
        6377298.556,
        300.8017,
        "Everest (Sabah & Sarawak)",
    ),
    by_inverse_flattening("fschr60", 6378166.0, 298.3, "Fischer (Mercury Datum) 1960"),
    by_inverse_flattening("fschr60m", 6378155.0, 298.3, "Modified Fischer 1960"),
    by_inverse_flattening("fschr68", 6378150.0, 298.3, "Fischer 1968"),
    by_inverse_flattening("helmert", 6378200.0, 298.3, "Helmert 1906"),
    by_inverse_flattening("hough", 6378270.0, 297.0, "Hough"),
    by_inverse_flattening(
        "intl",
        6378388.0,
        297.0,
        "International 1924 (Hayford 1909, 1910)",
    ),
    by_inverse_flattening("krass", 6378245.0, 298.3, "Krassovsky, 1942"),
    by_inverse_flattening("kaula", 6378163.0, 298.24, "Kaula 1961"),
    by_inverse_flattening("lerch", 6378139.0, 298.257, "Lerch 1979"),
    by_inverse_flattening("mprts", 6397300.0, 191.0, "Maupertius 1738"),
    by_semi_minor_axis("new_intl", 6378157.5, 6356772.2, "New International 1967"),
    by_semi_minor_axis("plessis", 6376523.0, 6355863.0, "Plessis 1817 (France)"),
    by_inverse_flattening("PZ90", 6378136.0, 298.25784, "PZ-90"),
    by_semi_minor_axis("SEasia", 6378155.0, 6356773.3205, "Southeast Asia"),
    by_semi_minor_axis("walbeck", 6376896.0, 6355834.8467, "Walbeck"),
    by_inverse_flattening("WGS60", 6378165.0, 298.3, "WGS 60"),
    by_inverse_flattening("WGS66", 6378145.0, 298.25, "WGS 66"),
    by_inverse_flattening("WGS72", 6378135.0, 298.26, "WGS 72"),
    by_inverse_flattening("WGS84", 6378137.0, 298.257223563, "WGS 84"),
    by_semi_minor_axis("sphere", 6370997.0, 6370997.0, "Normal Sphere (r=6370997)"),
];

fn metre(value: f64) -> Measure {
    Measure::new(value, UnitOfMeasure::metre())
}

fn flattened_ellipsoid(
    name: &str,
    identifiers: Vec<Identifier>,
    semi_major_axis: f64,
    inverse_flattening: f64,
    celestial_body: String,
) -> Ellipsoid {
    // Ellipsoid::createFlattenedSphere, where a zero inverse flattening is a sphere
    let shape = if inverse_flattening == 0.0 {
        EllipsoidShape::Sphere
    } else {
        EllipsoidShape::InverseFlattening(inverse_flattening)
    };
    Ellipsoid {
        name: name.to_string(),
        identifiers,
        semi_major_axis: metre(semi_major_axis),
        shape,
        celestial_body,
    }
}

fn two_axis_ellipsoid(
    name: &str,
    semi_major_axis: f64,
    semi_minor_axis: f64,
    celestial_body: String,
) -> Ellipsoid {
    Ellipsoid {
        name: name.to_string(),
        identifiers: Vec::new(),
        semi_major_axis: metre(semi_major_axis),
        shape: EllipsoidShape::SemiMinorAxis(metre(semi_minor_axis)),
        celestial_body,
    }
}

fn sphere(radius: f64, celestial_body: String) -> Ellipsoid {
    Ellipsoid {
        name: UNKNOWN.to_string(),
        identifiers: Vec::new(),
        semi_major_axis: metre(radius),
        shape: EllipsoidShape::Sphere,
        celestial_body,
    }
}

impl ProjEllipsoid {
    fn ellipsoid(&self) -> Ellipsoid {
        match self.shape {
            ProjEllipsoidShape::InverseFlattening(inverse_flattening) => flattened_ellipsoid(
                self.name,
                Vec::new(),
                self.semi_major_axis,
                inverse_flattening,
                EARTH.to_string(),
            ),
            ProjEllipsoidShape::SemiMinorAxis(semi_minor_axis) => two_axis_ellipsoid(
                self.name,
                self.semi_major_axis,
                semi_minor_axis,
                EARTH.to_string(),
            ),
        }
    }
}

pub(crate) fn proj_named_ellipsoid(proj_name: &str) -> Option<crate::Ellipsoid> {
    // ellps.cpp pj_ellps, which an +ellps= parameter names
    PROJ_ELLIPSOIDS
        .iter()
        .find(|known| known.proj_name == proj_name)
        .map(|known| crate::Ellipsoid::from(&known.ellipsoid()))
}

pub(super) fn proj_well_known_ellipsoid(
    a: f64,
    b: f64,
    inverse_flattening: f64,
) -> Option<&'static ProjEllipsoid> {
    // datum.cpp Ellipsoid::lookForProjWellKnownEllps
    PROJ_ELLIPSOIDS.iter().find(|known| {
        (a - known.semi_major_axis).abs() < 1e-10 * known.semi_major_axis
            && match known.shape {
                ProjEllipsoidShape::SemiMinorAxis(known_b) => (b - known_b).abs() < 1e-10 * known_b,
                ProjEllipsoidShape::InverseFlattening(known_inverse_flattening) => {
                    (inverse_flattening - known_inverse_flattening).abs()
                        < 1e-10 * known_inverse_flattening
                }
            }
    })
}

pub(crate) fn proj_string_number(value: f64) -> String {
    // io.cpp formatToString rounds a value within 1e-8 of a tenth to that tenth before writing it
    let tenths = value * 10.0;
    let rounded = if (tenths - tenths.round()).abs() < 1e-8 {
        tenths.round() / 10.0
    } else {
        value
    };
    proj_to_string(rounded, 15)
}

pub(crate) fn proj_ellipsoid_parameters(
    ellipsoid: &crate::Ellipsoid,
    defining_semi_minor_axis: Option<f64>,
) -> String {
    // datum.cpp Ellipsoid::_exportToPROJString
    let inverse_flattening = if ellipsoid.f == 0.0 {
        0.0
    } else {
        1.0 / ellipsoid.f
    };
    if let Some(known) = proj_well_known_ellipsoid(ellipsoid.a, ellipsoid.b(), inverse_flattening) {
        return format!("+ellps={}", known.proj_name);
    }
    if ellipsoid.f == 0.0 {
        return format!("+R={}", proj_string_number(ellipsoid.a));
    }
    match defining_semi_minor_axis {
        Some(semi_minor_axis) => format!(
            "+a={} +b={}",
            proj_string_number(ellipsoid.a),
            proj_string_number(semi_minor_axis)
        ),
        None => format!(
            "+a={} +rf={}",
            proj_string_number(ellipsoid.a),
            proj_string_number(inverse_flattening)
        ),
    }
}

pub(crate) fn defining_semi_minor_axis(ellipsoid: &Ellipsoid) -> Option<f64> {
    match &ellipsoid.shape {
        EllipsoidShape::SemiMinorAxis(semi_minor_axis) => Some(semi_minor_axis.si_value()),
        EllipsoidShape::Sphere | EllipsoidShape::InverseFlattening(_) => None,
    }
}

pub(crate) fn proj_datum_ellipsoid_parameters(ellipsoid: &Ellipsoid) -> String {
    proj_ellipsoid_parameters(
        &crate::Ellipsoid::from(ellipsoid),
        defining_semi_minor_axis(ellipsoid),
    )
}

fn identified_ellipsoid(mut ellipsoid: Ellipsoid) -> Ellipsoid {
    // Ellipsoid::identify and lookForProjWellKnownEllps name an unnamed ellipsoid after a PROJ one of the same shape
    if !ellipsoid.name.is_empty() && ellipsoid.name != UNKNOWN {
        return ellipsoid;
    }
    let known = proj_well_known_ellipsoid(
        ellipsoid.semi_major_axis.si_value(),
        ellipsoid.compute_semi_minor_axis().si_value(),
        ellipsoid.computed_inverse_flattening(),
    );
    if let Some(known) = known {
        ellipsoid.name = if known.name.starts_with("GRS 1980") {
            "GRS 1980".to_string()
        } else {
            known.name.to_string()
        };
    }
    ellipsoid
}

fn epsg_ellipsoid(
    name: &str,
    code: i32,
    semi_major_axis: f64,
    inverse_flattening: f64,
) -> Ellipsoid {
    flattened_ellipsoid(
        name,
        vec![epsg_identifier(code)],
        semi_major_axis,
        inverse_flattening,
        EARTH.to_string(),
    )
}

fn epsg_frame(
    name: &str,
    code: i32,
    ellipsoid: Ellipsoid,
    prime_meridian: PrimeMeridian,
) -> GeodeticReferenceFrame {
    GeodeticReferenceFrame {
        name: name.to_string(),
        identifiers: vec![epsg_identifier(code)],
        remarks: String::new(),
        domains: Vec::new(),
        anchor: None,
        anchor_epoch: None,
        ellipsoid,
        prime_meridian,
        dynamic: None,
    }
}

fn frame(
    name: String,
    ellipsoid: Ellipsoid,
    prime_meridian: PrimeMeridian,
) -> GeodeticReferenceFrame {
    GeodeticReferenceFrame {
        name,
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        anchor: None,
        anchor_epoch: None,
        ellipsoid,
        prime_meridian,
        dynamic: None,
    }
}

fn grs_1980() -> Ellipsoid {
    epsg_ellipsoid("GRS 1980", 7019, 6378137.0, 298.257222101)
}

struct DatumDescription {
    proj_name: &'static str,
    datum_name: &'static str,
    datum_code: i32,
    ellipsoid_name: &'static str,
    ellipsoid_code: i32,
    semi_major_axis: f64,
    inverse_flattening: f64,
}

// io.cpp datumDescs
static DATUM_DESCRIPTIONS: [DatumDescription; 7] = [
    DatumDescription {
        proj_name: "GGRS87",
        datum_name: "Greek Geodetic Reference System 1987",
        datum_code: 6121,
        ellipsoid_name: "GRS 1980",
        ellipsoid_code: 7019,
        semi_major_axis: 6378137.0,
        inverse_flattening: 298.257222101,
    },
    DatumDescription {
        proj_name: "potsdam",
        datum_name: "Deutsches Hauptdreiecksnetz",
        datum_code: 6314,
        ellipsoid_name: "Bessel 1841",
        ellipsoid_code: 7004,
        semi_major_axis: 6377397.155,
        inverse_flattening: 299.1528128,
    },
    DatumDescription {
        proj_name: "carthage",
        datum_name: "Carthage",
        datum_code: 6223,
        ellipsoid_name: "Clarke 1880 (IGN)",
        ellipsoid_code: 7011,
        semi_major_axis: 6378249.2,
        inverse_flattening: 293.4660213,
    },
    DatumDescription {
        proj_name: "hermannskogel",
        datum_name: "Militar-Geographische Institut",
        datum_code: 6312,
        ellipsoid_name: "Bessel 1841",
        ellipsoid_code: 7004,
        semi_major_axis: 6377397.155,
        inverse_flattening: 299.1528128,
    },
    DatumDescription {
        proj_name: "ire65",
        datum_name: "TM65",
        datum_code: 6299,
        ellipsoid_name: "Airy Modified 1849",
        ellipsoid_code: 7002,
        semi_major_axis: 6377340.189,
        inverse_flattening: 299.3249646,
    },
    DatumDescription {
        proj_name: "nzgd49",
        datum_name: "New Zealand Geodetic Datum 1949",
        datum_code: 6272,
        ellipsoid_name: "International 1924",
        ellipsoid_code: 7022,
        semi_major_axis: 6378388.0,
        inverse_flattening: 297.0,
    },
    DatumDescription {
        proj_name: "OSGB36",
        datum_name: "OSGB 1936",
        datum_code: 6277,
        ellipsoid_name: "Airy 1830",
        ellipsoid_code: 7001,
        semi_major_axis: 6377563.396,
        inverse_flattening: 299.3249646,
    },
];

// datums.cpp pj_prime_meridians after greenwich, which buildPrimeMeridian matches by name
static PROJ_PRIME_MERIDIANS: [(&str, &str); 13] = [
    ("lisbon", "9d07'54.862\"W"),
    ("paris", "2d20'14.025\"E"),
    ("bogota", "74d04'51.3\"W"),
    ("madrid", "3d41'16.58\"W"),
    ("rome", "12d27'8.4\"E"),
    ("bern", "7d26'22.5\"E"),
    ("jakarta", "106d48'27.79\"E"),
    ("ferro", "17d40'W"),
    ("brussels", "4d22'4.71\"E"),
    ("stockholm", "18d3'29.8\"E"),
    ("athens", "23d42'58.815\"E"),
    ("oslo", "10d43'22.5\"E"),
    ("copenhagen", "12d34'40.35\"E"),
];

pub(crate) fn proj_prime_meridian_definition(name: &str) -> Option<&'static str> {
    // datums.cpp pj_prime_meridians starts with greenwich at 0dE
    if name == "greenwich" {
        return Some("0dE");
    }
    PROJ_PRIME_MERIDIANS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, definition)| *definition)
}

fn proj_named_prime_meridian(radians: f64) -> Option<(&'static str, f64)> {
    // datum.cpp PrimeMeridian::getPROJStringWellKnownName matches a meridian within 1e-10 radians
    PROJ_PRIME_MERIDIANS
        .iter()
        .map(|(name, definition)| {
            let known = dmstor(definition)
                .expect("datums.cpp meridians are DMS strings")
                .0;
            (*name, known)
        })
        .find(|(_, known)| (radians - known).abs() < 1e-10)
}

pub(crate) fn proj_well_known_prime_meridian(radians: f64) -> Option<f64> {
    proj_named_prime_meridian(radians).map(|(_, known)| known)
}

pub(crate) fn proj_prime_meridian_parameter(radians: f64) -> String {
    // datum.cpp PrimeMeridian::_exportToPROJString
    match proj_named_prime_meridian(radians) {
        Some((name, _)) => format!("+pm={name}"),
        None => format!(
            "+pm={}",
            proj_string_number(radians / UnitOfMeasure::degree().conversion_to_si)
        ),
    }
}

fn build_prime_meridian(step: &Step) -> Result<PrimeMeridian, Error> {
    // PROJStringParser::Private::buildPrimeMeridian
    let text = step.value("pm");
    if text.is_empty() {
        return Ok(PrimeMeridian::greenwich());
    }
    if let Some(degrees) = dmstor(text)
        .filter(|(_, length)| *length == text.len())
        .map(|(radians, _)| radians * RAD_TO_DEG)
    {
        return Ok(PrimeMeridian {
            name: UNKNOWN.to_string(),
            identifiers: Vec::new(),
            longitude: Measure::new(degrees, UnitOfMeasure::degree()),
        });
    }
    if text == "paris" {
        // PrimeMeridian::PARIS
        return Ok(PrimeMeridian {
            name: "Paris".to_string(),
            identifiers: vec![epsg_identifier(8903)],
            longitude: Measure::new(2.5969213, grad()),
        });
    }
    if text == "greenwich" {
        return Ok(PrimeMeridian {
            name: "Greenwich".to_string(),
            identifiers: Vec::new(),
            longitude: Measure::new(0.0, UnitOfMeasure::degree()),
        });
    }
    let (name, definition) = PROJ_PRIME_MERIDIANS
        .iter()
        .find(|(name, _)| *name == text)
        .ok_or_else(|| unsupported(format!("unknown pm {text}")))?;
    let (radians, _) = dmstor(definition).expect("datums.cpp meridians are DMS strings");
    let mut capitalized = name.to_string();
    capitalized[..1].make_ascii_uppercase();
    Ok(PrimeMeridian {
        name: capitalized,
        identifiers: Vec::new(),
        longitude: Measure::new(radians * RAD_TO_DEG, UnitOfMeasure::degree()),
    })
}

fn build_datum(step: &Step, title: &str) -> Result<GeodeticReferenceFrame, Error> {
    // PROJStringParser::Private::buildDatum
    let mut ellipsoid_name = step.value("ellps");
    let datum_name = step.value("datum");
    let radius = step.value("R");
    let a_text = step.value("a");
    let b_text = step.value("b");
    let rf_text = step.value("rf");
    let f_text = step.value("f");
    let es_text = step.value("es");
    let e_text = step.value("e");
    let numeric_parameter_present = [radius, a_text, b_text, rf_text, f_text, es_text, e_text]
        .iter()
        .any(|text| !text.is_empty());
    if !numeric_parameter_present
        && ellipsoid_name.is_empty()
        && datum_name.is_empty()
        && matches!(step.name.as_str(), "krovak" | "mod_krovak")
    {
        ellipsoid_name = "bessel";
    }
    let prime_meridian = build_prime_meridian(step)?;
    let prime_meridian_given = !step.value("pm").is_empty();
    // io.cpp fixupPrimeMeridan, where buildPrimeMeridian gives PrimeMeridian::GREENWICH to a string without +pm
    let fixed_up_prime_meridian = |ellipsoid: &Ellipsoid| {
        if prime_meridian_given {
            prime_meridian.clone()
        } else {
            PrimeMeridian::default_for(ellipsoid)
        }
    };
    let nadgrids = step.value("nadgrids");
    let towgs84 = step.value("towgs84");
    let datum_name_suffix = if !nadgrids.is_empty() {
        format!(" using nadgrids={nadgrids}")
    } else if !towgs84.is_empty() {
        format!(" using towgs84={towgs84}")
    } else {
        String::new()
    };
    let is_greenwich = prime_meridian.is_equivalent_to(&PrimeMeridian::greenwich());
    let override_prime_meridian = |frame_of_datum: GeodeticReferenceFrame| {
        if is_greenwich {
            return frame_of_datum;
        }
        frame(
            format!(
                "{UNKNOWN_BASED_ON}{} ellipsoid{datum_name_suffix}",
                frame_of_datum.ellipsoid.name
            ),
            frame_of_datum.ellipsoid,
            prime_meridian.clone(),
        )
    };
    let named_or = |fallback: String| {
        if title.is_empty() {
            fallback
        } else {
            title.to_string()
        }
    };

    if !radius.is_empty() {
        let radius: f64 = radius.parse().map_err(|_| unsupported("Invalid R value"))?;
        let ellipsoid = sphere(radius, guess_body_name(radius, "")?);
        let prime_meridian = fixed_up_prime_meridian(&ellipsoid);
        return Ok(frame(
            named_or(format!("{UNKNOWN}{datum_name_suffix}")),
            ellipsoid,
            prime_meridian,
        ));
    }

    let mut a = -1.0;
    let mut b = -1.0;
    let mut inverse_flattening = -1.0;
    if !datum_name.is_empty() {
        let datum = match datum_name {
            "WGS84" => override_prime_meridian(wgs84_datum()),
            "NAD83" => override_prime_meridian(epsg_frame(
                "North American Datum 1983",
                6269,
                grs_1980(),
                PrimeMeridian::greenwich(),
            )),
            "NAD27" => override_prime_meridian(epsg_frame(
                "North American Datum 1927",
                6267,
                Ellipsoid {
                    identifiers: vec![epsg_identifier(7008)],
                    ..two_axis_ellipsoid("Clarke 1866", 6378206.4, 6356583.8, EARTH.to_string())
                },
                PrimeMeridian::greenwich(),
            )),
            other => {
                let description = DATUM_DESCRIPTIONS
                    .iter()
                    .find(|description| description.proj_name == other)
                    .ok_or_else(|| unsupported(format!("unknown datum {other}")))?;
                epsg_frame(
                    description.datum_name,
                    description.datum_code,
                    epsg_ellipsoid(
                        description.ellipsoid_name,
                        description.ellipsoid_code,
                        description.semi_major_axis,
                        description.inverse_flattening,
                    ),
                    prime_meridian.clone(),
                )
            }
        };
        if !numeric_parameter_present {
            return Ok(datum);
        }
        a = datum.ellipsoid.semi_major_axis.si_value();
        inverse_flattening = datum.ellipsoid.computed_inverse_flattening();
    } else if !ellipsoid_name.is_empty() {
        let ellipsoid = match ellipsoid_name {
            "WGS84" => epsg_ellipsoid("WGS 84", 7030, 6378137.0, 298.257223563),
            "GRS80" => grs_1980(),
            other => PROJ_ELLIPSOIDS
                .iter()
                .find(|known| known.proj_name == other)
                .ok_or_else(|| unsupported(format!("unknown ellipsoid {other}")))?
                .ellipsoid(),
        };
        if !numeric_parameter_present {
            return Ok(frame(
                named_or(format!(
                    "{UNKNOWN_BASED_ON}{} ellipsoid{datum_name_suffix}",
                    ellipsoid.name
                )),
                ellipsoid,
                prime_meridian,
            ));
        }
        a = ellipsoid.semi_major_axis.si_value();
        match &ellipsoid.shape {
            EllipsoidShape::SemiMinorAxis(semi_minor_axis) => b = semi_minor_axis.si_value(),
            EllipsoidShape::Sphere | EllipsoidShape::InverseFlattening(_) => {
                inverse_flattening = ellipsoid.computed_inverse_flattening();
            }
        }
    }

    if !a_text.is_empty() {
        a = a_text.parse().map_err(|_| unsupported("Invalid a value"))?;
    }
    let grf = |ellipsoid: Ellipsoid| {
        let name = if ellipsoid.name != UNKNOWN {
            format!(
                "{UNKNOWN_BASED_ON}{} ellipsoid{datum_name_suffix}",
                ellipsoid.name
            )
        } else {
            format!("{UNKNOWN}{datum_name_suffix}")
        };
        let prime_meridian = fixed_up_prime_meridian(&ellipsoid);
        frame(named_or(name), ellipsoid, prime_meridian)
    };
    let inverse_of = |flattening: f64| {
        if flattening != 0.0 {
            1.0 / flattening
        } else {
            0.0
        }
    };

    if a > 0.0 && (b > 0.0 || !b_text.is_empty()) {
        if !b_text.is_empty() {
            b = b_text.parse().map_err(|_| unsupported("Invalid b value"))?;
        }
        return Ok(grf(identified_ellipsoid(two_axis_ellipsoid(
            UNKNOWN,
            a,
            b,
            guess_body_name(a, "")?,
        ))));
    }
    if a > 0.0 && (inverse_flattening >= 0.0 || !rf_text.is_empty()) {
        if !rf_text.is_empty() {
            inverse_flattening = rf_text
                .parse()
                .map_err(|_| unsupported("Invalid rf value"))?;
        }
        return Ok(grf(identified_ellipsoid(flattened_ellipsoid(
            UNKNOWN,
            Vec::new(),
            a,
            inverse_flattening,
            guess_body_name(a, "")?,
        ))));
    }
    if a > 0.0 && !f_text.is_empty() {
        let flattening: f64 = f_text.parse().map_err(|_| unsupported("Invalid f value"))?;
        return Ok(grf(identified_ellipsoid(flattened_ellipsoid(
            UNKNOWN,
            Vec::new(),
            a,
            inverse_of(flattening),
            guess_body_name(a, "")?,
        ))));
    }
    if a > 0.0 && !e_text.is_empty() {
        let eccentricity: f64 = e_text.parse().map_err(|_| unsupported("Invalid e value"))?;
        let flattening = 1.0 - eccentricity.asin().cos();
        return Ok(grf(identified_ellipsoid(flattened_ellipsoid(
            UNKNOWN,
            Vec::new(),
            a,
            inverse_of(flattening),
            guess_body_name(a, "")?,
        ))));
    }
    if a > 0.0 && !es_text.is_empty() {
        let squared_eccentricity: f64 = es_text
            .parse()
            .map_err(|_| unsupported("Invalid es value"))?;
        let flattening = 1.0 - (1.0 - squared_eccentricity).sqrt();
        return Ok(grf(identified_ellipsoid(flattened_ellipsoid(
            UNKNOWN,
            Vec::new(),
            a,
            inverse_of(flattening),
            guess_body_name(a, "")?,
        ))));
    }
    if a > 0.0 {
        // the sphere branch of buildDatum calls createGRF without Ellipsoid::identify
        return Ok(grf(sphere(a, guess_body_name(a, "")?)));
    }
    for (text, key) in [
        (b_text, "b"),
        (rf_text, "rf"),
        (f_text, "f"),
        (e_text, "e"),
        (es_text, "es"),
    ] {
        if !text.is_empty() {
            return Err(unsupported(format!("{key} found, but a missing")));
        }
    }
    Ok(override_prime_meridian(wgs84_datum()))
}

#[derive(Clone, Copy, PartialEq)]
enum AxisType {
    Regular,
    NorthPole,
    SouthPole,
}

fn axes_from_step(
    step: &Step,
    unit: &UnitOfMeasure,
    axis_type: AxisType,
    ignore_proj_axis: bool,
) -> Result<[CoordinateSystemAxis; 2], Error> {
    // PROJStringParser::Private::processAxisSwap for a step with no axisswap step around it
    let geographic = unit.unit_type == UnitType::Angular;
    let polar = axis_type != AxisType::Regular;
    let (east_direction, north_direction) = match (geographic, axis_type) {
        (true, _) | (false, AxisType::Regular) => (AxisDirection::East, AxisDirection::North),
        (false, AxisType::NorthPole) => (AxisDirection::South, AxisDirection::South),
        (false, AxisType::SouthPole) => (AxisDirection::North, AxisDirection::North),
    };
    let spherical = geographic && step.has("geoc");
    let (east_name, east_abbreviation, north_name, north_abbreviation) = if spherical {
        (
            "Planetocentric longitude",
            "V",
            "Planetocentric latitude",
            "U",
        )
    } else if geographic {
        ("Longitude", "lon", "Latitude", "lat")
    } else {
        ("Easting", "E", "Northing", "N")
    };
    let mut east = axis(east_name, east_abbreviation, east_direction, unit);
    let mut north = axis(north_name, north_abbreviation, north_direction, unit);
    if !geographic && polar {
        east = with_meridian(east, 90.0);
        north = with_meridian(
            north,
            if axis_type == AxisType::NorthPole {
                180.0
            } else {
                0.0
            },
        );
    }
    let west = if geographic {
        axis(east_name, east_abbreviation, AxisDirection::West, unit)
    } else {
        axis("Westing", "", AxisDirection::West, unit)
    };
    let south = if geographic {
        axis(north_name, north_abbreviation, AxisDirection::South, unit)
    } else {
        axis("Southing", "", AxisDirection::South, unit)
    };
    let axis_text = step.value("axis");
    if !ignore_proj_axis && !axis_text.is_empty() {
        let letters = axis_text.as_bytes();
        if letters.len() != 3 {
            return Err(unsupported(format!("Unhandled axis={axis_text}")));
        }
        let pick = |letter: u8| match letter {
            b'n' => Ok(north.clone()),
            b's' => Ok(south.clone()),
            b'e' => Ok(east.clone()),
            b'w' => Ok(west.clone()),
            _ => Err(unsupported(format!("Unhandled axis={axis_text}"))),
        };
        return Ok([pick(letters[0])?, pick(letters[1])?]);
    }
    if matches!(step.name.as_str(), "krovak" | "mod_krovak") && step.has("czech") {
        return Ok([west, south]);
    }
    Ok([east, north])
}

fn ellipsoidal_cs(step: &Step, ignore_proj_axis: bool) -> Result<EllipsoidalCs, Error> {
    // PROJStringParser::Private::buildEllipsoidalCS
    let degree = UnitOfMeasure::degree();
    let [first, second] = axes_from_step(step, &degree, AxisType::Regular, ignore_proj_axis)?;
    let height_unit = build_unit(step, "vunits", "vto_meter")?;
    let mut axes = vec![first, second];
    if !step.has("geoidgrids") && (step.has("vunits") || step.has("vto_meter")) {
        axes.push(axis(
            "Ellipsoidal height",
            "h",
            AxisDirection::Up,
            &height_unit,
        ));
    }
    Ok(EllipsoidalCs {
        identifiers: Vec::new(),
        axes,
    })
}

fn geodetic_crs(
    step: &Step,
    title: &str,
    ignore_proj_axis: bool,
) -> Result<GeodeticBaseCrs, Error> {
    // PROJStringParser::Private::buildGeodeticCRS, which reads units only to mark it used
    step.mark_used("units");
    let datum = build_datum(step, title)?;
    let name = if title.is_empty() {
        UNKNOWN.to_string()
    } else {
        title.to_string()
    };
    if step.has("geoc") {
        let degree = UnitOfMeasure::degree();
        let [first, second] = axes_from_step(step, &degree, AxisType::Regular, ignore_proj_axis)?;
        return Ok(GeodeticBaseCrs::Geodetic(GeodeticCrs {
            name,
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            deprecated: false,
            datum: GeodeticDatum::ReferenceFrame(Arc::new(datum)),
            coordinate_system: GeodeticCs::Spherical(SphericalCs {
                identifiers: Vec::new(),
                axes: vec![first, second],
            }),
        }));
    }
    Ok(GeodeticBaseCrs::Geographic(GeographicCrs {
        name,
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: GeodeticDatum::ReferenceFrame(Arc::new(datum)),
        coordinate_system: ellipsoidal_cs(step, ignore_proj_axis)?,
        coordinate_system_is_implicit: true,
        wkt1_compound_form: None,
    }))
}

fn geocentric_crs(step: &Step, title: &str) -> Result<GeodeticCrs, Error> {
    // PROJStringParser::Private::buildGeocentricCRS
    let datum = build_datum(step, title)?;
    let unit = build_unit(step, "units", "")?;
    Ok(GeodeticCrs {
        name: if title.is_empty() {
            UNKNOWN.to_string()
        } else {
            title.to_string()
        },
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: GeodeticDatum::ReferenceFrame(Arc::new(datum)),
        coordinate_system: GeodeticCs::Cartesian(geocentric(&unit)),
    })
}

fn mapping_of_code(epsg_code: i32) -> &'static MethodMapping {
    mapping_by_code(epsg_code).expect("the EPSG method has a PROJ mapping")
}

fn mapping_of_wkt2_name(wkt2_name: &str) -> &'static MethodMapping {
    mapping_by_wkt2_name(wkt2_name).expect("the method name has a PROJ mapping")
}

fn mappings_of_proj_name(proj_name: &str) -> impl Iterator<Item = &'static MethodMapping> {
    // parammappings.cpp getMappingsFromPROJName
    PROJECTION_METHOD_MAPPINGS
        .iter()
        .filter(move |mapping| mapping.proj_name_main == Some(proj_name))
}

pub(crate) fn proj_name_has_epsg_method(proj_name: &str) -> bool {
    // buildProjectedCRS maps utm, etmerc and somerc to EPSG methods in branches of their own
    matches!(proj_name, "utm" | "etmerc" | "somerc")
        || mappings_of_proj_name(proj_name).any(|mapping| mapping.epsg_code != 0)
}

fn auxiliary_matches(step: &Step, auxiliary: &str) -> bool {
    match auxiliary.split_once('=') {
        None => step.has(auxiliary),
        Some((key, value)) => step.value(key) == value,
    }
}

fn method_by_name(step: &Step, base_is_sphere: bool) -> Option<&'static MethodMapping> {
    // the mapping selection of buildProjectedCRS
    let candidates: Vec<&'static MethodMapping> = mappings_of_proj_name(&step.name).collect();
    if candidates.len() >= 2 {
        let strictly_matching = candidates.iter().copied().find(|mapping| {
            mapping
                .proj_name_aux
                .is_some_and(|auxiliary| auxiliary_matches(step, auxiliary))
        });
        if strictly_matching.is_some() {
            return strictly_matching;
        }
        let all_have_auxiliary = candidates
            .iter()
            .all(|mapping| mapping.proj_name_aux.is_some());
        if all_have_auxiliary {
            return None;
        }
    }
    let first = candidates.first().copied()?;
    Some(spherical_or_ellipsoidal(first, base_is_sphere))
}

fn spherical_or_ellipsoidal(
    mapping: &'static MethodMapping,
    is_sphere: bool,
) -> &'static MethodMapping {
    // io.cpp selectSphericalOrEllipsoidal
    let pick = |spherical: i32, ellipsoidal: i32| {
        mapping_of_code(if is_sphere { spherical } else { ellipsoidal })
    };
    match mapping.epsg_code {
        9834 | 9835 => pick(9834, 9835),
        1027 | 9820 => pick(1027, 9820),
        1029 | 1028 => pick(1029, 1028),
        _ => mapping,
    }
}

struct ProjectionChoice {
    // buildProjectedCRS names the method after the PROJ string when there is no mapping
    method: Option<&'static MethodMapping>,
    axis_type: AxisType,
    web_mercator_name: Option<String>,
    ignore_nadgrids: bool,
}

fn polar_axis_type(step: &Step) -> Option<(AxisType, f64)> {
    if !step.has("lat_0") {
        return None;
    }
    let latitude = angular_degrees_or_zero(step.value("lat_0"));
    if (latitude.abs() - 90.0).abs() >= 1e-10 {
        return None;
    }
    let axis_type = if latitude > 0.0 {
        AxisType::NorthPole
    } else {
        AxisType::SouthPole
    };
    Some((axis_type, latitude))
}

fn choose_projection(step: &Step, ellipsoid: &Ellipsoid) -> Result<ProjectionChoice, Error> {
    // the method selection of PROJStringParser::Private::buildProjectedCRS
    let mut choice = ProjectionChoice {
        method: method_by_name(step, ellipsoid.is_sphere()),
        axis_type: AxisType::Regular,
        web_mercator_name: None,
        ignore_nadgrids: false,
    };
    // buildProjectedCRS marks k used through getParamValueK only in the lcc, merc, stere and ortho branches
    match step.name.as_str() {
        "tmerc" if step.value("axis") == "wsu" => choice.method = Some(mapping_of_code(9808)),
        "etmerc" => choice.method = Some(mapping_of_code(9807)),
        "lcc" => {
            let latitude_origin = step.value("lat_0");
            let latitude_first = step.value("lat_1");
            let latitude_second = step.value("lat_2");
            let k = step.value_k();
            let code = if latitude_second.is_empty()
                && !latitude_origin.is_empty()
                && !latitude_first.is_empty()
            {
                let same = latitude_origin == latitude_first
                    || angular_degrees_or_zero(latitude_origin)
                        == angular_degrees_or_zero(latitude_first);
                if same { 9801 } else { 1102 }
            } else if !k.is_empty() && numeric_or_zero(k) != 1.0 {
                1051
            } else {
                9802
            };
            choice.method = Some(mapping_of_code(code));
        }
        "aeqd" if step.has("guam") => choice.method = Some(mapping_of_code(9831)),
        "omerc" if step.has("no_rot") => choice.method = None,
        "omerc" => {
            choice.method = if step.has("no_uoff") || step.has("no_off") {
                Some(mapping_of_code(9812))
            } else if step.has("lat_1")
                && step.has("lon_1")
                && step.has("lat_2")
                && step.has("lon_2")
            {
                Some(mapping_of_wkt2_name(
                    "Hotine Oblique Mercator Two Point Natural Origin",
                ))
            } else {
                Some(mapping_of_code(9815))
            };
        }
        "somerc" => choice.method = Some(mapping_of_code(9815)),
        "krovak" | "mod_krovak" => {
            let (south_west_code, north_code) = if step.name == "krovak" {
                (9819, 1041)
            } else {
                (1042, 1043)
            };
            let czech = step.has("czech");
            let south_west_axes = if czech {
                !step.has("axis")
            } else {
                step.value("axis") == "swu"
            };
            if south_west_axes {
                choice.method = Some(mapping_of_code(south_west_code));
            } else if choice.method.is_none() {
                choice.method = Some(mapping_of_code(north_code));
            }
        }
        "merc" => {
            let latitude_true_scale_is_zero =
                !step.has("lat_ts") || angular_degrees_or_zero(step.value("lat_ts")) == 0.0;
            let pseudo_mercator = step.has("a")
                && step.has("b")
                && step.value("a") == step.value("b")
                && latitude_true_scale_is_zero
                && numeric_or_zero(step.value_k()) == 1.0
                && step.value("nadgrids") == "@null";
            if pseudo_mercator {
                choice.method = Some(mapping_of_code(1024));
                choice.ignore_nadgrids = true;
                let at_origin = numeric_or_zero(step.value("a")) == 6378137.0
                    && ["lon_0", "lat_0", "x_0", "y_0"]
                        .iter()
                        .all(|key| angular_degrees_or_zero(step.value(key)) == 0.0);
                if at_origin {
                    let units = step.value("units");
                    choice.web_mercator_name = Some(if step.has("units") && units != "m" {
                        format!("WGS 84 / Pseudo-Mercator (unit {units})")
                    } else {
                        "WGS 84 / Pseudo-Mercator".to_string()
                    });
                }
            } else if step.has("lat_ts") {
                if step.has("R_C")
                    && !ellipsoid.is_sphere()
                    && angular_degrees_or_zero(step.value("lat_ts")) != 0.0
                {
                    return Err(unsupported(
                        "lat_ts != 0 not supported for spherical Mercator on an ellipsoid",
                    ));
                }
                choice.method = Some(mapping_of_code(9805));
            } else if step.has("R_C") {
                let k = step.value_k();
                if !k.is_empty() && numeric_or_zero(k) != 1.0 {
                    if !ellipsoid.is_sphere() {
                        return Err(unsupported(
                            "k_0 != 1 not supported for spherical Mercator on an ellipsoid",
                        ));
                    }
                    choice.method = Some(mapping_of_code(9804));
                } else {
                    choice.method = Some(mapping_of_code(1026));
                }
            } else {
                choice.method = Some(mapping_of_code(9804));
            }
        }
        "stere" => {
            choice.method = match polar_axis_type(step) {
                Some((axis_type, latitude)) => {
                    choice.axis_type = axis_type;
                    let latitude_true_scale = step.value("lat_ts");
                    let k = step.value_k();
                    let scale_is_one = k.is_empty() || (numeric_or_zero(k) - 1.0).abs() < 1e-10;
                    if !latitude_true_scale.is_empty()
                        && (angular_degrees_or_zero(latitude_true_scale) - latitude).abs() > 1e-10
                        && !scale_is_one
                    {
                        return Err(unsupported(
                            "lat_ts != lat_0 and k != 1 not supported for Polar Stereographic",
                        ));
                    }
                    if !latitude_true_scale.is_empty() && scale_is_one {
                        Some(mapping_of_code(9829))
                    } else {
                        Some(mapping_of_code(9810))
                    }
                }
                None => Some(mapping_of_wkt2_name("Stereographic")),
            };
        }
        "laea" => {
            if let Some((axis_type, _)) = polar_axis_type(step) {
                choice.axis_type = axis_type;
            }
        }
        "ortho" => {
            let k = step.value_k();
            let local = (!k.is_empty() && numeric_or_zero(k) != 1.0)
                || (step.has("alpha") && numeric_or_zero(step.value("alpha")) != 0.0);
            if local {
                choice.method = Some(mapping_of_code(1130));
            }
        }
        _ => {}
    }
    Ok(choice)
}

fn cylindrical_equal_area_latitude(step: &Step, ellipsoid: &Ellipsoid) -> Result<f64, Error> {
    // buildProjectedCRS takes cea's standard parallel from its scale factor when lat_ts is absent
    let k = step.value_k();
    if k.is_empty() {
        return Ok(0.0);
    }
    let k = parsed_number("k/k_0", k)?;
    if !(0.0..=1.0).contains(&k) {
        return Err(unsupported("k/k_0 should be in [0,1]"));
    }
    let flattening = 1.0 / ellipsoid.computed_inverse_flattening();
    let flattening = if flattening.is_finite() {
        flattening
    } else {
        0.0
    };
    let squared_eccentricity = 2.0 * flattening - flattening * flattening;
    if squared_eccentricity < 0.0 || squared_eccentricity == 1.0 {
        return Err(unsupported("Invalid flattening"));
    }
    Ok(
        (k * ((1.0 - squared_eccentricity) / (1.0 - k * k * squared_eccentricity)).sqrt())
            .acos()
            .to_degrees(),
    )
}

fn krovak_default(epsg_code: i32) -> f64 {
    // io.cpp keeps these in sync with krovak.cpp's defaults
    match epsg_code {
        8811 => 49.5,
        8833 => 24.833333333333332,
        1036 => 30.288139752777777,
        8818 => 78.5,
        8819 => 0.9999,
        _ => 0.0,
    }
}

fn parameter_value(
    step: &Step,
    ellipsoid: &Ellipsoid,
    parameter: &ParamMapping,
) -> Result<f64, Error> {
    let text = match parameter.proj_name {
        Some("k" | "k_0") => step.value_k(),
        Some(proj_name) => step.value(proj_name),
        None => "",
    };
    if !text.is_empty() {
        let proj_name = parameter.proj_name.unwrap_or_default();
        return if parameter.unit_type == UnitType::Angular {
            angular_degrees(text)
                .ok_or_else(|| unsupported(format!("invalid value for {proj_name}")))
        } else {
            parsed_number(proj_name, text)
        };
    }
    let name = step.name.as_str();
    if name == "omerc" && parameter.proj_name == Some("gamma") {
        let alpha = step.value("alpha");
        return Ok(if alpha.is_empty() {
            0.0
        } else {
            angular_degrees_or_zero(alpha)
        });
    }
    if matches!(name, "krovak" | "mod_krovak") {
        return Ok(krovak_default(parameter.epsg_code));
    }
    if name == "cea" && parameter.proj_name == Some("lat_ts") {
        return cylindrical_equal_area_latitude(step, ellipsoid);
    }
    if parameter.unit_type == UnitType::Scale {
        return Ok(1.0);
    }
    if name == "peirce_q" && parameter.proj_name == Some("lat_0") {
        return Ok(90.0);
    }
    Ok(0.0)
}

fn conversion_of_mapping(
    step: &Step,
    ellipsoid: &Ellipsoid,
    mapping: &MethodMapping,
    unit: &UnitOfMeasure,
) -> Result<Conversion, Error> {
    let mut values = Vec::new();
    for parameter in mapping.params {
        let value = parameter_value(step, ellipsoid, parameter)?;
        // PROJ strings give linear parameters in metres, the conversion keeps them in the CRS's unit
        let mut rounded = if parameter.unit_type == UnitType::Linear {
            value / unit.conversion_to_si
        } else {
            value
        };
        if (rounded - rounded.round()).abs() < 1e-8 {
            rounded = rounded.round();
        }
        let measure_unit = match parameter.unit_type {
            UnitType::Angular => UnitOfMeasure::degree(),
            UnitType::Linear => unit.clone(),
            UnitType::Scale => UnitOfMeasure::scale_unity(),
            _ => UnitOfMeasure::none(),
        };
        values.push(Measure::new(rounded, measure_unit));
    }
    Ok(Conversion {
        name: UNKNOWN.to_string(),
        ..conversion_from_mapping(mapping, values)
    })
}

// buildProjectedCRS gives these no parameter of the method it names after the PROJ string
const PARAMETERS_OUTSIDE_THE_METHOD_WITHOUT_MAPPING: [&str; 17] = [
    "wktext",
    "no_defs",
    "datum",
    "ellps",
    "a",
    "b",
    "R",
    "f",
    "rf",
    "towgs84",
    "nadgrids",
    "geoidgrids",
    "units",
    "to_meter",
    "vunits",
    "vto_meter",
    "type",
];
const LINEAR_PARAMETERS_WITHOUT_MAPPING: [&str; 4] = ["x_0", "y_0", "h", "h_0"];
const SCALE_PARAMETERS_WITHOUT_MAPPING: [&str; 11] = [
    "k",
    "k_0",
    "north_square",
    "south_square",
    "n",
    "m",
    "q",
    "path",
    "lsat",
    "W",
    "M",
];

fn conversion_without_mapping(step: &Step) -> Result<Conversion, Error> {
    // the branch of buildProjectedCRS with no mapping, over the parameters createFromPROJString keeps, which it leaves unused
    let mut method_name = format!("PROJ {}", step.name);
    let mut parameter_values = Vec::new();
    let kept = (0..step.parameters.len()).filter(|index| kept_by_proj(step, *index));
    for parameter in kept.map(|index| &step.parameters[index]) {
        let key = parameter.key.as_str();
        let value = parameter.value.as_str();
        if PARAMETERS_OUTSIDE_THE_METHOD_WITHOUT_MAPPING.contains(&key) {
            continue;
        }
        if value.is_empty() {
            method_name.push(' ');
            method_name.push_str(key);
            continue;
        }
        // interrupted.cpp reads +gores as a name or a number
        if value.starts_with(|character: char| character.is_ascii_alphabetic()) || key == "gores" {
            method_name.push(' ');
            method_name.push_str(key);
            method_name.push('=');
            method_name.push_str(value);
            continue;
        }
        let invalid = || unsupported(format!("invalid value for {key}"));
        let measure = if LINEAR_PARAMETERS_WITHOUT_MAPPING.contains(&key) {
            Measure::new(
                value.parse().map_err(|_| invalid())?,
                UnitOfMeasure::metre(),
            )
        } else if SCALE_PARAMETERS_WITHOUT_MAPPING.contains(&key) {
            Measure::new(
                value.parse().map_err(|_| invalid())?,
                UnitOfMeasure::scale_unity(),
            )
        } else {
            Measure::new(
                angular_degrees(value).ok_or_else(invalid)?,
                UnitOfMeasure::degree(),
            )
        };
        parameter_values.push(OperationParameterValue {
            parameter: OperationParameter {
                name: key.to_string(),
                identifiers: Vec::new(),
            },
            value: ParameterValue::Measure(measure),
        });
    }
    Ok(Conversion {
        name: UNKNOWN.to_string(),
        interpolation_crs: None,
        identifiers: Vec::new(),
        method: OperationMethod {
            name: method_name,
            approximate_transverse_mercator: false,
            identifiers: Vec::new(),
        },
        parameter_values,
    })
}

fn utm_conversion(step: &Step) -> Result<Conversion, Error> {
    // Conversion::createUTM, refusing the zones utm.cpp refuses
    let zone = leading_integer(step.value("zone")).unwrap_or(0);
    if !(1..=60).contains(&zone) {
        return Err(unsupported("invalid UTM zone number"));
    }
    Ok(utm_zone_conversion(zone, !step.has("south")))
}

pub(in crate::iso19111) fn utm_zone_conversion(zone: i32, north: bool) -> Conversion {
    // Conversion::createUTM
    let false_northing = if north { 0.0 } else { 10_000_000.0 };
    identified(conversion_from_method_code(
        9807,
        vec![
            Measure::new(0.0, UnitOfMeasure::degree()),
            Measure::new(f64::from(zone * 6 - 183), UnitOfMeasure::degree()),
            Measure::new(0.9996, UnitOfMeasure::scale_unity()),
            metre(500_000.0),
            metre(false_northing),
        ],
    ))
}

pub(crate) const ROTATED_GEOGRAPHIC_METHOD_PREFIXES: [&str; 4] = [
    "PROJ ob_tran o_proj=longlat",
    "PROJ ob_tran o_proj=lonlat",
    "PROJ ob_tran o_proj=latlon",
    "PROJ ob_tran o_proj=latlong",
];

fn projected_crs(step: &Step, title: &str) -> Result<(Crs, bool), Error> {
    // PROJStringParser::Private::buildProjectedCRS over buildGeodeticCRS of the same step
    let base = geodetic_crs(step, "", true)?;
    let ellipsoid = base.datum().ellipsoid().clone();
    if !proj_name_has_epsg_method(&step.name) {
        mark_parameters_the_projection_reads(step, &crate::Ellipsoid::from(&ellipsoid))?;
    }
    let choice = choose_projection(step, &ellipsoid)?;
    let unit = build_unit(step, "units", "to_meter")?;
    let conversion = match choice.method {
        _ if step.name == "utm" => utm_conversion(step)?,
        None => {
            let conversion = conversion_without_mapping(step)?;
            let rotates_geographic = ROTATED_GEOGRAPHIC_METHOD_PREFIXES
                .iter()
                .any(|prefix| conversion.method.name.starts_with(prefix));
            // buildProjectedCRS builds a DerivedGeographicCRS named unknown on a geographic base, whose coordinate system reads +axis
            if rotates_geographic && let GeodeticBaseCrs::Geographic(base) = base {
                let derived = DerivedGeographicCrs {
                    name: UNKNOWN.to_string(),
                    identifiers: Vec::new(),
                    remarks: String::new(),
                    domains: Vec::new(),
                    coordinate_system: ellipsoidal_cs(step, false)?,
                    base_crs: Box::new(DerivedGeodeticBaseCrs::Geographic(base)),
                    deriving_conversion: conversion,
                };
                return Ok((Crs::DerivedGeographic(derived), choice.ignore_nadgrids));
            }
            conversion
        }
        Some(mapping) => {
            let conversion = conversion_of_mapping(step, &ellipsoid, mapping, &unit)?;
            // io.cpp sets proj_method "tmerc approx" on a tmerc step with +approx, and createUTM leaves a utm step's +approx unused
            let approximate_transverse_mercator = step.name == "tmerc" && step.has("approx");
            Conversion {
                method: OperationMethod {
                    approximate_transverse_mercator,
                    ..conversion.method
                },
                ..conversion
            }
        }
    };
    let [first, second] = axes_from_step(step, &unit, choice.axis_type, false)?;
    let mut axes = vec![first, second];
    if let Some(height) = base.axes().get(2) {
        axes.push(height.clone());
    }
    let coordinate_system = CartesianCs {
        identifiers: Vec::new(),
        axes,
    };
    if let Some(name) = choice.web_mercator_name {
        // createPseudoMercator
        let conversion = conversion_from_method_code(
            1024,
            vec![
                Measure::new(0.0, UnitOfMeasure::degree()),
                Measure::new(0.0, UnitOfMeasure::degree()),
                metre(0.0),
                metre(0.0),
            ],
        );
        let crs = ProjectedCrs {
            name,
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            deprecated: false,
            base_crs: Box::new(GeodeticBaseCrs::Geographic(wgs84_geographic_crs())),
            conversion: Conversion {
                name: UNKNOWN.to_string(),
                ..conversion
            },
            coordinate_system,
            coordinate_system_is_implicit: true,
            wkt1_compound_form: None,
        };
        return Ok((Crs::Projected(crs), choice.ignore_nadgrids));
    }
    let crs = ProjectedCrs {
        name: if title.is_empty() {
            UNKNOWN.to_string()
        } else {
            title.to_string()
        },
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        base_crs: Box::new(base),
        conversion,
        coordinate_system,
        coordinate_system_is_implicit: true,
        wkt1_compound_form: None,
    };
    Ok((Crs::Projected(crs), choice.ignore_nadgrids))
}

const METHOD_GEOCENTRIC_TOPOCENTRIC: i32 = 9836;
const TOPOCENTRIC_ORIGIN_PARAMETERS: [&str; 6] = ["X_0", "Y_0", "Z_0", "lon_0", "lat_0", "h_0"];

fn topocentric_origin(step: &Step, ellipsoid: &Ellipsoid) -> Result<[f64; 3], Error> {
    // io.cpp buildProjectedCRS reads X_0, Y_0 and Z_0 through the topocentric method's mapping, and topocentric.cpp reads h_0
    for key in TOPOCENTRIC_ORIGIN_PARAMETERS {
        step.mark_used(key);
    }
    let parameters: Vec<StepParameter> = step_parameters(step)
        .into_iter()
        .filter(|parameter| TOPOCENTRIC_ORIGIN_PARAMETERS.contains(&parameter.key.as_str()))
        .collect();
    let origin = PipelineStep {
        name: step.name.clone(),
        inverted: false,
        parameters,
    };
    // io.cpp createFromPROJString builds the PJ first, whose topocentric.cpp setup refuses a missing or doubly given origin
    ProjPipeline::new(&step_text(&origin))?;
    let value = |key: &str| origin.value(key).unwrap_or("");
    if origin.has("X_0") {
        return Ok(["X_0", "Y_0", "Z_0"].map(|key| numeric_or_zero(value(key))));
    }
    // io.cpp reads an origin given as lon_0, lat_0 and h_0 as X_0, Y_0 and Z_0 of zero
    let geocentric =
        GeocentricConversion::new(&crate::Ellipsoid::from(ellipsoid))?.forward(GeodeticCoord {
            longitude: angular_degrees_or_zero(value("lon_0")).to_radians(),
            latitude: angular_degrees_or_zero(value("lat_0")).to_radians(),
            height: numeric_or_zero(value("h_0")),
        })?;
    Ok([geocentric.x, geocentric.y, geocentric.z])
}

fn topocentric_crs(step: &Step, title: &str) -> Result<ProjectedCrs, Error> {
    // PROJStringParser::Private::buildProjectedCRS over buildGeocentricCRS of the same step
    let geocentric_crs = GeodeticCrs {
        // conversion.cpp reads geocentric coordinates in another unit as metres
        coordinate_system: GeodeticCs::Cartesian(geocentric(&UnitOfMeasure::metre())),
        ..geocentric_crs(step, title)?
    };
    let unit = build_unit(step, "units", "to_meter")?;
    let origin = topocentric_origin(step, geocentric_crs.datum.ellipsoid())?
        .map(|metres| Measure::new(metres / unit.conversion_to_si, unit.clone()));
    Ok(ProjectedCrs {
        name: geocentric_crs.name.clone(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        base_crs: Box::new(GeodeticBaseCrs::Geodetic(geocentric_crs)),
        conversion: Conversion {
            name: UNKNOWN.to_string(),
            ..conversion_from_method_code(METHOD_GEOCENTRIC_TOPOCENTRIC, origin.to_vec())
        },
        coordinate_system: CartesianCs {
            identifiers: Vec::new(),
            axes: vec![
                axis("topocentric East", "U", AxisDirection::East, &unit),
                axis("topocentric North", "V", AxisDirection::North, &unit),
                axis("topocentric Up", "W", AxisDirection::Up, &unit),
            ],
        },
        coordinate_system_is_implicit: true,
        wkt1_compound_form: None,
    })
}

fn bound_if_needed(step: &Step, crs: Crs, ignore_nadgrids: bool) -> Result<Crs, Error> {
    // PROJStringParser::Private::buildBoundOrCompoundCRSIfNeeded, nadgrids taking priority over towgs84
    let nadgrids = step.value("nadgrids");
    let towgs84 = step.value("towgs84");
    if !ignore_nadgrids && !nadgrids.is_empty() {
        return bound_crs_from_nadgrids(crs, nadgrids.to_string()).map(Crs::Bound);
    }
    if towgs84.is_empty() {
        return Ok(crs);
    }
    let mut values = towgs84
        .split(',')
        .map(|value| {
            value
                .parse::<f64>()
                .map_err(|_| unsupported("Non numerical value in towgs84 clause"))
        })
        .collect::<Result<Vec<f64>, Error>>()?;
    if values.len() != 3 && values.len() != 7 {
        return Err(unsupported(
            "Invalid number of elements in TOWGS84Parameters",
        ));
    }
    correct_towgs84_rotation_signs(&mut values);
    bound_crs_from_towgs84(crs, &values).map(Crs::Bound)
}

fn geoid_grid_hub_crs(step: &Step, horizontal: &Crs) -> Result<Crs, Error> {
    match step.value("geoid_crs") {
        "" | "WGS84" => return Ok(Crs::Geographic(wgs84_geographic_3d_crs())),
        "horizontal_crs" => {}
        _ => {
            return Err(unsupported(
                "Unsupported value for geoid_crs: should be 'WGS84' or 'horizontal_crs'",
            ));
        }
    }
    let geographic = horizontal
        .extract_geographic_crs()
        .ok_or_else(|| unsupported("+geoid_crs=horizontal_crs without a geographic CRS"))?;
    if geographic.datum().prime_meridian().longitude.si_value() == 0.0 {
        return Ok(promote_to_3d(&geographic.to_crs()));
    }
    Ok(Crs::Geographic(GeographicCrs {
        name: UNKNOWN.to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        deprecated: false,
        datum: datum_with_greenwich_prime_meridian(geographic.datum()),
        coordinate_system: EllipsoidalCs::longitude_latitude_ellipsoidal_height(
            &UnitOfMeasure::degree(),
            &UnitOfMeasure::metre(),
        ),
        coordinate_system_is_implicit: false,
        wkt1_compound_form: None,
    }))
}

fn compound_crs_with_geoid_grid(
    step: &Step,
    horizontal: Crs,
    geoid_grids: &str,
) -> Result<Crs, Error> {
    // PROJStringParser::Private::buildBoundOrCompoundCRSIfNeeded for +geoidgrids
    let vertical_crs = |unit: &UnitOfMeasure| {
        Crs::Vertical(VerticalCrs {
            name: UNKNOWN.to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            datum: VerticalDatum::ReferenceFrame(VerticalReferenceFrame {
                name: format!("unknown using geoidgrids={geoid_grids}"),
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                anchor: None,
                anchor_epoch: None,
                dynamic: None,
                wkt1_datum_type: WKT1_GEOID_MODEL_DERIVED.to_string(),
            }),
            coordinate_system: VerticalCs::gravity_related_height(unit),
            geoid_models: Vec::new(),
        })
    };
    let hub = geoid_grid_hub_crs(step, &horizontal)?;
    let vertical = Crs::Bound(bound_crs_from_geoid_grids(
        vertical_crs(&build_unit(step, "vunits", "vto_meter")?),
        vertical_crs(&UnitOfMeasure::metre()),
        hub,
        geoid_grids.to_string(),
    ));
    let components = vec![horizontal, vertical];
    CompoundCrs::check_components(&components)?;
    Ok(Crs::Compound(CompoundCrs {
        name: UNKNOWN.to_string(),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components,
    }))
}

// init.cpp pj_init_ctx, ell_set.cpp, datum_set.cpp and create.cpp look these up whatever the operation
pub(crate) const PARAMETERS_PROJ_READS: [&str; 41] = [
    "no_defs",
    "init",
    "datum",
    "ellps",
    "a",
    "b",
    "rf",
    "f",
    "e",
    "es",
    "R",
    "R_A",
    "R_V",
    "R_a",
    "R_g",
    "R_h",
    "R_lat_a",
    "R_lat_g",
    "R_C",
    "nadgrids",
    "towgs84",
    "geoc",
    "over",
    "geoidgrids",
    "lon_wrap",
    "axis",
    "lon_0",
    "lat_0",
    "x_0",
    "y_0",
    "z_0",
    "t_0",
    "k_0",
    "k",
    "units",
    "to_meter",
    "vunits",
    "vto_meter",
    "pm",
    "break_cs2cs_recursion",
    "disable_grid_presence_check",
];

// io.cpp reads +type=crs and +title= itself and skips +wktext, which no PROJ operation looks up
pub(crate) const PARAMETERS_PROJ_ACCEPTS_UNREAD: [&str; 3] = ["type", "title", "wktext"];

fn parameters_projection_reads(projection: &str) -> &'static [&'static str] {
    // the pj_param lookups of each projection's setup in PROJ's src/projections
    match projection {
        "tmerc" => &["approx", "algo"],
        "utm" => &["south", "zone", "approx", "algo"],
        "aea" | "lcc" => &["lat_1", "lat_2"],
        "aeqd" => &["guam"],
        "cea" | "eqc" | "merc" | "stere" => &["lat_ts"],
        "cass" => &["hyperbolic"],
        "omerc" => &[
            "no_rot", "alpha", "gamma", "lat_1", "lat_2", "lon_1", "lon_2", "lonc", "no_off",
            "no_uoff",
        ],
        // io.cpp createFromPROJString also keeps krovak's alpha
        "krovak" | "mod_krovak" => &["czech", "alpha"],
        "ortho" => &["alpha"],
        "labrd" => &["azi"],
        "col_urban" => &["h_0"],
        _ => &[],
    }
}

fn proj_looks_up(step: &Step, key: &str) -> bool {
    PARAMETERS_PROJ_READS.contains(&key)
        || parameters_projection_reads(&step.name).contains(&key)
        || (key == "geoid_crs" && step.has("geoidgrids"))
        || step
            .parameters
            .iter()
            .any(|parameter| parameter.key == key && parameter.read_by_projection.get())
}

fn kept_by_proj(step: &Step, index: usize) -> bool {
    // io.cpp createFromPROJString drops a repeated key and any key the PROJ object never looked up
    let key = step.parameters[index].key.as_str();
    let first_occurrence = step.parameters[..index]
        .iter()
        .all(|earlier| earlier.key != key);
    first_occurrence && proj_looks_up(step, key)
}

fn unread_parameters(step: &Step) -> Vec<String> {
    let mut unread: Vec<String> = Vec::new();
    for parameter in &step.parameters {
        let key = parameter.key.as_str();
        let read = PARAMETERS_PROJ_ACCEPTS_UNREAD.contains(&key)
            || proj_looks_up(step, key)
            || step
                .parameters
                .iter()
                .any(|other| other.key == key && other.used.get());
        if !read && !unread.iter().any(|earlier| earlier == key) {
            unread.push(key.to_string());
        }
    }
    unread
}

fn step_parameters(step: &Step) -> Vec<StepParameter> {
    step.parameters
        .iter()
        .map(|parameter| StepParameter::new(&parameter.key, &parameter.value))
        .collect()
}

fn setup_refusal(error: SetupError) -> Error {
    match error {
        SetupError::Refused(reason) => Error::Proj {
            code: ProjErrorCode::InvalidOpIllegalArgValue,
            reason,
        },
        SetupError::MissingArgument(reason) => Error::Proj {
            code: ProjErrorCode::InvalidOpMissingArg,
            reason,
        },
        SetupError::Unported(reason) => unsupported(reason),
    }
}

fn refuse_what_init_refuses(step: &Step) -> Result<(), Error> {
    // io.cpp createFromPROJString builds the PJ first, whose init.cpp refuses these for every operation
    let parameters = step_parameters(step);
    latitude_of_origin_and_scale(&ProjectionParameters::new(&parameters))
        .map(|_| ())
        .map_err(setup_refusal)
}

fn mark_parameters_the_projection_reads(
    step: &Step,
    ellipsoid: &crate::Ellipsoid,
) -> Result<(), Error> {
    // io.cpp createFromPROJString builds the PJ, refuses the string when its setup fails, and keeps the parameters the setup looked up
    let read = parameters_read_by_setup(&step.name, &step_parameters(step), ellipsoid)
        .map_err(setup_refusal)?;
    for parameter in &step.parameters {
        if read.contains(&parameter.key) {
            parameter.read_by_projection.set(true);
        }
    }
    Ok(())
}

impl Crs {
    pub fn from_proj_string(text: &str) -> Result<Self, Error> {
        crs_reading_every_parameter(text, Proj4InitRules::Disabled)
    }

    pub fn from_proj_string_with_proj4_init_rules(text: &str) -> Result<Self, Error> {
        crs_reading_every_parameter(text, Proj4InitRules::Enabled)
    }
}

fn crs_reading_every_parameter(text: &str, rules: Proj4InitRules) -> Result<Crs, Error> {
    let ProjStringCrs {
        crs,
        projection,
        unread_parameters,
    } = read_proj_string(text, rules)?;
    if !unread_parameters.is_empty() {
        return Err(Error::UnreadProjStringParameters {
            projection,
            parameters: unread_parameters,
        });
    }
    Ok(crs)
}

pub(crate) struct ProjStringCrs {
    pub(crate) crs: Crs,
    pub(crate) projection: String,
    pub(crate) unread_parameters: Vec<String>,
}

pub(crate) fn read_proj_string(text: &str, rules: Proj4InitRules) -> Result<ProjStringCrs, Error> {
    let Parsed {
        mut step,
        named_by_init,
        title,
    } = parse_syntax(text)?;
    if named_by_init {
        return crs_named_by_init(&step, &title, rules);
    }
    refuse_what_init_refuses(&step)?;
    if step.name == "somerc" && !step.has("alpha") && !step.has("gamma") && !step.has("lonc") {
        // buildProjectedCRS reads somerc as Hotine variant B with these three
        let longitude_origin = step.value("lon_0").to_string();
        for (key, value) in [
            ("alpha", "90".to_string()),
            ("gamma", "90".to_string()),
            ("lonc", longitude_origin),
        ] {
            step.parameters.push(Parameter {
                key: key.to_string(),
                value,
                used: Cell::new(false),
                read_by_projection: Cell::new(false),
            });
        }
    }
    let geoid_grids = step.value("geoidgrids");
    if !geoid_grids.is_empty() {
        // io.cpp builds the CRS twice, so the parameters of the vertical CRS are used before the remarks are written
        for key in ["geoid_crs", "vunits", "vto_meter"] {
            step.mark_used(key);
        }
    }
    let (crs, ignore_nadgrids) = match step.name.as_str() {
        "longlat" | "lonlat" | "latlong" | "latlon" => {
            let geodetic = geodetic_crs(&step, &title, false)?;
            let keeps_proj_string =
                has_unused_parameters(&step) || numeric_or_zero(step.value("lon_0")) != 0.0;
            let remarks = if keeps_proj_string {
                proj_string_remarks(&step)
            } else {
                String::new()
            };
            let crs = match geodetic {
                GeodeticBaseCrs::Geographic(geographic) => Crs::Geographic(GeographicCrs {
                    remarks,
                    ..geographic
                }),
                GeodeticBaseCrs::Geodetic(geodetic) => Crs::Geodetic(GeodeticCrs {
                    remarks,
                    ..geodetic
                }),
            };
            (crs, false)
        }
        "geocent" | "cart" => {
            let geocentric = geocentric_crs(&step, &title)?;
            let remarks = if has_unused_parameters(&step) {
                proj_string_remarks(&step)
            } else {
                String::new()
            };
            (
                Crs::Geodetic(GeodeticCrs {
                    remarks,
                    ..geocentric
                }),
                false,
            )
        }
        "topocentric" => (Crs::Projected(topocentric_crs(&step, &title)?), false),
        _ => match projected_crs(&step, &title)? {
            (Crs::Projected(projected), ignore_nadgrids) if has_unused_parameters(&step) => (
                Crs::Projected(ProjectedCrs {
                    remarks: proj_string_remarks(&step),
                    ..projected
                }),
                ignore_nadgrids,
            ),
            built => built,
        },
    };
    let crs = bound_if_needed(&step, crs, ignore_nadgrids)?;
    let crs = if geoid_grids.is_empty() {
        crs
    } else {
        compound_crs_with_geoid_grid(&step, crs, geoid_grids)?
    };
    Ok(ProjStringCrs {
        crs,
        unread_parameters: unread_parameters(&step),
        projection: step.name,
    })
}

fn parameters_text(parameters: &[Parameter]) -> String {
    parameters
        .iter()
        .map(|parameter| {
            if parameter.value.is_empty() {
                format!(" +{}", parameter.key)
            } else {
                format!(" +{}={}", parameter.key, quoted_if_needed(&parameter.value))
            }
        })
        .collect()
}

fn crs_named_by_init(
    step: &Step,
    title: &str,
    rules: Proj4InitRules,
) -> Result<ProjStringCrs, Error> {
    // io.cpp createFromPROJString reads the string its +init= expands to, after a title=
    let title_word = if title.is_empty() {
        String::new()
    } else {
        format!("title={} ", quoted_if_needed(title))
    };
    let init = &step.name;
    let Some((authority, code)) = registry_crs_init(init) else {
        let expansion = init_file_section(init)
            .map_err(|reason| unsupported(format!("cannot expand init={init}: {reason}")))?;
        if words(&expansion)?
            .iter()
            .any(|word| word.starts_with("init="))
        {
            return Err(unsupported(format!(
                "init={init} expands to another +init=, which io.cpp does not read as a CRS"
            )));
        }
        let expanded = format!(
            "{title_word}{expansion}{}",
            parameters_text(&step.parameters)
        );
        return read_proj_string(&expanded, rules);
    };
    if rules == Proj4InitRules::Disabled {
        return Err(unsupported(
            "init=epsg:/init=IGNF: syntax not supported in non-PROJ4 emulation mode",
        ));
    }
    let crs = registry_crs(authority, code)?;
    let has_significant_parameters = step.parameters.iter().any(|parameter| {
        let insignificant = (parameter.key == "type" && parameter.value == "crs")
            || ["wktext", "no_defs", "over"].contains(&parameter.key.as_str());
        !insignificant
    });
    if !has_significant_parameters {
        return Ok(ProjStringCrs {
            crs: registry_crs_under_init(crs, title),
            projection: init.clone(),
            unread_parameters: Vec::new(),
        });
    }
    let expanded = format!(
        "{title_word}{} {}",
        parameters_text(&step.parameters),
        crs_proj4_definition(&crs)?
    );
    read_proj_string(&expanded, rules)
}

fn registry_crs_under_init(crs: Crs, title: &str) -> Crs {
    // io.cpp rebuilds the CRS under the title, with no identifier and the extent of its first domain, in longitude, latitude or easting, northing order
    let name = |registry_name: String| {
        if title.is_empty() {
            registry_name
        } else {
            title.to_string()
        }
    };
    let domains = |domains: &[ObjectDomain]| -> Vec<ObjectDomain> {
        domains
            .first()
            .and_then(|domain| domain.domain_of_validity.clone())
            .map(|extent| ObjectDomain {
                scope: None,
                domain_of_validity: Some(extent),
            })
            .into_iter()
            .collect()
    };
    match crs {
        Crs::Geographic(geographic) => {
            let axes = &geographic.coordinate_system.axes;
            let degree = UnitOfMeasure::degree();
            let coordinate_system = match axes.get(2) {
                None => EllipsoidalCs::longitude_latitude(&degree),
                Some(height) => {
                    EllipsoidalCs::longitude_latitude_ellipsoidal_height(&degree, &height.unit)
                }
            };
            Crs::Geographic(GeographicCrs {
                name: name(geographic.name),
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: domains(&geographic.domains),
                deprecated: false,
                datum: geographic.datum,
                coordinate_system,
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            })
        }
        Crs::Projected(projected)
            if method_epsg_code(&projected.conversion.method)
                != METHOD_TRANSVERSE_MERCATOR_SOUTH_ORIENTATED =>
        {
            let unit = &projected.coordinate_system.axes[0].unit;
            Crs::Projected(ProjectedCrs {
                name: name(projected.name),
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: domains(&projected.domains),
                deprecated: false,
                coordinate_system: easting_northing(unit),
                base_crs: projected.base_crs,
                conversion: projected.conversion,
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            })
        }
        other => other,
    }
}

fn has_unused_parameters(step: &Step) -> bool {
    // io.cpp hasUnusedParameters, over the parameters createFromPROJString keeps
    step.parameters
        .iter()
        .enumerate()
        .any(|(index, parameter)| {
            !parameter.used.get() && parameter.key != "no_defs" && kept_by_proj(step, index)
        })
}

fn proj_string_remarks(step: &Step) -> String {
    // io.cpp buildGeodeticCRS and buildProjectedCRS keep the PROJ string as EXTENSION_PROJ4, which crs.cpp CRS::setProperties writes into the remarks
    format!("{PROJ_CRS_STRING_PREFIX}{}", proj_string_kept(step))
}

const PROJ_CRS_STRING_PREFIX: &str = "PROJ CRS string: ";

fn proj_string_kept(step: &Step) -> String {
    // io.cpp createFromPROJString rebuilds projString_ from the step name and the parameters it keeps
    let parameters = (0..step.parameters.len())
        .filter(|index| kept_by_proj(step, *index))
        .map(|index| {
            let parameter = &step.parameters[index];
            StepParameter::new(&parameter.key, &parameter.value)
        })
        .collect();
    step_text(&PipelineStep {
        name: step.name.clone(),
        inverted: false,
        parameters,
    })
}

pub(crate) fn remarks_with_proj_string_extension(remarks: &str, extension: &str) -> String {
    // crs.cpp CRS::setProperties puts EXTENSION_PROJ4 before the remarks, unless they already hold a PROJ string
    if remarks.contains(PROJ_CRS_STRING_PREFIX) {
        return remarks.to_string();
    }
    if remarks.is_empty() {
        return format!("{PROJ_CRS_STRING_PREFIX}{extension}");
    }
    format!("{PROJ_CRS_STRING_PREFIX}{extension}. {remarks}")
}

pub(crate) fn proj_string_extension(remarks: &str) -> Option<&str> {
    // crs.cpp CRS::setProperties reads EXTENSION_PROJ4 back from the remarks, up to ". " or their end
    let start = remarks.find(PROJ_CRS_STRING_PREFIX)? + PROJ_CRS_STRING_PREFIX.len();
    let extension = &remarks[start..];
    Some(
        extension
            .find(". ")
            .map_or(extension, |end| &extension[..end]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iso19111::{WktDialect, WktLayout};

    fn projected(text: &str) -> ProjectedCrs {
        match Crs::from_proj_string(text).unwrap() {
            Crs::Projected(projected) => projected,
            other => panic!("{text} read as {other:?}"),
        }
    }

    fn si_parameter(crs: &ProjectedCrs, code: i32) -> f64 {
        crs.conversion
            .parameter_values
            .iter()
            .find(|value| value.parameter.epsg_code() == code)
            .and_then(|value| match &value.value {
                super::super::operation::ParameterValue::Measure(measure) => {
                    Some(measure.si_value())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no parameter {code}"))
    }

    fn method_code(crs: &ProjectedCrs) -> i32 {
        super::super::common::epsg_code(&crs.conversion.method.identifiers)
    }

    #[test]
    fn dmstor_reads_degrees_minutes_seconds_and_a_hemisphere() {
        let (radians, length) = dmstor("2d20'14.025\"E").unwrap();
        assert_eq!(length, "2d20'14.025\"E".len());
        assert!((radians * RAD_TO_DEG - (2.0 + 20.0 / 60.0 + 14.025 / 3600.0)).abs() < 1e-12);
        let (west, _) = dmstor("17d40'W").unwrap();
        assert!((west * RAD_TO_DEG + 17.0 + 40.0 / 60.0).abs() < 1e-12);
        assert!((angular_degrees("-45.5").unwrap() + 45.5).abs() < 1e-12);
        assert_eq!(angular_degrees("45x"), None);
    }

    #[test]
    fn utm_reads_as_the_epsg_utm_conversion() {
        let crs = projected("+proj=utm +zone=18 +south +datum=WGS84 +units=m +no_defs");
        assert_eq!(crs.conversion.name, "UTM zone 18S");
        assert_eq!(method_code(&crs), 9807);
        assert!((si_parameter(&crs, 8802) - (-75.0f64).to_radians()).abs() < 1e-15);
        assert_eq!(si_parameter(&crs, 8807), 10_000_000.0);
        let datum = crs.base_crs.datum().ellipsoid();
        assert_eq!(datum.name, "WGS 84");
    }

    #[test]
    fn tmerczoned_reads_as_the_transverse_mercator_zoned_grid_system() {
        // projinfo 9.9.0 -o WKT2:2019 on this string writes method 9824 with initial longitude -180 and zone width 6
        let crs = projected(
            "+proj=tmerczoned +lat_0=0 +lon_0=-180 +width=6 +k_0=0.9996 +x_0=500000 +y_0=0 +datum=WGS84 +units=m +no_defs +type=crs",
        );
        assert_eq!(method_code(&crs), 9824);
        assert!((si_parameter(&crs, 8830) - (-180.0f64).to_radians()).abs() < 1e-15);
        assert!((si_parameter(&crs, 8831) - 6.0f64.to_radians()).abs() < 1e-15);
        assert_eq!(si_parameter(&crs, 8805), 0.9996);
        assert_eq!(si_parameter(&crs, 8806), 500_000.0);
    }

    #[test]
    fn datum_names_map_to_epsg_datums() {
        let Crs::Geographic(geographic) =
            Crs::from_proj_string("+proj=longlat +datum=NAD27 +no_defs").unwrap()
        else {
            panic!("not geographic");
        };
        let GeodeticDatum::ReferenceFrame(frame) = &geographic.datum else {
            panic!("not a reference frame");
        };
        assert_eq!(frame.name, "North American Datum 1927");
        assert_eq!(frame.identifiers, vec![epsg_identifier(6267)]);
    }

    #[test]
    fn towgs84_makes_a_bound_crs_to_wgs84() {
        let crs = Crs::from_proj_string(
            "+proj=tmerc +lat_0=49 +lon_0=-2 +k=0.9996012717 +x_0=400000 +y_0=-100000 +ellps=airy +towgs84=446.448,-125.157,542.060,0.1502,0.2470,0.8421,-20.4894 +units=m +no_defs",
        )
        .unwrap();
        let Crs::Bound(bound) = crs else {
            panic!("not bound");
        };
        assert_eq!(bound.target_crs.name(), "WGS 84");
        assert_eq!(bound.transformation.parameter_values.len(), 7);
        let Crs::Projected(source) = &*bound.source_crs else {
            panic!("source not projected");
        };
        assert_eq!(source.base_crs.datum().ellipsoid().name, "Airy 1830");
    }

    #[test]
    fn three_towgs84_values_make_geocentric_translations() {
        let Crs::Bound(bound) =
            Crs::from_proj_string("+proj=longlat +ellps=intl +towgs84=-87,-98,-121").unwrap()
        else {
            panic!("not bound");
        };
        assert_eq!(
            super::super::common::epsg_code(&bound.transformation.method.identifiers),
            9603
        );
        assert_eq!(bound.transformation.parameter_values.len(), 3);
    }

    #[test]
    fn nadgrids_makes_a_bound_crs_naming_the_grid_list() {
        let Crs::Bound(bound) =
            Crs::from_proj_string("+proj=longlat +ellps=clrk66 +nadgrids=@a.gsb,@b.gsb").unwrap()
        else {
            panic!("not bound");
        };
        let grid = bound
            .transformation
            .parameter_values
            .iter()
            .find_map(|value| match &value.value {
                super::super::operation::ParameterValue::Filename(name) => Some(name.clone()),
                _ => None,
            });
        assert_eq!(grid.as_deref(), Some("@a.gsb,@b.gsb"));
    }

    #[test]
    fn lcc_picks_its_variant_from_the_parameters_given() {
        let one_parallel = projected(
            "+proj=lcc +lat_0=46.8 +lat_1=46.8 +lon_0=2.337 +k_0=0.99987742 +x_0=600000 +y_0=2200000 +ellps=clrk80ign",
        );
        assert_eq!(method_code(&one_parallel), 9801);
        let two_parallels = projected(
            "+proj=lcc +lat_0=33.5 +lat_1=34.03 +lat_2=35.47 +lon_0=-118 +x_0=2000000 +y_0=500000 +ellps=GRS80",
        );
        assert_eq!(method_code(&two_parallels), 9802);
    }

    #[test]
    fn web_mercator_string_reads_as_pseudo_mercator_on_wgs84() {
        let crs = projected(
            "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +wktext +no_defs",
        );
        assert_eq!(crs.name, "WGS 84 / Pseudo-Mercator");
        assert_eq!(method_code(&crs), 1024);
        assert_eq!(crs.base_crs.name(), "WGS 84");
    }

    #[test]
    fn linear_parameters_take_the_unit_of_the_crs() {
        let crs = projected(
            "+proj=tmerc +lat_0=0 +lon_0=-75 +k=1 +x_0=304800 +y_0=0 +ellps=GRS80 +units=ft",
        );
        let false_easting = crs
            .conversion
            .parameter_values
            .iter()
            .find(|value| value.parameter.epsg_code() == 8806)
            .unwrap();
        let super::super::operation::ParameterValue::Measure(measure) = &false_easting.value else {
            panic!("not a measure");
        };
        assert_eq!(measure.value, 1_000_000.0);
        assert_eq!(measure.unit.name, "foot");
    }

    #[test]
    fn a_projection_with_no_epsg_method_reads_as_its_wkt2_method() {
        // proj990.sh projinfo "+proj=robin +lon_0=0 +datum=WGS84 +type=crs" -o WKT2_2019 writes METHOD["Robinson"] with no ID
        let crs = projected("+proj=robin +lon_0=0 +datum=WGS84");
        assert_eq!(crs.conversion.method.name, "Robinson");
        assert!(crs.conversion.method.identifiers.is_empty());
        assert!(crs.remarks.is_empty());
    }

    fn unread_parameters(text: &str) -> Vec<String> {
        match Crs::from_proj_string(text) {
            Err(Error::UnreadProjStringParameters { parameters, .. }) => parameters,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn a_projection_without_mapping_keeps_the_parameters_its_setup_reads() {
        // proj990.sh projinfo "+proj=lsat +lsat=5 +path=10 +lat_ts=3 +ellps=GRS80 +type=crs" -o WKT2_2019 writes METHOD["PROJ lsat"] with lsat and path, and drops lat_ts
        assert_eq!(
            unread_parameters("+proj=lsat +lsat=5 +path=10 +lat_ts=3 +ellps=GRS80"),
            ["lat_ts"]
        );
        let crs = projected("+proj=lsat +lsat=5 +path=10 +ellps=GRS80");
        assert_eq!(crs.conversion.method.name, "PROJ lsat");
        let names: Vec<&str> = crs
            .conversion
            .parameter_values
            .iter()
            .map(|value| value.parameter.name.as_str())
            .collect();
        assert_eq!(names, ["lsat", "path"]);
    }

    #[test]
    fn an_unknown_projection_is_refused_as_pj_init_refuses_it() {
        // proj990.sh projinfo "+proj=nonsuch +type=crs" fails with Error 1027 (Invalid value for an argument): Unknown projection
        let error = Crs::from_proj_string("+proj=nonsuch").unwrap_err();
        assert!(
            matches!(
                &error,
                Error::Proj {
                    code: ProjErrorCode::InvalidOpIllegalArgValue,
                    ..
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn a_geographic_parameter_with_no_iso_meaning_goes_into_the_extension() {
        // proj990.sh projinfo "+proj=longlat +datum=WGS84 +lon_wrap=180 +type=crs" -o WKT1_GDAL ends with EXTENSION["PROJ4","+proj=longlat +datum=WGS84 +lon_wrap=180"]
        let Ok(Crs::Geographic(crs)) =
            Crs::from_proj_string("+proj=longlat +datum=WGS84 +lon_wrap=180")
        else {
            panic!("not a geographic CRS");
        };
        assert_eq!(
            proj_string_extension(&crs.remarks),
            Some("+proj=longlat +datum=WGS84 +lon_wrap=180")
        );
    }

    #[test]
    fn a_parameter_proj_never_reads_raises_and_one_it_keeps_goes_into_the_extension() {
        // proj990.sh projinfo "+proj=utm +zone=32 +k=0.9996 +datum=WGS84 +lat_ts=5 +type=crs" -o WKT1_GDAL ends with EXTENSION["PROJ4","+proj=utm +zone=32 +k=0.9996 +datum=WGS84"]
        assert_eq!(
            unread_parameters("+proj=utm +zone=32 +k=0.9996 +datum=WGS84 +lat_ts=5 +type=crs"),
            ["lat_ts"]
        );
        let crs = projected("+proj=utm +zone=32 +k=0.9996 +datum=WGS84 +type=crs");
        assert_eq!(
            proj_string_extension(&crs.remarks),
            Some("+proj=utm +zone=32 +k=0.9996 +datum=WGS84")
        );
    }

    #[test]
    fn stere_off_a_pole_and_two_point_omerc_read_as_methods_with_no_epsg_code() {
        // proj990.sh projinfo "+proj=stere +lat_0=45 +type=crs" -o WKT2_2019 writes METHOD["Stereographic"] with no ID, and the two-point omerc string METHOD["Hotine Oblique Mercator Two Point Natural Origin"] with PARAMETER["Latitude of 1st point",40]
        let stere = projected("+proj=stere +lat_0=45 +datum=WGS84");
        assert_eq!(stere.conversion.method.name, "Stereographic");
        assert!(stere.conversion.method.identifiers.is_empty());
        assert!((si_parameter(&stere, 8801) - 45f64.to_radians()).abs() < 1e-15);
        let two_point = projected(
            "+proj=omerc +lat_0=45 +lat_1=40 +lon_1=-10 +lat_2=50 +lon_2=10 +k=0.9996 +x_0=100 +y_0=200 +ellps=GRS80",
        );
        assert_eq!(
            two_point.conversion.method.name,
            "Hotine Oblique Mercator Two Point Natural Origin"
        );
        assert!(two_point.conversion.method.identifiers.is_empty());
        let first_latitude = two_point
            .conversion
            .parameter_values
            .iter()
            .find(|value| value.parameter.name == "Latitude of 1st point")
            .unwrap();
        assert_eq!(
            first_latitude.value,
            ParameterValue::Measure(Measure::new(40.0, UnitOfMeasure::degree()))
        );
        assert_eq!(si_parameter(&two_point, 8816), 100.0);
    }

    #[test]
    fn omerc_no_rot_reads_as_a_method_named_after_the_proj_string_which_it_keeps() {
        // proj990.sh projinfo "+proj=omerc +no_rot +lat_0=45 +lonc=10 +alpha=30 +k=0.9996 +ellps=GRS80 +type=crs" -o WKT1_GDAL,WKT2_2019 writes METHOD["PROJ omerc no_rot"], PROJECTION["custom_proj4"] and this extension
        let extension = "+proj=omerc +no_rot +lat_0=45 +lonc=10 +alpha=30 +k=0.9996 +ellps=GRS80";
        let crs = projected(&format!("{extension} +type=crs"));
        assert_eq!(crs.conversion.method.name, "PROJ omerc no_rot");
        let names: Vec<&str> = crs
            .conversion
            .parameter_values
            .iter()
            .map(|value| value.parameter.name.as_str())
            .collect();
        assert_eq!(names, ["lat_0", "lonc", "alpha", "k"]);
        let crs = Crs::Projected(crs);
        let wkt1 = crs
            .to_wkt(WktDialect::Wkt1Gdal, WktLayout::SingleLine)
            .unwrap();
        assert!(wkt1.contains("PROJECTION[\"custom_proj4\"]"), "{wkt1}");
        assert!(
            wkt1.contains(&format!("EXTENSION[\"PROJ4\",\"{extension}\"]")),
            "{wkt1}"
        );
        let wkt2 = crs
            .to_wkt(WktDialect::Wkt2_2019, WktLayout::SingleLine)
            .unwrap();
        assert!(
            wkt2.contains(&format!("REMARK[\"PROJ CRS string: {extension}\"]")),
            "{wkt2}"
        );
    }

    #[test]
    fn lat_0_past_a_pole_is_refused_as_init_refuses_it() {
        // proj990.sh projinfo "+proj=merc +lat_0=100 +type=crs" fails with Error 1027: Invalid value for lat_0: |lat_0| should be <= 90°
        for text in [
            "+proj=merc +lat_0=100 +ellps=GRS80",
            "+proj=webmerc +lat_0=100 +ellps=GRS80",
            "+proj=longlat +lat_0=-100 +ellps=GRS80",
        ] {
            let error = Crs::from_proj_string(text).unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::Proj {
                        code: ProjErrorCode::InvalidOpIllegalArgValue,
                        ..
                    }
                ),
                "{text}: {error}"
            );
        }
    }

    #[test]
    fn approx_marks_tmerc_goes_into_the_utm_extension_and_on_lcc_raises() {
        // proj990.sh projinfo "+proj=lcc +approx +lat_1=40 +lat_2=50 +ellps=GRS80 +type=crs" -o WKT1_GDAL writes no EXTENSION, since lcc.cpp never reads +approx
        let tmerc = projected("+proj=tmerc +approx +lon_0=9 +ellps=GRS80");
        assert!(tmerc.conversion.method.approximate_transverse_mercator);
        assert!(tmerc.remarks.is_empty());
        let utm = projected("+proj=utm +zone=32 +approx +ellps=GRS80");
        assert!(!utm.conversion.method.approximate_transverse_mercator);
        assert_eq!(
            proj_string_extension(&utm.remarks),
            Some("+proj=utm +zone=32 +approx +ellps=GRS80")
        );
        assert_eq!(
            unread_parameters("+proj=lcc +approx +lat_1=40 +lat_2=50 +ellps=GRS80"),
            ["approx"]
        );
    }

    #[test]
    fn a_sphere_given_by_a_alone_keeps_unknown_names() {
        // projinfo -o PROJJSON '+proj=longlat +a=6370997 +type=crs' names the ellipsoid and the datum unknown
        let Crs::Geographic(geographic) =
            Crs::from_proj_string("+proj=longlat +a=6370997").unwrap()
        else {
            panic!("not geographic");
        };
        let GeodeticDatum::ReferenceFrame(frame) = &geographic.datum else {
            panic!("not a reference frame");
        };
        assert_eq!(frame.name, UNKNOWN);
        assert_eq!(frame.ellipsoid.name, UNKNOWN);
    }

    #[test]
    fn pipelines_raise() {
        assert!(Crs::from_proj_string("+proj=pipeline +step +proj=unitconvert").is_err());
    }

    #[test]
    fn prime_meridian_names_and_values_read() {
        let Crs::Geographic(geographic) =
            Crs::from_proj_string("+proj=longlat +ellps=intl +pm=rome").unwrap()
        else {
            panic!("not geographic");
        };
        let GeodeticDatum::ReferenceFrame(frame) = &geographic.datum else {
            panic!("not a reference frame");
        };
        assert_eq!(frame.prime_meridian.name, "Rome");
        let degrees = frame.prime_meridian.longitude.value;
        assert!((degrees - (12.0 + 27.0 / 60.0 + 8.4 / 3600.0)).abs() < 1e-12);
    }

    #[test]
    fn numeric_ellipsoid_takes_the_name_of_the_proj_ellipsoid_it_matches() {
        let Crs::Geographic(geographic) =
            Crs::from_proj_string("+proj=longlat +a=6378137 +rf=298.257222101").unwrap()
        else {
            panic!("not geographic");
        };
        assert_eq!(geographic.datum.ellipsoid().name, "GRS 1980");
    }
}
