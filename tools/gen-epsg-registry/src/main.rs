//! Generate projicio's embedded EPSG registry from PROJ's proj.db.
//!
//! Write: `cargo run --manifest-path tools/gen-epsg-registry/Cargo.toml -- --proj-db PATH`
//! Check: `cargo run --manifest-path tools/gen-epsg-registry/Cargo.toml -- --check --proj-db PATH`
//!
//! Outputs `crates/projicio-core/data/epsg.bin` and `epsg.provenance.json`.
//!
//! This package is deliberately outside the projicio workspace so that
//! `cargo test --all` never builds SQLite. The proj.db it reads must come from
//! the pinned PROJ release, [`PINNED_PROJ_VERSION`].

use flate2::Compression;
use flate2::write::GzEncoder;
use projicio_epsg_format::checksum::sha256_hex;
use projicio_epsg_format::records::{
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
    StepDirection, StepReference, StringIndex, SupersessionRecord, TransformationParameters,
    UnitKind, UnitRecord, Usage, VerticalDatumRecord,
};
use projicio_epsg_format::{
    CRS_KIND_GEOGRAPHIC, CRS_KIND_OTHER, CRS_KIND_PROJECTED, FLAG_DEPRECATED, HEADER_SIZE, MAGIC,
    NO_CODE, SECTION_AUTHORITY_CONVERSION, SECTION_AUTHORITY_COORDINATE_SYSTEM,
    SECTION_AUTHORITY_CRS, SECTION_AUTHORITY_ELLIPSOID, SECTION_AUTHORITY_EXTENT,
    SECTION_AUTHORITY_GEODETIC_DATUM, SECTION_AUTHORITY_PREFERENCE,
    SECTION_AUTHORITY_PRIME_MERIDIAN, SECTION_AUTHORITY_UNIT_OF_MEASURE,
    SECTION_AUTHORITY_VERTICAL_DATUM, SECTION_CELESTIAL_BODY, SECTION_CONVERSION,
    SECTION_COORDINATE_OPERATION, SECTION_COORDINATE_SYSTEM, SECTION_CRS, SECTION_CRS_DEFINITION,
    SECTION_CRS_DEPRECATION, SECTION_DATUM, SECTION_DATUM_ALIAS, SECTION_DEPRECATED_OPERATION, SECTION_ELLIPSOID,
    SECTION_ENGINEERING_DATUM, SECTION_ENTRY_SIZE, SECTION_EXTENT, SECTION_GEOID_MODEL,
    SECTION_GRID_RESOURCE, SECTION_NKG_EXTENT, SECTION_NKG_GEODETIC_CRS,
    SECTION_NON_GEODETIC_OPERATION, SECTION_PRIME_MERIDIAN, SECTION_PROJ_COMPOUND_CRS,
    SECTION_STRING, SECTION_SUPERSESSION, SECTION_UNIT_OF_MEASURE, SECTION_VERTICAL_DATUM, VERSION,
    write,
};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, Row};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use OperationStatus::{Current, Deprecated};

const REGISTRY_FILE: &str = "epsg.bin";
const PROVENANCE_FILE: &str = "epsg.provenance.json";
const PROVENANCE_SCHEMA_VERSION: u16 = 1;
const GENERATOR_NAME: &str = "gen-epsg-registry";
const GENERATOR_VERSION: &str = env!("CARGO_PKG_VERSION");

/// proj.db metadata keys recorded in the provenance file. Both must be
/// present: without them the artifact cannot be traced to a dataset release.
const EPSG_VERSION_KEY: &str = "EPSG.VERSION";
const PROJ_VERSION_KEY: &str = "PROJ.VERSION";

const PINNED_PROJ_VERSION: &str = "9.9.0";
const PINNED_EPSG_VERSION: &str = "v13.102";

fn main() {
    let args = Args::parse();
    eprintln!("Reading {}", args.proj_db.display());

    let connection = open_read_only(&args.proj_db);
    let source_metadata = read_source_metadata(&connection);
    let epsg_version = required_metadata(&source_metadata, EPSG_VERSION_KEY);
    let proj_version = required_metadata(&source_metadata, PROJ_VERSION_KEY);
    if proj_version != PINNED_PROJ_VERSION || epsg_version != PINNED_EPSG_VERSION {
        fatal(format!(
            "{} is from PROJ {proj_version} with EPSG {epsg_version}, the registry is pinned to PROJ {PINNED_PROJ_VERSION} with EPSG {PINNED_EPSG_VERSION}",
            args.proj_db.display()
        ));
    }
    let source_digest = normalized_proj_db_sha256(&connection);

    let extent_codes_by_crs = load_extent_codes_by_crs(&connection);
    let datum_codes_by_crs = load_datum_codes_by_crs(&connection);
    let extents = load_extents(&connection);
    let crs_records = load_crs_records(&connection, &datum_codes_by_crs, &extent_codes_by_crs);

    let tables = load_epsg_tables(&connection);
    let selection = select_reachable(&tables);

    let referenced_extents = referenced_extents(&crs_records, &selection.extent_codes, &extents);
    let aliased_datum_codes: BTreeSet<u32> = crs_records
        .iter()
        .map(|record| record.datum_code)
        .filter(|code| *code != NO_CODE)
        .chain(selection.datums.iter().map(|datum| datum.code))
        .collect();
    let datum_aliases = load_datum_aliases(&connection, &aliased_datum_codes);

    let mut string_use_counts = BTreeMap::new();
    encode_string_referencing_sections(&selection, &mut |text| {
        *string_use_counts.entry(text).or_insert(0) += 1;
        0
    });
    let string_index = StringIndex::from_use_counts(&string_use_counts);
    let string_payload = string_index
        .encode()
        .unwrap_or_else(|error| fatal(format!("cannot encode the string table: {error}")));

    let mut sections = vec![
        Section {
            tag: SECTION_CRS,
            record_count: crs_records.len(),
            payload: encode_crs_records(&crs_records),
        },
        Section {
            tag: SECTION_EXTENT,
            record_count: referenced_extents.len(),
            payload: encode_extent_records(&referenced_extents),
        },
        Section {
            tag: SECTION_DATUM_ALIAS,
            record_count: datum_aliases.len(),
            payload: encode_datum_alias_records(&datum_aliases),
        },
        Section {
            tag: SECTION_STRING,
            record_count: string_index.string_count(),
            payload: string_payload,
        },
    ];
    sections.extend(encode_string_referencing_sections(
        &selection,
        &mut |text| string_index.index(text),
    ));
    sections.extend([
        Section {
            tag: SECTION_SUPERSESSION,
            record_count: selection.supersessions.len(),
            payload: encode_each(&selection.supersessions, |record, out| record.encode(out)),
        },
    ]);
    let blob = assemble(&sections);

    for section in &sections {
        eprintln!(
            "section {:>2}: {:>6} records, {:>7} bytes",
            section.tag,
            section.record_count,
            section.payload.len()
        );
    }
    eprintln!(
        "{REGISTRY_FILE}: {} bytes, {} bytes after gzip -9",
        blob.len(),
        gzip_len(&blob)
    );

    let counts = Counts {
        crs: crs_records.len(),
        extents: referenced_extents.len(),
        datum_aliases: datum_aliases.len(),
        strings: string_index.string_count(),
        units_of_measure: selection.units.len(),
        ellipsoids: selection.ellipsoids.len(),
        prime_meridians: selection.prime_meridians.len(),
        datums: selection.datums.len(),
        vertical_datums: selection.vertical_datums.len(),
        engineering_datums: selection.engineering_datums.len(),
        coordinate_systems: selection.coordinate_systems.len(),
        crs_definitions: selection.crs_definitions.len(),
        proj_compound_crs: selection.proj_compound_crs.len(),
        nkg_extents: selection.nkg_extents.len(),
        nkg_geodetic_crs: selection.nkg_geodetic_crs.len(),
        conversions: selection.conversions.len(),
        coordinate_operations: selection.operations.len(),
        non_geodetic_operations: selection.non_geodetic_operations.len(),
        deprecated_operations: selection.deprecated_operations.len(),
        grid_alternatives: selection.grid_alternatives.len(),
        supersessions: selection.supersessions.len(),
        authority_units_of_measure: selection.authority.units.len(),
        authority_ellipsoids: selection.authority.ellipsoids.len(),
        authority_prime_meridians: selection.authority.prime_meridians.len(),
        authority_geodetic_datums: selection.authority.geodetic_datums.len(),
        authority_vertical_datums: selection.authority.vertical_datums.len(),
        authority_coordinate_systems: selection.authority.coordinate_systems.len(),
        authority_conversions: selection.authority.conversions.len(),
        authority_crs: selection.authority.crs.len(),
        authority_extents: selection.authority_extents.len(),
        authority_preferences: selection.authority_preferences.len(),
        celestial_bodies: selection.celestial_bodies.len(),
        crs_deprecations: selection.crs_deprecations.len(),
        geoid_models: selection.geoid_models.len(),
    };

    let provenance = Provenance {
        schema_version: PROVENANCE_SCHEMA_VERSION,
        generator: GeneratorProvenance {
            name: GENERATOR_NAME,
            version: GENERATOR_VERSION,
        },
        registry_format: FormatProvenance {
            magic: std::str::from_utf8(&MAGIC).expect("magic is ascii"),
            version: VERSION,
        },
        source_database: SourceProvenance {
            kind: "PROJ proj.db",
            file_name: "proj.db",
            epsg_version,
            proj_version,
            normalized_content_sha256: source_digest,
        },
        output: OutputProvenance {
            file_name: REGISTRY_FILE,
            byte_len: blob.len(),
            sha256: sha256_hex(&blob),
        },
        counts,
    };
    let mut provenance_json = serde_json::to_vec_pretty(&provenance)
        .unwrap_or_else(|error| fatal(format!("failed to serialize provenance: {error}")));
    provenance_json.push(b'\n');

    let registry_path = args.out_dir.join(REGISTRY_FILE);
    let provenance_path = args.out_dir.join(PROVENANCE_FILE);
    match args.mode {
        Mode::Write => {
            fs::create_dir_all(&args.out_dir).unwrap_or_else(|error| {
                fatal(format!(
                    "failed to create {}: {error}",
                    args.out_dir.display()
                ))
            });
            write_file(&registry_path, &blob);
            write_file(&provenance_path, &provenance_json);
            eprintln!(
                "Wrote {} ({:.1} KiB) and {}",
                registry_path.display(),
                blob.len() as f64 / 1024.0,
                provenance_path.display()
            );
        }
        Mode::Check => {
            assert_reproducible(&registry_path, &blob);
            assert_reproducible(&provenance_path, &provenance_json);
            eprintln!(
                "Reproducible from PROJ {PINNED_PROJ_VERSION}'s proj.db: {}, {}",
                registry_path.display(),
                provenance_path.display()
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Write,
    Check,
}

struct Args {
    mode: Mode,
    proj_db: PathBuf,
    out_dir: PathBuf,
}

impl Args {
    fn parse() -> Self {
        Self::parse_from(std::env::args().skip(1)).unwrap_or_else(|message| {
            eprintln!("{message}");
            std::process::exit(2);
        })
    }

    fn parse_from<I: IntoIterator<Item = String>>(args: I) -> Result<Self, String> {
        let mut mode = Mode::Write;
        let mut proj_db = None;
        let mut out_dir =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../crates/projicio-core/data");

        let mut remaining = args.into_iter();
        while let Some(arg) = remaining.next() {
            match arg.as_str() {
                "--write" => mode = Mode::Write,
                "--check" => mode = Mode::Check,
                "--proj-db" => {
                    proj_db = Some(PathBuf::from(
                        remaining
                            .next()
                            .ok_or_else(|| "--proj-db needs a path".to_string())?,
                    ));
                }
                "--out-dir" => {
                    out_dir = PathBuf::from(
                        remaining
                            .next()
                            .ok_or_else(|| "--out-dir needs a path".to_string())?,
                    );
                }
                "--help" | "-h" => {
                    return Err(
                        "usage: gen-epsg-registry [--write|--check] --proj-db PATH [--out-dir DIR]"
                            .to_string(),
                    );
                }
                other => return Err(format!("unknown argument: {other}")),
            }
        }

        Ok(Self {
            mode,
            proj_db: proj_db.ok_or_else(|| {
                format!("--proj-db is required, pass the proj.db of PROJ {PINNED_PROJ_VERSION}")
            })?,
            out_dir,
        })
    }
}

fn open_read_only(path: &Path) -> Connection {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|error| fatal(format!("failed to open {}: {error}", path.display())))
}

// ---------------------------------------------------------------------------
// proj.db reading
// ---------------------------------------------------------------------------

struct CrsRecord {
    code: u32,
    kind: u8,
    flags: u8,
    datum_code: u32,
    extent_code: u32,
    name: String,
}

#[derive(Clone)]
struct ExtentBoundsRecord {
    west: f64,
    south: f64,
    east: f64,
    north: f64,
}

#[derive(Clone)]
struct ExtentRecord {
    code: u32,
    bounds: Option<ExtentBoundsRecord>,
    description: String,
}

fn load_crs_records(
    connection: &Connection,
    datum_codes: &BTreeMap<u32, u32>,
    extent_codes: &BTreeMap<u32, u32>,
) -> Vec<CrsRecord> {
    let mut statement = prepare(
        connection,
        "SELECT CAST(code AS TEXT), name, type, deprecated
         FROM crs_view
         WHERE auth_name = 'EPSG'",
    );
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .unwrap_or_else(|error| fatal(format!("failed to query crs_view: {error}")));

    let mut records = BTreeMap::<u32, CrsRecord>::new();
    for row in rows {
        let (code_text, name, kind_text, deprecated) =
            row.unwrap_or_else(|error| fatal(format!("failed to read a crs_view row: {error}")));
        let code = parse_code(&code_text, "CRS");
        let datum_code = datum_codes.get(&code).copied().unwrap_or(NO_CODE);
        let extent_code = extent_codes.get(&code).copied().unwrap_or(NO_CODE);
        let record = CrsRecord {
            code,
            kind: crs_kind(&kind_text),
            flags: if deprecated == 0 { 0 } else { FLAG_DEPRECATED },
            datum_code,
            extent_code,
            name,
        };
        if records.insert(code, record).is_some() {
            fatal(format!(
                "EPSG CRS code {code} appears in two crs_view tables"
            ));
        }
    }

    records.into_values().collect()
}

fn crs_kind(kind_text: &str) -> u8 {
    match kind_text {
        "geographic 2D" | "geographic 3D" => CRS_KIND_GEOGRAPHIC,
        "projected" => CRS_KIND_PROJECTED,
        _ => CRS_KIND_OTHER,
    }
}

/// Map each EPSG CRS to its geodetic datum, following projected CRS through
/// their base geographic CRS.
///
/// Vertical and engineering CRS reference datums in other tables, so they get
/// no link: the registry's datum codes all name entries of `geodetic_datum`.
fn load_datum_codes_by_crs(connection: &Connection) -> BTreeMap<u32, u32> {
    let pairs = query_code_pairs(
        connection,
        "SELECT CAST(code AS TEXT), CAST(datum_code AS TEXT)
         FROM geodetic_crs
         WHERE auth_name = 'EPSG' AND datum_auth_name = 'EPSG'
         UNION ALL
         SELECT CAST(projected.code AS TEXT), CAST(base.datum_code AS TEXT)
         FROM projected_crs projected
         JOIN geodetic_crs base
           ON base.auth_name = projected.geodetic_crs_auth_name
          AND base.code = projected.geodetic_crs_code
         WHERE projected.auth_name = 'EPSG'
           AND base.auth_name = 'EPSG'
           AND base.datum_auth_name = 'EPSG'",
    );

    let mut datum_codes = BTreeMap::new();
    for (crs_text, datum_text) in pairs {
        let crs_code = parse_code(&crs_text, "CRS");
        let datum_code = parse_code(&datum_text, "geodetic datum");
        datum_codes.insert(crs_code, datum_code);
    }
    datum_codes
}

/// Map each EPSG CRS to its area of use.
///
/// A handful of CRS record more than one usage. The lowest extent code wins so
/// the choice does not depend on row order.
fn load_extent_codes_by_crs(connection: &Connection) -> BTreeMap<u32, u32> {
    let pairs = query_code_pairs(
        connection,
        "SELECT CAST(usage.object_code AS TEXT),
                usage.extent_auth_name || ':' || CAST(usage.extent_code AS TEXT)
         FROM usage
         JOIN crs_view
           ON crs_view.table_name = usage.object_table_name
          AND crs_view.auth_name = usage.object_auth_name
          AND crs_view.code = usage.object_code
         WHERE usage.object_auth_name = 'EPSG'",
    );

    let mut extent_codes = BTreeMap::<u32, u32>::new();
    for (crs_text, extent_reference) in pairs {
        let crs_code = parse_code(&crs_text, "CRS");
        let Some(extent_text) = extent_reference.strip_prefix("EPSG:") else {
            fatal(format!(
                "proj.db gives EPSG:{crs_code} the area of use {extent_reference}, and the registry holds EPSG areas of use only for EPSG CRSs"
            ))
        };
        let extent_code = parse_code(extent_text, "extent");
        extent_codes
            .entry(crs_code)
            .and_modify(|current| *current = (*current).min(extent_code))
            .or_insert(extent_code);
    }
    extent_codes
}

fn load_extents(connection: &Connection) -> BTreeMap<u32, ExtentRecord> {
    let mut statement = prepare(
        connection,
        "SELECT CAST(code AS TEXT), description, west_lon, south_lat, east_lon, north_lat
         FROM extent
         WHERE auth_name = 'EPSG'",
    );
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<f64>>(2)?,
                row.get::<_, Option<f64>>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, Option<f64>>(5)?,
            ))
        })
        .unwrap_or_else(|error| fatal(format!("failed to query extent: {error}")));

    let mut extents = BTreeMap::new();
    for row in rows {
        let (code_text, description, west, south, east, north) =
            row.unwrap_or_else(|error| fatal(format!("failed to read an extent row: {error}")));
        let code = parse_code(&code_text, "extent");
        let bounds = match (west, south, east, north) {
            (Some(west), Some(south), Some(east), Some(north)) => Some(ExtentBoundsRecord {
                west,
                south,
                east,
                north,
            }),
            (None, None, None, None) => None,
            _ => fatal(format!("extent {code} has some of its bounds null")),
        };
        extents.insert(
            code,
            ExtentRecord {
                code,
                bounds,
                description,
            },
        );
    }
    extents
}

