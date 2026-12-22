// adapted from PROJ src/iso19111/io.cpp (createFromUserInput, importFromCRSURL) and src/iso19111/static.cpp (WKTConstants) (MIT), see LICENSES/PROJ-MIT.txt

use std::collections::BTreeMap;

use super::Crs;
use super::authority_factory::{
    OperationOrConversion, create_coordinate_operation_from_urn,
    create_coordinate_reference_system_from_urn, create_coordinate_reference_system_of, crs_code,
    is_wms_auto_urn, ogc_urn_part, wms_auto_crs, wrong_syntax_error,
};
use super::common::leading_integer;
use super::identify::{NameRow, NameSearch, NameTable, objects_named};
use super::metadata::{
    VERSIONED_AUTHORITIES, is_equivalent_name, is_equivalent_name_without_bigger_differences,
    versioned_authority_name,
};
use super::proj_init::Proj4InitRules;
use super::wkt::{
    as_double, create_compound_crs_lax_named_by_components,
    create_compound_crs_named_by_components, is_space, starts_with_ignoring_case,
};
use crate::Error;
use crate::operation_factory::OperationAuthority;
use crate::registry::CrsCode;

impl Crs {
    pub fn from_user_input(text: &str) -> Result<Self, Error> {
        crs_from_user_input(text, Proj4InitRules::Disabled)
    }

    pub fn from_user_input_with_proj4_init_rules(text: &str) -> Result<Self, Error> {
        crs_from_user_input(text, Proj4InitRules::Enabled)
    }
}

