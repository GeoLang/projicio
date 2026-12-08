use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use projicio_core::iso19111::authority_factory::{
    OperationOrConversion, create_coordinate_operation_from_urn,
};
use projicio_core::operation_factory::{CoordinateUnits, ProjPipeline};
use projicio_core::{
    Coord3d, Ellipsoid, Error, GeocentricConversion, GeodeticCoord, ProjErrorCode, Transform,
    horizontal_shift_grid,
};

pub const SUITES: [(&str, &str); 2] = [("GIGS", "gigs"), ("test/gie", "proj-gie")];

const TAGS: [&str; 19] = [
    "<gie>",
    "operation",
    "crs_src",
    "crs_dst",
    "use_proj4_init_rules",
    "accept",
    "expect",
    "roundtrip",
    "banner",
    "verbose",
    "direction",
    "tolerance",
    "ignore",
    "require_grid",
    "echo",
    "skip",
    "</gie>",
    "<gie-strict>",
    "</gie-strict>",
];

const DEFAULT_TOLERANCE: f64 = 0.0005;

#[derive(Debug, Clone, PartialEq)]
pub enum Setup {
    CrsPair {
        source: u32,
        target: u32,
    },
    ProjString {
        operation: String,
        // the value of gie.cpp's use_proj4_init_rules command, given to proj_context_use_proj4_init_rules before proj_create
        proj4_init_rules: bool,
    },
    OperationUrn {
        urn: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Direction {
    Forward,
    Inverse,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coordinate {
    pub values: [f64; 4],
    pub dimensions: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    Coordinate(Coordinate),
    Failure { errno: Option<ProjErrorCode> },
    Roundtrip { trips: u32, tolerance: f64 },
}

#[derive(Debug)]
pub struct Case {
    pub line: usize,
    pub block: usize,
    pub setup: Setup,
    pub direction: Direction,
    pub tolerance: f64,
    pub accept: Coordinate,
    pub check: Check,
    pub required_grids: Vec<String>,
}

#[derive(Debug)]
pub enum Outcome {
    Passed,
    Failed(Failure),
    Skipped(SkipReason),
}

#[derive(Debug)]
pub enum Failure {
    Outside {
        error: f64,
    },
    TimeOutside {
        years: f64,
    },
    Raised(Error),
    DidNotFail,
    WrongErrorCode {
        expected: ProjErrorCode,
        error: Error,
    },
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Outside { error } => write!(f, "off by {error:.3e}"),
            Failure::TimeOutside { years } => write!(f, "time off by {years:.3e} years"),
            Failure::Raised(error) => write!(f, "raised {error}"),
            Failure::DidNotFail => write!(f, "returned a coordinate where failure is expected"),
            Failure::WrongErrorCode { expected, error } => {
                write!(f, "raised {error} where {expected:?} is expected")
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkipReason {
    RequiredGridNotRegistered,
}

impl SkipReason {
    pub fn label(self) -> &'static str {
        match self {
            SkipReason::RequiredGridNotRegistered => "require_grid not registered",
        }
    }
}

fn file_names(directory: &Path) -> Result<Vec<String>, String> {
    let entries =
        std::fs::read_dir(directory).map_err(|e| format!("{}: {e}", directory.display()))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", directory.display()))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|name| format!("{}: file name {name:?} is not UTF-8", directory.display()))?;
        names.push(name);
    }
    names.sort();
    Ok(names)
}

pub fn gie_files(directory: &Path) -> Result<Vec<String>, String> {
    let mut names = file_names(directory)?;
    names.retain(|name| name.contains(".gie"));
    Ok(names)
}

pub struct UnreadableTestFile {
    pub name: String,
    pub reason: String,
}

// PROJ 9.9.0's data/CMakeLists.txt copies these from data/tests beside proj.db, two of them renamed, and +datum=NAD27 and +datum=potsdam name them
const TOP_LEVEL_TEST_FILES: [(&str, &str); 7] = [
    ("alaska", "alaska"),
    ("BETA2007.gsb", "BETA2007.gsb"),
    ("conus", "conus"),
    ("egm96_15.gtx", "egm96_15_downsampled.gtx"),
    ("ntf_r93.gsb", "ntf_r93.gsb"),
    ("ntv1_can.dat", "ntv1_can.dat"),
    ("ntv2_0.gsb", "ntv2_0_downsampled.gsb"),
];

pub fn register_proj_test_files(data: &Path) -> Result<Vec<UnreadableTestFile>, String> {
    let directory = data.join("proj-gie/tests");
    let mut files: Vec<(String, PathBuf)> = TOP_LEVEL_TEST_FILES
        .iter()
        .map(|(name, file_name)| (name.to_string(), directory.join(file_name)))
        .collect();
    // PROJ's tests read data/tests from their copy in for_tests/tests, so the suites name each file tests/<file>
    for file_name in file_names(&directory)? {
        files.push((format!("tests/{file_name}"), directory.join(&file_name)));
    }
    let mut unreadable = Vec::new();
    for (name, path) in files {
        if horizontal_shift_grid::is_registered(&name) {
            continue;
        }
        match horizontal_shift_grid::register_file(&name, &path) {
            Ok(()) => {}
            // tests running in parallel can register the same name between is_registered and register_file
            Err(_) if horizontal_shift_grid::is_registered(&name) => {}
            Err(error) => unreadable.push(UnreadableTestFile {
                name,
                reason: error.to_string(),
            }),
        }
    }
    Ok(unreadable)
}

// epsg_grid.gie names the first two with require_grid, and the operations nkg.gie names by URN read the others
const PROJ_DATA_GRIDS: [&str; 5] = [
    "us_nga_egm08_25.tif",
    "fr_ign_RAF20.tif",
    "eur_nkg_nkgrf03vel_realigned.tif",
    "eur_nkg_nkgrf17vel.tif",
    "no_kv_NKGETRF14_EPSG7922_2000.tif",
];

pub fn register_proj_data_grids() -> bool {
    let Some(directory) = crate::proj_data::proj_data_directory(&PROJ_DATA_GRIDS) else {
        return false;
    };
    for grid_name in PROJ_DATA_GRIDS {
        horizontal_shift_grid::register_from_directory(&directory, grid_name).unwrap();
    }
    true
}

fn chomp(line: &str) -> &str {
    let uncommented = line.split_once('#').map_or(line, |(before, _)| before);
    uncommented.trim_matches(|c: char| c.is_ascii_whitespace() || c == ';')
}

fn shrink(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut after_space = false;
    let mut in_string = false;
    let mut chars = chomp(text).chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            collapsed.push(c);
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    collapsed.push('"');
                    chars.next();
                } else {
                    in_string = false;
                }
            }
            continue;
        }
        let c = if c == '+' && (collapsed.is_empty() || after_space) {
            ' '
        } else {
            c
        };
        if c == '"' && collapsed.ends_with('=') {
            in_string = true;
            after_space = false;
            collapsed.push(c);
        } else if c.is_ascii_whitespace() || c == ';' {
            if !after_space && !collapsed.is_empty() {
                collapsed.push(' ');
            }
            after_space = true;
        } else {
            after_space = false;
            collapsed.push(c);
        }
    }

    let mut shrunk = String::with_capacity(collapsed.len());
    for c in collapsed.chars() {
        if (c == '=' || c == ',') && shrunk.ends_with(' ') {
            shrunk.pop();
        }
        if c == ' ' && (shrunk.ends_with('=') || shrunk.ends_with(',')) {
            continue;
        }
        shrunk.push(c);
    }
    shrunk
}

