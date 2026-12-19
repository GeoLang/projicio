//! Embedded EPSG registry.
//!
//! Reads the blob generated from PROJ's proj.db by `tools/gen-epsg-registry`.
//! It carries names, kind, deprecation, datum links, areas of use, and datum
//! aliases, plus the definitions behind EPSG's geodetic, projected, vertical,
//! compound and engineering CRSs, deprecated ones included, every current EPSG
//! coordinate operation, PROJ's own operations between EPSG CRSs and its PROJ
//! string operations with the PROJ-authority compound CRSs they reach, the
//! NKG operations with the NKG geodetic CRSs and areas of use they reach, and
//! the ESRI, IGNF, IAU_2015 and OGC CRSs with the objects they reference and
//! the ESRI, IGNF and NRCAN operations, looked up by authority and code.
//! Nothing here takes part in transforming a coordinate.
//!
//! The blob is parsed once on first use. The provenance file next to it
//! records the dataset it came from and the checksum CI reproduces.

use projicio_epsg_format::read::Reader;
use projicio_epsg_format::records::{StringTable, decode_records};
use projicio_epsg_format::{
    CRS_KIND_GEOGRAPHIC, CRS_KIND_OTHER, CRS_KIND_PROJECTED, CRS_RECORD_BASE_SIZE,
    DATUM_ALIAS_RECORD_BASE_SIZE, EXTENT_RECORD_BASE_SIZE, FLAG_DEPRECATED, HEADER_SIZE, MAGIC,
    NO_CODE, SECTION_AUTHORITY_CONVERSION, SECTION_AUTHORITY_COORDINATE_SYSTEM,
    SECTION_AUTHORITY_CRS, SECTION_AUTHORITY_ELLIPSOID, SECTION_AUTHORITY_EXTENT,
    SECTION_AUTHORITY_GEODETIC_DATUM, SECTION_AUTHORITY_PREFERENCE,
    SECTION_AUTHORITY_PRIME_MERIDIAN, SECTION_AUTHORITY_UNIT_OF_MEASURE,
    SECTION_AUTHORITY_VERTICAL_DATUM, SECTION_CELESTIAL_BODY, SECTION_CONVERSION,
    SECTION_COORDINATE_OPERATION, SECTION_COORDINATE_SYSTEM, SECTION_CRS, SECTION_CRS_DEFINITION,
    SECTION_CRS_DEPRECATION, SECTION_DATUM, SECTION_DATUM_ALIAS, SECTION_DEPRECATED_OPERATION,
    SECTION_ELLIPSOID, SECTION_ENGINEERING_DATUM, SECTION_ENTRY_SIZE, SECTION_EXTENT,
    SECTION_GEOID_MODEL, SECTION_GRID_RESOURCE, SECTION_NKG_EXTENT, SECTION_NKG_GEODETIC_CRS,
    SECTION_NON_GEODETIC_OPERATION, SECTION_PRIME_MERIDIAN, SECTION_PROJ_COMPOUND_CRS,
    SECTION_STRING, SECTION_SUPERSESSION, SECTION_UNIT_OF_MEASURE, SECTION_VERTICAL_DATUM, VERSION,
    read,
};
use std::sync::OnceLock;
use thiserror::Error;

pub use projicio_epsg_format::records::{
    Authority, AuthorityAxis, AuthorityCode, AuthorityConversionRecord,
    AuthorityCoordinateSystemRecord, AuthorityCrsKind, AuthorityCrsRecord,
    AuthorityEllipsoidRecord, AuthorityExtentRecord, AuthorityGeodeticDatumRecord, AuthorityMethod,
    AuthorityPreferenceRecord, AuthorityPrimeMeridianRecord, AuthorityUnitRecord,
    AuthorityVerticalDatumRecord, Axis, CelestialBodyRecord, ConversionRecord,
    CoordinateSystemKind, CoordinateSystemRecord, CrsCode, CrsDefinitionKind, CrsDefinitionRecord,
    CrsDeprecationRecord, DatumEnsemble, DatumRecord, EllipsoidRecord, EllipsoidShape,
    EngineeringDatumRecord, ExtentCode, GeodeticCrsType, GeoidModelRecord, GridAlternativeRecord,
    GridFileReference, HelmertParameters, Measure, MeasuredVector, NkgDatum, NkgExtentRecord,
    NkgGeodeticCrsRecord, ObjectCode, OperationCode, OperationKind, OperationMethod,
    OperationRecord, OperationStep, ParameterValue, PrimeMeridianRecord, ProjCompoundCrsRecord,
    StepDirection, StepReference, SupersessionRecord, TransformationParameters, UnitKind,
    UnitRecord, Usage, VerticalDatumRecord,
};

static REGISTRY_BYTES: &[u8] = include_bytes!("../data/epsg.bin");
static PROVENANCE_JSON: &str = include_str!("../data/epsg.provenance.json");
static CRS_AND_VERTICAL_DATUM_NAMES_TSV: &str =
    include_str!("../data/crs_and_vertical_datum_names.tsv");

/// What a CRS measures in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrsKind {
    /// Longitude and latitude.
    Geographic,
    /// Projected plane coordinates.
    Projected,
    /// Anything else, including vertical, compound, geocentric, and
    /// engineering CRS.
    Other,
}

/// An EPSG, NKG, ESRI or IGNF area of use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    pub code: ExtentCode<'static>,
    pub description: &'static str,
    pub bounds: Option<ExtentBounds>,
}

/// The bounding box of an EPSG area of use, in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtentBounds {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

impl ExtentBounds {
    /// True when the coordinate falls inside the area of use.
    ///
    /// An extent whose west bound is east of its east bound wraps the
    /// antimeridian, so it covers both sides of the seam.
    pub fn contains(&self, longitude: f64, latitude: f64) -> bool {
        let within_latitude = latitude >= self.south && latitude <= self.north;
        let within_longitude = if self.west <= self.east {
            longitude >= self.west && longitude <= self.east
        } else {
            longitude >= self.west || longitude <= self.east
        };
        within_latitude && within_longitude
    }
}

/// What the EPSG dataset records about a CRS, transform behavior aside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrsMetadata {
    pub code: u32,
    pub name: &'static str,
    pub kind: CrsKind,
    /// EPSG has retired this code. It still resolves, but new data should not
    /// use it.
    pub deprecated: bool,
    /// The geodetic datum this CRS is referenced to, where EPSG records one.
    /// Vertical, compound and engineering CRSs report `None`, their datums are
    /// in their `crs_definition`.
    pub datum_code: Option<u32>,
    pub extent: Option<Extent>,
}

/// A name or alternative name EPSG records for a geodetic datum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DatumAlias {
    pub datum_code: u32,
    pub name: &'static str,
}

/// Look up what the EPSG dataset records about a code.
pub fn metadata(code: u32) -> Option<CrsMetadata> {
    let registry = registry();
    let record = registry.find_crs(code)?;
    Some(CrsMetadata {
        code: record.code,
        name: record.name,
        kind: record.kind,
        deprecated: record.flags & FLAG_DEPRECATED != 0,
        datum_code: optional_code(record.datum_code),
        extent: optional_code(record.extent_code)
            .and_then(|extent_code| registry.find_extent(ExtentCode::Epsg(extent_code)).copied()),
    })
}

pub fn is_current_crs(code: u32) -> bool {
    metadata(code).is_some_and(|metadata| !metadata.deprecated)
}

pub fn extent(code: ExtentCode<'_>) -> Option<&'static Extent> {
    registry().find_extent(code)
}

/// Whether a CRS is meant to be used at this coordinate.
///
/// `None` when the code is unknown or EPSG records no bounded area of use for
/// it. A coordinate outside the area of use still transforms, just with
/// accuracy EPSG makes no claim about.
pub fn applies_at(code: u32, longitude: f64, latitude: f64) -> Option<bool> {
    let bounds = metadata(code)?.extent?.bounds?;
    Some(bounds.contains(longitude, latitude))
}

/// Every name EPSG records for a geodetic datum, sorted, including the
/// alternative names other authorities use for it.
pub fn datum_aliases(datum_code: u32) -> &'static [DatumAlias] {
    let aliases = &registry().datum_aliases;
    let start = aliases.partition_point(|alias| alias.datum_code < datum_code);
    let end = aliases.partition_point(|alias| alias.datum_code <= datum_code);
    &aliases[start..end]
}

/// Provenance of the embedded registry: the EPSG and PROJ versions it was
/// generated from, its checksum, and its record counts.
pub fn provenance_json() -> &'static str {
    PROVENANCE_JSON
}

pub fn unit_of_measure(code: u32) -> Option<&'static UnitRecord<'static>> {
    find_by_code(&registry().units, code, |unit| unit.code)
}

pub fn ellipsoid(code: u32) -> Option<&'static EllipsoidRecord<'static>> {
    find_by_code(&registry().ellipsoids, code, |ellipsoid| ellipsoid.code)
}

pub fn ellipsoids() -> &'static [EllipsoidRecord<'static>] {
    &registry().ellipsoids
}

pub fn prime_meridian(code: u32) -> Option<&'static PrimeMeridianRecord<'static>> {
    find_by_code(&registry().prime_meridians, code, |meridian| meridian.code)
}

pub fn geodetic_datum(code: u32) -> Option<&'static DatumRecord<'static>> {
    find_by_code(&registry().datums, code, |datum| datum.code)
}

pub fn vertical_datum(code: u32) -> Option<&'static VerticalDatumRecord<'static>> {
    find_by_code(&registry().vertical_datums, code, |datum| datum.code)
}

pub fn engineering_datum(code: u32) -> Option<&'static EngineeringDatumRecord<'static>> {
    find_by_code(&registry().engineering_datums, code, |datum| datum.code)
}

pub fn engineering_datums() -> &'static [EngineeringDatumRecord<'static>] {
    &registry().engineering_datums
}

pub fn coordinate_system(code: u32) -> Option<&'static CoordinateSystemRecord<'static>> {
    find_by_code(&registry().coordinate_systems, code, |system| system.code)
}

pub fn crs_definition(code: u32) -> Option<&'static CrsDefinitionRecord<'static>> {
    find_by_code(&registry().crs_definitions, code, |definition| {
        definition.code
    })
}

pub fn crs_definitions() -> &'static [CrsDefinitionRecord<'static>] {
    &registry().crs_definitions
}

pub fn proj_compound_crs(code: &str) -> Option<&'static ProjCompoundCrsRecord<'static>> {
    let definitions = &registry().proj_compound_crs;
    let index = definitions
        .binary_search_by(|definition| definition.code.cmp(code))
        .ok()?;
    Some(&definitions[index])
}

pub fn proj_compound_crs_definitions() -> &'static [ProjCompoundCrsRecord<'static>] {
    &registry().proj_compound_crs
}

pub fn nkg_geodetic_crs(code: &str) -> Option<&'static NkgGeodeticCrsRecord<'static>> {
    let definitions = &registry().nkg_geodetic_crs;
    let index = definitions
        .binary_search_by(|definition| definition.code.cmp(code))
        .ok()?;
    Some(&definitions[index])
}

pub fn conversion(code: u32) -> Option<&'static ConversionRecord<'static>> {
    find_by_code(&registry().conversions, code, |conversion| conversion.code)
}

pub fn conversions() -> &'static [ConversionRecord<'static>] {
    &registry().conversions
}

pub fn authority_unit_of_measure(
    code: ObjectCode<'_>,
) -> Option<&'static AuthorityUnitRecord<'static>> {
    find_by_code(&registry().authority_units, code, |unit| unit.code)
}