fn referenced_extents(
    crs_records: &[CrsRecord],
    selected_extent_codes: &BTreeSet<u32>,
    extents: &BTreeMap<u32, ExtentRecord>,
) -> Vec<ExtentRecord> {
    let mut referenced: BTreeSet<u32> = crs_records
        .iter()
        .map(|record| record.extent_code)
        .filter(|code| *code != NO_CODE)
        .collect();
    referenced.extend(selected_extent_codes);
    referenced
        .into_iter()
        .map(|code| extents[&code].clone())
        .collect()
}

/// Names and alternative names for the geodetic datums the CRS records link
/// to or the datum section holds, deduplicated and sorted.
fn load_datum_aliases(
    connection: &Connection,
    aliased_datum_codes: &BTreeSet<u32>,
) -> Vec<(u32, String)> {
    let pairs = query_code_pairs(
        connection,
        "SELECT CAST(code AS TEXT), name
         FROM geodetic_datum
         WHERE auth_name = 'EPSG'
         UNION ALL
         SELECT CAST(code AS TEXT), alt_name
         FROM alias_name
         WHERE table_name = 'geodetic_datum' AND auth_name = 'EPSG'",
    );

    let mut aliases = BTreeSet::<(u32, String)>::new();
    for (code_text, name) in pairs {
        let code = parse_code(&code_text, "geodetic datum");
        if aliased_datum_codes.contains(&code) && !name.is_empty() {
            aliases.insert((code, name));
        }
    }
    aliases.into_iter().collect()
}

fn read_source_metadata(connection: &Connection) -> BTreeMap<String, String> {
    query_code_pairs(connection, "SELECT key, value FROM metadata")
        .into_iter()
        .collect()
}

fn required_metadata(metadata: &BTreeMap<String, String>, key: &str) -> String {
    metadata
        .get(key)
        .cloned()
        .unwrap_or_else(|| fatal(format!("proj.db metadata has no {key}")))
}

/// Digest the database contents rather than the file, so that a rebuild that
/// only changes SQLite page layout or free-page noise still compares equal.
fn normalized_proj_db_sha256(connection: &Connection) -> String {
    let mut payload = Vec::new();
    let tables = query_single_column(
        connection,
        "SELECT name
         FROM sqlite_schema
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
         ORDER BY name",
    );

    for table in tables {
        append_tagged(&mut payload, b't', table.as_bytes());
        let columns = query_single_column(
            connection,
            &format!(
                "SELECT name FROM pragma_table_info({})",
                quote_string(&table)
            ),
        );
        for column in &columns {
            append_tagged(&mut payload, b'c', column.as_bytes());
        }

        let column_list = columns
            .iter()
            .map(|column| quote_identifier(column))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {column_list} FROM {} ORDER BY {column_list}",
            quote_identifier(&table)
        );
        let mut statement = prepare(connection, &sql);
        let mut rows = statement
            .query([])
            .unwrap_or_else(|error| fatal(format!("failed to scan {table}: {error}")));
        while let Some(row) = rows
            .next()
            .unwrap_or_else(|error| fatal(format!("failed to read a {table} row: {error}")))
        {
            payload.push(b'r');
            for index in 0..columns.len() {
                let value = row.get_ref(index).unwrap_or_else(|error| {
                    fatal(format!("failed to read {table} value: {error}"))
                });
                match value {
                    ValueRef::Null => payload.push(b'n'),
                    ValueRef::Integer(value) => {
                        payload.push(b'i');
                        payload.extend_from_slice(&value.to_le_bytes());
                    }
                    ValueRef::Real(value) => {
                        payload.push(b'f');
                        payload.extend_from_slice(&value.to_le_bytes());
                    }
                    ValueRef::Text(value) => append_tagged(&mut payload, b's', value),
                    ValueRef::Blob(value) => append_tagged(&mut payload, b'b', value),
                }
            }
        }
    }

    sha256_hex(&payload)
}

fn append_tagged(payload: &mut Vec<u8>, tag: u8, bytes: &[u8]) {
    payload.push(tag);
    payload.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    payload.extend_from_slice(bytes);
}

fn prepare<'a>(connection: &'a Connection, sql: &str) -> rusqlite::Statement<'a> {
    connection
        .prepare(sql)
        .unwrap_or_else(|error| fatal(format!("failed to prepare `{sql}`: {error}")))
}

fn query_code_pairs(connection: &Connection, sql: &str) -> Vec<(String, String)> {
    let mut statement = prepare(connection, sql);
    statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap_or_else(|error| fatal(format!("failed to run `{sql}`: {error}")))
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|error| fatal(format!("failed to read `{sql}`: {error}")))
}

fn query_single_column(connection: &Connection, sql: &str) -> Vec<String> {
    let mut statement = prepare(connection, sql);
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap_or_else(|error| fatal(format!("failed to run `{sql}`: {error}")))
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|error| fatal(format!("failed to read `{sql}`: {error}")))
}

fn quote_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn quote_string(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn parse_code(text: &str, kind: &str) -> u32 {
    let code = text
        .parse::<u32>()
        .unwrap_or_else(|_| fatal(format!("EPSG {kind} code {text:?} is not a number")));
    if code == NO_CODE {
        fatal(format!(
            "EPSG {kind} code 0 collides with the absent marker"
        ));
    }
    code
}

// ---------------------------------------------------------------------------
// definitions and coordinate operations
// ---------------------------------------------------------------------------

struct EpsgTables {
    units: BTreeMap<u32, UnitRecord<'static>>,
    ellipsoids: BTreeMap<u32, EllipsoidRecord<'static>>,
    prime_meridians: BTreeMap<u32, PrimeMeridianRecord<'static>>,
    datums: BTreeMap<u32, DatumRecord<'static>>,
    vertical_datums: BTreeMap<u32, VerticalDatumRecord<'static>>,
    engineering_datums: BTreeMap<u32, EngineeringDatumRecord<'static>>,
    coordinate_systems: BTreeMap<u32, CoordinateSystemRecord<'static>>,
    crs_definitions: BTreeMap<u32, CrsDefinitionRecord<'static>>,
    proj_compound_crs: BTreeMap<&'static str, ProjCompoundCrsRecord<'static>>,
    nkg_extents: BTreeMap<&'static str, NkgExtentRecord<'static>>,
    nkg_geodetic_crs: BTreeMap<&'static str, NkgGeodeticCrsRecord<'static>>,
    conversions: BTreeMap<u32, ConversionRecord<'static>>,
    current_operations: BTreeMap<OperationCode<'static>, OperationRecord<'static>>,
    deprecated_operations: BTreeMap<OperationCode<'static>, OperationRecord<'static>>,
    grid_alternatives: BTreeMap<&'static str, GridAlternativeRecord<'static>>,
    supersessions: Vec<SupersessionRecord>,
    authority_units: BTreeMap<ObjectCode<'static>, AuthorityUnitRecord<'static>>,
    authority_ellipsoids: BTreeMap<ObjectCode<'static>, AuthorityEllipsoidRecord<'static>>,
    authority_prime_meridians: BTreeMap<ObjectCode<'static>, AuthorityPrimeMeridianRecord<'static>>,
    authority_geodetic_datums: BTreeMap<ObjectCode<'static>, AuthorityGeodeticDatumRecord<'static>>,
    authority_vertical_datums: BTreeMap<ObjectCode<'static>, AuthorityVerticalDatumRecord<'static>>,
    authority_coordinate_systems:
        BTreeMap<ObjectCode<'static>, AuthorityCoordinateSystemRecord<'static>>,
    authority_conversions: BTreeMap<ObjectCode<'static>, AuthorityConversionRecord<'static>>,
    authority_crs: BTreeMap<AuthorityCode<'static>, AuthorityCrsRecord<'static>>,
    authority_extents: BTreeMap<AuthorityCode<'static>, AuthorityExtentRecord<'static>>,
    authority_preferences: Vec<AuthorityPreferenceRecord<'static>>,
    celestial_bodies: Vec<CelestialBodyRecord<'static>>,
    crs_deprecations: Vec<CrsDeprecationRecord<'static>>,
    geoid_models: Vec<GeoidModelRecord<'static>>,
}

#[derive(Clone, Copy)]
enum OperationStatus {
    Current,
    Deprecated,
}

fn load_epsg_tables(connection: &Connection) -> EpsgTables {
    let usages = |table: &str| load_usages(connection, table, EPSG);
    let proj_usages = |table: &str| load_usages(connection, table, PROJ);
    let nkg_usages = |table: &str| load_usages(connection, table, NKG);
    let esri_usages = |table: &str| load_usages(connection, table, ESRI);
    let ignf_usages = |table: &str| load_usages(connection, table, IGNF);
    let nrcan_usages = |table: &str| load_usages(connection, table, NRCAN);

    let mut crs_definitions = BTreeMap::new();
    let definitions = load_geodetic_crs(connection, &usages("geodetic_crs"))
        .into_iter()
        .chain(load_projected_crs(connection, &usages("projected_crs")))
        .chain(load_crs_on_datum(
            connection,
            "vertical_crs",
            &usages("vertical_crs"),
            |datum_code, coordinate_system_code| CrsDefinitionKind::Vertical {
                datum_code,
                coordinate_system_code,
            },
        ))
        .chain(load_crs_on_datum(
            connection,
            "engineering_crs",
            &usages("engineering_crs"),
            |datum_code, coordinate_system_code| CrsDefinitionKind::Engineering {
                datum_code,
                coordinate_system_code,
            },
        ))
        .chain(load_compound_crs(connection, &usages("compound_crs")));
    for definition in definitions {
        insert_unique(&mut crs_definitions, definition.code, definition, "CRS");
    }

    let mut current_operations = BTreeMap::new();
    let operations = [
        load_helmert_transformations(connection, EPSG, Current, &usages("helmert_transformation")),
        load_helmert_transformations(connection, PROJ, Current, &proj_usages("helmert_transformation")),
        load_grid_transformations(connection, EPSG, Current, &usages("grid_transformation")),
        load_grid_transformations(connection, PROJ, Current, &proj_usages("grid_transformation")),
        load_other_transformations(connection, EPSG, Current, &usages("other_transformation")),
        load_other_transformations(connection, PROJ, Current, &proj_usages("other_transformation")),
        load_helmert_transformations(connection, NKG, Current, &nkg_usages("helmert_transformation")),
        load_other_transformations(connection, NKG, Current, &nkg_usages("other_transformation")),
        load_concatenated_operations(connection, EPSG, Current, &usages("concatenated_operation")),
        load_concatenated_operations(connection, PROJ, Current, &proj_usages("concatenated_operation")),
        load_concatenated_operations(connection, NKG, Current, &nkg_usages("concatenated_operation")),
        load_helmert_transformations(connection, ESRI, Current, &esri_usages("helmert_transformation")),
        load_grid_transformations(connection, ESRI, Current, &esri_usages("grid_transformation")),
        load_other_transformations(connection, ESRI, Current, &esri_usages("other_transformation")),
        load_concatenated_operations(connection, ESRI, Current, &esri_usages("concatenated_operation")),
        load_helmert_transformations(connection, IGNF, Current, &ignf_usages("helmert_transformation")),
        load_grid_transformations(connection, IGNF, Current, &ignf_usages("grid_transformation")),
        load_other_transformations(connection, IGNF, Current, &ignf_usages("other_transformation")),
        load_concatenated_operations(connection, IGNF, Current, &ignf_usages("concatenated_operation")),
        load_grid_transformations(connection, NRCAN, Current, &nrcan_usages("grid_transformation")),
    ];
    for operation in operations.into_iter().flatten() {
        insert_unique(
            &mut current_operations,
            operation.code,
            operation,
            "coordinate operation",
        );
    }

    // EPSG is the only authority with deprecated operations in proj.db 9.9.0
    let mut deprecated_operations = BTreeMap::new();
    let operations = [
        load_helmert_transformations(
            connection,
            EPSG,
            Deprecated,
            &usages("helmert_transformation"),
        ),
        load_grid_transformations(connection, EPSG, Deprecated, &usages("grid_transformation")),
        load_other_transformations(connection, EPSG, Deprecated, &usages("other_transformation")),
        load_concatenated_operations(
            connection,
            EPSG,
            Deprecated,
            &usages("concatenated_operation"),
        ),
    ];
    for operation in operations.into_iter().flatten() {
        insert_unique(
            &mut deprecated_operations,
            operation.code,
            operation,
            "deprecated coordinate operation",
        );
    }

    EpsgTables {
        units: load_units(connection),
        ellipsoids: load_ellipsoids(connection),
        prime_meridians: load_prime_meridians(connection),
        datums: load_datums(connection, &usages("geodetic_datum")),
        vertical_datums: load_vertical_datums(connection, &usages("vertical_datum")),
        engineering_datums: load_engineering_datums(connection, &usages("engineering_datum")),
        coordinate_systems: load_coordinate_systems(connection),
        crs_definitions,
        proj_compound_crs: load_proj_compound_crs(connection, &proj_usages("compound_crs")),
        nkg_extents: load_nkg_extents(connection),
        nkg_geodetic_crs: load_nkg_geodetic_crs(
            connection,
            &nkg_usages("geodetic_crs"),
            &nkg_usages("geodetic_datum"),
        ),
        conversions: load_conversions(connection),
        current_operations,
        deprecated_operations,
        grid_alternatives: load_grid_alternatives(connection),
        supersessions: load_supersessions(connection),
        authority_units: load_authority_units(connection),
        authority_ellipsoids: load_authority_ellipsoids(connection),
        authority_prime_meridians: load_authority_prime_meridians(connection),
        authority_geodetic_datums: load_authority_geodetic_datums(connection),
        authority_vertical_datums: load_authority_vertical_datums(connection),
        authority_coordinate_systems: load_authority_coordinate_systems(connection),
        authority_conversions: load_authority_conversions(connection),
        authority_crs: load_authority_crs(connection),
        authority_extents: load_authority_extents(connection),
        authority_preferences: load_authority_preferences(connection),
        celestial_bodies: load_celestial_bodies(connection),
        crs_deprecations: load_crs_deprecations(connection),
        geoid_models: load_geoid_models(connection),
    }
}

const EPSG: &str = "EPSG";
const PROJ: &str = "PROJ";
const NKG: &str = "NKG";
const ESRI: &str = "ESRI";
const IGNF: &str = "IGNF";
const NRCAN: &str = "NRCAN";
// the authorities whose crs the registry holds next to EPSG, PROJ and NKG
const CRS_AUTHORITIES: [&str; 4] = ["ESRI", "IGNF", "IAU_2015", "OGC"];
// the authorities of the objects those crs reference, PROJ's coordinate systems and units included
const OBJECT_AUTHORITIES: [&str; 5] = ["ESRI", "IGNF", "IAU_2015", "OGC", "PROJ"];

fn sql_list(authorities: &[&str]) -> String {
    let quoted: Vec<String> = authorities.iter().map(|name| quote_string(name)).collect();
    format!("({})", quoted.join(", "))
}

fn authority_code(authority: &str, code: &'static str) -> AuthorityCode<'static> {
    AuthorityCode {
        authority: Authority::from_name(authority)
            .unwrap_or_else(|| fatal(format!("the registry holds no {authority} objects"))),
        code,
    }
}

fn object_code(authority: &str, code: &'static str) -> ObjectCode<'static> {
    match authority {
        EPSG => ObjectCode::Epsg(parse_code(code, "object")),
        PROJ => ObjectCode::Proj(code),
        other => ObjectCode::Authority(authority_code(other, code)),
    }
}

fn crs_code(authority: &str, code: &'static str) -> CrsCode<'static> {
    match authority {
        EPSG => CrsCode::Epsg(parse_code(code, "CRS")),
        PROJ => CrsCode::Proj(code),
        NKG => CrsCode::Nkg(code),
        other => CrsCode::Authority(authority_code(other, code)),
    }
}

type Usages = BTreeMap<String, Vec<Usage<'static>>>;

// keyed by the object code as proj.db's text, since proj's own codes are not numbers
fn load_usages(connection: &Connection, table: &str, authority: &str) -> Usages {
    // proj's createPropertiesSearchUsages orders domains by scope score, then by usage authority and code, and leaves out the PROJ unknown extent and scope that IAU_2015 objects use
    let sql = format!(
        "SELECT CAST(usage.object_code AS TEXT), usage.extent_auth_name,
                CAST(usage.extent_code AS TEXT), scope.scope
         FROM usage
         JOIN scope
           ON scope.auth_name = usage.scope_auth_name
          AND scope.code = usage.scope_code
         WHERE usage.object_table_name = {}
           AND usage.object_auth_name = {}
           AND NOT (usage.extent_auth_name = 'PROJ' AND usage.extent_code = 'EXTENT_UNKNOWN')
           AND NOT (usage.scope_auth_name = 'PROJ' AND usage.scope_code = 'SCOPE_UNKNOWN')
         ORDER BY usage.object_code,
                  CASE WHEN scope.scope LIKE '%large scale%' THEN 0 ELSE 1 END,
                  usage.auth_name,
                  CAST(usage.code AS TEXT),
                  usage.rowid",
        quote_string(table),
        quote_string(authority)
    );
    let mut usages = Usages::new();
    for_each_row(connection, &sql, |row| {
        let extent_code = column_text(row, 2);
        let extent_code = match column_text(row, 1) {
            EPSG => ExtentCode::Epsg(parse_code(extent_code, "extent")),
            NKG => ExtentCode::Nkg(extent_code),
            other => ExtentCode::Authority(authority_code(other, extent_code)),
        };
        usages
            .entry(column_text(row, 0).to_string())
            .or_default()
            .push(Usage {
                extent_code,
                scope: column_text(row, 3),
            });
    });
    usages
}

fn usages_of(usages: &Usages, code: &str) -> Vec<Usage<'static>> {
    usages.get(code).cloned().unwrap_or_default()
}

fn usages_by_authority(
    connection: &Connection,
    table: &str,
    authorities: &[&'static str],
) -> BTreeMap<&'static str, Usages> {
    authorities
        .iter()
        .map(|authority| (*authority, load_usages(connection, table, authority)))
        .collect()
}

const UNIT_KINDS_BY_NAME: [(&str, UnitKind); 4] = [
    ("length", UnitKind::Length),
    ("angle", UnitKind::Angle),
    ("scale", UnitKind::Scale),
    ("time", UnitKind::Time),
];

fn load_units(connection: &Connection) -> BTreeMap<u32, UnitRecord<'static>> {
    let mut units = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT code, name, type, conv_factor
         FROM unit_of_measure
         WHERE auth_name = 'EPSG'",
        |row| {
            let unit = UnitRecord {
                code: column_code(row, 0),
                name: column_text(row, 1),
                kind: named(&UNIT_KINDS_BY_NAME, column_text(row, 2), "unit type"),
                to_si_factor: column_optional_number(row, 3),
            };
            insert_unique(&mut units, unit.code, unit, "unit of measure");
        },
    );
    units
}

fn load_ellipsoids(connection: &Connection) -> BTreeMap<u32, EllipsoidRecord<'static>> {
    let mut ellipsoids = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT ellipsoid.code, ellipsoid.name, ellipsoid.semi_major_axis, uom_auth_name,
                uom_code, inv_flattening, semi_minor_axis, celestial_body.name
         FROM ellipsoid
         JOIN celestial_body ON celestial_body.auth_name = celestial_body_auth_name
             AND celestial_body.code = celestial_body_code
         WHERE ellipsoid.auth_name = 'EPSG'",
        |row| {
            let code = column_code(row, 0);
            let ellipsoid = EllipsoidRecord {
                code,
                name: column_text(row, 1),
                semi_major_axis: column_number(row, 2),
                unit_code: required_epsg_reference(row, 3),
                shape: read_ellipsoid_shape(row, 5, ObjectCode::Epsg(code)),
                celestial_body: column_text(row, 7),
            };
            insert_unique(&mut ellipsoids, code, ellipsoid, "ellipsoid");
        },
    );
    ellipsoids
}