fn tag_of(line: &str) -> Option<&'static str> {
    TAGS.iter().copied().find(|tag| line.starts_with(tag))
}

fn is_decoration(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes.len() >= 5 && bytes[1..5].iter().all(|&byte| byte == bytes[0])
}

struct Command {
    tag: &'static str,
    args: String,
    line: usize,
}

fn read_block(lines: &[&str], mut index: usize, commands: &mut Vec<Command>) -> usize {
    loop {
        let Some((start, tag)) =
            (index..lines.len()).find_map(|i| tag_of(lines[i]).map(|tag| (i, tag)))
        else {
            return lines.len();
        };
        if tag == "</gie>" {
            return start + 1;
        }
        let end = (start + 1..lines.len())
            .find(|&i| is_decoration(lines[i]) || tag_of(lines[i]).is_some());
        // gie drops a command that is still open at the end of the file
        let Some(end) = end else {
            return lines.len();
        };
        let mut args = lines[start][tag.len()..].to_string();
        for line in &lines[start + 1..end] {
            args.push(' ');
            args.push_str(line);
        }
        commands.push(Command {
            tag,
            args: shrink(&args),
            line: start + 1,
        });
        index = end;
    }
}

fn read_strict_block(
    lines: &[&str],
    mut index: usize,
    commands: &mut Vec<Command>,
) -> Result<usize, String> {
    while index < lines.len() {
        let line = lines[index];
        let number = index + 1;
        index += 1;
        if line.is_empty() || is_decoration(line) {
            continue;
        }
        let tag = tag_of(line)
            .ok_or_else(|| format!("line {number}: unknown command in <gie-strict>: {line}"))?;
        let mut args = shrink(&line[tag.len()..]);
        while args.ends_with('\\') {
            args.pop();
            // gie drops a continued command that is still open at the end of the file
            let Some(next) = lines.get(index) else {
                return Ok(lines.len());
            };
            index += 1;
            let next = tag_of(next).map_or(*next, |next_tag| &next[next_tag.len()..]);
            args = shrink(&format!("{args} {next}"));
        }
        if tag == "</gie-strict>" {
            return Ok(index);
        }
        commands.push(Command {
            tag,
            args,
            line: number,
        });
    }
    Ok(index)
}