enum UserInputObject {
    Crs(Box<Crs>),
    // an ellipsoid, datum, datum ensemble or coordinate operation
    OtherObject { kind: &'static str, name: String },
}

impl From<Crs> for UserInputObject {
    fn from(crs: Crs) -> Self {
        Self::Crs(Box::new(crs))
    }
}

impl UserInputObject {
    fn name(&self) -> &str {
        match self {
            Self::Crs(crs) => crs.name(),
            Self::OtherObject { name, .. } => name,
        }
    }
}

fn crs_from_user_input(text: &str, rules: Proj4InitRules) -> Result<Crs, Error> {
    let metadata = coordinate_metadata_from_user_input(text, rules)?;
    if let Some(epoch) = metadata.coordinate_epoch {
        return Err(Error::UnsupportedCrs(format!(
            "{text}: {} at the coordinate epoch {epoch} is a CoordinateMetadata, which Transform::new reads and a Crs has no epoch for",
            metadata.crs.name()
        )));
    }
    Ok(metadata.crs)
}

pub struct CoordinateMetadata {
    pub crs: Crs,
    // decimal years
    pub coordinate_epoch: Option<f64>,
}

impl CoordinateMetadata {
    pub fn from_user_input(text: &str) -> Result<Self, Error> {
        coordinate_metadata_from_user_input(text, Proj4InitRules::Disabled)
    }
}

pub(crate) fn coordinate_metadata_from_user_input(
    text: &str,
    rules: Proj4InitRules,
) -> Result<CoordinateMetadata, Error> {
    // io.cpp createFromUserInput
    let text = text.trim_start_matches([' ', '\t', '\r', '\n']);
    let whole = object_from_user_input_without_epoch(text, rules);
    // io.cpp createFromUserInput first reads the '@' as part of a name, and ignores every exception of that attempt
    if let (Err(_), Some(at)) = (&whole, text.find('@')) {
        let left_part = text[..at].trim_end_matches(' ');
        let epoch_text = text[at + 1..].trim_start_matches(' ');
        if !epoch_text.is_empty()
            && let UserInputObject::Crs(crs) =
                object_from_user_input_without_epoch(left_part, rules)?
        {
            let coordinate_epoch = as_double(epoch_text)
                .map_err(|_| wrong_syntax_error(text, "non-numeric value after @".to_string()))?;
            return Ok(CoordinateMetadata {
                crs: *crs,
                coordinate_epoch: Some(coordinate_epoch),
            });
        }
    }
    match whole? {
        UserInputObject::Crs(crs) => Ok(CoordinateMetadata {
            crs: *crs,
            coordinate_epoch: None,
        }),
        UserInputObject::OtherObject { kind, name } => Err(Error::UnsupportedCrs(format!(
            "{text} names the {kind} {name}, which is not a CRS"
        ))),
    }
}

const WKT_KEYWORDS: [&str; 104] = [
    "GEOCCS",
    "GEOGCS",
    "DATUM",
    "UNIT",
    "SPHEROID",
    "AXIS",
    "PRIMEM",
    "AUTHORITY",
    "PROJCS",
    "PROJECTION",
    "PARAMETER",
    "VERT_CS",
    "VERTCS",
    "VERT_DATUM",
    "COMPD_CS",
    "TOWGS84",
    "EXTENSION",
    "LOCAL_CS",
    "LOCAL_DATUM",
    "LINUNIT",
    "GEODCRS",
    "LENGTHUNIT",
    "ANGLEUNIT",
    "SCALEUNIT",
    "TIMEUNIT",
    "ELLIPSOID",
    "ID",
    "PROJCRS",
    "BASEGEODCRS",
    "MERIDIAN",
    "ORDER",
    "ANCHOR",
    "ANCHOREPOCH",
    "CONVERSION",
    "METHOD",
    "REMARK",
    "GEOGCRS",
    "BASEGEOGCRS",
    "SCOPE",
    "AREA",
    "BBOX",
    "CITATION",
    "URI",
    "VERTCRS",
    "VDATUM",
    "COMPOUNDCRS",
    "PARAMETERFILE",
    "COORDINATEOPERATION",
    "SOURCECRS",
    "TARGETCRS",
    "INTERPOLATIONCRS",
    "OPERATIONACCURACY",
    "CONCATENATEDOPERATION",
    "STEP",
    "BOUNDCRS",
    "ABRIDGEDTRANSFORMATION",
    "DERIVINGCONVERSION",
    "TDATUM",
    "CALENDAR",
    "TIMEORIGIN",
    "TIMECRS",
    "VERTICALEXTENT",
    "TIMEEXTENT",
    "USAGE",
    "DYNAMIC",
    "FRAMEEPOCH",
    "MODEL",
    "VELOCITYGRID",
    "ENSEMBLE",
    "MEMBER",
    "ENSEMBLEACCURACY",
    "DERIVEDPROJCRS",
    "BASEPROJCRS",
    "EDATUM",
    "ENGCRS",
    "PDATUM",
    "PARAMETRICCRS",
    "PARAMETRICUNIT",
    "BASEVERTCRS",
    "BASEENGCRS",
    "BASEPARAMCRS",
    "BASETIMECRS",
    "VERSION",
    "GEOIDMODEL",
    "COORDINATEMETADATA",
    "EPOCH",
    "AXISMINVALUE",
    "AXISMAXVALUE",
    "RANGEMEANING",
    "POINTMOTIONOPERATION",
    "GEODETICCRS",
    "GEODETICDATUM",
    "PROJECTEDCRS",
    "PRIMEMERIDIAN",
    "GEOGRAPHICCRS",
    "TRF",
    "VERTICALCRS",
    "VERTICALDATUM",
    "VRF",
    "TIMEDATUM",
    "TEMPORALQUANTITY",
    "ENGINEERINGDATUM",
    "ENGINEERINGCRS",
    "PARAMETRICDATUM",
];

fn is_wkt(text: &str) -> bool {
    // io.cpp createFromUserInput leaves PROJ pipeline steps to the PROJ string parser
    if starts_with_ignoring_case(text, "step proj=")
        || starts_with_ignoring_case(text, "step +proj=")
    {
        return false;
    }
    WKT_KEYWORDS.iter().any(|keyword| {
        starts_with_ignoring_case(text, keyword)
            && text[keyword.len()..]
                .trim_start_matches(|character: char| u8::try_from(character).is_ok_and(is_space))
                .starts_with('[')
    })
}

fn is_proj_string(text: &str) -> bool {
    let without_plus = text.strip_prefix('+').unwrap_or(text);
    ["proj=", "init=", "title="]
        .iter()
        .any(|prefix| without_plus.starts_with(prefix))
        || [" +proj=", " proj=", " +init=", " init="]
            .iter()
            .any(|parameter| text.contains(parameter))
}

fn authority_crs(authority: &str, code: &str) -> Result<Crs, Error> {
    let crs_code = match authority {
        "EPSG" => CrsCode::Epsg(
            code.parse()
                .map_err(|_| Error::UnsupportedCrs(format!("{authority}:{code}")))?,
        ),
        _ => crs_code(authority, code)?,
    };
    create_coordinate_reference_system_of(crs_code)
}

fn versioned_authorities_named(name: &str) -> impl Iterator<Item = &'static str> {
    VERSIONED_AUTHORITIES
        .iter()
        .filter(move |authority| authority.name == name)
        .map(|authority| authority.versioned_name)
}