fn load_prime_meridians(connection: &Connection) -> BTreeMap<u32, PrimeMeridianRecord<'static>> {
    let mut prime_meridians = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT code, name, longitude, uom_auth_name, uom_code
         FROM prime_meridian
         WHERE auth_name = 'EPSG'",
        |row| {
            let prime_meridian = PrimeMeridianRecord {
                code: column_code(row, 0),
                name: column_text(row, 1),
                longitude: column_number(row, 2),
                unit_code: required_epsg_reference(row, 3),
            };
            insert_unique(
                &mut prime_meridians,
                prime_meridian.code,
                prime_meridian,
                "prime meridian",
            );
        },
    );
    prime_meridians
}

fn load_ensemble_members(connection: &Connection, table: &str) -> BTreeMap<u32, Vec<u32>> {
    let mut members = BTreeMap::<u32, Vec<u32>>::new();
    for_each_row(
        connection,
        &format!(
            "SELECT ensemble_code, member_auth_name, member_code
             FROM {}
             WHERE ensemble_auth_name = 'EPSG'
             ORDER BY ensemble_code, sequence",
            quote_identifier(table)
        ),
        |row| {
            members
                .entry(column_code(row, 0))
                .or_default()
                .push(required_epsg_reference(row, 1));
        },
    );
    members
}

fn ensemble_of(
    code: u32,
    accuracy: Option<f64>,
    members: &mut BTreeMap<u32, Vec<u32>>,
) -> Option<DatumEnsemble> {
    match (accuracy, members.remove(&code)) {
        (Some(accuracy), Some(member_codes)) => Some(DatumEnsemble {
            accuracy,
            member_codes,
        }),
        (None, None) => None,
        _ => fatal(format!(
            "EPSG datum {code} needs both an ensemble accuracy and ensemble members, or neither"
        )),
    }
}

fn load_datums(connection: &Connection, usages: &Usages) -> BTreeMap<u32, DatumRecord<'static>> {
    let mut members = load_ensemble_members(connection, "geodetic_datum_ensemble_member");
    let mut datums = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT code, name, ellipsoid_auth_name, ellipsoid_code, prime_meridian_auth_name,
                prime_meridian_code, frame_reference_epoch, ensemble_accuracy, anchor_epoch,
                publication_date
         FROM geodetic_datum
         WHERE auth_name = 'EPSG'",
        |row| {
            let code = column_code(row, 0);
            let ensemble = ensemble_of(code, column_optional_number(row, 7), &mut members);
            let datum = DatumRecord {
                code,
                name: column_text(row, 1),
                ellipsoid_code: required_epsg_reference(row, 2),
                prime_meridian_code: required_epsg_reference(row, 4),
                publication_date: column_optional_text(row, 9),
                frame_reference_epoch: column_optional_number(row, 6),
                anchor_epoch: column_optional_number(row, 8),
                ensemble,
                usages: usages_of(usages, &code.to_string()),
            };
            insert_unique(&mut datums, code, datum, "datum");
        },
    );
    datums
}

fn load_vertical_datums(
    connection: &Connection,
    usages: &Usages,
) -> BTreeMap<u32, VerticalDatumRecord<'static>> {
    let mut members = load_ensemble_members(connection, "vertical_datum_ensemble_member");
    let mut datums = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT code, name, frame_reference_epoch, ensemble_accuracy, anchor_epoch
         FROM vertical_datum
         WHERE auth_name = 'EPSG'",
        |row| {
            let code = column_code(row, 0);
            let datum = VerticalDatumRecord {
                code,
                name: column_text(row, 1),
                frame_reference_epoch: column_optional_number(row, 2),
                anchor_epoch: column_optional_number(row, 4),
                ensemble: ensemble_of(code, column_optional_number(row, 3), &mut members),
                usages: usages_of(usages, &code.to_string()),
            };
            insert_unique(&mut datums, code, datum, "vertical datum");
        },
    );
    datums
}

fn load_engineering_datums(
    connection: &Connection,
    usages: &Usages,
) -> BTreeMap<u32, EngineeringDatumRecord<'static>> {
    let mut datums = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT code, name
         FROM engineering_datum
         WHERE auth_name = 'EPSG'",
        |row| {
            let code = column_code(row, 0);
            let datum = EngineeringDatumRecord {
                code,
                name: column_text(row, 1),
                usages: usages_of(usages, &code.to_string()),
            };
            insert_unique(&mut datums, code, datum, "engineering datum");
        },
    );
    datums
}

const COORDINATE_SYSTEM_KINDS_BY_NAME: [(&str, CoordinateSystemKind); 4] = [
    ("Cartesian", CoordinateSystemKind::Cartesian),
    ("ellipsoidal", CoordinateSystemKind::Ellipsoidal),
    ("vertical", CoordinateSystemKind::Vertical),
    ("spherical", CoordinateSystemKind::Spherical),
];

fn load_coordinate_systems(
    connection: &Connection,
) -> BTreeMap<u32, CoordinateSystemRecord<'static>> {
    let mut coordinate_systems = BTreeMap::<u32, CoordinateSystemRecord<'static>>::new();
    let mut dimensions = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT coordinate_system.code, coordinate_system.type, coordinate_system.dimension,
                axis.coordinate_system_order, axis.name, axis.abbrev, axis.orientation,
                axis.uom_auth_name, axis.uom_code
         FROM coordinate_system
         JOIN axis
           ON axis.coordinate_system_auth_name = coordinate_system.auth_name
          AND axis.coordinate_system_code = coordinate_system.code
         WHERE coordinate_system.auth_name = 'EPSG'
           AND coordinate_system.type IN ('Cartesian', 'ellipsoidal', 'vertical')
         ORDER BY coordinate_system.code, axis.coordinate_system_order",
        |row| {
            let code = column_code(row, 0);
            dimensions.insert(code, column_usize(row, 2));
            let coordinate_system =
                coordinate_systems
                    .entry(code)
                    .or_insert_with(|| CoordinateSystemRecord {
                        code,
                        kind: named(
                            &COORDINATE_SYSTEM_KINDS_BY_NAME,
                            column_text(row, 1),
                            "coordinate system type",
                        ),
                        axes: Vec::new(),
                    });
            if column_usize(row, 3) != coordinate_system.axes.len() + 1 {
                fatal(format!("EPSG coordinate system {code} skips an axis order"));
            }
            coordinate_system.axes.push(Axis {
                name: column_text(row, 4),
                abbreviation: column_text(row, 5),
                orientation: column_text(row, 6),
                unit_code: required_epsg_reference(row, 7),
            });
        },
    );
    for (code, coordinate_system) in &coordinate_systems {
        if dimensions[code] != coordinate_system.axes.len() {
            fatal(format!(
                "EPSG coordinate system {code} has {} axes for dimension {}",
                coordinate_system.axes.len(),
                dimensions[code]
            ));
        }
    }
    coordinate_systems
}

const GEODETIC_CRS_TYPES_BY_NAME: [(&str, GeodeticCrsType); 4] = [
    ("geographic 2D", GeodeticCrsType::Geographic2D),
    ("geographic 3D", GeodeticCrsType::Geographic3D),
    ("geocentric", GeodeticCrsType::Geocentric),
    ("other", GeodeticCrsType::Other),
];

fn remarks_column(row: &Row<'_>, column: usize) -> Option<&'static str> {
    // proj's createPropertiesSearchUsages sets no remarks for an empty description
    column_optional_text(row, column).filter(|remarks| !remarks.is_empty())
}

fn load_geodetic_crs(connection: &Connection, usages: &Usages) -> Vec<CrsDefinitionRecord<'static>> {
    let mut definitions = Vec::new();
    for_each_row(
        connection,
        "SELECT code, type, coordinate_system_auth_name, coordinate_system_code,
                datum_auth_name, datum_code, description
         FROM geodetic_crs
         WHERE auth_name = 'EPSG'",
        |row| {
            let code = column_code(row, 0);
            definitions.push(CrsDefinitionRecord {
                code,
                kind: CrsDefinitionKind::Geodetic {
                    geodetic_type: named(
                        &GEODETIC_CRS_TYPES_BY_NAME,
                        column_text(row, 1),
                        "geodetic CRS type",
                    ),
                    datum_code: required_epsg_reference(row, 4),
                    coordinate_system_code: required_epsg_reference(row, 2),
                },
                remarks: remarks_column(row, 6),
                usages: usages_of(usages, &code.to_string()),
            });
        },
    );
    definitions
}

fn load_projected_crs(connection: &Connection, usages: &Usages) -> Vec<CrsDefinitionRecord<'static>> {
    let mut definitions = Vec::new();
    for_each_row(
        connection,
        "SELECT code, coordinate_system_auth_name, coordinate_system_code,
                geodetic_crs_auth_name, geodetic_crs_code, conversion_auth_name,
                conversion_code, description
         FROM projected_crs
         WHERE auth_name = 'EPSG'",
        |row| {
            let code = column_code(row, 0);
            definitions.push(CrsDefinitionRecord {
                code,
                kind: CrsDefinitionKind::Projected {
                    base_crs_code: required_epsg_reference(row, 3),
                    conversion_code: required_epsg_reference(row, 5),
                    coordinate_system_code: required_epsg_reference(row, 1),
                },
                remarks: remarks_column(row, 7),
                usages: usages_of(usages, &code.to_string()),
            });
        },
    );
    definitions
}

fn load_crs_on_datum(
    connection: &Connection,
    table: &str,
    usages: &Usages,
    kind_of: impl Fn(u32, u32) -> CrsDefinitionKind,
) -> Vec<CrsDefinitionRecord<'static>> {
    let mut definitions = Vec::new();
    for_each_row(
        connection,
        &format!(
            "SELECT code, coordinate_system_auth_name, coordinate_system_code,
                    datum_auth_name, datum_code, description
             FROM {}
             WHERE auth_name = 'EPSG'",
            quote_identifier(table)
        ),
        |row| {
            let code = column_code(row, 0);
            definitions.push(CrsDefinitionRecord {
                code,
                kind: kind_of(
                    required_epsg_reference(row, 3),
                    required_epsg_reference(row, 1),
                ),
                remarks: remarks_column(row, 5),
                usages: usages_of(usages, &code.to_string()),
            });
        },
    );
    definitions
}