fn read_commands(text: &str) -> Result<Vec<Command>, String> {
    // gie reads lines with fgets and drops a last line that has no newline
    let lines: Vec<&str> = text
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .map(chomp)
        .collect();
    let mut commands = Vec::new();
    let mut index = 0;
    while let Some(start) = (index..lines.len())
        .find(|&i| lines[i].starts_with("<gie>") || lines[i].starts_with("<gie-strict>"))
    {
        index = if lines[start].starts_with("<gie-strict>") {
            read_strict_block(&lines, start + 1, &mut commands)?
        } else {
            read_block(&lines, start + 1, &mut commands)
        };
    }
    Ok(commands)
}

fn leading_number(word: &str) -> Option<f64> {
    if word
        .get(..3)
        .is_some_and(|start| start.eq_ignore_ascii_case("nan"))
    {
        return Some(f64::NAN);
    }
    let candidate: String = word
        .chars()
        .take_while(|c| c.is_ascii_digit() || "+-._eE".contains(*c))
        .filter(|&c| c != '_')
        .collect();
    (1..=candidate.len())
        .rev()
        .find_map(|end| candidate[..end].parse::<f64>().ok())
}

fn scaled_length(text: &str) -> Option<f64> {
    // gie's strtod_scaled turns angles into metres along GRS80's equator
    const GRS80_METRES_PER_DEGREE: f64 = 111319.4908;
    let text = text.trim_start();
    let (number, unit) = text.split_once(' ').unwrap_or((text, ""));
    let value = leading_number(number)?;
    Some(match unit {
        "km" => value * 1000.0,
        "m" => value,
        "dm" => value / 10.0,
        "cm" => value / 100.0,
        "mm" => value / 1000.0,
        "um" => value / 1e6,
        "nm" => value / 1e9,
        "rad" => GRS80_METRES_PER_DEGREE * value.to_degrees(),
        "deg" => GRS80_METRES_PER_DEGREE * value,
        _ => value,
    })
}

const DEGREE_MINUTE_SECOND_DIVISORS: [f64; 3] = [1.0, 60.0, 3600.0];

fn dms_degrees(word: &str) -> Option<f64> {
    let (mut sign, mut rest) = match word.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, word.strip_prefix('+').unwrap_or(word)),
    };
    let mut degrees = 0.0;
    let mut next_unit = 0;
    while next_unit < DEGREE_MINUTE_SECOND_DIVISORS.len() {
        let digits = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        if digits == 0 {
            break;
        }
        let value: f64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let mut symbols = rest.chars();
        let unit = match symbols.next() {
            Some('d' | 'D' | '°') => 0,
            Some('\'') => 1,
            Some('"') => 2,
            _ => {
                degrees += value / DEGREE_MINUTE_SECOND_DIVISORS[next_unit];
                break;
            }
        };
        if unit < next_unit {
            return None;
        }
        degrees += value / DEGREE_MINUTE_SECOND_DIVISORS[unit];
        rest = symbols.as_str();
        next_unit = unit + 1;
    }
    let mut symbols = rest.chars();
    match symbols.next() {
        Some('N' | 'n' | 'E' | 'e') => {
            sign = 1.0;
            rest = symbols.as_str();
        }
        Some('S' | 's' | 'W' | 'w') => {
            sign = -1.0;
            rest = symbols.as_str();
        }
        _ => {}
    }
    rest.is_empty().then_some(sign * degrees)
}