const CRS_URL_PREFIXES: [&str; 5] = [
    "http://opengis.net/def/crs",
    "https://opengis.net/def/crs",
    "http://www.opengis.net/def/crs",
    "https://www.opengis.net/def/crs",
    "www.opengis.net/def/crs",
];

fn compound_crs_from_crs_url(text: &str) -> Result<Crs, Error> {
    // io.cpp importFromCRSURL, http://www.opengis.net/def/crs-compound?1=<CRS URL>&2=<CRS URL>
    let invalid = || wrong_syntax_error(text, "invalid OGC CRS URL".to_string());
    let (_, query) = text.split_once('?').ok_or_else(invalid)?;
    let mut urls_by_index = BTreeMap::new();
    for part in query.split('&') {
        let query_parameter: Vec<&str> = part.split('=').collect();
        let [index, url] = query_parameter.as_slice() else {
            return Err(invalid());
        };
        urls_by_index.insert(leading_integer(index).ok_or_else(invalid)?, *url);
    }
    let components = (1..=urls_by_index.len())
        .map(|index| {
            let index = i32::try_from(index).map_err(|_| invalid())?;
            let url = urls_by_index.get(&index).ok_or_else(invalid)?;
            crs_from_crs_url(url)
        })
        .collect::<Result<Vec<_>, _>>()?;
    create_compound_crs_named_by_components(components)
}

fn crs_from_crs_url(text: &str) -> Result<Crs, Error> {
    // io.cpp importFromCRSURL, http://www.opengis.net/def/crs/EPSG/0/4326 as OGC Best Practice document 11-135 writes it
    let parts: Vec<&str> = CRS_URL_PREFIXES
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .map_or_else(Vec::new, |rest| rest.split('/').collect());
    if parts
        .first()
        .is_some_and(|first| first.starts_with("-compound?"))
    {
        return compound_crs_from_crs_url(text);
    }
    let [_, authority, version, code, ..] = parts.as_slice() else {
        return Err(wrong_syntax_error(text, "invalid OGC CRS URL".to_string()));
    };
    let error = match authority_crs(authority, code) {
        Ok(crs) => return Ok(crs),
        Err(error) => error,
    };
    if version.is_empty() || *version == "0" {
        // io.cpp importFromCRSURL ignores the exception of each versioned authority
        for versioned_authority in versioned_authorities_named(authority) {
            if let Ok(crs) = authority_crs(versioned_authority, code) {
                return Ok(crs);
            }
        }
        return Err(error);
    }
    let Some(versioned_name) = versioned_authority_name(authority, version) else {
        return Err(error);
    };
    authority_crs(versioned_name, code)
}

// proj.db 9.9.0's authority_list, which DatabaseContext::getAuthorities reads
const AUTHORITY_NAMES: [&str; 8] = [
    "EPSG", "ESRI", "IAU_2015", "IGNF", "NKG", "NRCAN", "OGC", "PROJ",
];