fn load_proj_compound_crs(
    connection: &Connection,
    usages: &Usages,
) -> BTreeMap<&'static str, ProjCompoundCrsRecord<'static>> {
    let mut definitions = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT code, name, horiz_crs_auth_name, horiz_crs_code, vertical_crs_auth_name,
                vertical_crs_code
         FROM compound_crs
         WHERE auth_name = 'PROJ' AND deprecated = 0",
        |row| {
            let code = column_text(row, 0);
            let definition = ProjCompoundCrsRecord {
                code,
                name: column_text(row, 1),
                horizontal_crs_code: required_epsg_reference(row, 2),
                vertical_crs_code: required_epsg_reference(row, 4),
                usages: usages_of(usages, code),
            };
            insert_unique(&mut definitions, code, definition, "PROJ compound CRS");
        },
    );
    definitions
}

fn load_nkg_extents(connection: &Connection) -> BTreeMap<&'static str, NkgExtentRecord<'static>> {
    let mut extents = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT code, description, west_lon, south_lat, east_lon, north_lat
         FROM extent
         WHERE auth_name = 'NKG' AND deprecated = 0",
        |row| {
            let code = column_text(row, 0);
            let extent = NkgExtentRecord {
                code,
                description: column_text(row, 1),
                west: column_number(row, 2),
                south: column_number(row, 3),
                east: column_number(row, 4),
                north: column_number(row, 5),
            };
            insert_unique(&mut extents, code, extent, "NKG area of use");
        },
    );
    extents
}

fn load_nkg_geodetic_crs(
    connection: &Connection,
    usages: &Usages,
    datum_usages: &Usages,
) -> BTreeMap<&'static str, NkgGeodeticCrsRecord<'static>> {
    let mut definitions = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT crs.code, crs.name, crs.description, crs.type,
                crs.coordinate_system_auth_name, crs.coordinate_system_code,
                crs.datum_auth_name, crs.datum_code, datum.name,
                datum.ellipsoid_auth_name, datum.ellipsoid_code,
                datum.prime_meridian_auth_name, datum.prime_meridian_code,
                datum.frame_reference_epoch, datum.anchor_epoch, datum.ensemble_accuracy,
                datum.publication_date
         FROM geodetic_crs crs
         LEFT JOIN geodetic_datum datum
           ON datum.auth_name = crs.datum_auth_name
          AND datum.code = crs.datum_code
         WHERE crs.auth_name = 'NKG' AND crs.deprecated = 0",
        |row| {
            let code = column_text(row, 0);
            if column_text(row, 6) != NKG || column_optional_text(row, 8).is_none() {
                fatal(format!(
                    "NKG CRS {code} is on datum {}:{}, and the registry holds NKG CRSs on NKG datums proj.db has only",
                    column_text(row, 6),
                    column_text(row, 7)
                ));
            }
            if column_optional_number(row, 15).is_some() {
                fatal(format!(
                    "NKG CRS {code} is on a datum ensemble, which the registry does not hold for NKG"
                ));
            }
            let datum_code = column_text(row, 7);
            let definition = NkgGeodeticCrsRecord {
                code,
                name: column_text(row, 1),
                remarks: remarks_column(row, 2),
                geodetic_type: named(
                    &GEODETIC_CRS_TYPES_BY_NAME,
                    column_text(row, 3),
                    "geodetic CRS type",
                ),
                coordinate_system_code: required_epsg_reference(row, 4),
                datum: NkgDatum {
                    code: datum_code,
                    name: column_text(row, 8),
                    ellipsoid_code: required_epsg_reference(row, 9),
                    prime_meridian_code: required_epsg_reference(row, 11),
                    publication_date: column_optional_text(row, 16),
                    frame_reference_epoch: column_optional_number(row, 13),
                    anchor_epoch: column_optional_number(row, 14),
                    usages: usages_of(datum_usages, datum_code),
                },
                usages: usages_of(usages, code),
            };
            insert_unique(&mut definitions, code, definition, "NKG geodetic CRS");
        },
    );
    definitions
}

fn load_compound_crs(connection: &Connection, usages: &Usages) -> Vec<CrsDefinitionRecord<'static>> {
    let mut definitions = Vec::new();
    for_each_row(
        connection,
        "SELECT code, horiz_crs_auth_name, horiz_crs_code, vertical_crs_auth_name,
                vertical_crs_code, description
         FROM compound_crs
         WHERE auth_name = 'EPSG'",
        |row| {
            let code = column_code(row, 0);
            definitions.push(CrsDefinitionRecord {
                code,
                kind: CrsDefinitionKind::Compound {
                    horizontal_crs_code: required_epsg_reference(row, 1),
                    vertical_crs_code: required_epsg_reference(row, 3),
                },
                remarks: remarks_column(row, 5),
                usages: usages_of(usages, &code.to_string()),
            });
        },
    );
    definitions
}

const PARAMETER_COLUMN_COUNT: usize = 6;
const CONVERSION_PARAMETER_SLOTS: usize = 7;
const GRID_TRANSFORMATION_PARAMETER_SLOTS: usize = 2;
const OTHER_TRANSFORMATION_PARAMETER_SLOTS: usize = 9;