fn coordinate_value(word: &str) -> Option<f64> {
    if word.starts_with("HUGE_VAL") {
        return Some(f64::INFINITY);
    }
    word.replace('_', "")
        .parse::<f64>()
        .ok()
        .or_else(|| dms_degrees(word))
}

fn parse_coordinate(args: &str) -> Option<Coordinate> {
    let mut values = [0.0; 4];
    let mut dimensions = 0;
    for (index, word) in args.split_whitespace().take(4).enumerate() {
        let Some(value) = coordinate_value(word) else {
            break;
        };
        values[index] = value;
        dimensions = index + 1;
    }
    (dimensions >= 2).then_some(Coordinate { values, dimensions })
}

fn epsg_code(spec: &str) -> Option<u32> {
    let (authority, code) = spec.split_once(':')?;
    if !authority.eq_ignore_ascii_case("epsg") {
        return None;
    }
    code.parse().ok()
}

fn operation_setup(operation: &str, proj4_init_rules: bool) -> Setup {
    if operation.starts_with("urn:") {
        return Setup::OperationUrn {
            urn: operation.to_string(),
        };
    }
    Setup::ProjString {
        operation: operation.to_string(),
        proj4_init_rules,
    }
}

// gie.cpp's names of the error codes projicio raises
const ERROR_CODE_NAMES: [(&str, ProjErrorCode); 11] = [
    (
        "invalid_op_wrong_syntax",
        ProjErrorCode::InvalidOpWrongSyntax,
    ),
    ("invalid_op_missing_arg", ProjErrorCode::InvalidOpMissingArg),
    (
        "invalid_op_illegal_arg_value",
        ProjErrorCode::InvalidOpIllegalArgValue,
    ),
    (
        "invalid_op_mutually_exclusive_args",
        ProjErrorCode::InvalidOpMutuallyExclusiveArgs,
    ),
    (
        "invalid_op_file_not_found_or_invalid",
        ProjErrorCode::InvalidOpFileNotFoundOrInvalid,
    ),
    (
        "coord_transfm_invalid_coord",
        ProjErrorCode::CoordTransfmInvalidCoord,
    ),
    (
        "coord_transfm_outside_projection_domain",
        ProjErrorCode::CoordTransfmOutsideProjectionDomain,
    ),
    (
        "coord_transfm_outside_grid",
        ProjErrorCode::CoordTransfmOutsideGrid,
    ),
    (
        "coord_transfm_missing_time",
        ProjErrorCode::CoordTransfmMissingTime,
    ),
    ("other", ProjErrorCode::Other),
    ("no_inverse_op", ProjErrorCode::OtherNoInverseOp),
];

fn error_code(name: &str) -> Result<ProjErrorCode, String> {
    ERROR_CODE_NAMES
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, code)| *code)
        .ok_or_else(|| format!("errno {name} is no error code projicio raises"))
}

fn expectation(args: &str) -> Result<Check, String> {
    if args.starts_with("failure") {
        let mut words = args.split_whitespace().skip(1);
        let errno = match words.next() {
            Some(word) if word.starts_with("errno") => words.next().map(error_code).transpose()?,
            _ => None,
        };
        return Ok(Check::Failure { errno });
    }
    parse_coordinate(args)
        .map(Check::Coordinate)
        .ok_or_else(|| format!("expect {args} is not a coordinate"))
}

fn roundtrip(args: &str, tolerance: f64) -> Result<Check, String> {
    let (count, rest) = args.split_once(' ').unwrap_or((args, ""));
    let trips = match leading_number(count) {
        None => 100,
        Some(count) if (1.0..=1_000_000.0).contains(&count) => count as u32,
        Some(count) => return Err(format!("roundtrip count {count} is outside 1 to 1000000")),
    };
    Ok(Check::Roundtrip {
        trips,
        tolerance: scaled_length(rest).unwrap_or(tolerance),
    })
}

struct Settings {
    direction: Direction,
    tolerance: f64,
    required_grids: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            direction: Direction::Forward,
            tolerance: DEFAULT_TOLERANCE,
            required_grids: Vec::new(),
        }
    }
}