fn crs_from_authority_and_code(authority: &str, code: &str) -> Result<Crs, Error> {
    // io.cpp createFromUserInput, EPSG:4326
    let error = match authority_crs(authority, code) {
        Ok(crs) => return Ok(crs),
        Err(error) => error,
    };
    // io.cpp createFromUserInput reads the ESRI code EPSG:102100, PROJ issue 1730
    if authority.eq_ignore_ascii_case("EPSG") && code == "102100" {
        return authority_crs("ESRI", code);
    }
    // io.cpp createFromUserInput ignores the exception of each versioned authority
    for versioned_authority in versioned_authorities_named(authority) {
        if let Ok(crs) = authority_crs(versioned_authority, code) {
            return Ok(crs);
        }
    }
    let Some(candidate) = AUTHORITY_NAMES
        .iter()
        .find(|candidate| candidate.eq_ignore_ascii_case(authority))
    else {
        return Err(error);
    };
    let candidate_error = match authority_crs(candidate, code) {
        Ok(crs) => return Ok(crs),
        Err(candidate_error) => candidate_error,
    };
    // EPSG:4326+3855
    let codes: Vec<&str> = code.split('+').collect();
    let [first_code, second_code] = codes.as_slice() else {
        return Err(candidate_error);
    };
    create_compound_crs_lax_named_by_components(vec![
        authority_crs(candidate, first_code)?,
        authority_crs(candidate, second_code)?,
    ])
}

fn object_from_user_input_without_epoch(
    text: &str,
    rules: Proj4InitRules,
) -> Result<UserInputObject, Error> {
    if text.starts_with('{') {
        return Crs::from_projjson(text).map(UserInputObject::from);
    }
    if is_wkt(text) {
        return Crs::from_wkt(text).map(UserInputObject::from);
    }
    if is_proj_string(text) {
        let crs = match rules {
            Proj4InitRules::Disabled => Crs::from_proj_string(text),
            Proj4InitRules::Enabled => Crs::from_proj_string_with_proj4_init_rules(text),
        };
        return crs.map(UserInputObject::from);
    }
    if CRS_URL_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        return crs_from_crs_url(text).map(UserInputObject::from);
    }
    if starts_with_ignoring_case(text, "AUTO:") {
        return wms_auto_crs(&text["AUTO:".len()..]).map(UserInputObject::from);
    }
    // io.cpp createFromUserInput splits a text at its colons only when it has no space
    let tokens: Vec<&str> = if text.contains(' ') {
        Vec::new()
    } else {
        text.split(':').collect()
    };
    if let [authority, code] = tokens.as_slice() {
        return crs_from_authority_and_code(authority, code).map(UserInputObject::from);
    }
    if let [first_authority, middle, second_code] = tokens.as_slice()
        && let [first_code, second_authority] = middle.split('+').collect::<Vec<_>>().as_slice()
    {
        // ESRI:103668+EPSG:5703
        return create_compound_crs_lax_named_by_components(vec![
            authority_crs(first_authority, first_code)?,
            authority_crs(second_authority, second_code)?,
        ])
        .map(UserInputObject::from);
    }
    let reads_as_crs_urn = text.starts_with("urn:ogc:def:crs,")
        || ogc_urn_part(&tokens).is_some()
        || is_wms_auto_urn(&tokens);
    if reads_as_crs_urn {
        return create_coordinate_reference_system_from_urn(text).map(UserInputObject::from);
    }
    if text.starts_with("urn:ogc:def:coordinateOperation,") {
        return Ok(match create_coordinate_operation_from_urn(text)? {
            OperationOrConversion::Operation(operation) => UserInputObject::OtherObject {
                kind: "coordinate operation",
                name: operation.name().to_string(),
            },
            OperationOrConversion::Conversion(conversion) => UserInputObject::OtherObject {
                kind: "conversion",
                name: conversion.name,
            },
        });
    }
    object_named(text)
}

fn user_input_object(table: NameTable, row: &NameRow) -> Result<UserInputObject, Error> {
    if table == NameTable::Crs {
        return authority_crs(row.code_space, row.code).map(UserInputObject::from);
    }
    Ok(UserInputObject::OtherObject {
        kind: row.object_kind(),
        name: row.official_name.to_string(),
    })
}

// io.cpp createFromUserInput lists the names of several matching objects up to this many bytes
const SEVERAL_OBJECTS_MESSAGE_LENGTH: usize = 200;