fn parameter_columns(slot_count: usize) -> String {
    (1..=slot_count)
        .map(|slot| {
            format!(
                "param{slot}_auth_name, param{slot}_code, param{slot}_name, param{slot}_value, \
                 param{slot}_uom_auth_name, param{slot}_uom_code"
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn read_parameters(
    row: &Row<'_>,
    first_index: usize,
    slot_count: usize,
) -> Vec<ParameterValue<'static>> {
    (0..slot_count)
        .filter_map(|slot| {
            let index = first_index + slot * PARAMETER_COLUMN_COUNT;
            Some(ParameterValue {
                code: epsg_reference(row, index)?,
                name: column_text(row, index + 2),
                value: column_number(row, index + 3),
                unit_code: required_epsg_reference(row, index + 4),
            })
        })
        .collect()
}

fn read_method(row: &Row<'_>, authority_index: usize) -> OperationMethod<'static> {
    OperationMethod {
        code: required_epsg_reference(row, authority_index),
        name: column_text(row, authority_index + 2),
    }
}

fn load_conversions(connection: &Connection) -> BTreeMap<u32, ConversionRecord<'static>> {
    let sql = format!(
        "SELECT code, name, method_auth_name, method_code, method_name, {}
         FROM conversion
         WHERE auth_name = 'EPSG'",
        parameter_columns(CONVERSION_PARAMETER_SLOTS)
    );
    let mut conversions = BTreeMap::new();
    for_each_row(connection, &sql, |row| {
        let conversion = ConversionRecord {
            code: column_code(row, 0),
            name: column_text(row, 1),
            method: read_method(row, 2),
            parameters: read_parameters(row, 5, CONVERSION_PARAMETER_SLOTS),
        };
        insert_unique(&mut conversions, conversion.code, conversion, "conversion");
    });
    conversions
}

const OPERATION_COLUMNS: &str = "code, name, source_crs_auth_name, source_crs_code, \
     target_crs_auth_name, target_crs_code, accuracy";

fn operations_of(authority: &str, status: OperationStatus) -> String {
    let deprecated = match status {
        Current => 0,
        Deprecated => 1,
    };
    format!(
        "auth_name = {} AND deprecated = {deprecated}",
        quote_string(authority)
    )
}

fn operation_code(row: &Row<'_>, authority: &str) -> OperationCode<'static> {
    match authority {
        EPSG => OperationCode::Epsg(column_code(row, 0)),
        PROJ => OperationCode::Proj(column_text(row, 0)),
        NKG => OperationCode::Nkg(column_text(row, 0)),
        other => OperationCode::Authority(authority_code(other, column_code_text(row, 0))),
    }
}

fn read_operation(
    row: &Row<'_>,
    authority: &str,
    usages: &Usages,
    kind: OperationKind<'static>,
) -> OperationRecord<'static> {
    let code = operation_code(row, authority);
    let remarks_index = row
        .as_ref()
        .column_index("description")
        .unwrap_or_else(|error| fatal(format!("operation {code} query: {error}")));
    OperationRecord {
        code,
        name: column_text(row, 1),
        remarks: remarks_column(row, remarks_index),
        source_crs_code: operation_crs_code(row, 2),
        target_crs_code: operation_crs_code(row, 4),
        accuracy: column_optional_number(row, 6),
        usages: usages_of(usages, &code.code_text()),
        kind,
    }
}

fn operation_crs_code(row: &Row<'_>, authority_index: usize) -> CrsCode<'static> {
    crs_code(
        column_text(row, authority_index),
        column_code_text(row, authority_index + 1),
    )
}

fn read_optional_vector(row: &Row<'_>, first_index: usize) -> Option<MeasuredVector> {
    let values = [
        column_optional_number(row, first_index),
        column_optional_number(row, first_index + 1),
        column_optional_number(row, first_index + 2),
    ];
    match (values, epsg_reference(row, first_index + 3)) {
        ([Some(x), Some(y), Some(z)], Some(unit_code)) => Some(MeasuredVector {
            values: [x, y, z],
            unit_code,
        }),
        ([None, None, None], None) => None,
        _ => fatal(format!(
            "proj.db {} is set for only some of its axes or has no unit",
            column_name(row, first_index)
        )),
    }
}

fn read_optional_measure(row: &Row<'_>, first_index: usize) -> Option<Measure> {
    match (
        column_optional_number(row, first_index),
        epsg_reference(row, first_index + 1),
    ) {
        (Some(value), Some(unit_code)) => Some(Measure { value, unit_code }),
        (None, None) => None,
        _ => fatal(format!(
            "proj.db {} and its unit are not both set",
            column_name(row, first_index)
        )),
    }
}

fn load_helmert_transformations(
    connection: &Connection,
    authority: &str,
    status: OperationStatus,
    usages: &Usages,
) -> Vec<OperationRecord<'static>> {
    let sql = format!(
        "SELECT {OPERATION_COLUMNS}, method_auth_name, method_code, method_name,
                tx, ty, tz, translation_uom_auth_name, translation_uom_code,
                rx, ry, rz, rotation_uom_auth_name, rotation_uom_code,
                scale_difference, scale_difference_uom_auth_name, scale_difference_uom_code,
                rate_tx, rate_ty, rate_tz, rate_translation_uom_auth_name,
                rate_translation_uom_code,
                rate_rx, rate_ry, rate_rz, rate_rotation_uom_auth_name, rate_rotation_uom_code,
                rate_scale_difference, rate_scale_difference_uom_auth_name,
                rate_scale_difference_uom_code,
                epoch, epoch_uom_auth_name, epoch_uom_code,
                px, py, pz, pivot_uom_auth_name, pivot_uom_code, description
         FROM helmert_transformation
         WHERE {}",
        operations_of(authority, status)
    );
    let mut operations = Vec::new();
    for_each_row(connection, &sql, |row| {
        let translation = read_optional_vector(row, 10).unwrap_or_else(|| {
            fatal(format!(
                "Helmert transformation {} has no translation",
                operation_code(row, authority)
            ))
        });
        let parameters = HelmertParameters {
            method: read_method(row, 7),
            translation,
            rotation: read_optional_vector(row, 15),
            scale_difference: read_optional_measure(row, 20),
            rate_translation: read_optional_vector(row, 23),
            rate_rotation: read_optional_vector(row, 28),
            rate_scale_difference: read_optional_measure(row, 33),
            epoch: read_optional_measure(row, 36),
            pivot: read_optional_vector(row, 39),
        };
        operations.push(read_operation(
            row,
            authority,
            usages,
            OperationKind::HelmertTransformation(Box::new(parameters)),
        ));
    });
    operations
}

fn read_optional_grid(row: &Row<'_>, first_index: usize) -> Option<GridFileReference<'static>> {
    Some(GridFileReference {
        parameter_code: epsg_reference(row, first_index)?,
        parameter_name: column_text(row, first_index + 2),
        file_name: column_text(row, first_index + 3),
    })
}

fn load_grid_transformations(
    connection: &Connection,
    authority: &str,
    status: OperationStatus,
    usages: &Usages,
) -> Vec<OperationRecord<'static>> {
    let sql = format!(
        "SELECT {OPERATION_COLUMNS}, method_auth_name, method_code, method_name,
                grid_param_auth_name, grid_param_code, grid_param_name, grid_name,
                grid2_param_auth_name, grid2_param_code, grid2_param_name, grid2_name,
                interpolation_crs_auth_name, interpolation_crs_code, {}, description
         FROM grid_transformation
         WHERE {}",
        parameter_columns(GRID_TRANSFORMATION_PARAMETER_SLOTS),
        operations_of(authority, status)
    );
    let mut operations = Vec::new();
    for_each_row(connection, &sql, |row| {
        let parameters = TransformationParameters {
            method: read_method(row, 7),
            parameters: read_parameters(row, 20, GRID_TRANSFORMATION_PARAMETER_SLOTS),
            grids: [read_optional_grid(row, 10), read_optional_grid(row, 14)]
                .into_iter()
                .flatten()
                .collect(),
            interpolation_crs_code: epsg_reference(row, 18),
        };
        operations.push(read_operation(
            row,
            authority,
            usages,
            OperationKind::GridTransformation(parameters),
        ));
    });
    operations
}

fn load_other_transformations(
    connection: &Connection,
    authority: &str,
    status: OperationStatus,
    usages: &Usages,
) -> Vec<OperationRecord<'static>> {
    // proj refuses EPSG:10095, 10096 and 10097 with "non double value", since their parameter values are null in proj.db
    let sql = format!(
        "SELECT {OPERATION_COLUMNS}, method_auth_name, method_code, method_name,
                grid_param_auth_name, grid_param_code, grid_param_name, grid_name,
                interpolation_crs_auth_name, interpolation_crs_code, {}, description
         FROM other_transformation
         WHERE {} AND NOT (deprecated = 1 AND param1_code IS NOT NULL AND param1_value IS NULL)",
        parameter_columns(OTHER_TRANSFORMATION_PARAMETER_SLOTS),
        operations_of(authority, status)
    );
    let mut operations = Vec::new();
    for_each_row(connection, &sql, |row| {
        if column_text(row, 7) == PROJ && column_text(row, 8) == "PROJString" {
            let has_parameters = !read_parameters(row, 16, OTHER_TRANSFORMATION_PARAMETER_SLOTS)
                .is_empty()
                || read_optional_grid(row, 10).is_some()
                || epsg_reference(row, 14).is_some();
            if has_parameters {
                fatal(format!(
                    "PROJ string operation {} has parameters, grids or an interpolation CRS, which factory.cpp leaves out",
                    operation_code(row, authority)
                ));
            }
            operations.push(read_operation(
                row,
                authority,
                usages,
                OperationKind::ProjStringTransformation(column_text(row, 9)),
            ));
            return;
        }
        let parameters = TransformationParameters {
            method: read_method(row, 7),
            parameters: read_parameters(row, 16, OTHER_TRANSFORMATION_PARAMETER_SLOTS),
            grids: read_optional_grid(row, 10).into_iter().collect(),
            interpolation_crs_code: epsg_reference(row, 14),
        };
        operations.push(read_operation(
            row,
            authority,
            usages,
            OperationKind::OtherTransformation(parameters),
        ));
    });
    operations
}

fn load_concatenated_operations(
    connection: &Connection,
    authority: &str,
    status: OperationStatus,
    usages: &Usages,
) -> Vec<OperationRecord<'static>> {
    let mut steps_by_operation = BTreeMap::<String, Vec<OperationStep<'static>>>::new();
    let steps_sql = format!(
        "SELECT CAST(step.operation_code AS TEXT), step.step_auth_name,
                CAST(step.step_code AS TEXT), step.step_direction, step_object.type
         FROM concatenated_operation_step step
         LEFT JOIN coordinate_operation_with_conversion_view step_object
           ON step_object.auth_name = step.step_auth_name
          AND step_object.code = step.step_code
         WHERE step.operation_auth_name = {}
         ORDER BY step.operation_code, step.step_number",
        quote_string(authority)
    );
    for_each_row(connection, &steps_sql, |row| {
        let operation_code = column_text(row, 0);
        let step_authority = column_text(row, 1);
        let step_code = column_text(row, 2);
        let direction = match column_optional_text(row, 3) {
            None => None,
            Some("forward") => Some(StepDirection::Forward),
            Some("reverse") => Some(StepDirection::Reverse),
            Some(other) => fatal(format!(
                "{authority} concatenated operation {operation_code} gives step {step_authority}:{step_code} the direction {other:?}"
            )),
        };
        let reference = match (column_optional_text(row, 4), step_authority) {
            (Some("conversion"), EPSG) => {
                StepReference::Conversion(parse_code(step_code, "conversion"))
            }
            (Some(_), EPSG) => {
                StepReference::Operation(OperationCode::Epsg(parse_code(step_code, "operation")))
            }
            (Some(step_type), PROJ) if step_type != "conversion" => {
                StepReference::Operation(OperationCode::Proj(step_code))
            }
            (Some(step_type), NKG) if step_type != "conversion" => {
                StepReference::Operation(OperationCode::Nkg(step_code))
            }
            (Some(step_type), ESRI | IGNF) if step_type != "conversion" => {
                StepReference::Operation(OperationCode::Authority(authority_code(
                    step_authority,
                    step_code,
                )))
            }
            (Some(_), _) => fatal(format!(
                "{authority} concatenated operation {operation_code} names step {step_authority}:{step_code}, which the registry cannot hold"
            )),
            (None, _) => fatal(format!(
                "{authority} concatenated operation {operation_code} names step {step_authority}:{step_code}, which proj.db does not have"
            )),
        };
        steps_by_operation
            .entry(operation_code.to_string())
            .or_default()
            .push(OperationStep {
                reference,
                direction,
            });
    });

    let sql = format!(
        "SELECT {OPERATION_COLUMNS}, description
         FROM concatenated_operation
         WHERE {}",
        operations_of(authority, status)
    );
    let mut operations = Vec::new();
    for_each_row(connection, &sql, |row| {
        let code = operation_code(row, authority);
        let steps = steps_by_operation
            .remove(&code.code_text())
            .unwrap_or_else(|| fatal(format!("concatenated operation {code} has no steps")));
        operations.push(read_operation(
            row,
            authority,
            usages,
            OperationKind::ConcatenatedOperation(steps),
        ));
    });
    operations
}

fn load_grid_alternatives(
    connection: &Connection,
) -> BTreeMap<&'static str, GridAlternativeRecord<'static>> {
    let mut alternatives = BTreeMap::new();
    for_each_row(
        connection,
        "SELECT original_grid_name, proj_grid_name, old_proj_grid_name, proj_grid_format,
                proj_method, inverse_direction, url, open_license, direct_download
         FROM grid_alternatives",
        |row| {
            let alternative = GridAlternativeRecord {
                original_name: column_text(row, 0),
                // proj.db stores an empty name for grids the cdn does not carry
                proj_grid_name: Some(column_text(row, 1)).filter(|name| !name.is_empty()),
                old_proj_grid_name: column_optional_text(row, 2),
                format: column_text(row, 3),
                proj_method: column_text(row, 4),
                inverse_direction: column_flag(row, 5),
                url: column_optional_text(row, 6),
                open_license: column_optional_flag(row, 7) == Some(true),
                direct_download: column_optional_flag(row, 8) == Some(true),
            };
            insert_unique(
                &mut alternatives,
                alternative.original_name,
                alternative,
                "grid alternative",
            );
        },
    );
    alternatives
}

fn load_supersessions(connection: &Connection) -> Vec<SupersessionRecord> {
    let mut supersessions = Vec::new();
    for_each_row(
        connection,
        "SELECT superseded_code, replacement_code, same_source_target_crs
         FROM supersession
         WHERE superseded_auth_name = 'EPSG' AND replacement_auth_name = 'EPSG'",
        |row| {
            supersessions.push(SupersessionRecord {
                superseded_code: column_code(row, 0),
                replacement_code: column_code(row, 1),
                same_source_target_crs: column_flag(row, 2),
            });
        },
    );
    supersessions.sort_by_key(|supersession| {
        (
            supersession.superseded_code,
            supersession.replacement_code,
            supersession.same_source_target_crs,
        )
    });
    supersessions.dedup();
    supersessions
}

fn object_reference(row: &Row<'_>, authority_index: usize) -> Option<ObjectCode<'static>> {
    match (
        column_optional_text(row, authority_index),
        column_value(row, authority_index + 1),
    ) {
        (None, ValueRef::Null) => None,
        (Some(authority), ValueRef::Integer(_) | ValueRef::Text(_)) => Some(object_code(
            authority,
            column_code_text(row, authority_index + 1),
        )),
        _ => fatal(format!(
            "proj.db {} and its code are not both set",
            column_name(row, authority_index)
        )),
    }
}

fn required_object_reference(row: &Row<'_>, authority_index: usize) -> ObjectCode<'static> {
    required(object_reference(row, authority_index), row, authority_index)
}

fn row_object_code(row: &Row<'_>) -> ObjectCode<'static> {
    object_code(column_text(row, 0), column_code_text(row, 1))
}

fn read_ellipsoid_shape(
    row: &Row<'_>,
    inverse_flattening_index: usize,
    code: impl std::fmt::Display,
) -> EllipsoidShape {
    match (
        column_optional_number(row, inverse_flattening_index),
        column_optional_number(row, inverse_flattening_index + 1),
    ) {
        (Some(inverse_flattening), None) => EllipsoidShape::InverseFlattening(inverse_flattening),
        (None, Some(semi_minor_axis)) => EllipsoidShape::SemiMinorAxis(semi_minor_axis),
        _ => fatal(format!(
            "ellipsoid {code} needs exactly one of inverse flattening and semi-minor axis"
        )),
    }
}

fn load_authority_units(
    connection: &Connection,
) -> BTreeMap<ObjectCode<'static>, AuthorityUnitRecord<'static>> {
    let mut units = BTreeMap::new();
    for_each_row(
        connection,
        &format!(
            "SELECT auth_name, code, name, type, conv_factor
             FROM unit_of_measure
             WHERE auth_name IN {}",
            sql_list(&OBJECT_AUTHORITIES)
        ),
        |row| {
            let unit = AuthorityUnitRecord {
                code: row_object_code(row),
                name: column_text(row, 2),
                kind: named(&UNIT_KINDS_BY_NAME, column_text(row, 3), "unit type"),
                to_si_factor: column_optional_number(row, 4),
            };
            insert_unique(&mut units, unit.code, unit, "unit of measure");
        },
    );
    units
}

fn load_authority_ellipsoids(
    connection: &Connection,
) -> BTreeMap<ObjectCode<'static>, AuthorityEllipsoidRecord<'static>> {
    let mut ellipsoids = BTreeMap::new();
    for_each_row(
        connection,
        &format!(
            "SELECT ellipsoid.auth_name, ellipsoid.code, ellipsoid.name,
                    ellipsoid.semi_major_axis, uom_auth_name, uom_code, inv_flattening,
                    semi_minor_axis, celestial_body.name
             FROM ellipsoid
             JOIN celestial_body ON celestial_body.auth_name = celestial_body_auth_name
                 AND celestial_body.code = celestial_body_code
             WHERE ellipsoid.auth_name IN {}",
            sql_list(&OBJECT_AUTHORITIES)
        ),
        |row| {
            let code = row_object_code(row);
            let ellipsoid = AuthorityEllipsoidRecord {
                code,
                name: column_text(row, 2),
                semi_major_axis: column_number(row, 3),
                unit_code: required_object_reference(row, 4),
                shape: read_ellipsoid_shape(row, 6, code),
                celestial_body: column_text(row, 8),
            };
            insert_unique(&mut ellipsoids, code, ellipsoid, "ellipsoid");
        },
    );
    ellipsoids
}

fn load_authority_prime_meridians(
    connection: &Connection,
) -> BTreeMap<ObjectCode<'static>, AuthorityPrimeMeridianRecord<'static>> {
    let mut prime_meridians = BTreeMap::new();
    for_each_row(
        connection,
        &format!(
            "SELECT auth_name, code, name, longitude, uom_auth_name, uom_code
             FROM prime_meridian
             WHERE auth_name IN {}",
            sql_list(&OBJECT_AUTHORITIES)
        ),
        |row| {
            let prime_meridian = AuthorityPrimeMeridianRecord {
                code: row_object_code(row),
                name: column_text(row, 2),
                longitude: column_number(row, 3),
                unit_code: required_object_reference(row, 4),
            };
            insert_unique(
                &mut prime_meridians,
                prime_meridian.code,
                prime_meridian,
                "prime meridian",
            );
        },
    );
    prime_meridians
}

fn reject_ensemble(row: &Row<'_>, accuracy_index: usize) {
    if column_optional_number(row, accuracy_index).is_some() {
        fatal(format!(
            "datum {} is an ensemble, which the registry holds for EPSG only",
            row_object_code(row)
        ));
    }
}

fn load_authority_geodetic_datums(
    connection: &Connection,
) -> BTreeMap<ObjectCode<'static>, AuthorityGeodeticDatumRecord<'static>> {
    let usages = usages_by_authority(connection, "geodetic_datum", &OBJECT_AUTHORITIES);
    let mut datums = BTreeMap::new();
    for_each_row(
        connection,
        &format!(
            "SELECT auth_name, code, name, ellipsoid_auth_name, ellipsoid_code,
                    prime_meridian_auth_name, prime_meridian_code, frame_reference_epoch,
                    ensemble_accuracy, anchor, anchor_epoch
             FROM geodetic_datum
             WHERE auth_name IN {}",
            sql_list(&OBJECT_AUTHORITIES)
        ),
        |row| {
            reject_ensemble(row, 8);
            let code = row_object_code(row);
            let datum = AuthorityGeodeticDatumRecord {
                code,
                name: column_text(row, 2),
                ellipsoid_code: required_object_reference(row, 3),
                prime_meridian_code: required_object_reference(row, 5),
                frame_reference_epoch: column_optional_number(row, 7),
                // proj's createGeodeticDatumOrEnsemble sets no anchor for an empty one
                anchor: column_optional_text(row, 9).filter(|anchor| !anchor.is_empty()),
                anchor_epoch: column_optional_number(row, 10),
                usages: usages_of(
                    &usages[column_text(row, 0)],
                    &code.code_text(),
                ),
            };
            insert_unique(&mut datums, code, datum, "geodetic datum");
        },
    );
    datums
}

fn load_authority_vertical_datums(
    connection: &Connection,
) -> BTreeMap<ObjectCode<'static>, AuthorityVerticalDatumRecord<'static>> {
    let usages = usages_by_authority(connection, "vertical_datum", &OBJECT_AUTHORITIES);
    let mut datums = BTreeMap::new();
    for_each_row(
        connection,
        &format!(
            "SELECT auth_name, code, name, frame_reference_epoch, ensemble_accuracy,
                    anchor_epoch
             FROM vertical_datum
             WHERE auth_name IN {}",
            sql_list(&OBJECT_AUTHORITIES)
        ),
        |row| {
            reject_ensemble(row, 4);
            let code = row_object_code(row);
            let datum = AuthorityVerticalDatumRecord {
                code,
                name: column_text(row, 2),
                frame_reference_epoch: column_optional_number(row, 3),
                anchor_epoch: column_optional_number(row, 5),
                usages: usages_of(
                    &usages[column_text(row, 0)],
                    &code.code_text(),
                ),
            };
            insert_unique(&mut datums, code, datum, "vertical datum");
        },
    );
    datums
}

fn load_authority_coordinate_systems(
    connection: &Connection,
) -> BTreeMap<ObjectCode<'static>, AuthorityCoordinateSystemRecord<'static>> {
    let mut coordinate_systems =
        BTreeMap::<ObjectCode<'static>, AuthorityCoordinateSystemRecord<'static>>::new();
    let mut dimensions = BTreeMap::new();
    for_each_row(
        connection,
        &format!(
            "SELECT coordinate_system.auth_name, coordinate_system.code, coordinate_system.type,
                    coordinate_system.dimension, axis.coordinate_system_order, axis.name,
                    axis.abbrev, axis.orientation, axis.uom_auth_name, axis.uom_code
             FROM coordinate_system
             JOIN axis
               ON axis.coordinate_system_auth_name = coordinate_system.auth_name
              AND axis.coordinate_system_code = coordinate_system.code
             WHERE coordinate_system.auth_name IN {}
               AND coordinate_system.type IN ('Cartesian', 'ellipsoidal', 'vertical', 'spherical')
             ORDER BY coordinate_system.auth_name, coordinate_system.code,
                      axis.coordinate_system_order",
            sql_list(&OBJECT_AUTHORITIES)
        ),
        |row| {
            let code = row_object_code(row);
            dimensions.insert(code, column_usize(row, 3));
            let coordinate_system =
                coordinate_systems
                    .entry(code)
                    .or_insert_with(|| AuthorityCoordinateSystemRecord {
                        code,
                        kind: named(
                            &COORDINATE_SYSTEM_KINDS_BY_NAME,
                            column_text(row, 2),
                            "coordinate system type",
                        ),
                        axes: Vec::new(),
                    });
            // proj.db 9.9.0 gives PROJ:ENh two axes of order 2, and factory.cpp createCoordinateSystem takes the axes in query order unchecked
            coordinate_system.axes.push(AuthorityAxis {
                name: column_text(row, 5),
                abbreviation: column_text(row, 6),
                orientation: column_text(row, 7),
                unit_code: required_object_reference(row, 8),
            });
        },
    );
    for (code, coordinate_system) in &coordinate_systems {
        if dimensions[code] != coordinate_system.axes.len() {
            fatal(format!(
                "coordinate system {code} has {} axes for dimension {}",
                coordinate_system.axes.len(),
                dimensions[code]
            ));
        }
    }
    coordinate_systems
}

fn load_authority_conversions(
    connection: &Connection,
) -> BTreeMap<ObjectCode<'static>, AuthorityConversionRecord<'static>> {
    let sql = format!(
        "SELECT auth_name, code, name, description, method_auth_name, method_code,
                method_name, {}
         FROM conversion
         WHERE auth_name IN {}",
        parameter_columns(CONVERSION_PARAMETER_SLOTS),
        sql_list(&OBJECT_AUTHORITIES)
    );
    let mut conversions = BTreeMap::new();
    for_each_row(connection, &sql, |row| {
        let code = row_object_code(row);
        if column_optional_text(row, 3).is_some_and(|description| !description.is_empty()) {
            fatal(format!(
                "conversion {code} has a description, which the registry does not hold"
            ));
        }
        let conversion = AuthorityConversionRecord {
            code,
            name: column_text(row, 2),
            method: AuthorityMethod {
                code: required_object_reference(row, 4),
                name: column_text(row, 6),
            },
            parameters: read_parameters(row, 7, CONVERSION_PARAMETER_SLOTS),
        };
        insert_unique(&mut conversions, code, conversion, "conversion");
    });
    conversions
}

fn row_authority_code(row: &Row<'_>) -> AuthorityCode<'static> {
    authority_code(column_text(row, 0), column_code_text(row, 1))
}

fn read_authority_crs(
    row: &Row<'_>,
    usages: &BTreeMap<&'static str, Usages>,
    remarks: Option<&'static str>,
    kind: AuthorityCrsKind<'static>,
) -> AuthorityCrsRecord<'static> {
    let code = row_authority_code(row);
    AuthorityCrsRecord {
        code,
        name: column_text(row, 2),
        remarks,
        deprecated: column_flag(row, row.as_ref().column_count() - 1),
        kind,
        usages: usages_of(&usages[column_text(row, 0)], code.code),
    }
}

fn load_authority_crs(
    connection: &Connection,
) -> BTreeMap<AuthorityCode<'static>, AuthorityCrsRecord<'static>> {
    let mut definitions = Vec::new();
    let authorities = sql_list(&CRS_AUTHORITIES);

    let usages = usages_by_authority(connection, "geodetic_crs", &CRS_AUTHORITIES);
    for_each_row(
        connection,
        &format!(
            "SELECT auth_name, code, name, description, type, coordinate_system_auth_name,
                    coordinate_system_code, datum_auth_name, datum_code, text_definition,
                    deprecated
             FROM geodetic_crs
             WHERE auth_name IN {authorities}"
        ),
        |row| {
            if column_optional_text(row, 9).is_some() {
                fatal(format!(
                    "geodetic CRS {} has a text definition, which the registry holds for projected CRSs only",
                    row_authority_code(row)
                ));
            }
            let kind = AuthorityCrsKind::Geodetic {
                geodetic_type: named(
                    &GEODETIC_CRS_TYPES_BY_NAME,
                    column_text(row, 4),
                    "geodetic CRS type",
                ),
                datum_code: required_object_reference(row, 7),
                coordinate_system_code: required_object_reference(row, 5),
            };
            definitions.push(read_authority_crs(row, &usages, remarks_column(row, 3), kind));
        },
    );

    let usages = usages_by_authority(connection, "projected_crs", &CRS_AUTHORITIES);
    for_each_row(
        connection,
        &format!(
            "SELECT auth_name, code, name, coordinate_system_auth_name, coordinate_system_code,
                    geodetic_crs_auth_name, geodetic_crs_code, conversion_auth_name,
                    conversion_code, text_definition, deprecated
             FROM projected_crs
             WHERE auth_name IN {authorities}"
        ),
        |row| {
            let base_crs_code = crs_code(column_text(row, 5), column_code_text(row, 6));
            let kind = match column_optional_text(row, 9) {
                Some(text) => AuthorityCrsKind::ProjectedWkt {
                    text,
                    base_crs_code,
                },
                None => AuthorityCrsKind::Projected {
                    base_crs_code,
                    conversion_code: required_object_reference(row, 7),
                    coordinate_system_code: required_object_reference(row, 3),
                },
            };
            definitions.push(read_authority_crs(row, &usages, None, kind));
        },
    );

    let usages = usages_by_authority(connection, "vertical_crs", &CRS_AUTHORITIES);
    for_each_row(
        connection,
        &format!(
            "SELECT auth_name, code, name, coordinate_system_auth_name, coordinate_system_code,
                    datum_auth_name, datum_code, deprecated
             FROM vertical_crs
             WHERE auth_name IN {authorities}"
        ),
        |row| {
            let kind = AuthorityCrsKind::Vertical {
                datum_code: required_object_reference(row, 5),
                coordinate_system_code: required_object_reference(row, 3),
            };
            definitions.push(read_authority_crs(row, &usages, None, kind));
        },
    );

    let usages = usages_by_authority(connection, "compound_crs", &CRS_AUTHORITIES);
    for_each_row(
        connection,
        &format!(
            "SELECT auth_name, code, name, horiz_crs_auth_name, horiz_crs_code,
                    vertical_crs_auth_name, vertical_crs_code, deprecated
             FROM compound_crs
             WHERE auth_name IN {authorities}"
        ),
        |row| {
            let kind = AuthorityCrsKind::Compound {
                horizontal_crs_code: crs_code(column_text(row, 3), column_code_text(row, 4)),
                vertical_crs_code: crs_code(column_text(row, 5), column_code_text(row, 6)),
            };
            definitions.push(read_authority_crs(row, &usages, None, kind));
        },
    );

    let mut crs = BTreeMap::new();
    for definition in definitions {
        insert_unique(&mut crs, definition.code, definition, "CRS");
    }
    let unheld_components: Vec<AuthorityCode<'static>> = crs
        .values()
        .filter(|definition| match definition.kind {
            AuthorityCrsKind::Compound {
                horizontal_crs_code,
                vertical_crs_code,
            } => [horizontal_crs_code, vertical_crs_code]
                .into_iter()
                .any(|code| matches!(code, CrsCode::Authority(code) if !crs.contains_key(&code))),
            _ => false,
        })
        .map(|definition| definition.code)
        .collect();
    for code in unheld_components {
        eprintln!("leaving out {code}: a component is a CRS the registry does not hold");
        crs.remove(&code);
    }
    crs
}

fn load_authority_extents(
    connection: &Connection,
) -> BTreeMap<AuthorityCode<'static>, AuthorityExtentRecord<'static>> {
    let mut extents = BTreeMap::new();
    for_each_row(
        connection,
        &format!(
            "SELECT auth_name, code, description, west_lon, south_lat, east_lon, north_lat
             FROM extent
             WHERE auth_name IN {}",
            sql_list(&CRS_AUTHORITIES)
        ),
        |row| {
            let extent = AuthorityExtentRecord {
                code: row_authority_code(row),
                description: column_text(row, 2),
                west: column_number(row, 3),
                south: column_number(row, 4),
                east: column_number(row, 5),
                north: column_number(row, 6),
            };
            insert_unique(&mut extents, extent.code, extent, "area of use");
        },
    );
    extents
}

fn load_authority_preferences(connection: &Connection) -> Vec<AuthorityPreferenceRecord<'static>> {
    let mut preferences = Vec::new();
    for_each_row(
        connection,
        "SELECT source_auth_name, target_auth_name, allowed_authorities
         FROM authority_to_authority_preference
         ORDER BY source_auth_name, target_auth_name",
        |row| {
            preferences.push(AuthorityPreferenceRecord {
                source_authority: column_text(row, 0),
                target_authority: column_text(row, 1),
                allowed_authorities: column_text(row, 2),
            });
        },
    );
    preferences
}

fn load_crs_deprecations(connection: &Connection) -> Vec<CrsDeprecationRecord<'static>> {
    // proj's CRS::getNonDeprecated reads the rows of these tables only
    let mut deprecations = Vec::new();
    for_each_row(
        connection,
        "SELECT deprecated_auth_name, deprecated_code, replacement_auth_name, replacement_code, source
         FROM deprecation
         WHERE table_name IN ('geodetic_crs', 'projected_crs', 'vertical_crs', 'compound_crs')",
        |row| {
            deprecations.push(CrsDeprecationRecord {
                deprecated: crs_code(column_text(row, 0), column_code_text(row, 1)),
                replacement: crs_code(column_text(row, 2), column_code_text(row, 3)),
                proj_source: column_optional_text(row, 4) == Some(PROJ),
            });
        },
    );
    deprecations.sort_by_key(|deprecation| {
        (
            deprecation.deprecated,
            deprecation.replacement,
            deprecation.proj_source,
        )
    });
    deprecations.dedup();
    deprecations
}

fn load_geoid_models(connection: &Connection) -> Vec<GeoidModelRecord<'static>> {
    let mut geoid_models = Vec::new();
    for_each_row(
        connection,
        "SELECT operation_code, operation_auth_name, name FROM geoid_model",
        |row| {
            geoid_models.push(GeoidModelRecord {
                name: column_text(row, 2),
                operation: operation_code(row, column_text(row, 1)),
            });
        },
    );
    geoid_models.sort_by_key(|geoid_model| (geoid_model.name, geoid_model.operation));
    geoid_models
}

fn load_celestial_bodies(connection: &Connection) -> Vec<CelestialBodyRecord<'static>> {
    let mut bodies = Vec::new();
    for_each_row(
        connection,
        "SELECT name, semi_major_axis FROM celestial_body ORDER BY auth_name, code",
        |row| {
            bodies.push(CelestialBodyRecord {
                name: column_text(row, 0),
                semi_major_axis: column_number(row, 1),
            });
        },
    );
    bodies
}