pub fn parse(text: &str) -> Result<Vec<Case>, String> {
    let mut cases = Vec::new();
    let mut setup = None;
    let mut block = 0;
    let mut crs_source = None;
    let mut crs_target = None;
    let mut settings = Settings::default();
    // gie.cpp keeps use_proj4_init_rules from the command to the end of the run, starting false
    let mut proj4_init_rules = false;
    let mut accept = Coordinate {
        values: [0.0; 4],
        dimensions: 0,
    };
    for Command { tag, args, line } in read_commands(text)? {
        match tag {
            "operation" => {
                setup = Some(operation_setup(&args, proj4_init_rules));
                block += 1;
                settings = Settings::default();
            }
            "crs_src" | "crs_dst" => {
                let code = epsg_code(&args)
                    .ok_or_else(|| format!("line {line}: {tag} {args} is not an EPSG code"))?;
                if tag == "crs_src" {
                    crs_source = Some(code);
                } else {
                    crs_target = Some(code);
                }
                if let (Some(source), Some(target)) = (crs_source, crs_target) {
                    setup = Some(Setup::CrsPair { source, target });
                    block += 1;
                    settings = Settings::default();
                    crs_source = None;
                    crs_target = None;
                }
            }
            "accept" => {
                accept = parse_coordinate(&args)
                    .ok_or_else(|| format!("line {line}: accept {args} is not a coordinate"))?;
            }
            "expect" | "roundtrip" => {
                let check = if tag == "expect" {
                    expectation(&args).map_err(|e| format!("line {line}: {e}"))?
                } else {
                    roundtrip(&args, settings.tolerance).map_err(|e| format!("line {line}: {e}"))?
                };
                let setup = setup
                    .clone()
                    .ok_or_else(|| format!("line {line}: {tag} before any operation"))?;
                cases.push(Case {
                    line,
                    block,
                    setup,
                    direction: settings.direction,
                    tolerance: settings.tolerance,
                    accept,
                    check,
                    required_grids: settings.required_grids.clone(),
                });
            }
            "direction" => match args.chars().next() {
                Some('f' | 'F') => settings.direction = Direction::Forward,
                Some('i' | 'I' | 'r' | 'R') => settings.direction = Direction::Inverse,
                _ => {}
            },
            "tolerance" => settings.tolerance = scaled_length(&args).unwrap_or(DEFAULT_TOLERANCE),
            "require_grid" => {
                if let Some(grid) = args.split_whitespace().next() {
                    settings.required_grids.push(grid.to_string());
                }
            }
            "use_proj4_init_rules" => proj4_init_rules = args == "true",
            "skip" => break,
            _ => {}
        }
    }
    Ok(cases)
}

pub struct CrsAxis {
    unit: String,
    first_axis: String,
}

struct Side {
    code: u32,
    swap_axes: bool,
    angular: bool,
}

impl Side {
    fn spec(&self) -> String {
        format!("EPSG:{}", self.code)
    }

    fn in_projicio_order(&self, coordinate: &Coordinate) -> Coord3d {
        let [x, y, z, _] = coordinate.values;
        if self.swap_axes {
            Coord3d::new(y, x, z)
        } else {
            Coord3d::new(x, y, z)
        }
    }

    fn distance(&self, a: Coord3d, b: Coord3d) -> f64 {
        // gie counts a NaN result as a match when NaN is expected
        if a.x.is_nan() && b.x.is_nan() {
            return 0.0;
        }
        let vertical = a.z - b.z;
        if !self.angular {
            return (a.x - b.x).hypot(a.y - b.y).hypot(vertical);
        }
        // proj_lpz_dist is the hypotenuse of the geodesic distance and the height difference
        surface_distance(
            &Ellipsoid::GRS80,
            [a.x.to_radians(), a.y.to_radians()],
            [b.x.to_radians(), b.y.to_radians()],
        )
        .hypot(vertical)
    }
}

fn surface_distance(ellipsoid: &Ellipsoid, a: [f64; 2], b: [f64; 2]) -> f64 {
    // the chord is within a micrometre of gie's geodesic distance below 1 km
    let conversion =
        GeocentricConversion::new(ellipsoid).expect("ProjPipeline::new and GRS80 give ellipsoids");
    let geocentric = |[longitude, latitude]: [f64; 2]| {
        conversion.forward(GeodeticCoord {
            longitude,
            latitude,
            height: 0.0,
        })
    };
    // a latitude past the pole has no geocentric point, and matches nothing
    let (Ok(p), Ok(q)) = (geocentric(a), geocentric(b)) else {
        return f64::INFINITY;
    };
    ((p.x - q.x).powi(2) + (p.y - q.y).powi(2) + (p.z - q.z).powi(2)).sqrt()
}

pub struct AxisTable(HashMap<u32, CrsAxis>);