fn searched_object(
    text: &str,
    approximate: bool,
    table: NameTable,
) -> Result<Option<UserInputObject>, Error> {
    // the searchObject lambda of io.cpp createFromUserInput, which asks createObjectsFromName for 10 objects
    let search = NameSearch {
        authority: OperationAuthority::Any,
        approximate,
        limit: Some(10),
    };
    let mut objects = objects_named(table, text, search)
        .into_iter()
        .map(|row| user_input_object(table, row))
        .collect::<Result<Vec<_>, _>>()?;
    if objects.len() <= 1 {
        return Ok(objects.pop());
    }
    if table == NameTable::Crs {
        for axis_count in [2, 3] {
            let geographic = objects.iter().position(|object| {
                let UserInputObject::Crs(crs) = object else {
                    return false;
                };
                matches!(
                    &**crs,
                    Crs::Geographic(geographic)
                        if geographic.coordinate_system.axes.len() == axis_count
                )
            });
            if let Some(index) = geographic {
                return Ok(Some(objects.swap_remove(index)));
            }
        }
    }
    let equivalence_passes: [fn(&str, &str) -> bool; 2] = [
        is_equivalent_name_without_bigger_differences,
        is_equivalent_name,
    ];
    for names_are_equivalent in equivalence_passes {
        let mut equivalent = objects
            .iter()
            .enumerate()
            .filter(|(_, object)| names_are_equivalent(object.name(), text))
            .map(|(index, _)| index);
        if let (Some(index), None) = (equivalent.next(), equivalent.next()) {
            return Ok(Some(objects.swap_remove(index)));
        }
    }
    let mut message = "several objects matching this name: ".to_string();
    for (index, object) in objects.iter().enumerate() {
        if message.len() > SEVERAL_OBJECTS_MESSAGE_LENGTH {
            message.push_str(", ...");
            break;
        }
        if index > 0 {
            message.push_str(", ");
        }
        message.push_str(object.name());
    }
    Err(wrong_syntax_error(text, message))
}

fn crs_named(name: &str) -> Result<Option<UserInputObject>, Error> {
    // the searchCRS lambda of io.cpp createFromUserInput
    match searched_object(name, false, NameTable::Crs)? {
        Some(object) => Ok(Some(object)),
        None => searched_object(name, true, NameTable::Crs),
    }
}

fn compound_crs_of_crs_names(text: &str) -> Result<Option<Crs>, Error> {
    // io.cpp createFromUserInput, WGS 84 + EGM96 height
    let names: Vec<&str> = text.split(" + ").collect();
    let [first_name, second_name] = names.as_slice() else {
        return Ok(None);
    };
    let (Some(UserInputObject::Crs(first)), Some(UserInputObject::Crs(second))) =
        (crs_named(first_name)?, crs_named(second_name)?)
    else {
        return Ok(None);
    };
    create_compound_crs_named_by_components(vec![*first, *second]).map(Some)
}

// io.cpp createFromUserInput matches approximately only a text this long or longer, where "foo" matches "Amersfoort"
const APPROXIMATE_MATCH_MINIMUM_LENGTH: usize = 5;

fn object_named(text: &str) -> Result<UserInputObject, Error> {
    // io.cpp createFromUserInput ignores every exception while it reads the two names of a compound CRS
    let mut compound_crs = compound_crs_of_crs_names(text).ok().flatten();
    let pass_count = if text.len() < APPROXIMATE_MATCH_MINIMUM_LENGTH {
        2
    } else {
        4
    };
    for pass in 0..pass_count {
        let approximate = pass >= 2;
        let table = if pass % 2 == 0 {
            NameTable::Crs
        } else {
            NameTable::EllipsoidsDatumsEnsemblesAndOperations
        };
        // io.cpp createFromUserInput refuses an approximate match twice as long as the text, where "omerc" matches "WGS 84 / Pseudo-Mercator"
        let accepted = |name: &str| !approximate || name.len() < 2 * text.len();
        if let Some(object) = searched_object(text, approximate, table)?
            && accepted(object.name())
        {
            return Ok(object);
        }
        if let Some(crs) = compound_crs.take_if(|crs| accepted(crs.name())) {
            return Ok(UserInputObject::from(crs));
        }
    }
    Err(Error::UnsupportedCrs(format!(
        "{text}: unrecognized format / unknown name"
    )))
}