pub fn authority_ellipsoid(
    code: ObjectCode<'_>,
) -> Option<&'static AuthorityEllipsoidRecord<'static>> {
    find_by_code(&registry().authority_ellipsoids, code, |ellipsoid| {
        ellipsoid.code
    })
}

pub fn authority_ellipsoids() -> &'static [AuthorityEllipsoidRecord<'static>] {
    &registry().authority_ellipsoids
}

pub fn authority_prime_meridian(
    code: ObjectCode<'_>,
) -> Option<&'static AuthorityPrimeMeridianRecord<'static>> {
    find_by_code(&registry().authority_prime_meridians, code, |meridian| {
        meridian.code
    })
}

pub fn authority_geodetic_datum(
    code: ObjectCode<'_>,
) -> Option<&'static AuthorityGeodeticDatumRecord<'static>> {
    find_by_code(&registry().authority_geodetic_datums, code, |datum| {
        datum.code
    })
}

pub fn authority_vertical_datum(
    code: ObjectCode<'_>,
) -> Option<&'static AuthorityVerticalDatumRecord<'static>> {
    find_by_code(&registry().authority_vertical_datums, code, |datum| {
        datum.code
    })
}

pub fn authority_coordinate_system(
    code: ObjectCode<'_>,
) -> Option<&'static AuthorityCoordinateSystemRecord<'static>> {
    find_by_code(&registry().authority_coordinate_systems, code, |system| {
        system.code
    })
}

pub fn authority_conversion(
    code: ObjectCode<'_>,
) -> Option<&'static AuthorityConversionRecord<'static>> {
    find_by_code(&registry().authority_conversions, code, |conversion| {
        conversion.code
    })
}

pub fn authority_conversions() -> &'static [AuthorityConversionRecord<'static>] {
    &registry().authority_conversions
}

pub fn authority_crs(code: AuthorityCode<'_>) -> Option<&'static AuthorityCrsRecord<'static>> {
    find_by_code(&registry().authority_crs, code, |definition| {
        definition.code
    })
}

pub fn authority_crs_definitions() -> &'static [AuthorityCrsRecord<'static>] {
    &registry().authority_crs
}

pub fn celestial_bodies() -> &'static [CelestialBodyRecord<'static>] {
    &registry().celestial_bodies
}

pub fn non_deprecated_crs(code: CrsCode<'_>) -> Vec<CrsCode<'static>> {
    // proj's DatabaseContext::getNonDeprecated, which keeps the rows proj itself is the source of where a crs has any
    let rows = equal_range(&registry().crs_deprecations, code, |deprecation| {
        deprecation.deprecated
    });
    let from_proj: Vec<CrsCode<'static>> = rows
        .iter()
        .filter(|deprecation| deprecation.proj_source)
        .map(|deprecation| deprecation.replacement)
        .collect();
    if !from_proj.is_empty() {
        return from_proj;
    }
    rows.iter()
        .map(|deprecation| deprecation.replacement)
        .collect()
}

pub fn geoid_model_operation_codes(
    name: &str,
) -> impl Iterator<Item = OperationCode<'static>> + use<> {
    equal_range(&registry().geoid_models, name, |geoid_model| {
        geoid_model.name
    })
    .iter()
    .map(|geoid_model| geoid_model.operation)
}

pub fn allowed_authorities(source_authority: &str, target_authority: &str) -> Vec<&'static str> {
    // factory.cpp DatabaseContext::getAllowedAuthorities tries the pair, then the source to any, then any to the target, then any to any
    let preferences = &registry().authority_preferences;
    let row_of = |source: &str, target: &str| {
        preferences
            .iter()
            .find(|row| row.source_authority == source && row.target_authority == target)
    };
    row_of(source_authority, target_authority)
        .or_else(|| row_of(source_authority, "any"))
        .or_else(|| row_of("any", target_authority))
        .or_else(|| row_of("any", "any"))
        .map(|row| row.allowed_authorities.split(',').collect())
        .unwrap_or_default()
}

pub fn coordinate_operation(code: OperationCode<'_>) -> Option<&'static OperationRecord<'static>> {
    find_operation(&registry().operations, code)
}

pub fn coordinate_operations() -> &'static [OperationRecord<'static>] {
    &registry().operations
}

pub fn non_geodetic_operation(
    code: OperationCode<'_>,
) -> Option<&'static OperationRecord<'static>> {
    find_operation(&registry().non_geodetic_operations, code)
}

pub fn deprecated_operation(code: OperationCode<'_>) -> Option<&'static OperationRecord<'static>> {
    find_operation(&registry().deprecated_operations, code)
}

fn find_operation<'r>(
    operations: &'r [OperationRecord<'static>],
    code: OperationCode<'_>,
) -> Option<&'r OperationRecord<'static>> {
    let index = operations
        .binary_search_by(|operation| operation.code.cmp(&code))
        .ok()?;
    Some(&operations[index])
}

pub fn operation_in_either_section(
    code: OperationCode<'_>,
) -> Option<&'static OperationRecord<'static>> {
    // proj.db's coordinate_operation_view holds the operations kept here in two sections
    coordinate_operation(code).or_else(|| non_geodetic_operation(code))
}

pub fn grid_alternative(original_name: &str) -> Option<&'static GridAlternativeRecord<'static>> {
    let alternatives = &registry().grid_alternatives;
    let index = alternatives
        .binary_search_by(|alternative| alternative.original_name.cmp(original_name))
        .ok()?;
    Some(&alternatives[index])
}

pub fn grid_alternative_for_file(
    file_name: &str,
) -> Option<&'static GridAlternativeRecord<'static>> {
    // proj's factory writes proj's file name in place of epsg's
    grid_alternative(file_name).or_else(|| {
        registry().grid_alternatives.iter().find(|alternative| {
            alternative.proj_grid_name == Some(file_name)
                || alternative.old_proj_grid_name == Some(file_name)
        })
    })
}

pub fn supersessions(superseded_code: u32) -> &'static [SupersessionRecord] {
    equal_range(&registry().supersessions, superseded_code, |supersession| {
        supersession.superseded_code
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectedOperation {
    pub operation: &'static OperationRecord<'static>,
    // true when the request runs from the operation's target crs to its source crs
    pub inverse: bool,
}

pub fn operations_between(
    source_crs_code: CrsCode<'_>,
    target_crs_code: CrsCode<'_>,
) -> Vec<DirectedOperation> {
    let registry = registry();
    equal_range(
        &registry.operation_endpoints,
        (source_crs_code, target_crs_code),
        |endpoint| (endpoint.crs_code, endpoint.other_crs_code),
    )
    .iter()
    .map(|endpoint| registry.directed(endpoint))
    .collect()
}

pub fn operations_from(crs_code: CrsCode<'_>) -> Vec<DirectedOperation> {
    let registry = registry();
    equal_range(&registry.operation_endpoints, crs_code, |endpoint| {
        endpoint.crs_code
    })
    .iter()
    .map(|endpoint| registry.directed(endpoint))
    .collect()
}

pub fn non_geodetic_operations_between(
    source_crs_code: CrsCode<'_>,
    target_crs_code: CrsCode<'_>,
) -> Vec<DirectedOperation> {
    let registry = registry();
    equal_range(
        &registry.non_geodetic_operation_endpoints,
        (source_crs_code, target_crs_code),
        |endpoint| (endpoint.crs_code, endpoint.other_crs_code),
    )
    .iter()
    .map(|endpoint| registry.directed_non_geodetic(endpoint))
    .collect()
}

pub fn non_geodetic_operations_from(crs_code: CrsCode<'_>) -> Vec<DirectedOperation> {
    let registry = registry();
    equal_range(
        &registry.non_geodetic_operation_endpoints,
        crs_code,
        |endpoint| endpoint.crs_code,
    )
    .iter()
    .map(|endpoint| registry.directed_non_geodetic(endpoint))
    .collect()
}

pub fn non_geodetic_operations() -> &'static [OperationRecord<'static>] {
    &registry().non_geodetic_operations
}

pub fn vertical_crs_with_datum(datum_code: u32) -> Vec<u32> {
    registry()
        .crs_definitions
        .iter()
        .filter(|definition| {
            matches!(
                definition.kind,
                CrsDefinitionKind::Vertical { datum_code: code, .. } if code == datum_code
            )
        })
        .map(|definition| definition.code)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectNameTable {
    VerticalCrs,
    VerticalDatum,
    CompoundCrs,
    Geographic2dCrs,
    Geographic3dCrs,
    GeocentricCrs,
    // proj.db's geodetic CRSs of type "other", which IAU_2015 gives to its spherical planetocentric CRSs
    OtherGeodeticCrs,
    ProjectedCrs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectNameRecord {
    pub table: ObjectNameTable,
    pub auth_name: &'static str,
    pub code: &'static str,
    pub name: &'static str,
    pub deprecated: bool,
    pub is_alias: bool,
}

fn malformed_name_line(line: &str) -> ! {
    panic!("crs_and_vertical_datum_names.tsv has a malformed line: {line}")
}

pub fn crs_and_vertical_datum_names() -> &'static [ObjectNameRecord] {
    static PARSED: OnceLock<Vec<ObjectNameRecord>> = OnceLock::new();
    PARSED.get_or_init(|| {
        CRS_AND_VERTICAL_DATUM_NAMES_TSV
            .lines()
            .map(|line| {
                let fields: Vec<&'static str> = line.split('\t').collect();
                let [table, auth_name, code, name, deprecated, is_alias] = fields.as_slice() else {
                    malformed_name_line(line)
                };
                ObjectNameRecord {
                    table: match *table {
                        "vertical_crs" => ObjectNameTable::VerticalCrs,
                        "vertical_datum" => ObjectNameTable::VerticalDatum,
                        "compound_crs" => ObjectNameTable::CompoundCrs,
                        "geographic_2D_crs" => ObjectNameTable::Geographic2dCrs,
                        "geographic_3D_crs" => ObjectNameTable::Geographic3dCrs,
                        "geocentric_crs" => ObjectNameTable::GeocentricCrs,
                        "other_geodetic_crs" => ObjectNameTable::OtherGeodeticCrs,
                        "projected_crs" => ObjectNameTable::ProjectedCrs,
                        _ => malformed_name_line(line),
                    },
                    auth_name,
                    code,
                    name,
                    deprecated: *deprecated == "1",
                    is_alias: *is_alias == "1",
                }
            })
            .collect()
    })
}

pub fn geodetic_crs_with_datum(datum_code: u32) -> Vec<u32> {
    registry()
        .crs_definitions
        .iter()
        .filter(|definition| {
            matches!(
                definition.kind,
                CrsDefinitionKind::Geodetic { datum_code: code, .. } if code == datum_code
            )
        })
        .map(|definition| definition.code)
        .collect()
}

pub fn nkg_geodetic_crs_with_datum(datum_code: &str) -> Vec<&'static str> {
    registry()
        .nkg_geodetic_crs
        .iter()
        .filter(|definition| definition.datum.code == datum_code)
        .map(|definition| definition.code)
        .collect()
}

fn find_by_code<T, K: Ord>(records: &[T], code: K, code_of: impl Fn(&T) -> K) -> Option<&T> {
    let index = records.binary_search_by_key(&code, code_of).ok()?;
    Some(&records[index])
}

fn equal_range<T, K: Ord>(records: &[T], key: K, key_of: impl Fn(&T) -> K) -> &[T] {
    let start = records.partition_point(|record| key_of(record) < key);
    let end = records.partition_point(|record| key_of(record) <= key);
    &records[start..end]
}

fn optional_code(code: u32) -> Option<u32> {
    (code != NO_CODE).then_some(code)
}

fn registry() -> &'static Registry {
    static PARSED: OnceLock<Registry> = OnceLock::new();
    PARSED.get_or_init(|| {
        parse(REGISTRY_BYTES)
            .unwrap_or_else(|error| panic!("embedded EPSG registry is corrupt: {error}"))
    })
}