impl AxisTable {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut axes = HashMap::new();
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let [code, unit, first_axis] = fields[..] else {
                return Err(format!(
                    "{}: want three tab-separated fields in {line:?}",
                    path.display()
                ));
            };
            let code = code
                .parse::<u32>()
                .map_err(|e| format!("{}: code {code:?}: {e}", path.display()))?;
            axes.insert(
                code,
                CrsAxis {
                    unit: unit.to_string(),
                    first_axis: first_axis.to_string(),
                },
            );
        }
        Ok(Self(axes))
    }

    pub fn get(&self, code: u32) -> Option<&CrsAxis> {
        self.0.get(&code)
    }

    fn axis(&self, code: u32) -> &CrsAxis {
        self.get(code)
            .unwrap_or_else(|| panic!("EPSG:{code} is missing from crs_axes.tsv"))
    }

    fn crs_side(&self, code: u32) -> Side {
        let axis = self.axis(code);
        let first_axis = axis.first_axis.to_ascii_lowercase();
        // gie swaps the axes when the first axis name contains latitude or northing
        let swap_axes = first_axis.contains("latitude") || first_axis.contains("northing");
        Side {
            code,
            swap_axes,
            angular: axis.unit == "degree",
        }
    }
}

fn within(error: f64, tolerance: f64) -> Outcome {
    if error <= tolerance {
        Outcome::Passed
    } else {
        Outcome::Failed(Failure::Outside { error })
    }
}

// gie.cpp's TEMPORAL_THRESHOLD_IN_YEAR
const TIME_TOLERANCE_IN_YEARS: f64 = 1e-4;

fn compare(
    target: &Side,
    output: Coord3d,
    output_time: f64,
    expected: &Coordinate,
    tolerance: f64,
) -> Outcome {
    // gie zeroes the output height when the expected coordinate has no height
    let output = if expected.dimensions < 3 {
        Coord3d { z: 0.0, ..output }
    } else {
        output
    };
    let years = (expected.values[3] - output_time).abs();
    match within(
        target.distance(output, target.in_projicio_order(expected)),
        tolerance,
    ) {
        Outcome::Passed if expected.dimensions == 4 && years > TIME_TOLERANCE_IN_YEARS => {
            Outcome::Failed(Failure::TimeOutside { years })
        }
        outcome => outcome,
    }
}

fn roundtrip_distance(
    forward: &Transform,
    inverse: &Transform,
    source: &Side,
    start: Coord3d,
    trips: u32,
) -> Result<f64, Error> {
    // proj_roundtrip takes half a step forward, trips - 1 full steps, then half a step back
    let mut point = forward.convert(start)?;
    for _ in 1..trips {
        point = forward.convert(inverse.convert(point)?)?;
    }
    Ok(source.distance(start, inverse.convert(point)?))
}

fn angular_components(operation: &str, direction: Direction) -> [bool; 4] {
    // gie's torad_coord converts the coordinates whose letter in +axis is n, e, w or s, reading +axis in the inverse direction only and enut otherwise
    let axis = match direction {
        Direction::Inverse => operation
            .split(' ')
            .find_map(|word| word.strip_prefix("axis="))
            .unwrap_or("enut"),
        Direction::Forward => "enut",
    };
    let mut components = [false; 4];
    for (component, letter) in components.iter_mut().zip(axis.chars()) {
        *component = "news".contains(letter);
    }
    components
}

fn in_radians(values: [f64; 4], components: [bool; 4]) -> [f64; 4] {
    std::array::from_fn(|index| {
        if components[index] {
            values[index].to_radians()
        } else {
            values[index]
        }
    })
}

fn lpz_distance(ellipsoid: &Ellipsoid, a: [f64; 4], b: [f64; 4]) -> f64 {
    // dist.cpp proj_lpz_dist, HUGE_VAL for a HUGE_VAL longitude
    if a[0] == f64::INFINITY || b[0] == f64::INFINITY {
        return f64::INFINITY;
    }
    surface_distance(ellipsoid, [a[0], a[1]], [b[0], b[1]]).hypot(a[2] - b[2])
}

fn xyz_distance(a: [f64; 4], b: [f64; 4]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
}

struct ProjStringRun<'a> {
    pipeline: &'a ProjPipeline,
    forward: bool,
}