struct Selection<'t> {
    units: Vec<&'t UnitRecord<'static>>,
    ellipsoids: Vec<&'t EllipsoidRecord<'static>>,
    prime_meridians: Vec<&'t PrimeMeridianRecord<'static>>,
    datums: Vec<&'t DatumRecord<'static>>,
    vertical_datums: Vec<&'t VerticalDatumRecord<'static>>,
    engineering_datums: Vec<&'t EngineeringDatumRecord<'static>>,
    coordinate_systems: Vec<&'t CoordinateSystemRecord<'static>>,
    crs_definitions: Vec<&'t CrsDefinitionRecord<'static>>,
    proj_compound_crs: Vec<&'t ProjCompoundCrsRecord<'static>>,
    nkg_extents: Vec<&'t NkgExtentRecord<'static>>,
    nkg_geodetic_crs: Vec<&'t NkgGeodeticCrsRecord<'static>>,
    conversions: Vec<&'t ConversionRecord<'static>>,
    operations: Vec<&'t OperationRecord<'static>>,
    non_geodetic_operations: Vec<&'t OperationRecord<'static>>,
    deprecated_operations: Vec<&'t OperationRecord<'static>>,
    grid_alternatives: Vec<&'t GridAlternativeRecord<'static>>,
    supersessions: Vec<&'t SupersessionRecord>,
    extent_codes: BTreeSet<u32>,
    authority: AuthorityObjects<'t>,
    authority_extents: Vec<&'t AuthorityExtentRecord<'static>>,
    authority_preferences: &'t [AuthorityPreferenceRecord<'static>],
    celestial_bodies: &'t [CelestialBodyRecord<'static>],
    crs_deprecations: Vec<&'t CrsDeprecationRecord<'static>>,
    geoid_models: &'t [GeoidModelRecord<'static>],
}

struct AuthorityObjects<'t> {
    units: Vec<&'t AuthorityUnitRecord<'static>>,
    ellipsoids: Vec<&'t AuthorityEllipsoidRecord<'static>>,
    prime_meridians: Vec<&'t AuthorityPrimeMeridianRecord<'static>>,
    geodetic_datums: Vec<&'t AuthorityGeodeticDatumRecord<'static>>,
    vertical_datums: Vec<&'t AuthorityVerticalDatumRecord<'static>>,
    coordinate_systems: Vec<&'t AuthorityCoordinateSystemRecord<'static>>,
    conversions: Vec<&'t AuthorityConversionRecord<'static>>,
    crs: Vec<&'t AuthorityCrsRecord<'static>>,
    epsg_references: EpsgReferences,
}

#[derive(Default)]
struct EpsgReferences {
    units: BTreeSet<u32>,
    ellipsoids: BTreeSet<u32>,
    prime_meridians: BTreeSet<u32>,
    coordinate_systems: BTreeSet<u32>,
}

fn non_epsg_codes(
    codes: impl IntoIterator<Item = ObjectCode<'static>>,
    epsg_codes: &mut BTreeSet<u32>,
) -> BTreeSet<ObjectCode<'static>> {
    let mut others = BTreeSet::new();
    for code in codes {
        match code {
            ObjectCode::Epsg(code) => {
                epsg_codes.insert(code);
            }
            code => {
                others.insert(code);
            }
        }
    }
    others
}

fn select_authority_objects(tables: &EpsgTables) -> AuthorityObjects<'_> {
    let mut epsg_references = EpsgReferences::default();
    let crs: Vec<&AuthorityCrsRecord> = tables.authority_crs.values().collect();
    let mut geodetic_datum_codes = Vec::new();
    let mut vertical_datum_codes = Vec::new();
    let mut coordinate_system_codes = Vec::new();
    for definition in &crs {
        match definition.kind {
            AuthorityCrsKind::Geodetic {
                datum_code,
                coordinate_system_code,
                ..
            } => {
                geodetic_datum_codes.push(datum_code);
                coordinate_system_codes.push(coordinate_system_code);
            }
            AuthorityCrsKind::Projected {
                coordinate_system_code,
                ..
            } => {
                coordinate_system_codes.push(coordinate_system_code);
            }
            AuthorityCrsKind::Vertical {
                datum_code,
                coordinate_system_code,
            } => {
                vertical_datum_codes.push(datum_code);
                coordinate_system_codes.push(coordinate_system_code);
            }
            AuthorityCrsKind::ProjectedWkt { .. } | AuthorityCrsKind::Compound { .. } => {}
        }
    }

    // proj's factory builds every datum by code, those that no crs uses included, and the EPSG sections hold every EPSG datum
    let mut epsg_geodetic_datum_codes = BTreeSet::new();
    lookup_all(
        &tables.authority_geodetic_datums,
        &non_epsg_codes(geodetic_datum_codes, &mut epsg_geodetic_datum_codes),
        "geodetic datum",
    );
    lookup_all(&tables.datums, &epsg_geodetic_datum_codes, "geodetic datum");
    let geodetic_datums: Vec<&AuthorityGeodeticDatumRecord> =
        tables.authority_geodetic_datums.values().collect();
    let mut epsg_vertical_datum_codes = BTreeSet::new();
    lookup_all(
        &tables.authority_vertical_datums,
        &non_epsg_codes(vertical_datum_codes, &mut epsg_vertical_datum_codes),
        "vertical datum",
    );
    lookup_all(
        &tables.vertical_datums,
        &epsg_vertical_datum_codes,
        "vertical datum",
    );
    let vertical_datums: Vec<&AuthorityVerticalDatumRecord> =
        tables.authority_vertical_datums.values().collect();
    // proj's factory builds every coordinate system by code, PROJ:ENh included, which no crs uses
    lookup_all(
        &tables.authority_coordinate_systems,
        &non_epsg_codes(
            coordinate_system_codes,
            &mut epsg_references.coordinate_systems,
        ),
        "coordinate system",
    );
    let coordinate_systems: Vec<&AuthorityCoordinateSystemRecord> =
        tables.authority_coordinate_systems.values().collect();
    // proj's factory builds every conversion by code, which a coordinateOperation URN can name
    let conversions: Vec<&AuthorityConversionRecord> =
        tables.authority_conversions.values().collect();
    let ellipsoids = lookup_all(
        &tables.authority_ellipsoids,
        &non_epsg_codes(
            geodetic_datums.iter().map(|datum| datum.ellipsoid_code),
            &mut epsg_references.ellipsoids,
        ),
        "ellipsoid",
    );
    let prime_meridians = lookup_all(
        &tables.authority_prime_meridians,
        &non_epsg_codes(
            geodetic_datums
                .iter()
                .map(|datum| datum.prime_meridian_code),
            &mut epsg_references.prime_meridians,
        ),
        "prime meridian",
    );
    let unit_codes = ellipsoids
        .iter()
        .map(|ellipsoid| ellipsoid.unit_code)
        .chain(prime_meridians.iter().map(|meridian| meridian.unit_code))
        .chain(
            coordinate_systems
                .iter()
                .flat_map(|system| system.axes.iter().map(|axis| axis.unit_code)),
        );
    let units = lookup_all(
        &tables.authority_units,
        &non_epsg_codes(unit_codes, &mut epsg_references.units),
        "unit of measure",
    );
    epsg_references
        .units
        .extend(conversions.iter().flat_map(|conversion| {
            conversion
                .parameters
                .iter()
                .map(|parameter| parameter.unit_code)
        }));

    AuthorityObjects {
        units,
        ellipsoids,
        prime_meridians,
        geodetic_datums,
        vertical_datums,
        coordinate_systems,
        conversions,
        crs,
        epsg_references,
    }
}