struct CrsRecord {
    code: u32,
    kind: CrsKind,
    flags: u8,
    datum_code: u32,
    extent_code: u32,
    name: &'static str,
}

struct OperationEndpoint {
    crs_code: CrsCode<'static>,
    other_crs_code: CrsCode<'static>,
    operation_index: usize,
    inverse: bool,
}

struct Registry {
    crs: Vec<CrsRecord>,
    extents: Vec<Extent>,
    nkg_extents: Vec<Extent>,
    datum_aliases: Vec<DatumAlias>,
    units: Vec<UnitRecord<'static>>,
    ellipsoids: Vec<EllipsoidRecord<'static>>,
    prime_meridians: Vec<PrimeMeridianRecord<'static>>,
    datums: Vec<DatumRecord<'static>>,
    vertical_datums: Vec<VerticalDatumRecord<'static>>,
    engineering_datums: Vec<EngineeringDatumRecord<'static>>,
    coordinate_systems: Vec<CoordinateSystemRecord<'static>>,
    crs_definitions: Vec<CrsDefinitionRecord<'static>>,
    proj_compound_crs: Vec<ProjCompoundCrsRecord<'static>>,
    nkg_geodetic_crs: Vec<NkgGeodeticCrsRecord<'static>>,
    conversions: Vec<ConversionRecord<'static>>,
    operations: Vec<OperationRecord<'static>>,
    non_geodetic_operations: Vec<OperationRecord<'static>>,
    deprecated_operations: Vec<OperationRecord<'static>>,
    grid_alternatives: Vec<GridAlternativeRecord<'static>>,
    supersessions: Vec<SupersessionRecord>,
    operation_endpoints: Vec<OperationEndpoint>,
    non_geodetic_operation_endpoints: Vec<OperationEndpoint>,
    authority_units: Vec<AuthorityUnitRecord<'static>>,
    authority_ellipsoids: Vec<AuthorityEllipsoidRecord<'static>>,
    authority_prime_meridians: Vec<AuthorityPrimeMeridianRecord<'static>>,
    authority_geodetic_datums: Vec<AuthorityGeodeticDatumRecord<'static>>,
    authority_vertical_datums: Vec<AuthorityVerticalDatumRecord<'static>>,
    authority_coordinate_systems: Vec<AuthorityCoordinateSystemRecord<'static>>,
    authority_conversions: Vec<AuthorityConversionRecord<'static>>,
    authority_crs: Vec<AuthorityCrsRecord<'static>>,
    authority_extents: Vec<Extent>,
    authority_preferences: Vec<AuthorityPreferenceRecord<'static>>,
    celestial_bodies: Vec<CelestialBodyRecord<'static>>,
    crs_deprecations: Vec<CrsDeprecationRecord<'static>>,
    geoid_models: Vec<GeoidModelRecord<'static>>,
}

impl Registry {
    fn find_crs(&self, code: u32) -> Option<&CrsRecord> {
        let index = self
            .crs
            .binary_search_by_key(&code, |record| record.code)
            .ok()?;
        Some(&self.crs[index])
    }

    fn find_extent(&self, code: ExtentCode<'_>) -> Option<&Extent> {
        let extents = match code {
            ExtentCode::Epsg(_) => &self.extents,
            ExtentCode::Nkg(_) => &self.nkg_extents,
            ExtentCode::Authority(_) => &self.authority_extents,
        };
        let index = extents
            .binary_search_by(|extent| extent.code.cmp(&code))
            .ok()?;
        Some(&extents[index])
    }

    fn directed(&'static self, endpoint: &OperationEndpoint) -> DirectedOperation {
        DirectedOperation {
            operation: &self.operations[endpoint.operation_index],
            inverse: endpoint.inverse,
        }
    }