impl ProjStringRun<'_> {
    fn there(&self, point: [f64; 4]) -> Result<[f64; 4], Error> {
        if self.forward {
            self.pipeline.forward(point)
        } else {
            self.pipeline.inverse(point)
        }
    }

    fn back(&self, point: [f64; 4]) -> Result<[f64; 4], Error> {
        if self.forward {
            self.pipeline.inverse(point)
        } else {
            self.pipeline.forward(point)
        }
    }

    fn input_units(&self) -> CoordinateUnits {
        if self.forward {
            self.pipeline.input_units()
        } else {
            self.pipeline.output_units()
        }
    }

    fn output_units(&self) -> CoordinateUnits {
        if self.forward {
            self.pipeline.output_units()
        } else {
            self.pipeline.input_units()
        }
    }

    fn roundtrip_distance(&self, start: [f64; 4], trips: u32) -> Result<f64, Error> {
        // proj_roundtrip takes half a step, trips - 1 full steps back and forth, then half a step back
        let mut point = self.there(start)?;
        for _ in 1..trips {
            point = self.there(self.back(point)?)?;
        }
        let end = self.back(point)?;
        // proj_roundtrip counts all NaN output from a start with a NaN as no deviation
        if start.iter().any(|value| value.is_nan()) && end.iter().all(|value| value.is_nan()) {
            return Ok(0.0);
        }
        Ok(if self.input_units() == CoordinateUnits::Radians {
            lpz_distance(&self.pipeline.ellipsoid(), start, end)
        } else {
            xyz_distance(start, end)
        })
    }
}

fn compare_proj_string_output(
    run: &ProjStringRun,
    output: [f64; 4],
    expected: &Coordinate,
    components: [bool; 4],
    tolerance: f64,
) -> Outcome {
    // gie's expect zeroes the output coordinates the expected coordinate does not give
    let mut output = output;
    if expected.dimensions < 4 {
        output[3] = 0.0;
    }
    if expected.dimensions < 3 {
        output[2] = 0.0;
    }
    let output_units = run.output_units();
    let expected_values = if output_units == CoordinateUnits::Radians {
        in_radians(expected.values, components)
    } else {
        expected.values
    };
    let ellipsoid = run.pipeline.ellipsoid();
    let error = if output[0].is_nan() && expected_values[0].is_nan() {
        0.0
    } else {
        match output_units {
            CoordinateUnits::Radians => lpz_distance(&ellipsoid, expected_values, output),
            CoordinateUnits::Degrees => lpz_distance(
                &ellipsoid,
                in_radians(expected_values, [true, true, false, false]),
                in_radians(output, [true, true, false, false]),
            ),
            CoordinateUnits::Whatever | CoordinateUnits::Projected | CoordinateUnits::Cartesian => {
                xyz_distance(expected_values, output)
            }
        }
    };
    let years = (expected_values[3] - output[3]).abs();
    match within(error, tolerance) {
        Outcome::Passed if expected.dimensions == 4 && years > TIME_TOLERANCE_IN_YEARS => {
            Outcome::Failed(Failure::TimeOutside { years })
        }
        outcome => outcome,
    }
}

fn expected_failure(errno: Option<ProjErrorCode>, error: Error) -> Outcome {
    // gie passes any failure without an errno, and with one only a failure that sets that error code
    match (errno, &error) {
        (None, _) => Outcome::Passed,
        (Some(expected), Error::Proj { code, .. }) if *code == expected => Outcome::Passed,
        (Some(expected), _) => Outcome::Failed(Failure::WrongErrorCode { expected, error }),
    }
}

type BlockPipeline = Option<(usize, ProjPipeline)>;

type PipelineCreation = fn(&str) -> Result<ProjPipeline, Error>;

fn run_proj_string(
    case: &Case,
    operation: &str,
    create: PipelineCreation,
    block_pipeline: &mut BlockPipeline,
) -> Outcome {
    if block_pipeline
        .as_ref()
        .is_some_and(|(block, _)| *block != case.block)
    {
        *block_pipeline = None;
    }
    let pipeline = match block_pipeline {
        Some((_, pipeline)) => pipeline,
        None => match create(operation) {
            Ok(pipeline) => &block_pipeline.insert((case.block, pipeline)).1,
            Err(error) => {
                // gie counts an operation proj_create refuses as the expected failure, and an operator projicio has not ported is no such refusal
                let refused_by_proj = !matches!(error, Error::OperationNotExecutable { .. });
                return match case.check {
                    Check::Failure { errno } if refused_by_proj => expected_failure(errno, error),
                    _ => Outcome::Failed(Failure::Raised(error)),
                };
            }
        },
    };
    let run = ProjStringRun {
        pipeline,
        forward: case.direction == Direction::Forward,
    };
    let components = angular_components(operation, case.direction);
    let start = if run.input_units() == CoordinateUnits::Radians {
        in_radians(case.accept.values, components)
    } else {
        case.accept.values
    };
    match &case.check {
        Check::Coordinate(expected) => match run.there(start) {
            Ok(output) => {
                compare_proj_string_output(&run, output, expected, components, case.tolerance)
            }
            Err(error) => Outcome::Failed(Failure::Raised(error)),
        },
        Check::Failure { errno } => match run.there(start) {
            Ok(_) => Outcome::Failed(Failure::DidNotFail),
            Err(error) => expected_failure(*errno, error),
        },
        Check::Roundtrip { trips, tolerance } => match run.roundtrip_distance(start, *trips) {
            Ok(distance) => within(distance, *tolerance),
            Err(error) => Outcome::Failed(Failure::Raised(error)),
        },
    }
}