fn select_reachable(tables: &EpsgTables) -> Selection<'_> {
    let is_geodetic = |code: CrsCode<'static>| match code {
        CrsCode::Epsg(code) => matches!(
            tables
                .crs_definitions
                .get(&code)
                .map(|definition| definition.kind),
            Some(CrsDefinitionKind::Geodetic { .. })
        ),
        CrsCode::Proj(_) => false,
        CrsCode::Nkg(code) => tables.nkg_geodetic_crs.contains_key(code),
        CrsCode::Authority(code) => matches!(
            tables
                .authority_crs
                .get(&code)
                .map(|definition| definition.kind),
            Some(AuthorityCrsKind::Geodetic { .. })
        ),
    };
    let is_held = |code: CrsCode<'static>| match code {
        CrsCode::Authority(code) => tables.authority_crs.contains_key(&code),
        CrsCode::Epsg(_) | CrsCode::Proj(_) | CrsCode::Nkg(_) => true,
    };
    let steps_resolve = |operation: &OperationRecord<'static>| match &operation.kind {
        OperationKind::ConcatenatedOperation(steps) => {
            steps.iter().all(|step| match step.reference {
                StepReference::Operation(code) => tables.current_operations.contains_key(&code),
                StepReference::Conversion(code) => tables.conversions.contains_key(&code),
            })
        }
        _ => true,
    };
    let mut geodetic_pending = Vec::new();
    let mut non_geodetic_pending = Vec::new();
    for operation in tables.current_operations.values() {
        if !matches!(operation.code, OperationCode::Epsg(_)) && !steps_resolve(operation) {
            eprintln!(
                "leaving out {}: a step is a proj.db operation the registry does not hold",
                operation.code
            );
            continue;
        }
        if !is_held(operation.source_crs_code) || !is_held(operation.target_crs_code) {
            eprintln!(
                "leaving out {}: its source or target CRS is one the registry does not hold",
                operation.code
            );
            continue;
        }
        if is_geodetic(operation.source_crs_code) && is_geodetic(operation.target_crs_code) {
            geodetic_pending.push(operation.code);
        } else {
            non_geodetic_pending.push(operation.code);
        }
    }
    let mut operation_codes = BTreeSet::new();
    while let Some(code) = geodetic_pending.pop() {
        if !operation_codes.insert(code) {
            continue;
        }
        let operation = lookup(
            &tables.current_operations,
            code,
            "current coordinate operation",
        );
        if let OperationKind::ConcatenatedOperation(steps) = &operation.kind {
            for step in steps {
                if let StepReference::Operation(step_code) = step.reference {
                    geodetic_pending.push(step_code);
                }
            }
        }
    }
    let operations = lookup_all(
        &tables.current_operations,
        &operation_codes,
        "current coordinate operation",
    );

    let mut non_geodetic_operation_codes = BTreeSet::new();
    while let Some(code) = non_geodetic_pending.pop() {
        if operation_codes.contains(&code) || !non_geodetic_operation_codes.insert(code) {
            continue;
        }
        let operation = lookup(
            &tables.current_operations,
            code,
            "current coordinate operation",
        );
        if let OperationKind::ConcatenatedOperation(steps) = &operation.kind {
            for step in steps {
                if let StepReference::Operation(step_code) = step.reference {
                    non_geodetic_pending.push(step_code);
                }
            }
        }
    }
    let non_geodetic_operations = lookup_all(
        &tables.current_operations,
        &non_geodetic_operation_codes,
        "current coordinate operation",
    );
    // proj's factory builds a deprecated operation from its code, and createOperations never finds one
    let deprecated_operations: Vec<&OperationRecord<'static>> =
        tables.deprecated_operations.values().collect();
    let all_operations = || {
        operations
            .iter()
            .chain(&non_geodetic_operations)
            .chain(&deprecated_operations)
    };
    let proj_compound_crs_codes: BTreeSet<&'static str> = all_operations()
        .flat_map(|operation| [operation.source_crs_code, operation.target_crs_code])
        .filter_map(|code| match code {
            CrsCode::Proj(code) => Some(code),
            CrsCode::Epsg(_) | CrsCode::Nkg(_) | CrsCode::Authority(_) => None,
        })
        .collect();
    let proj_compound_crs = lookup_all(
        &tables.proj_compound_crs,
        &proj_compound_crs_codes,
        "PROJ compound CRS",
    );
    let nkg_geodetic_crs_codes: BTreeSet<&'static str> = all_operations()
        .flat_map(|operation| [operation.source_crs_code, operation.target_crs_code])
        .filter_map(|code| match code {
            CrsCode::Nkg(code) => Some(code),
            CrsCode::Epsg(_) | CrsCode::Proj(_) | CrsCode::Authority(_) => None,
        })
        .collect();
    let nkg_geodetic_crs = lookup_all(
        &tables.nkg_geodetic_crs,
        &nkg_geodetic_crs_codes,
        "NKG geodetic CRS",
    );

    // proj's factory builds deprecated EPSG CRSs too
    let crs_definitions: Vec<&CrsDefinitionRecord<'static>> = tables.crs_definitions.values().collect();
    // the authority objects reference EPSG objects that no EPSG object references, which the EPSG sections hold too
    let authority = select_authority_objects(tables);
    let epsg_references = &authority.epsg_references;

    // proj's factory builds every EPSG datum, deprecated ones that no crs uses included
    let datums: Vec<&DatumRecord> = tables.datums.values().collect();
    let vertical_datums: Vec<&VerticalDatumRecord> = tables.vertical_datums.values().collect();
    let engineering_datums: Vec<&EngineeringDatumRecord> =
        tables.engineering_datums.values().collect();
    let ellipsoids = lookup_all(
        &tables.ellipsoids,
        &datums
            .iter()
            .map(|datum| datum.ellipsoid_code)
            .chain(
                nkg_geodetic_crs
                    .iter()
                    .map(|definition| definition.datum.ellipsoid_code),
            )
            .chain(epsg_references.ellipsoids.iter().copied())
            .collect(),
        "ellipsoid",
    );
    let prime_meridians = lookup_all(
        &tables.prime_meridians,
        &datums
            .iter()
            .map(|datum| datum.prime_meridian_code)
            .chain(
                nkg_geodetic_crs
                    .iter()
                    .map(|definition| definition.datum.prime_meridian_code),
            )
            .chain(epsg_references.prime_meridians.iter().copied())
            .collect(),
        "prime meridian",
    );
    let coordinate_systems = lookup_all(
        &tables.coordinate_systems,
        &crs_definitions
            .iter()
            .filter_map(|definition| definition.kind.coordinate_system_code())
            .chain(
                nkg_geodetic_crs
                    .iter()
                    .map(|definition| definition.coordinate_system_code),
            )
            .chain(epsg_references.coordinate_systems.iter().copied())
            .collect(),
        "coordinate system",
    );
    // proj's factory builds every EPSG conversion, which a coordinateOperation URN can name
    let conversions: Vec<&ConversionRecord> = tables.conversions.values().collect();

    let mut unit_codes = BTreeSet::new();
    unit_codes.extend(ellipsoids.iter().map(|ellipsoid| ellipsoid.unit_code));
    unit_codes.extend(prime_meridians.iter().map(|meridian| meridian.unit_code));
    unit_codes.extend(
        coordinate_systems
            .iter()
            .flat_map(|system| system.axes.iter().map(|axis| axis.unit_code)),
    );
    unit_codes.extend(conversions.iter().flat_map(|conversion| {
        conversion
            .parameters
            .iter()
            .map(|parameter| parameter.unit_code)
    }));
    unit_codes.extend(all_operations().flat_map(|operation| operation_unit_codes(operation)));
    unit_codes.extend(&epsg_references.units);
    let units = lookup_all(&tables.units, &unit_codes, "unit of measure");

    let grid_file_names: BTreeSet<&str> = all_operations()
        .filter_map(|operation| transformation_parameters(operation))
        .flat_map(|parameters| parameters.grids.iter().map(|grid| grid.file_name))
        .collect();
    // factory.cpp lookForGridInfo finds the grids a PROJ string names by proj_grid_name or old_proj_grid_name
    let proj_string_grid_names: BTreeSet<&str> = all_operations()
        .filter_map(|operation| match operation.kind {
            OperationKind::ProjStringTransformation(proj_string) => Some(proj_string),
            _ => None,
        })
        .flat_map(str::split_whitespace)
        .filter_map(|word| {
            let word = word.trim_start_matches('+');
            word.strip_prefix("grids=")
                .or_else(|| word.strip_prefix("file="))
        })
        .flat_map(|value| value.split(','))
        .collect();
    let grid_alternatives = tables
        .grid_alternatives
        .values()
        .filter(|alternative| {
            grid_file_names.contains(alternative.original_name)
                || [alternative.proj_grid_name, alternative.old_proj_grid_name]
                    .into_iter()
                    .flatten()
                    .any(|name| proj_string_grid_names.contains(name))
        })
        .collect();

    let usages = all_operations()
        .flat_map(|operation| &operation.usages)
        .chain(
            nkg_geodetic_crs
                .iter()
                .flat_map(|definition| definition.usages.iter().chain(&definition.datum.usages)),
        )
        .chain(crs_definitions.iter().flat_map(|definition| &definition.usages))
        .chain(proj_compound_crs.iter().flat_map(|definition| &definition.usages))
        .chain(datums.iter().flat_map(|datum| &datum.usages))
        .chain(vertical_datums.iter().flat_map(|datum| &datum.usages))
        .chain(engineering_datums.iter().flat_map(|datum| &datum.usages))
        .chain(authority.crs.iter().flat_map(|definition| &definition.usages))
        .chain(authority.geodetic_datums.iter().flat_map(|datum| &datum.usages))
        .chain(authority.vertical_datums.iter().flat_map(|datum| &datum.usages));
    let mut extent_codes = BTreeSet::new();
    let mut nkg_extent_codes = BTreeSet::new();
    let mut authority_area_codes = BTreeSet::new();
    for usage in usages {
        match usage.extent_code {
            ExtentCode::Epsg(code) => extent_codes.insert(code),
            ExtentCode::Nkg(code) => nkg_extent_codes.insert(code),
            ExtentCode::Authority(code) => authority_area_codes.insert(code),
        };
    }
    let nkg_extents = lookup_all(&tables.nkg_extents, &nkg_extent_codes, "NKG area of use");
    let authority_extents = lookup_all(
        &tables.authority_extents,
        &authority_area_codes,
        "area of use",
    );

    let supersessions = tables
        .supersessions
        .iter()
        .filter(|supersession| {
            let superseded = OperationCode::Epsg(supersession.superseded_code);
            operation_codes.contains(&superseded)
                || non_geodetic_operation_codes.contains(&superseded)
        })
        .collect();

    let held_authority_crs: BTreeSet<AuthorityCode<'static>> = authority
        .crs
        .iter()
        .map(|definition| definition.code)
        .collect();
    let is_held = |code: CrsCode<'static>| match code {
        CrsCode::Epsg(_) => true,
        CrsCode::Authority(code) => held_authority_crs.contains(&code),
        CrsCode::Proj(_) | CrsCode::Nkg(_) => false,
    };
    let crs_deprecations = tables
        .crs_deprecations
        .iter()
        .filter(|deprecation| is_held(deprecation.deprecated) && is_held(deprecation.replacement))
        .collect();

    Selection {
        units,
        ellipsoids,
        prime_meridians,
        datums,
        vertical_datums,
        engineering_datums,
        coordinate_systems,
        crs_definitions,
        proj_compound_crs,
        nkg_extents,
        nkg_geodetic_crs,
        conversions,
        operations,
        non_geodetic_operations,
        deprecated_operations,
        grid_alternatives,
        supersessions,
        extent_codes,
        authority,
        authority_extents,
        authority_preferences: &tables.authority_preferences,
        celestial_bodies: &tables.celestial_bodies,
        crs_deprecations,
        geoid_models: &tables.geoid_models,
    }
}

fn transformation_parameters<'r>(
    operation: &'r OperationRecord<'static>,
) -> Option<&'r TransformationParameters<'static>> {
    match &operation.kind {
        OperationKind::GridTransformation(parameters)
        | OperationKind::OtherTransformation(parameters) => Some(parameters),
        OperationKind::HelmertTransformation(_)
        | OperationKind::ConcatenatedOperation(_)
        | OperationKind::ProjStringTransformation(_) => None,
    }
}

fn operation_unit_codes(operation: &OperationRecord<'static>) -> Vec<u32> {
    match &operation.kind {
        OperationKind::HelmertTransformation(helmert) => {
            let vectors = [
                Some(helmert.translation),
                helmert.rotation,
                helmert.rate_translation,
                helmert.rate_rotation,
                helmert.pivot,
            ];
            let measures = [
                helmert.scale_difference,
                helmert.rate_scale_difference,
                helmert.epoch,
            ];
            vectors
                .iter()
                .flatten()
                .map(|vector| vector.unit_code)
                .chain(measures.iter().flatten().map(|measure| measure.unit_code))
                .collect()
        }
        OperationKind::GridTransformation(parameters)
        | OperationKind::OtherTransformation(parameters) => parameters
            .parameters
            .iter()
            .map(|parameter| parameter.unit_code)
            .collect(),
        OperationKind::ConcatenatedOperation(_) | OperationKind::ProjStringTransformation(_) => {
            Vec::new()
        }
    }
}

fn lookup<'t, K: Ord + Copy + std::fmt::Display, T>(
    records: &'t BTreeMap<K, T>,
    key: K,
    kind: &str,
) -> &'t T {
    records.get(&key).unwrap_or_else(|| {
        fatal(format!(
            "EPSG {kind} {key} is referenced from the registry's scope but proj.db has none"
        ))
    })
}

fn lookup_all<'t, K: Ord + Copy + std::fmt::Display, T>(
    records: &'t BTreeMap<K, T>,
    codes: &BTreeSet<K>,
    kind: &str,
) -> Vec<&'t T> {
    codes
        .iter()
        .map(|code| lookup(records, *code, kind))
        .collect()
}

fn insert_unique<K: Ord + Copy + std::fmt::Display, T>(
    records: &mut BTreeMap<K, T>,
    key: K,
    record: T,
    kind: &str,
) {
    if records.insert(key, record).is_some() {
        fatal(format!("EPSG {kind} {key} appears twice in proj.db"));
    }
}

fn named<T: Copy>(values_by_name: &[(&str, T)], name: &str, kind: &str) -> T {
    values_by_name
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, value)| *value)
        .unwrap_or_else(|| fatal(format!("unknown {kind} {name:?} in proj.db")))
}

fn encode_each<T>(records: &[&T], mut encode: impl FnMut(&T, &mut Vec<u8>)) -> Vec<u8> {
    let mut payload = Vec::new();
    for record in records {
        encode(record, &mut payload);
    }
    payload
}