    fn directed_non_geodetic(&'static self, endpoint: &OperationEndpoint) -> DirectedOperation {
        DirectedOperation {
            operation: &self.non_geodetic_operations[endpoint.operation_index],
            inverse: endpoint.inverse,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
enum RegistryError {
    #[error("registry is {0} bytes, too short to hold a header")]
    TooShort(usize),

    #[error("registry does not start with the format magic")]
    BadMagic,

    #[error("registry format version is {found}, expected {VERSION}")]
    UnsupportedVersion { found: u16 },

    #[error("registry section table is truncated")]
    MalformedSectionTable,

    #[error("registry has no section {tag}")]
    MissingSection { tag: u32 },

    #[error("registry section {tag} is truncated or misencoded")]
    MalformedSection { tag: u32 },

    #[error("registry section {tag} is not sorted by code")]
    UnsortedSection { tag: u32 },
}

/// Parse a registry blob.
///
/// Takes `&'static [u8]` so records can borrow their names straight out of the
/// blob. The only caller outside tests is the embedded-blob initializer.
fn parse(bytes: &'static [u8]) -> Result<Registry, RegistryError> {
    let magic = read::bytes(bytes, 0, MAGIC.len()).ok_or(RegistryError::TooShort(bytes.len()))?;
    if magic != MAGIC.as_slice() {
        return Err(RegistryError::BadMagic);
    }
    let version = read::u16(bytes, MAGIC.len()).ok_or(RegistryError::TooShort(bytes.len()))?;
    if version != VERSION {
        return Err(RegistryError::UnsupportedVersion { found: version });
    }
    let section_count =
        usize::from(read::u16(bytes, MAGIC.len() + 2).ok_or(RegistryError::TooShort(bytes.len()))?);
    let table = read_section_table(bytes, section_count)?;

    let crs = parse_crs_records(find_section(&table, SECTION_CRS)?)?;
    let extents = parse_extents(find_section(&table, SECTION_EXTENT)?)?;
    let datum_aliases = parse_datum_aliases(find_section(&table, SECTION_DATUM_ALIAS)?)?;

    require_sorted(crs.iter().map(|record| record.code), SECTION_CRS)?;
    require_sorted(extents.iter().map(|extent| extent.code), SECTION_EXTENT)?;

    let string_section = find_section(&table, SECTION_STRING)?;
    let strings = StringTable::decode(string_section.payload, string_section.record_count).ok_or(
        RegistryError::MalformedSection {
            tag: SECTION_STRING,
        },
    )?;
    let units = decode_section(&table, SECTION_UNIT_OF_MEASURE, |reader| {
        UnitRecord::decode(reader, &strings)
    })?;
    let ellipsoids = decode_section(&table, SECTION_ELLIPSOID, |reader| {
        EllipsoidRecord::decode(reader, &strings)
    })?;
    let prime_meridians = decode_section(&table, SECTION_PRIME_MERIDIAN, |reader| {
        PrimeMeridianRecord::decode(reader, &strings)
    })?;
    let datums = decode_section(&table, SECTION_DATUM, |reader| {
        DatumRecord::decode(reader, &strings)
    })?;
    let vertical_datums = decode_section(&table, SECTION_VERTICAL_DATUM, |reader| {
        VerticalDatumRecord::decode(reader, &strings)
    })?;
    let engineering_datums = decode_section(&table, SECTION_ENGINEERING_DATUM, |reader| {
        EngineeringDatumRecord::decode(reader, &strings)
    })?;
    let coordinate_systems = decode_section(&table, SECTION_COORDINATE_SYSTEM, |reader| {
        CoordinateSystemRecord::decode(reader, &strings)
    })?;
    let crs_definitions = decode_section(&table, SECTION_CRS_DEFINITION, |reader| {
        CrsDefinitionRecord::decode(reader, &strings)
    })?;
    let conversions = decode_section(&table, SECTION_CONVERSION, |reader| {
        ConversionRecord::decode(reader, &strings)
    })?;
    let operations = decode_section(&table, SECTION_COORDINATE_OPERATION, |reader| {
        OperationRecord::decode(reader, &strings)
    })?;
    let non_geodetic_operations =
        decode_section(&table, SECTION_NON_GEODETIC_OPERATION, |reader| {
            OperationRecord::decode(reader, &strings)
        })?;
    let deprecated_operations = decode_section(&table, SECTION_DEPRECATED_OPERATION, |reader| {
        OperationRecord::decode(reader, &strings)
    })?;
    let grid_alternatives = decode_section(&table, SECTION_GRID_RESOURCE, |reader| {
        GridAlternativeRecord::decode(reader, &strings)
    })?;
    let supersessions = decode_section(&table, SECTION_SUPERSESSION, SupersessionRecord::decode)?;
    let proj_compound_crs = decode_section(&table, SECTION_PROJ_COMPOUND_CRS, |reader| {
        ProjCompoundCrsRecord::decode(reader, &strings)
    })?;
    let nkg_extents = decode_section(&table, SECTION_NKG_EXTENT, |reader| {
        NkgExtentRecord::decode(reader, &strings)
    })?;
    let nkg_geodetic_crs = decode_section(&table, SECTION_NKG_GEODETIC_CRS, |reader| {
        NkgGeodeticCrsRecord::decode(reader, &strings)
    })?;
    require_sorted(
        nkg_extents.iter().map(|extent| extent.code),
        SECTION_NKG_EXTENT,
    )?;
    require_sorted(
        nkg_geodetic_crs.iter().map(|definition| definition.code),
        SECTION_NKG_GEODETIC_CRS,
    )?;
    let nkg_extents = nkg_extents
        .into_iter()
        .map(|extent| Extent {
            code: ExtentCode::Nkg(extent.code),
            description: extent.description,
            bounds: Some(ExtentBounds {
                west: extent.west,
                south: extent.south,
                east: extent.east,
                north: extent.north,
            }),
        })
        .collect();

    require_sorted(units.iter().map(|unit| unit.code), SECTION_UNIT_OF_MEASURE)?;
    require_sorted(
        ellipsoids.iter().map(|ellipsoid| ellipsoid.code),
        SECTION_ELLIPSOID,
    )?;
    require_sorted(
        prime_meridians.iter().map(|meridian| meridian.code),
        SECTION_PRIME_MERIDIAN,
    )?;
    require_sorted(datums.iter().map(|datum| datum.code), SECTION_DATUM)?;
    require_sorted(
        vertical_datums.iter().map(|datum| datum.code),
        SECTION_VERTICAL_DATUM,
    )?;
    require_sorted(
        engineering_datums.iter().map(|datum| datum.code),
        SECTION_ENGINEERING_DATUM,
    )?;
    require_sorted(
        coordinate_systems.iter().map(|system| system.code),
        SECTION_COORDINATE_SYSTEM,
    )?;
    require_sorted(
        crs_definitions.iter().map(|definition| definition.code),
        SECTION_CRS_DEFINITION,
    )?;
    require_sorted(
        conversions.iter().map(|conversion| conversion.code),
        SECTION_CONVERSION,
    )?;
    for (records, tag) in [
        (&operations, SECTION_COORDINATE_OPERATION),
        (&non_geodetic_operations, SECTION_NON_GEODETIC_OPERATION),
        (&deprecated_operations, SECTION_DEPRECATED_OPERATION),
    ] {
        if records.windows(2).any(|pair| pair[0].code >= pair[1].code) {
            return Err(RegistryError::UnsortedSection { tag });
        }
    }
    if proj_compound_crs
        .windows(2)
        .any(|pair| pair[0].code >= pair[1].code)
    {
        return Err(RegistryError::UnsortedSection {
            tag: SECTION_PROJ_COMPOUND_CRS,
        });
    }
    if grid_alternatives
        .windows(2)
        .any(|pair| pair[0].original_name >= pair[1].original_name)
    {
        return Err(RegistryError::UnsortedSection {
            tag: SECTION_GRID_RESOURCE,
        });
    }
    if supersessions.windows(2).any(|pair| {
        (pair[0].superseded_code, pair[0].replacement_code)
            > (pair[1].superseded_code, pair[1].replacement_code)
    }) {
        return Err(RegistryError::UnsortedSection {
            tag: SECTION_SUPERSESSION,
        });
    }
    let operation_endpoints = index_operation_endpoints(&operations);
    let non_geodetic_operation_endpoints = index_operation_endpoints(&non_geodetic_operations);

    let authority_units = decode_section(&table, SECTION_AUTHORITY_UNIT_OF_MEASURE, |reader| {
        AuthorityUnitRecord::decode(reader, &strings)
    })?;
    let authority_ellipsoids = decode_section(&table, SECTION_AUTHORITY_ELLIPSOID, |reader| {
        AuthorityEllipsoidRecord::decode(reader, &strings)
    })?;
    let authority_prime_meridians =
        decode_section(&table, SECTION_AUTHORITY_PRIME_MERIDIAN, |reader| {
            AuthorityPrimeMeridianRecord::decode(reader, &strings)
        })?;
    let authority_geodetic_datums =
        decode_section(&table, SECTION_AUTHORITY_GEODETIC_DATUM, |reader| {
            AuthorityGeodeticDatumRecord::decode(reader, &strings)
        })?;
    let authority_vertical_datums =
        decode_section(&table, SECTION_AUTHORITY_VERTICAL_DATUM, |reader| {
            AuthorityVerticalDatumRecord::decode(reader, &strings)
        })?;
    let authority_coordinate_systems =
        decode_section(&table, SECTION_AUTHORITY_COORDINATE_SYSTEM, |reader| {
            AuthorityCoordinateSystemRecord::decode(reader, &strings)
        })?;
    let authority_conversions = decode_section(&table, SECTION_AUTHORITY_CONVERSION, |reader| {
        AuthorityConversionRecord::decode(reader, &strings)
    })?;
    let authority_crs = decode_section(&table, SECTION_AUTHORITY_CRS, |reader| {
        AuthorityCrsRecord::decode(reader, &strings)
    })?;
    let authority_extents = decode_section(&table, SECTION_AUTHORITY_EXTENT, |reader| {
        AuthorityExtentRecord::decode(reader, &strings)
    })?;
    let authority_preferences = decode_section(&table, SECTION_AUTHORITY_PREFERENCE, |reader| {
        AuthorityPreferenceRecord::decode(reader, &strings)
    })?;
    let celestial_bodies = decode_section(&table, SECTION_CELESTIAL_BODY, |reader| {
        CelestialBodyRecord::decode(reader, &strings)
    })?;
    let crs_deprecations = decode_section(&table, SECTION_CRS_DEPRECATION, |reader| {
        CrsDeprecationRecord::decode(reader, &strings)
    })?;
    let geoid_models = decode_section(&table, SECTION_GEOID_MODEL, |reader| {
        GeoidModelRecord::decode(reader, &strings)
    })?;
    require_sorted(
        authority_units.iter().map(|unit| unit.code),
        SECTION_AUTHORITY_UNIT_OF_MEASURE,
    )?;
    require_sorted(
        authority_ellipsoids.iter().map(|ellipsoid| ellipsoid.code),
        SECTION_AUTHORITY_ELLIPSOID,
    )?;
    require_sorted(
        authority_prime_meridians
            .iter()
            .map(|meridian| meridian.code),
        SECTION_AUTHORITY_PRIME_MERIDIAN,
    )?;
    require_sorted(
        authority_geodetic_datums.iter().map(|datum| datum.code),
        SECTION_AUTHORITY_GEODETIC_DATUM,
    )?;
    require_sorted(
        authority_vertical_datums.iter().map(|datum| datum.code),
        SECTION_AUTHORITY_VERTICAL_DATUM,
    )?;
    require_sorted(
        authority_coordinate_systems
            .iter()
            .map(|system| system.code),
        SECTION_AUTHORITY_COORDINATE_SYSTEM,
    )?;
    require_sorted(
        authority_conversions
            .iter()
            .map(|conversion| conversion.code),
        SECTION_AUTHORITY_CONVERSION,
    )?;
    require_sorted(
        authority_crs.iter().map(|definition| definition.code),
        SECTION_AUTHORITY_CRS,
    )?;
    require_sorted(
        authority_extents.iter().map(|extent| extent.code),
        SECTION_AUTHORITY_EXTENT,
    )?;
    require_sorted(
        crs_deprecations
            .iter()
            .map(|deprecation| (deprecation.deprecated, deprecation.replacement)),
        SECTION_CRS_DEPRECATION,
    )?;
    require_sorted(
        geoid_models
            .iter()
            .map(|geoid_model| (geoid_model.name, geoid_model.operation)),
        SECTION_GEOID_MODEL,
    )?;
    let authority_extents = authority_extents
        .into_iter()
        .map(|extent| Extent {
            code: ExtentCode::Authority(extent.code),
            description: extent.description,
            bounds: Some(ExtentBounds {
                west: extent.west,
                south: extent.south,
                east: extent.east,
                north: extent.north,
            }),
        })
        .collect();

    Ok(Registry {
        crs,
        extents,
        nkg_extents,
        datum_aliases,
        units,
        ellipsoids,
        prime_meridians,
        datums,
        vertical_datums,
        engineering_datums,
        coordinate_systems,
        crs_definitions,
        proj_compound_crs,
        nkg_geodetic_crs,
        conversions,
        operations,
        non_geodetic_operations,
        deprecated_operations,
        grid_alternatives,
        supersessions,
        operation_endpoints,
        non_geodetic_operation_endpoints,
        authority_units,
        authority_ellipsoids,
        authority_prime_meridians,
        authority_geodetic_datums,
        authority_vertical_datums,
        authority_coordinate_systems,
        authority_conversions,
        authority_crs,
        authority_extents,
        authority_preferences,
        celestial_bodies,
        crs_deprecations,
        geoid_models,
    })
}

fn decode_section<T>(
    table: &[SectionEntry],
    tag: u32,
    decode: impl FnMut(&mut Reader<'static>) -> Option<T>,
) -> Result<Vec<T>, RegistryError> {
    let section = find_section(table, tag)?;
    decode_records(section.payload, section.record_count, decode)
        .ok_or(RegistryError::MalformedSection { tag })
}

fn index_operation_endpoints(operations: &[OperationRecord<'static>]) -> Vec<OperationEndpoint> {
    let mut endpoints: Vec<OperationEndpoint> = operations
        .iter()
        .enumerate()
        .flat_map(|(operation_index, operation)| {
            let source = operation.source_crs_code;
            let target = operation.target_crs_code;
            [
                OperationEndpoint {
                    crs_code: source,
                    other_crs_code: target,
                    operation_index,
                    inverse: false,
                },
                OperationEndpoint {
                    crs_code: target,
                    other_crs_code: source,
                    operation_index,
                    inverse: true,
                },
            ]
        })
        .collect();
    endpoints.sort_by_key(|endpoint| {
        (
            endpoint.crs_code,
            endpoint.other_crs_code,
            endpoint.operation_index,
            endpoint.inverse,
        )
    });
    endpoints
}

struct SectionEntry {
    tag: u32,
    record_count: usize,
    payload: &'static [u8],
}

fn read_section_table(
    bytes: &'static [u8],
    section_count: usize,
) -> Result<Vec<SectionEntry>, RegistryError> {
    let mut entries = Vec::with_capacity(section_count);
    for index in 0..section_count {
        let entry = HEADER_SIZE + index * SECTION_ENTRY_SIZE;
        let tag = read::u32(bytes, entry).ok_or(RegistryError::MalformedSectionTable)?;
        let record_count =
            read::u32(bytes, entry + 4).ok_or(RegistryError::MalformedSectionTable)?;
        let offset = read::u32(bytes, entry + 8).ok_or(RegistryError::MalformedSectionTable)?;
        let byte_len = read::u32(bytes, entry + 12).ok_or(RegistryError::MalformedSectionTable)?;
        let payload = read::bytes(bytes, offset as usize, byte_len as usize)
            .ok_or(RegistryError::MalformedSection { tag })?;
        entries.push(SectionEntry {
            tag,
            record_count: record_count as usize,
            payload,
        });
    }
    Ok(entries)
}

/// Sections the reader does not know are skipped, so the generator can add one
/// without breaking older readers.
fn find_section(table: &[SectionEntry], tag: u32) -> Result<&SectionEntry, RegistryError> {
    table
        .iter()
        .find(|entry| entry.tag == tag)
        .ok_or(RegistryError::MissingSection { tag })
}

fn parse_crs_records(section: &SectionEntry) -> Result<Vec<CrsRecord>, RegistryError> {
    let malformed = || RegistryError::MalformedSection { tag: section.tag };
    let payload = section.payload;
    let mut records = Vec::new();
    let mut offset = 0;
    for _ in 0..section.record_count {
        let code = read::u32(payload, offset).ok_or_else(malformed)?;
        let kind = read::u8(payload, offset + 4).ok_or_else(malformed)?;
        let flags = read::u8(payload, offset + 5).ok_or_else(malformed)?;
        let datum_code = read::u32(payload, offset + 6).ok_or_else(malformed)?;
        let extent_code = read::u32(payload, offset + 10).ok_or_else(malformed)?;
        let (name, name_len) =
            read::string_u16(payload, offset + CRS_RECORD_BASE_SIZE).ok_or_else(malformed)?;
        offset += CRS_RECORD_BASE_SIZE + name_len;
        records.push(CrsRecord {
            code,
            kind: decode_kind(kind).ok_or_else(malformed)?,
            flags,
            datum_code,
            extent_code,
            name,
        });
    }
    require_exhausted(offset, section)?;
    Ok(records)
}

fn parse_extents(section: &SectionEntry) -> Result<Vec<Extent>, RegistryError> {
    let malformed = || RegistryError::MalformedSection { tag: section.tag };
    let payload = section.payload;
    let mut extents = Vec::new();
    let mut offset = 0;
    for _ in 0..section.record_count {
        let code = read::u32(payload, offset).ok_or_else(malformed)?;
        let west = read::f64(payload, offset + 4).ok_or_else(malformed)?;
        let south = read::f64(payload, offset + 12).ok_or_else(malformed)?;
        let east = read::f64(payload, offset + 20).ok_or_else(malformed)?;
        let north = read::f64(payload, offset + 28).ok_or_else(malformed)?;
        let (description, description_len) =
            read::string_u16(payload, offset + EXTENT_RECORD_BASE_SIZE).ok_or_else(malformed)?;
        offset += EXTENT_RECORD_BASE_SIZE + description_len;
        let bounds = match [west, south, east, north].map(f64::is_nan) {
            [false, false, false, false] => Some(ExtentBounds {
                west,
                south,
                east,
                north,
            }),
            [true, true, true, true] => None,
            _ => return Err(malformed()),
        };
        extents.push(Extent {
            code: ExtentCode::Epsg(code),
            description,
            bounds,
        });
    }
    require_exhausted(offset, section)?;
    Ok(extents)
}

fn parse_datum_aliases(section: &SectionEntry) -> Result<Vec<DatumAlias>, RegistryError> {
    let malformed = || RegistryError::MalformedSection { tag: section.tag };
    let payload = section.payload;
    let mut aliases = Vec::new();
    let mut offset = 0;
    for _ in 0..section.record_count {
        let datum_code = read::u32(payload, offset).ok_or_else(malformed)?;
        let (name, name_len) = read::string_u16(payload, offset + DATUM_ALIAS_RECORD_BASE_SIZE)
            .ok_or_else(malformed)?;
        offset += DATUM_ALIAS_RECORD_BASE_SIZE + name_len;
        aliases.push(DatumAlias { datum_code, name });
    }
    require_exhausted(offset, section)?;
    if aliases
        .windows(2)
        .any(|pair| pair[0].datum_code > pair[1].datum_code)
    {
        return Err(RegistryError::UnsortedSection { tag: section.tag });
    }
    Ok(aliases)
}

fn decode_kind(kind: u8) -> Option<CrsKind> {
    match kind {
        CRS_KIND_GEOGRAPHIC => Some(CrsKind::Geographic),
        CRS_KIND_PROJECTED => Some(CrsKind::Projected),
        CRS_KIND_OTHER => Some(CrsKind::Other),
        _ => None,
    }
}

/// Records must fill the section exactly, so a record count that disagrees
/// with the payload cannot slip through.
fn require_exhausted(offset: usize, section: &SectionEntry) -> Result<(), RegistryError> {
    if offset == section.payload.len() {
        return Ok(());
    }
    Err(RegistryError::MalformedSection { tag: section.tag })
}

/// Lookups binary search, so a section out of order would answer wrongly
/// rather than fail.
fn require_sorted<T: Ord>(codes: impl Iterator<Item = T>, tag: u32) -> Result<(), RegistryError> {
    let mut previous = None;
    for code in codes {
        if previous.as_ref().is_some_and(|earlier| *earlier >= code) {
            return Err(RegistryError::UnsortedSection { tag });
        }
        previous = Some(code);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WGS84_DATUM_ENSEMBLE: u32 = 6326;
    const UTM_ZONE_18N: u32 = 32618;
    const DEPRECATED_SCOPQ_ZONE_2: u32 = 2008;

    fn provenance_field(key: &str) -> &'static str {
        let needle = format!("\"{key}\":");
        let start = PROVENANCE_JSON
            .find(&needle)
            .unwrap_or_else(|| panic!("provenance has no {key}"))
            + needle.len();
        let rest = PROVENANCE_JSON[start..].trim_start();
        let end = rest.find([',', '\n', '}']).expect("provenance field ends");
        rest[..end].trim().trim_matches('"')
    }

    fn provenance_count(key: &str) -> usize {
        provenance_field(key).parse().expect("count is a number")
    }

    #[test]
    fn provenance_pins_the_committed_blob() {
        assert_eq!(
            provenance_field("sha256"),
            projicio_epsg_format::checksum::sha256_hex(REGISTRY_BYTES)
        );
        assert_eq!(provenance_count("byte_len"), REGISTRY_BYTES.len());
        assert_eq!(provenance_field("magic"), "EPSGMETA");
        assert_eq!(provenance_field("epsg_version"), "v13.108");
        assert_eq!(provenance_field("proj_version"), "9.9.1");
    }

    #[test]
    fn section_counts_match_the_provenance() {
        let registry = registry();

        assert!(!registry.crs.is_empty());
        assert!(!registry.extents.is_empty());
        assert!(!registry.datum_aliases.is_empty());
        assert_eq!(registry.crs.len(), provenance_count("crs"));
        assert_eq!(registry.extents.len(), provenance_count("extents"));
        assert_eq!(
            registry.datum_aliases.len(),
            provenance_count("datum_aliases")
        );
        assert_eq!(registry.units.len(), provenance_count("units_of_measure"));
        assert_eq!(registry.ellipsoids.len(), provenance_count("ellipsoids"));
        assert_eq!(
            registry.prime_meridians.len(),
            provenance_count("prime_meridians")
        );
        assert_eq!(registry.datums.len(), provenance_count("datums"));
        assert_eq!(
            registry.vertical_datums.len(),
            provenance_count("vertical_datums")
        );
        assert_eq!(
            registry.engineering_datums.len(),
            provenance_count("engineering_datums")
        );
        assert_eq!(
            registry.coordinate_systems.len(),
            provenance_count("coordinate_systems")
        );
        assert_eq!(
            registry.crs_definitions.len(),
            provenance_count("crs_definitions")
        );
        assert_eq!(registry.conversions.len(), provenance_count("conversions"));
        assert_eq!(
            registry.operations.len(),
            provenance_count("coordinate_operations")
        );
        assert_eq!(
            registry.non_geodetic_operations.len(),
            provenance_count("non_geodetic_operations")
        );
        assert_eq!(
            registry.deprecated_operations.len(),
            provenance_count("deprecated_operations")
        );
        assert_eq!(
            registry.grid_alternatives.len(),
            provenance_count("grid_alternatives")
        );
        assert_eq!(
            registry.supersessions.len(),
            provenance_count("supersessions")
        );
        assert_eq!(registry.nkg_extents.len(), provenance_count("nkg_extents"));
        assert_eq!(
            registry.nkg_geodetic_crs.len(),
            provenance_count("nkg_geodetic_crs")
        );
        assert_eq!(
            registry.authority_units.len(),
            provenance_count("authority_units_of_measure")
        );
        assert_eq!(
            registry.authority_ellipsoids.len(),
            provenance_count("authority_ellipsoids")
        );
        assert_eq!(
            registry.authority_prime_meridians.len(),
            provenance_count("authority_prime_meridians")
        );
        assert_eq!(
            registry.authority_geodetic_datums.len(),
            provenance_count("authority_geodetic_datums")
        );
        assert_eq!(
            registry.authority_vertical_datums.len(),
            provenance_count("authority_vertical_datums")
        );
        assert_eq!(
            registry.authority_coordinate_systems.len(),
            provenance_count("authority_coordinate_systems")
        );
        assert_eq!(
            registry.authority_conversions.len(),
            provenance_count("authority_conversions")
        );
        assert_eq!(
            registry.authority_crs.len(),
            provenance_count("authority_crs")
        );
        assert_eq!(
            registry.authority_extents.len(),
            provenance_count("authority_extents")
        );
        assert_eq!(
            registry.authority_preferences.len(),
            provenance_count("authority_preferences")
        );
        assert_eq!(
            registry.celestial_bodies.len(),
            provenance_count("celestial_bodies")
        );
        assert_eq!(
            registry.crs_deprecations.len(),
            provenance_count("crs_deprecations")
        );
        assert_eq!(
            registry.geoid_models.len(),
            provenance_count("geoid_models")
        );
    }

    #[test]
    fn authority_crs_reference_their_objects_by_authority_and_code() {
        // sqlite3 proj.db "SELECT * FROM projected_crs WHERE auth_name = 'IGNF' AND code = 'LAMB93'" and the geodetic CRS and extent it names
        let ignf = |code| AuthorityCode {
            authority: Authority::Ignf,
            code,
        };
        let lambert_93 = authority_crs(ignf("LAMB93")).unwrap();
        assert_eq!(lambert_93.name, "RGF93 Lambert 93");
        assert_eq!(
            lambert_93.kind,
            AuthorityCrsKind::Projected {
                base_crs_code: CrsCode::Authority(ignf("RGF93G")),
                conversion_code: ObjectCode::Authority(ignf("PRC014052")),
                coordinate_system_code: ObjectCode::Epsg(4499),
            }
        );
        assert_eq!(
            lambert_93.usages,
            [Usage {
                extent_code: ExtentCode::Authority(ignf("4")),
                scope: "NATIONALE A CARACTERE LEGAL"
            }]
        );
        assert_eq!(
            extent(ExtentCode::Authority(ignf("4")))
                .unwrap()
                .description,
            "FRANCE METROPOLITAINE (CORSE COMPRISE)"
        );
        assert!(authority_conversion(ObjectCode::Authority(ignf("PRC014052"))).is_some());
        assert!(matches!(
            authority_crs(ignf("RGF93G")).unwrap().kind,
            AuthorityCrsKind::Geodetic {
                geodetic_type: GeodeticCrsType::Geographic2D,
                ..
            }
        ));
    }

    #[test]
    fn spherical_iau_crs_and_the_projected_crs_on_them_are_held() {
        let iau = |code| AuthorityCode {
            authority: Authority::Iau2015,
            code,
        };
        let ocentric = ObjectCode::Proj("OCENTRIC_LAT_LON");
        // sqlite3 proj.db "SELECT type, coordinate_system_auth_name, coordinate_system_code FROM geodetic_crs WHERE auth_name = 'IAU_2015' AND code = '49902'" is other|PROJ|OCENTRIC_LAT_LON
        assert!(matches!(
            authority_crs(iau("49902")).unwrap().kind,
            AuthorityCrsKind::Geodetic {
                geodetic_type: GeodeticCrsType::Other,
                coordinate_system_code,
                ..
            } if coordinate_system_code == ocentric
        ));
        // sqlite3 proj.db "SELECT type FROM coordinate_system WHERE auth_name = 'PROJ' AND code = 'OCENTRIC_LAT_LON'" is spherical
        assert_eq!(
            authority_coordinate_system(ocentric).unwrap().kind,
            CoordinateSystemKind::Spherical
        );
        // sqlite3 proj.db "SELECT geodetic_crs_auth_name, geodetic_crs_code FROM projected_crs WHERE auth_name = 'IAU_2015' AND code = '49912'" is IAU_2015|49902
        assert!(matches!(
            authority_crs(iau("49912")).unwrap().kind,
            AuthorityCrsKind::Projected {
                base_crs_code: CrsCode::Authority(base),
                ..
            } if base == iau("49902")
        ));
    }

    #[test]
    fn allowed_authorities_fall_back_from_the_pair_to_any_as_proj_does() {
        // sqlite3 proj.db "SELECT * FROM authority_to_authority_preference"
        assert_eq!(allowed_authorities("EPSG", "EPSG"), ["PROJ", "EPSG", "NKG"]);
        assert_eq!(
            allowed_authorities("IGNF", "EPSG"),
            ["PROJ", "IGNF", "EPSG"]
        );
        assert_eq!(allowed_authorities("OGC", "EPSG"), ["PROJ", "EPSG", "any"]);
        assert!(allowed_authorities("EPSG", "IGNF").is_empty());
    }

    #[test]
    fn wgs84_is_geographic_and_current() {
        let wgs84 = metadata(4326).unwrap();

        assert_eq!(wgs84.name, "WGS 84");
        assert_eq!(wgs84.kind, CrsKind::Geographic);
        assert!(!wgs84.deprecated);
        assert_eq!(wgs84.datum_code, Some(WGS84_DATUM_ENSEMBLE));
    }

    #[test]
    fn utm_zone_18n_is_projected() {
        let zone = metadata(UTM_ZONE_18N).unwrap();

        assert_eq!(zone.name, "WGS 84 / UTM zone 18N");
        assert_eq!(zone.kind, CrsKind::Projected);
        assert_eq!(zone.extent.unwrap().bounds.unwrap().west, -78.0);
    }

    #[test]
    fn deprecated_code_is_flagged() {
        let retired = metadata(DEPRECATED_SCOPQ_ZONE_2).unwrap();

        assert!(retired.deprecated);
        assert!(!metadata(4326).unwrap().deprecated);
        assert!(!is_current_crs(DEPRECATED_SCOPQ_ZONE_2));
        assert!(is_current_crs(4326));
        assert!(!is_current_crs(999_999));
    }

    #[test]
    fn deprecated_crs_keeps_the_deprecated_objects_it_references() {
        // proj.db: EPSG:3785 on EPSG:4055, whose datum 6055, ellipsoid 7059 and conversion 19847 are deprecated
        assert_eq!(
            crs_definition(4055).unwrap().kind,
            CrsDefinitionKind::Geodetic {
                geodetic_type: GeodeticCrsType::Geographic2D,
                datum_code: 6055,
                coordinate_system_code: 6422,
            }
        );
        let datum = geodetic_datum(6055).unwrap();
        assert_eq!(datum.name, "Popular Visualisation Datum");
        assert_eq!(
            ellipsoid(datum.ellipsoid_code).unwrap().name,
            "Popular Visualisation Sphere"
        );
        assert_eq!(
            crs_definition(3785).unwrap().kind,
            CrsDefinitionKind::Projected {
                base_crs_code: 4055,
                conversion_code: 19847,
                coordinate_system_code: 4499,
            }
        );
        assert_eq!(conversion(19847).unwrap().method.code, 9841);
        assert!(!is_current_crs(3785));
    }

    #[test]
    fn unknown_code_has_no_metadata() {
        assert!(metadata(999_999).is_none());
        assert!(applies_at(999_999, 0.0, 0.0).is_none());
    }

    #[test]
    fn utm_zone_18n_applies_over_new_york_only() {
        assert_eq!(applies_at(UTM_ZONE_18N, -74.0, 40.7), Some(true));
        assert_eq!(applies_at(UTM_ZONE_18N, 2.35, 48.85), Some(false));
    }

    #[test]
    fn extent_wrapping_the_antimeridian_covers_both_sides() {
        let wrapping = ExtentBounds {
            west: 170.0,
            south: -10.0,
            east: -170.0,
            north: 10.0,
        };

        assert!(wrapping.contains(179.0, 0.0));
        assert!(wrapping.contains(-179.0, 0.0));
        assert!(!wrapping.contains(0.0, 0.0));
        assert!(!wrapping.contains(179.0, 20.0));
    }

    #[test]
    fn extent_carries_the_description_proj_reads() {
        // sqlite3 proj.db "SELECT description FROM extent WHERE code = '2588'"
        let bali_sea = extent(ExtentCode::Epsg(2588)).expect("EPSG:1814 refers to extent 2588");
        assert_eq!(
            bali_sea.description,
            "Indonesia - offshore Madura Strait and western Bali Sea."
        );
    }

    #[test]
    fn datum_aliases_cover_every_recorded_name() {
        let names: Vec<&str> = datum_aliases(WGS84_DATUM_ENSEMBLE)
            .iter()
            .map(|alias| alias.name)
            .collect();

        assert!(names.contains(&"World Geodetic System 1984 ensemble"));
        assert!(names.contains(&"D_WGS_1984"));
        assert!(datum_aliases(999_999).is_empty());
    }

    fn parse_error(bytes: &'static [u8]) -> RegistryError {
        match parse(bytes) {
            Ok(_) => panic!("expected the blob to be rejected"),
            Err(error) => error,
        }
    }

    #[test]
    fn truncated_blob_is_rejected() {
        assert_eq!(
            parse_error(&REGISTRY_BYTES[..4]),
            RegistryError::TooShort(4)
        );
        assert_eq!(
            parse_error(&REGISTRY_BYTES[..HEADER_SIZE + 8]),
            RegistryError::MalformedSectionTable
        );
        assert_eq!(read::u32(REGISTRY_BYTES, HEADER_SIZE), Some(SECTION_CRS));
        let crs_payload_offset = read::u32(REGISTRY_BYTES, HEADER_SIZE + 8).unwrap() as usize;
        assert_eq!(
            parse_error(&REGISTRY_BYTES[..crs_payload_offset + 1]),
            RegistryError::MalformedSection { tag: SECTION_CRS }
        );
    }

    #[test]
    fn foreign_blob_is_rejected() {
        static NOT_A_REGISTRY: &[u8] = b"this is not an epsg registry blob at all";
        assert_eq!(parse_error(NOT_A_REGISTRY), RegistryError::BadMagic);
    }

    fn helmert(code: u32) -> &'static HelmertParameters<'static> {
        match &coordinate_operation(OperationCode::Epsg(code))
            .unwrap()
            .kind
        {
            OperationKind::HelmertTransformation(parameters) => parameters.as_ref(),
            other => panic!("EPSG:{code} is not a Helmert transformation: {other:?}"),
        }
    }

    fn metres(values: [f64; 3]) -> MeasuredVector {
        MeasuredVector {
            values,
            unit_code: 9001,
        }
    }

    #[test]
    fn nad83_is_geographic_2d_on_grs_1980() {
        let nad83 = crs_definition(4269).unwrap();
        assert_eq!(
            nad83.kind,
            CrsDefinitionKind::Geodetic {
                geodetic_type: GeodeticCrsType::Geographic2D,
                datum_code: 6269,
                coordinate_system_code: 6422,
            }
        );
        assert_eq!(
            nad83.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(1350),
                scope: "Geodesy."
            }]
        );
        assert!(
            nad83
                .remarks
                .unwrap()
                .starts_with("Longitude is POSITIVE EAST.")
        );

        let datum = geodetic_datum(6269).unwrap();
        assert_eq!(datum.name, "North American Datum 1983");
        assert_eq!(datum.ellipsoid_code, 7019);
        assert_eq!(datum.prime_meridian_code, 8901);
        assert_eq!(datum.frame_reference_epoch, None);
        assert_eq!(datum.ensemble, None);

        let grs_1980 = ellipsoid(7019).unwrap();
        assert_eq!(grs_1980.name, "GRS 1980");
        assert_eq!(grs_1980.semi_major_axis, 6_378_137.0);
        assert_eq!(grs_1980.unit_code, 9001);
        assert_eq!(
            grs_1980.shape,
            EllipsoidShape::InverseFlattening(298.257_222_101)
        );

        let greenwich = prime_meridian(8901).unwrap();
        assert_eq!(greenwich.name, "Greenwich");
        assert_eq!(greenwich.longitude, 0.0);
        assert_eq!(greenwich.unit_code, 9102);
    }

    #[test]
    fn geographic_axes_are_latitude_then_longitude() {
        let axes = &coordinate_system(6422).unwrap().axes;

        assert_eq!(
            coordinate_system(6422).unwrap().kind,
            CoordinateSystemKind::Ellipsoidal
        );
        assert_eq!(
            axes,
            &[
                Axis {
                    name: "Geodetic latitude",
                    abbreviation: "Lat",
                    orientation: "north",
                    unit_code: 9122,
                },
                Axis {
                    name: "Geodetic longitude",
                    abbreviation: "Lon",
                    orientation: "east",
                    unit_code: 9122,
                },
            ]
        );
    }

    #[test]
    fn lambert_93_is_projected_with_easting_first() {
        let lambert_93 = crs_definition(2154).unwrap();
        assert_eq!(
            lambert_93.kind,
            CrsDefinitionKind::Projected {
                base_crs_code: 4171,
                conversion_code: 18085,
                coordinate_system_code: 4499,
            }
        );

        let system = coordinate_system(4499).unwrap();
        assert_eq!(system.kind, CoordinateSystemKind::Cartesian);
        assert_eq!(
            system.axes,
            [
                Axis {
                    name: "Easting",
                    abbreviation: "X",
                    orientation: "east",
                    unit_code: 9001,
                },
                Axis {
                    name: "Northing",
                    abbreviation: "Y",
                    orientation: "north",
                    unit_code: 9001,
                },
            ]
        );
        let lambert = conversion(18085).unwrap();
        assert_eq!(lambert.method.code, 9802);
        assert_eq!(lambert.parameters[0].unit_code, 9110);

        let sexagesimal = unit_of_measure(9110).unwrap();
        assert_eq!(sexagesimal.name, "sexagesimal DMS");
        assert_eq!(sexagesimal.kind, UnitKind::Angle);
        assert_eq!(sexagesimal.to_si_factor, None);
        assert_eq!(unit_of_measure(9001).unwrap().to_si_factor, Some(1.0));
    }

    #[test]
    fn utm_zone_32n_is_transverse_mercator_with_five_parameters() {
        let zone = crs_definition(32632).unwrap();
        assert_eq!(
            zone.kind,
            CrsDefinitionKind::Projected {
                base_crs_code: 4326,
                conversion_code: 16032,
                coordinate_system_code: 4400,
            }
        );
        assert_eq!(
            zone.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(2062),
                scope: "Navigation and medium accuracy spatial referencing."
            }]
        );
        assert_eq!(zone.remarks, None);

        let utm = conversion(16032).unwrap();
        assert_eq!(utm.name, "UTM zone 32N");
        assert_eq!(
            utm.method,
            OperationMethod {
                code: 9807,
                name: "Transverse Mercator",
            }
        );
        let parameter = |code, name, value, unit_code| ParameterValue {
            code,
            name,
            value,
            unit_code,
        };
        assert_eq!(
            utm.parameters,
            [
                parameter(8801, "Latitude of natural origin", 0.0, 9102),
                parameter(8802, "Longitude of natural origin", 9.0, 9102),
                parameter(8805, "Scale factor at natural origin", 0.9996, 9201),
                parameter(8806, "False easting", 500_000.0, 9001),
                parameter(8807, "False northing", 0.0, 9001),
            ]
        );
    }

    #[test]
    fn wgs84_ensemble_lists_its_realizations_in_order() {
        let ensemble = geodetic_datum(WGS84_DATUM_ENSEMBLE).unwrap();

        assert_eq!(ensemble.name, "World Geodetic System 1984 ensemble");
        assert_eq!(ensemble.ellipsoid_code, 7030);
        assert_eq!(
            ensemble.ensemble,
            Some(DatumEnsemble {
                accuracy: 2.0,
                member_codes: vec![1166, 1152, 1153, 1154, 1155, 1156, 1309, 1383],
            })
        );
        let g2139 = geodetic_datum(1309).unwrap();
        assert_eq!(g2139.frame_reference_epoch, Some(2016.0));
        assert_eq!(g2139.ensemble, None);
    }

    #[test]
    fn nad83_to_wgs84_1_is_a_zero_translation_good_to_4_m() {
        let operation = coordinate_operation(OperationCode::Epsg(1188)).unwrap();
        assert_eq!(operation.name, "NAD83 to WGS 84 (1)");
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(4269), CrsCode::Epsg(4326))
        );
        assert_eq!(operation.accuracy, Some(4.0));
        assert_eq!(
            operation.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(1325),
                scope: "Military survey."
            }]
        );

        assert_eq!(
            *helmert(1188),
            HelmertParameters {
                method: OperationMethod {
                    code: 9603,
                    name: "Geocentric translations (geog2D domain)",
                },
                translation: metres([0.0, 0.0, 0.0]),
                rotation: None,
                scale_difference: None,
                rate_translation: None,
                rate_rotation: None,
                rate_scale_difference: None,
                epoch: None,
                pivot: None,
            }
        );
    }

    #[test]
    fn etrs89_to_wgs84_1_is_a_zero_translation_good_to_1_m() {
        let operation = coordinate_operation(OperationCode::Epsg(1149)).unwrap();
        assert_eq!(operation.name, "ETRS89 to WGS 84 (1)");
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(4258), CrsCode::Epsg(4326))
        );
        assert_eq!(operation.accuracy, Some(1.0));
        assert_eq!(
            operation.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(4755),
                scope: "(null/copy) Approximation for medium and low accuracy applications assuming equality between plate-fixed static and earth-fixed dynamic CRSs, ignoring static/dynamic CRS differences."
            }]
        );
        assert_eq!(helmert(1149).method.code, 9603);
        assert_eq!(helmert(1149).translation, metres([0.0, 0.0, 0.0]));
        assert_eq!(helmert(1149).epoch, None);
    }

    #[test]
    fn itrf2014_to_etrf2014_carries_rates_and_epoch() {
        let operation = coordinate_operation(OperationCode::Epsg(8366)).unwrap();
        assert_eq!(operation.name, "ITRF2014 to ETRF2014 (1)");
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(7789), CrsCode::Epsg(8401))
        );
        assert_eq!(
            operation.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(1298),
                scope: "Geodesy. Defines ETRF2014."
            }]
        );

        let zero = |unit_code| MeasuredVector {
            values: [0.0, 0.0, 0.0],
            unit_code,
        };
        let parameters = helmert(8366);
        assert_eq!(
            parameters.method,
            OperationMethod {
                code: 1053,
                name: "Time-dependent Position Vector tfm (geocentric)",
            }
        );
        assert_eq!(parameters.translation, zero(1025));
        assert_eq!(parameters.rotation, Some(zero(1031)));
        assert_eq!(
            parameters.scale_difference,
            Some(Measure {
                value: 0.0,
                unit_code: 1028,
            })
        );
        assert_eq!(parameters.rate_translation, Some(zero(1027)));
        assert_eq!(
            parameters.rate_rotation,
            Some(MeasuredVector {
                values: [0.085, 0.531, -0.77],
                unit_code: 1032,
            })
        );
        assert_eq!(
            parameters.epoch,
            Some(Measure {
                value: 1989.0,
                unit_code: 1029,
            })
        );
        assert_eq!(parameters.pivot, None);
        assert_eq!(unit_of_measure(1029).unwrap().name, "year");
    }

    #[test]
    fn operations_keep_every_area_of_use_in_proj_order() {
        assert_eq!(
            coordinate_operation(OperationCode::Epsg(1240))
                .unwrap()
                .usages,
            [
                Usage {
                    extent_code: ExtentCode::Epsg(1262),
                    scope: "Geodesy."
                },
                Usage {
                    extent_code: ExtentCode::Epsg(4780),
                    scope: "Oil and gas exploration and production."
                }
            ]
        );
    }

    fn undirected(reference: StepReference<'static>) -> OperationStep<'static> {
        OperationStep {
            reference,
            direction: None,
        }
    }

    #[test]
    fn concatenated_operation_lists_its_steps() {
        let operation = coordinate_operation(OperationCode::Epsg(10778)).unwrap();
        assert_eq!(operation.name, "KKJ to ETRS89-FIN [EUREF-FIN] (3)");
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(4123), CrsCode::Epsg(10690))
        );
        assert_eq!(operation.accuracy, Some(0.03));
        assert_eq!(
            operation.kind,
            OperationKind::ConcatenatedOperation(vec![
                undirected(StepReference::Conversion(18193)),
                undirected(StepReference::Operation(OperationCode::Epsg(10703))),
                undirected(StepReference::Conversion(16065)),
            ])
        );

        let tin = coordinate_operation(OperationCode::Epsg(10703)).unwrap();
        assert_eq!(
            (tin.source_crs_code, tin.target_crs_code),
            (CrsCode::Epsg(2393), CrsCode::Epsg(3067))
        );
        assert_eq!(
            conversion(18193).unwrap().name,
            "Finland Uniform Coordinate System"
        );
        assert_eq!(conversion(16065).unwrap().name, "TM35FIN");
    }

    #[test]
    fn ntv2_operation_names_its_grid_and_proj_cdn_file() {
        let operation = coordinate_operation(OperationCode::Epsg(1313)).unwrap();
        assert_eq!(operation.name, "NAD27 to NAD83 (4)");
        assert_eq!(operation.accuracy, Some(1.5));
        assert_eq!(
            operation.kind,
            OperationKind::GridTransformation(TransformationParameters {
                method: OperationMethod {
                    code: 9615,
                    name: "NTv2",
                },
                parameters: Vec::new(),
                grids: vec![GridFileReference {
                    parameter_code: 8656,
                    parameter_name: "Latitude and longitude difference file",
                    file_name: "NTv2_0.gsb",
                }],
                interpolation_crs_code: None,
            })
        );

        assert_eq!(
            grid_alternative("NTv2_0.gsb"),
            Some(&GridAlternativeRecord {
                original_name: "NTv2_0.gsb",
                proj_grid_name: Some("ca_nrc_ntv2_0.tif"),
                old_proj_grid_name: Some("ntv2_0.gsb"),
                format: "GTiff",
                proj_method: "hgridshift",
                inverse_direction: false,
                url: Some("https://cdn.proj.org/ca_nrc_ntv2_0.tif"),
                open_license: true,
                direct_download: true,
            })
        );
        assert_eq!(grid_alternative("no such grid"), None);
    }

    #[test]
    fn operations_between_two_crs_answer_both_directions() {
        let expected: Vec<u32> = [1188, 1251, 1252, 1696, 1697, 1702]
            .into_iter()
            .chain(1708..=1750)
            .chain([15835, 15837, 15839])
            .collect();
        // proj.db files ESRI:108190 from EPSG:4326 to EPSG:4269
        let esri_operation = OperationCode::Authority(AuthorityCode {
            authority: Authority::Esri,
            code: "108190",
        });
        let codes_and_directions = |source, target| -> Vec<(OperationCode<'static>, bool)> {
            operations_between(CrsCode::Epsg(source), CrsCode::Epsg(target))
                .iter()
                .map(|directed| (directed.operation.code, directed.inverse))
                .collect()
        };

        assert_eq!(
            codes_and_directions(4269, 4326),
            expected
                .iter()
                .map(|code| (OperationCode::Epsg(*code), false))
                .chain([(esri_operation, true)])
                .collect::<Vec<_>>()
        );
        assert_eq!(
            codes_and_directions(4326, 4269),
            expected
                .iter()
                .map(|code| (OperationCode::Epsg(*code), true))
                .chain([(esri_operation, false)])
                .collect::<Vec<_>>()
        );
        assert!(operations_from(CrsCode::Epsg(4269)).iter().any(|directed| {
            directed.operation.code == OperationCode::Epsg(1313) && directed.inverse
        }));
        assert!(operations_between(CrsCode::Epsg(4269), CrsCode::Epsg(999_999)).is_empty());
    }

    #[test]
    fn supersession_names_the_replacement() {
        assert_eq!(
            supersessions(1112),
            [SupersessionRecord {
                superseded_code: 1112,
                replacement_code: 1672,
                same_source_target_crs: true,
            }]
        );
        assert!(supersessions(1188).is_empty());
    }
    #[test]
    fn deprecated_crs_name_their_replacements() {
        // sqlite3 proj.db "SELECT * FROM deprecation WHERE deprecated_code IN ('3785', '4172', '2181')"
        assert_eq!(
            non_deprecated_crs(CrsCode::Epsg(3785)),
            [CrsCode::Epsg(3857)]
        );
        assert_eq!(
            non_deprecated_crs(CrsCode::Epsg(4172)),
            [CrsCode::Epsg(4190), CrsCode::Epsg(4694)]
        );
        let esri = |code| {
            CrsCode::Authority(AuthorityCode {
                authority: Authority::Esri,
                code,
            })
        };
        assert_eq!(non_deprecated_crs(esri("2181")), [esri("102550")]);
        assert!(non_deprecated_crs(CrsCode::Epsg(4326)).is_empty());
    }

    #[test]
    fn geoid_model_operations_are_found_by_name_and_in_the_registry() {
        // sqlite3 proj.db "SELECT * FROM geoid_model WHERE name IN ('GEOID09', 'GGM10')"
        let codes = |name| geoid_model_operation_codes(name).collect::<Vec<_>>();
        assert_eq!(
            codes("GEOID09"),
            [OperationCode::Epsg(9173), OperationCode::Epsg(9174)]
        );
        assert_eq!(
            codes("GGM10"),
            [OperationCode::Epsg(11386), OperationCode::Epsg(11387)]
        );
        assert!(codes("GEOID").is_empty());
        for geoid_model in &registry().geoid_models {
            assert!(
                operation_in_either_section(geoid_model.operation).is_some(),
                "{} of {} is missing",
                geoid_model.operation,
                geoid_model.name
            );
        }
    }

    #[test]
    fn proj_authority_concatenated_operation_keeps_step_directions() {
        let operation = coordinate_operation(OperationCode::Proj("KKJ_TO_EUREF_FIN")).unwrap();
        assert_eq!(operation.name, "KKJ to EUREF-FIN (using EPSG:10703)");
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(4123), CrsCode::Epsg(10690))
        );
        assert_eq!(operation.accuracy, None);
        assert_eq!(
            operation.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(3333),
                scope: "Not known."
            }]
        );
        let step = |reference, direction| OperationStep {
            reference,
            direction: Some(direction),
        };
        assert_eq!(
            operation.kind,
            OperationKind::ConcatenatedOperation(vec![
                step(StepReference::Conversion(18193), StepDirection::Forward),
                step(
                    StepReference::Operation(OperationCode::Epsg(10703)),
                    StepDirection::Forward
                ),
                step(StepReference::Conversion(16065), StepDirection::Reverse),
            ])
        );
    }

    #[test]
    fn proj_authority_helmert_sits_between_the_epsg_and_nkg_operations() {
        let operation = coordinate_operation(OperationCode::Proj("WGS84_TO_WGS84_G1762")).unwrap();
        assert_eq!(operation.name, "WGS 84 to WGS 84 (G1762)");
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(4326), CrsCode::Epsg(9057))
        );
        assert_eq!(operation.accuracy, Some(2.0));
        assert_eq!(
            operation.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(1262),
                scope: "Not known."
            }]
        );
        assert!(
            operations_between(CrsCode::Epsg(4326), CrsCode::Epsg(9057))
                .iter()
                .any(|directed| directed.operation.code == operation.code && !directed.inverse)
        );
        let codes: Vec<OperationCode> = registry()
            .operations
            .iter()
            .map(|operation| operation.code)
            .collect();
        let first_proj = codes
            .iter()
            .position(|code| matches!(code, OperationCode::Proj(_)))
            .unwrap();
        let first_nkg = codes
            .iter()
            .position(|code| matches!(code, OperationCode::Nkg(_)))
            .unwrap();
        assert!(matches!(codes[first_proj - 1], OperationCode::Epsg(_)));
        assert!(matches!(codes[first_nkg - 1], OperationCode::Proj(_)));
        assert!(
            codes[first_nkg..]
                .iter()
                .all(|code| matches!(code, OperationCode::Nkg(_) | OperationCode::Authority(_)))
        );
    }

    #[test]
    fn proj_string_operations_keep_their_pipeline_and_reach_proj_compound_crs() {
        let operation =
            non_geodetic_operation(OperationCode::Proj("ETRS89_3D_TO_S_JTSK_BALTIC_HEIGHT"))
                .unwrap();
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(4937), CrsCode::Proj("S_JTSK_BALTIC_HEIGHT"))
        );
        assert_eq!(operation.accuracy, Some(0.05));
        assert!(matches!(
            operation.kind,
            OperationKind::ProjStringTransformation(proj_string)
                if proj_string.starts_with("+proj=pipeline +step +proj=axisswap +order=2,1")
        ));
        let compound = proj_compound_crs("S_JTSK_BALTIC_HEIGHT").unwrap();
        assert_eq!(
            (compound.horizontal_crs_code, compound.vertical_crs_code),
            (5513, 8357)
        );
        let concatenated =
            coordinate_operation(OperationCode::Proj("S_JTSK_GEOG_TO_S_JTSK05_GEOG")).unwrap();
        assert_eq!(
            (concatenated.source_crs_code, concatenated.target_crs_code),
            (CrsCode::Epsg(4156), CrsCode::Epsg(5228))
        );
        assert!(
            non_geodetic_operations_from(CrsCode::Epsg(4937))
                .iter()
                .any(|directed| directed.operation.code == operation.code && !directed.inverse)
        );
        assert!(
            non_geodetic_operations_from(CrsCode::Proj("S_JTSK_BALTIC_HEIGHT"))
                .iter()
                .any(|directed| directed.operation.code == operation.code && directed.inverse)
        );
    }

    #[test]
    fn nkg_operations_reach_nkg_geodetic_crs_on_nkg_areas_of_use() {
        // sqlite3 proj.db "SELECT * FROM concatenated_operation_step WHERE operation_code = 'ITRF2014_TO_NO'"
        let operation = coordinate_operation(OperationCode::Nkg("ITRF2014_TO_NO")).unwrap();
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(7789), CrsCode::Epsg(4936))
        );
        let step = |reference, direction| OperationStep {
            reference,
            direction: Some(direction),
        };
        assert_eq!(
            operation.kind,
            OperationKind::ConcatenatedOperation(vec![
                step(
                    StepReference::Operation(OperationCode::Epsg(8366)),
                    StepDirection::Forward
                ),
                step(
                    StepReference::Operation(OperationCode::Nkg("NKG_ETRF14_TO_ETRF2014")),
                    StepDirection::Reverse
                ),
                step(
                    StepReference::Operation(OperationCode::Nkg("NKG_ETRF14_ETRF93_2000")),
                    StepDirection::Forward
                ),
                step(
                    StepReference::Operation(OperationCode::Nkg("NO_2020_INTRAPLATE")),
                    StepDirection::Forward
                ),
            ])
        );
        assert!(
            operations_between(CrsCode::Epsg(7789), CrsCode::Epsg(4936))
                .iter()
                .any(|directed| directed.operation.code == operation.code)
        );

        let deformation =
            coordinate_operation(OperationCode::Nkg("NKG_ETRF14_TO_ETRF2014")).unwrap();
        assert_eq!(deformation.source_crs_code, CrsCode::Nkg("ETRF14"));
        assert_eq!(
            deformation.usages,
            [Usage {
                extent_code: ExtentCode::Nkg("EXTENT_2020"),
                scope: "Geodesy. High accuracy ETRS89 transformations"
            }]
        );
        let nkg_etrf14 = nkg_geodetic_crs("ETRF14").unwrap();
        assert_eq!(nkg_etrf14.name, "NKG_ETRF14");
        assert_eq!(nkg_etrf14.geodetic_type, GeodeticCrsType::Geocentric);
        assert_eq!(nkg_etrf14.coordinate_system_code, 6500);
        assert_eq!(nkg_etrf14.datum.code, "DATUM_NKG_ETRF14");
        assert_eq!(nkg_etrf14.datum.frame_reference_epoch, Some(2000.0));
        assert_eq!(nkg_geodetic_crs_with_datum("DATUM_NKG_ETRF14"), ["ETRF14"]);
        assert!(
            operations_between(CrsCode::Epsg(8401), CrsCode::Nkg("ETRF14"))
                .iter()
                .any(|directed| directed.operation.code == deformation.code && directed.inverse)
        );
        // sqlite3 proj.db "SELECT * FROM extent WHERE code = 'EXTENT_2020'"
        let area = extent(ExtentCode::Nkg("EXTENT_2020")).unwrap();
        assert_eq!(
            area.description,
            "Denmark; Estonia; Finland; Latvia; Lithuania; Norway; Sweden"
        );
        assert_eq!(
            area.bounds,
            Some(ExtentBounds {
                west: 0.0,
                south: 50.0,
                east: 49.0,
                north: 75.0,
            })
        );
        assert!(nkg_geodetic_crs("ETRF00").is_some());
        assert!(nkg_geodetic_crs("NO_SUCH_CRS").is_none());
    }

    #[test]
    fn nad83_2011_datum_carries_its_anchor_epoch() {
        let datum = geodetic_datum(1116).unwrap();
        assert_eq!(datum.name, "NAD83 (National Spatial Reference System 2011)");
        assert_eq!(datum.anchor_epoch, Some(2010.0));
        assert_eq!(geodetic_datum(6269).unwrap().anchor_epoch, None);
    }

    #[test]
    fn grid_file_resolves_by_epsg_or_proj_name() {
        let by_epsg_name = grid_alternative_for_file("NTv2_0.gsb").unwrap();
        let by_proj_name = grid_alternative_for_file("ca_nrc_ntv2_0.tif").unwrap();
        assert_eq!(by_epsg_name, by_proj_name);
        assert_eq!(by_proj_name.original_name, "NTv2_0.gsb");
        assert_eq!(grid_alternative_for_file("no such grid"), None);
    }

    #[test]
    fn navd88_height_is_vertical_on_its_datum() {
        let navd88 = crs_definition(5703).unwrap();
        assert_eq!(
            navd88.kind,
            CrsDefinitionKind::Vertical {
                datum_code: 5103,
                coordinate_system_code: 6499,
            }
        );
        assert_eq!(
            navd88.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(4161),
                scope: "Geodesy, engineering survey, topographic mapping."
            }]
        );
        assert_eq!(
            vertical_datum(5103),
            Some(&VerticalDatumRecord {
                code: 5103,
                name: "North American Vertical Datum 1988",
                frame_reference_epoch: None,
                anchor_epoch: None,
                ensemble: None,
                usages: vec![Usage {
                    extent_code: ExtentCode::Epsg(4161),
                    scope: "Geodesy, topographic mapping."
                }],
            })
        );
        let height = coordinate_system(6499).unwrap();
        assert_eq!(height.kind, CoordinateSystemKind::Vertical);
        assert_eq!(
            height.axes,
            [Axis {
                name: "Gravity-related height",
                abbreviation: "H",
                orientation: "up",
                unit_code: 9001,
            }]
        );
    }

    #[test]
    fn vertical_datums_carry_epochs_and_ensembles() {
        assert_eq!(
            vertical_datum(5208).unwrap().frame_reference_epoch,
            Some(2000.0)
        );
        assert_eq!(vertical_datum(1256).unwrap().anchor_epoch, Some(2010.0));
        assert_eq!(
            vertical_datum(1288).unwrap().ensemble,
            Some(DatumEnsemble {
                accuracy: 0.4,
                member_codes: vec![5130, 5131, 5101, 1164, 5138, 5140, 5144, 5148, 5147],
            })
        );
        assert_eq!(vertical_datum(5130).unwrap().name, "Malin Head");
        assert_eq!(geodetic_datum(5103), None);
    }

    #[test]
    fn compound_and_engineering_crs_name_their_parts() {
        let compound = crs_definition(5498).unwrap();
        assert_eq!(
            compound.kind,
            CrsDefinitionKind::Compound {
                horizontal_crs_code: 4269,
                vertical_crs_code: 5703,
            }
        );
        assert_eq!(compound.kind.coordinate_system_code(), None);
        assert_eq!(
            compound.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(3664),
                scope: "Engineering survey, topographic mapping."
            }]
        );

        let astra_minas = crs_definition(5800).unwrap();
        assert_eq!(
            astra_minas.kind,
            CrsDefinitionKind::Engineering {
                datum_code: 9300,
                coordinate_system_code: 6507,
            }
        );
        assert_eq!(
            astra_minas.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(1265),
                scope: "Oil and gas exploration and production."
            }]
        );
        assert_eq!(engineering_datum(9300).unwrap().name, "Astra Minas");
        // EPSG:9309 is a current engineering datum no current CRS uses
        assert_eq!(engineering_datum(9309).unwrap().name, "El Mene");
    }

    #[test]
    fn geoid_operation_is_held_apart_from_geodetic_operations() {
        let code = OperationCode::Epsg(10084);
        let operation = non_geodetic_operation(code).unwrap();
        assert_eq!(operation.name, "WGS 84 to EGM96 height (1)");
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(4979), CrsCode::Epsg(5773))
        );
        assert_eq!(operation.accuracy, Some(1.0));
        assert_eq!(
            operation.usages,
            [Usage {
                extent_code: ExtentCode::Epsg(1262),
                scope: "Derivation of gravity-related heights from GNSS observations."
            }]
        );
        assert_eq!(
            operation.kind,
            OperationKind::GridTransformation(TransformationParameters {
                method: OperationMethod {
                    code: 9661,
                    name: "Geographic3D to GravityRelatedHeight (EGM)",
                },
                parameters: Vec::new(),
                grids: vec![GridFileReference {
                    parameter_code: 8666,
                    parameter_name: "Geoid (height correction) model file",
                    file_name: "WW15MGH.GRD",
                }],
                interpolation_crs_code: None,
            })
        );
        assert_eq!(
            grid_alternative("WW15MGH.GRD"),
            Some(&GridAlternativeRecord {
                original_name: "WW15MGH.GRD",
                proj_grid_name: Some("us_nga_egm96_15.tif"),
                old_proj_grid_name: Some("egm96_15.gtx"),
                format: "GTiff",
                proj_method: "geoid_like",
                inverse_direction: false,
                url: Some("https://cdn.proj.org/us_nga_egm96_15.tif"),
                open_license: true,
                direct_download: true,
            })
        );
        assert_eq!(coordinate_operation(code), None);
        assert!(operations_between(CrsCode::Epsg(4979), CrsCode::Epsg(5773)).is_empty());
        assert!(
            registry()
                .non_geodetic_operations
                .iter()
                .all(|operation| coordinate_operation(operation.code).is_none())
        );
    }

    #[test]
    fn compound_geoid_operation_names_its_interpolation_crs() {
        let operation = non_geodetic_operation(OperationCode::Epsg(9704)).unwrap();
        assert_eq!(
            (operation.source_crs_code, operation.target_crs_code),
            (CrsCode::Epsg(4979), CrsCode::Epsg(9518))
        );
        let OperationKind::GridTransformation(parameters) = &operation.kind else {
            panic!(
                "EPSG:9704 is not a grid transformation: {:?}",
                operation.kind
            );
        };
        assert_eq!(parameters.method.code, 1092);
        assert_eq!(parameters.interpolation_crs_code, Some(4326));
        assert_eq!(
            grid_alternative(parameters.grids[0].file_name)
                .unwrap()
                .proj_grid_name,
            Some("us_nga_egm08_25.tif")
        );
    }

    #[test]
    fn every_registry_crs_builds() {
        let registry = registry();
        let codes = registry
            .crs_definitions
            .iter()
            .map(|definition| CrsCode::Epsg(definition.code))
            .chain(
                registry
                    .proj_compound_crs
                    .iter()
                    .map(|definition| CrsCode::Proj(definition.code)),
            )
            .chain(
                registry
                    .nkg_geodetic_crs
                    .iter()
                    .map(|definition| CrsCode::Nkg(definition.code)),
            )
            .chain(
                registry
                    .authority_crs
                    .iter()
                    .map(|definition| CrsCode::Authority(definition.code)),
            );
        for code in codes {
            crate::iso19111::authority_factory::create_coordinate_reference_system_of(code)
                .unwrap_or_else(|error| panic!("{code:?}: {error}"));
        }
    }
}