fn operation_grids_registered(urn: &str) -> bool {
    // PROJ runs nkg.gie as a network test, which reaches the grids its operations name, and run_proj_string raises for a URN projicio cannot build
    create_coordinate_operation_from_urn(urn).map_or(true, |object| match object {
        OperationOrConversion::Operation(operation) => operation
            .grids_needed()
            .iter()
            .all(|grid| horizontal_shift_grid::is_available(grid.file_name)),
        OperationOrConversion::Conversion(_) => true,
    })
}

pub fn run_file(cases: &[Case], axes: &AxisTable) -> Vec<Outcome> {
    // gie.cpp runs every case after an operation command on the one PJ it creates, and gridshift.cpp keeps its HORIZONTAL_OFFSET fallback on that PJ
    let mut block_pipeline = None;
    cases
        .iter()
        .map(|case| run_in_block(case, axes, &mut block_pipeline))
        .collect()
}

fn run_in_block(case: &Case, axes: &AxisTable, block_pipeline: &mut BlockPipeline) -> Outcome {
    if case
        .required_grids
        .iter()
        .any(|grid| !horizontal_shift_grid::is_available(grid))
    {
        return Outcome::Skipped(SkipReason::RequiredGridNotRegistered);
    }
    let (source, target) = match &case.setup {
        Setup::CrsPair { source, target } => (axes.crs_side(*source), axes.crs_side(*target)),
        Setup::ProjString {
            operation,
            proj4_init_rules,
        } => {
            let create: PipelineCreation = if *proj4_init_rules {
                ProjPipeline::new_with_proj4_init_rules
            } else {
                ProjPipeline::new
            };
            return run_proj_string(case, operation, create, block_pipeline);
        }
        Setup::OperationUrn { urn } if !operation_grids_registered(urn) => {
            return Outcome::Skipped(SkipReason::RequiredGridNotRegistered);
        }
        Setup::OperationUrn { urn } => {
            return run_proj_string(case, urn, ProjPipeline::new, block_pipeline);
        }
    };
    let (source, target) = match case.direction {
        Direction::Forward => (source, target),
        Direction::Inverse => (target, source),
    };

    let accepted_time = case.accept.values[3];
    let transform_between = |from: &Side, to: &Side| {
        if case.accept.dimensions == 4 {
            Transform::at_epoch(&from.spec(), &to.spec(), accepted_time)
        } else {
            Transform::new(&from.spec(), &to.spec())
        }
    };
    let forward = match (transform_between(&source, &target), &case.check) {
        (Ok(transform), _) => transform,
        (Err(error), Check::Failure { errno }) => return expected_failure(*errno, error),
        (Err(error), _) => return Outcome::Failed(Failure::Raised(error)),
    };
    let start = source.in_projicio_order(&case.accept);
    match &case.check {
        Check::Coordinate(expected) => match forward.convert(start) {
            // proj_trans returns the time it is given between two CRSs without an epoch, and Coord3d has no time
            Ok(output) => compare(&target, output, accepted_time, expected, case.tolerance),
            Err(error) => Outcome::Failed(Failure::Raised(error)),
        },
        Check::Failure { errno } => match forward.convert(start) {
            Ok(_) => Outcome::Failed(Failure::DidNotFail),
            Err(error) => expected_failure(*errno, error),
        },
        Check::Roundtrip { trips, tolerance } => {
            let distance = transform_between(&target, &source)
                .and_then(|inverse| roundtrip_distance(&forward, &inverse, &source, start, *trips));
            match distance {
                Ok(distance) => within(distance, *tolerance),
                Err(error) => Outcome::Failed(Failure::Raised(error)),
            }
        }
    }
}