fn encode_string_referencing_sections(
    selection: &Selection<'_>,
    strings: &mut impl FnMut(&'static str) -> u32,
) -> Vec<Section> {
    let authority = &selection.authority;
    vec![
        Section {
            tag: SECTION_CRS_DEFINITION,
            record_count: selection.crs_definitions.len(),
            payload: encode_each(&selection.crs_definitions, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_UNIT_OF_MEASURE,
            record_count: selection.units.len(),
            payload: encode_each(&selection.units, |record, out| record.encode(out, strings)),
        },
        Section {
            tag: SECTION_ELLIPSOID,
            record_count: selection.ellipsoids.len(),
            payload: encode_each(&selection.ellipsoids, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_PRIME_MERIDIAN,
            record_count: selection.prime_meridians.len(),
            payload: encode_each(&selection.prime_meridians, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_DATUM,
            record_count: selection.datums.len(),
            payload: encode_each(&selection.datums, |record, out| record.encode(out, strings)),
        },
        Section {
            tag: SECTION_VERTICAL_DATUM,
            record_count: selection.vertical_datums.len(),
            payload: encode_each(&selection.vertical_datums, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_ENGINEERING_DATUM,
            record_count: selection.engineering_datums.len(),
            payload: encode_each(&selection.engineering_datums, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_COORDINATE_SYSTEM,
            record_count: selection.coordinate_systems.len(),
            payload: encode_each(&selection.coordinate_systems, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_CONVERSION,
            record_count: selection.conversions.len(),
            payload: encode_each(&selection.conversions, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_COORDINATE_OPERATION,
            record_count: selection.operations.len(),
            payload: encode_each(&selection.operations, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_NON_GEODETIC_OPERATION,
            record_count: selection.non_geodetic_operations.len(),
            payload: encode_each(&selection.non_geodetic_operations, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_DEPRECATED_OPERATION,
            record_count: selection.deprecated_operations.len(),
            payload: encode_each(&selection.deprecated_operations, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_GRID_RESOURCE,
            record_count: selection.grid_alternatives.len(),
            payload: encode_each(&selection.grid_alternatives, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_PROJ_COMPOUND_CRS,
            record_count: selection.proj_compound_crs.len(),
            payload: encode_each(&selection.proj_compound_crs, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_NKG_EXTENT,
            record_count: selection.nkg_extents.len(),
            payload: encode_each(&selection.nkg_extents, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_NKG_GEODETIC_CRS,
            record_count: selection.nkg_geodetic_crs.len(),
            payload: encode_each(&selection.nkg_geodetic_crs, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_AUTHORITY_UNIT_OF_MEASURE,
            record_count: authority.units.len(),
            payload: encode_each(&authority.units, |record, out| record.encode(out, strings)),
        },
        Section {
            tag: SECTION_AUTHORITY_ELLIPSOID,
            record_count: authority.ellipsoids.len(),
            payload: encode_each(&authority.ellipsoids, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_AUTHORITY_PRIME_MERIDIAN,
            record_count: authority.prime_meridians.len(),
            payload: encode_each(&authority.prime_meridians, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_AUTHORITY_GEODETIC_DATUM,
            record_count: authority.geodetic_datums.len(),
            payload: encode_each(&authority.geodetic_datums, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_AUTHORITY_VERTICAL_DATUM,
            record_count: authority.vertical_datums.len(),
            payload: encode_each(&authority.vertical_datums, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_AUTHORITY_COORDINATE_SYSTEM,
            record_count: authority.coordinate_systems.len(),
            payload: encode_each(&authority.coordinate_systems, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_AUTHORITY_CONVERSION,
            record_count: authority.conversions.len(),
            payload: encode_each(&authority.conversions, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_AUTHORITY_CRS,
            record_count: authority.crs.len(),
            payload: encode_each(&authority.crs, |record, out| record.encode(out, strings)),
        },
        Section {
            tag: SECTION_AUTHORITY_EXTENT,
            record_count: selection.authority_extents.len(),
            payload: encode_each(&selection.authority_extents, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_AUTHORITY_PREFERENCE,
            record_count: selection.authority_preferences.len(),
            payload: selection
                .authority_preferences
                .iter()
                .fold(Vec::new(), |mut out, record| {
                    record.encode(&mut out, strings);
                    out
                }),
        },
        Section {
            tag: SECTION_CELESTIAL_BODY,
            record_count: selection.celestial_bodies.len(),
            payload: selection
                .celestial_bodies
                .iter()
                .fold(Vec::new(), |mut out, record| {
                    record.encode(&mut out, strings);
                    out
                }),
        },
        Section {
            tag: SECTION_CRS_DEPRECATION,
            record_count: selection.crs_deprecations.len(),
            payload: encode_each(&selection.crs_deprecations, |record, out| {
                record.encode(out, strings)
            }),
        },
        Section {
            tag: SECTION_GEOID_MODEL,
            record_count: selection.geoid_models.len(),
            payload: selection
                .geoid_models
                .iter()
                .fold(Vec::new(), |mut out, record| {
                    record.encode(&mut out, strings);
                    out
                }),
        },
    ]
}

fn gzip_len(blob: &[u8]) -> usize {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(blob)
        .unwrap_or_else(|error| fatal(format!("gzip failed: {error}")));
    encoder
        .finish()
        .unwrap_or_else(|error| fatal(format!("gzip failed: {error}")))
        .len()
}

// ---------------------------------------------------------------------------
// proj.db columns
// ---------------------------------------------------------------------------

fn for_each_row(connection: &Connection, sql: &str, mut visit: impl FnMut(&Row<'_>)) {
    let mut statement = prepare(connection, sql);
    let mut rows = statement
        .query([])
        .unwrap_or_else(|error| fatal(format!("failed to run `{sql}`: {error}")));
    while let Some(row) = rows
        .next()
        .unwrap_or_else(|error| fatal(format!("failed to read `{sql}`: {error}")))
    {
        visit(row);
    }
}

fn column_name(row: &Row<'_>, index: usize) -> String {
    row.as_ref()
        .column_name(index)
        .map_or_else(|_| format!("column {index}"), str::to_string)
}

fn column_value<'r>(row: &'r Row<'_>, index: usize) -> ValueRef<'r> {
    row.get_ref(index).unwrap_or_else(|error| {
        fatal(format!(
            "failed to read {}: {error}",
            column_name(row, index)
        ))
    })
}

fn required<T>(value: Option<T>, row: &Row<'_>, index: usize) -> T {
    value.unwrap_or_else(|| fatal(format!("proj.db {} is null", column_name(row, index))))
}

fn column_optional_text(row: &Row<'_>, index: usize) -> Option<&'static str> {
    match column_value(row, index) {
        ValueRef::Null => None,
        ValueRef::Text(bytes) => {
            let text: &'static str = String::from_utf8(bytes.to_vec())
                .unwrap_or_else(|_| {
                    fatal(format!("proj.db {} is not UTF-8", column_name(row, index)))
                })
                .leak();
            Some(text)
        }
        _ => fatal(format!("proj.db {} is not text", column_name(row, index))),
    }
}

fn column_text(row: &Row<'_>, index: usize) -> &'static str {
    required(column_optional_text(row, index), row, index)
}

fn column_code_text(row: &Row<'_>, index: usize) -> &'static str {
    // proj.db stores ESRI and IAU_2015 codes as integers and IGNF, OGC and PROJ codes as text
    match column_value(row, index) {
        ValueRef::Integer(value) => value.to_string().leak(),
        ValueRef::Text(_) => column_text(row, index),
        _ => fatal(format!("proj.db {} is not a code", column_name(row, index))),
    }
}

fn column_optional_number(row: &Row<'_>, index: usize) -> Option<f64> {
    match column_value(row, index) {
        ValueRef::Null => None,
        ValueRef::Integer(value) => Some(value as f64),
        ValueRef::Real(value) => Some(finite_f64(value)),
        _ => fatal(format!(
            "proj.db {} is not a number",
            column_name(row, index)
        )),
    }
}

fn column_number(row: &Row<'_>, index: usize) -> f64 {
    required(column_optional_number(row, index), row, index)
}

fn column_optional_code(row: &Row<'_>, index: usize) -> Option<u32> {
    match column_value(row, index) {
        ValueRef::Null => None,
        ValueRef::Integer(value) => Some(
            u32::try_from(value)
                .ok()
                .filter(|code| *code != NO_CODE)
                .unwrap_or_else(|| {
                    fatal(format!(
                        "proj.db {} holds {value}, which is not an EPSG code",
                        column_name(row, index)
                    ))
                }),
        ),
        ValueRef::Text(bytes) => {
            let text = std::str::from_utf8(bytes).unwrap_or_else(|_| {
                fatal(format!("proj.db {} is not UTF-8", column_name(row, index)))
            });
            Some(parse_code(text, &column_name(row, index)))
        }
        _ => fatal(format!("proj.db {} is not a code", column_name(row, index))),
    }
}

fn column_code(row: &Row<'_>, index: usize) -> u32 {
    required(column_optional_code(row, index), row, index)
}

fn column_usize(row: &Row<'_>, index: usize) -> usize {
    match column_value(row, index) {
        ValueRef::Integer(value) => usize::try_from(value).unwrap_or_else(|_| {
            fatal(format!(
                "proj.db {} holds {value}, which is not a count",
                column_name(row, index)
            ))
        }),
        _ => fatal(format!(
            "proj.db {} is not an integer",
            column_name(row, index)
        )),
    }
}

fn column_optional_flag(row: &Row<'_>, index: usize) -> Option<bool> {
    match column_value(row, index) {
        ValueRef::Null => None,
        ValueRef::Integer(0) => Some(false),
        ValueRef::Integer(1) => Some(true),
        _ => fatal(format!("proj.db {} is not 0 or 1", column_name(row, index))),
    }
}

fn column_flag(row: &Row<'_>, index: usize) -> bool {
    required(column_optional_flag(row, index), row, index)
}

fn epsg_reference(row: &Row<'_>, authority_index: usize) -> Option<u32> {
    let is_epsg = match column_value(row, authority_index) {
        ValueRef::Null => None,
        ValueRef::Text(authority) => Some(authority == b"EPSG"),
        _ => fatal(format!(
            "proj.db {} is not text",
            column_name(row, authority_index)
        )),
    };
    match (is_epsg, column_optional_code(row, authority_index + 1)) {
        (None, None) => None,
        (Some(true), Some(code)) => Some(code),
        _ => fatal(format!(
            "proj.db {} is not an EPSG reference",
            column_name(row, authority_index)
        )),
    }
}

fn required_epsg_reference(row: &Row<'_>, authority_index: usize) -> u32 {
    required(epsg_reference(row, authority_index), row, authority_index)
}

// ---------------------------------------------------------------------------
// blob assembly
// ---------------------------------------------------------------------------

struct Section {
    tag: u32,
    record_count: usize,
    payload: Vec<u8>,
}

fn assemble(sections: &[Section]) -> Vec<u8> {
    let mut blob = Vec::new();
    blob.extend_from_slice(&MAGIC);
    write::u16(&mut blob, VERSION);
    write::u16(&mut blob, to_u16(sections.len(), "section count"));

    let mut offset = HEADER_SIZE + sections.len() * SECTION_ENTRY_SIZE;
    for section in sections {
        write::u32(&mut blob, section.tag);
        write::u32(&mut blob, to_u32(section.record_count, "record count"));
        write::u32(&mut blob, to_u32(offset, "section offset"));
        write::u32(&mut blob, to_u32(section.payload.len(), "section length"));
        offset += section.payload.len();
    }
    for section in sections {
        blob.extend_from_slice(&section.payload);
    }
    blob
}

fn encode_crs_records(records: &[CrsRecord]) -> Vec<u8> {
    let mut payload = Vec::new();
    for record in records {
        write::u32(&mut payload, record.code);
        write::u8(&mut payload, record.kind);
        write::u8(&mut payload, record.flags);
        write::u32(&mut payload, record.datum_code);
        write::u32(&mut payload, record.extent_code);
        write_string(&mut payload, &record.name);
    }
    payload
}

fn encode_extent_records(records: &[ExtentRecord]) -> Vec<u8> {
    let mut payload = Vec::new();
    for record in records {
        write::u32(&mut payload, record.code);
        let bounds = match &record.bounds {
            Some(bounds) => [bounds.west, bounds.south, bounds.east, bounds.north].map(finite_f64),
            None => [f64::NAN; 4],
        };
        for bound in bounds {
            write::f64(&mut payload, bound);
        }
        write_string(&mut payload, &record.description);
    }
    payload
}

fn encode_datum_alias_records(records: &[(u32, String)]) -> Vec<u8> {
    let mut payload = Vec::new();
    for (code, name) in records {
        write::u32(&mut payload, *code);
        write_string(&mut payload, name);
    }
    payload
}

fn write_string(payload: &mut Vec<u8>, value: &str) {
    write::string_u16(payload, value)
        .unwrap_or_else(|error| fatal(format!("cannot encode {value:?}: {error}")));
}

fn finite_f64(value: f64) -> f64 {
    // PROJ's AuthorityFactory reads each proj.db float as the exact double sqlite stores
    if !value.is_finite() {
        fatal(format!("registry value {value} is not finite"));
    }
    value
}

fn to_u16(value: usize, label: &str) -> u16 {
    u16::try_from(value).unwrap_or_else(|_| fatal(format!("{label} {value} does not fit in u16")))
}

fn to_u32(value: usize, label: &str) -> u32 {
    u32::try_from(value).unwrap_or_else(|_| fatal(format!("{label} {value} does not fit in u32")))
}

// ---------------------------------------------------------------------------
// provenance and output
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct Provenance {
    schema_version: u16,
    generator: GeneratorProvenance,
    registry_format: FormatProvenance,
    source_database: SourceProvenance,
    output: OutputProvenance,
    counts: Counts,
}

#[derive(Serialize)]
struct GeneratorProvenance {
    name: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
struct FormatProvenance {
    magic: &'static str,
    version: u16,
}

#[derive(Serialize)]
struct SourceProvenance {
    kind: &'static str,
    file_name: &'static str,
    epsg_version: String,
    proj_version: String,
    normalized_content_sha256: String,
}

#[derive(Serialize)]
struct OutputProvenance {
    file_name: &'static str,
    byte_len: usize,
    sha256: String,
}

#[derive(Clone, Copy, Serialize)]
struct Counts {
    crs: usize,
    extents: usize,
    datum_aliases: usize,
    strings: usize,
    units_of_measure: usize,
    ellipsoids: usize,
    prime_meridians: usize,
    datums: usize,
    vertical_datums: usize,
    engineering_datums: usize,
    coordinate_systems: usize,
    crs_definitions: usize,
    proj_compound_crs: usize,
    nkg_extents: usize,
    nkg_geodetic_crs: usize,
    conversions: usize,
    coordinate_operations: usize,
    non_geodetic_operations: usize,
    deprecated_operations: usize,
    grid_alternatives: usize,
    supersessions: usize,
    authority_units_of_measure: usize,
    authority_ellipsoids: usize,
    authority_prime_meridians: usize,
    authority_geodetic_datums: usize,
    authority_vertical_datums: usize,
    authority_coordinate_systems: usize,
    authority_conversions: usize,
    authority_crs: usize,
    authority_extents: usize,
    authority_preferences: usize,
    celestial_bodies: usize,
    crs_deprecations: usize,
    geoid_models: usize,
}

fn write_file(path: &Path, contents: &[u8]) {
    fs::write(path, contents)
        .unwrap_or_else(|error| fatal(format!("failed to write {}: {error}", path.display())));
}

fn assert_reproducible(path: &Path, expected: &[u8]) {
    let existing = fs::read(path).unwrap_or_else(|error| {
        fatal(format!(
            "{} is missing or unreadable: {error}",
            path.display()
        ))
    });
    if existing != expected {
        fatal(format!(
            "{} does not match the pinned proj.db\n  expected {} ({} bytes)\n  found    {} ({} bytes)\nregenerate with: cargo run --manifest-path tools/gen-epsg-registry/Cargo.toml -- --proj-db PATH",
            path.display(),
            sha256_hex(expected),
            expected.len(),
            sha256_hex(&existing),
            existing.len()
        ));
    }
}

fn fatal(message: impl AsRef<str>) -> ! {
    eprintln!("error: {}", message.as_ref());
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crs_kind_maps_geographic_and_projected() {
        assert_eq!(crs_kind("geographic 2D"), CRS_KIND_GEOGRAPHIC);
        assert_eq!(crs_kind("geographic 3D"), CRS_KIND_GEOGRAPHIC);
        assert_eq!(crs_kind("projected"), CRS_KIND_PROJECTED);
        assert_eq!(crs_kind("geocentric"), CRS_KIND_OTHER);
        assert_eq!(crs_kind("vertical"), CRS_KIND_OTHER);
        assert_eq!(crs_kind("compound"), CRS_KIND_OTHER);
    }

    #[test]
    fn section_offsets_follow_the_header_and_table() {
        let sections = [
            Section {
                tag: SECTION_CRS,
                record_count: 1,
                payload: vec![1, 2, 3],
            },
            Section {
                tag: SECTION_EXTENT,
                record_count: 2,
                payload: vec![4, 5],
            },
        ];

        let blob = assemble(&sections);

        let first_payload_offset = HEADER_SIZE + 2 * SECTION_ENTRY_SIZE;
        let offset_field = HEADER_SIZE + 8;
        assert_eq!(&blob[..MAGIC.len()], MAGIC);
        assert_eq!(
            &blob[offset_field..offset_field + 4],
            &(first_payload_offset as u32).to_le_bytes()
        );
        assert_eq!(
            &blob[offset_field + SECTION_ENTRY_SIZE..offset_field + SECTION_ENTRY_SIZE + 4],
            &(first_payload_offset as u32 + 3).to_le_bytes()
        );
        assert_eq!(&blob[first_payload_offset..], &[1, 2, 3, 4, 5]);
    }

    #[test]
    fn identifiers_and_strings_are_quoted() {
        assert_eq!(quote_identifier(r#"od"d"#), r#""od""d""#);
        assert_eq!(quote_string("it's"), "'it''s'");
    }

    #[test]
    fn usages_keep_areas_of_use_of_other_authorities() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE scope(auth_name TEXT, code TEXT, scope TEXT);
                 CREATE TABLE usage(auth_name TEXT, code TEXT, object_table_name TEXT,
                     object_auth_name TEXT, object_code TEXT, extent_auth_name TEXT,
                     extent_code TEXT, scope_auth_name TEXT, scope_code TEXT);
                 INSERT INTO scope VALUES ('EPSG', '1024', 'Not known.');
                 INSERT INTO usage VALUES (NULL, NULL, 'helmert_transformation', 'PROJ',
                     'IGNF_RGF93G_TO_EPSG_4326', 'IGNF', '4', 'EPSG', '1024');",
            )
            .unwrap();

        let usages = load_usages(&connection, "helmert_transformation", PROJ);

        assert_eq!(
            usages["IGNF_RGF93G_TO_EPSG_4326"],
            [Usage {
                extent_code: ExtentCode::Authority(authority_code("IGNF", "4")),
                scope: "Not known.",
            }]
        );
    }

    #[test]
    fn args_default_to_writing_and_require_a_proj_db() {
        let proj_db = || ["--proj-db".to_string(), "proj.db".to_string()];

        let args = Args::parse_from(proj_db()).unwrap();
        assert!(args.mode == Mode::Write);
        assert_eq!(args.proj_db, PathBuf::from("proj.db"));

        let args =
            Args::parse_from(std::iter::once("--check".to_string()).chain(proj_db())).unwrap();
        assert!(args.mode == Mode::Check);

        assert!(Args::parse_from(Vec::new()).is_err());
        assert!(Args::parse_from(["--check".to_string()]).is_err());
        assert!(Args::parse_from(["--proj-db".to_string()]).is_err());
        assert!(Args::parse_from(["--nope".to_string()]).is_err());
    }
}
