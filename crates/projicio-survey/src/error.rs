use thiserror::Error;

use crate::DatumPart;

#[derive(Debug, Clone, PartialEq, Error)]
pub enum Error {
    #[error("{text:?}, character {position}: {reason}")]
    Text {
        text: String,
        position: usize,
        reason: String,
    },

    #[error("a curve needs two of its elements, {given} given")]
    TooFewCurveElements { given: usize },

    #[error("no curve has these elements: {reason}")]
    ImpossibleCurve { reason: String },

    #[error("the {element} is {written} and the other elements give {computed}")]
    ContradictoryCurveElement {
        element: &'static str,
        written: f64,
        computed: f64,
    },

    #[error("course {course}: {reason}")]
    Course { course: usize, reason: String },

    #[error("the traverse has no courses")]
    NoCourses,

    #[error("{0} is not a finite coordinate")]
    NotFinite(f64),

    #[error("the two points are the same, so there is no direction between them")]
    SamePoint,

    #[error(
        "the transit rule cannot correct the {axis}, no course changes it and it is off by {misclosure}"
    )]
    NothingToCorrect { axis: &'static str, misclosure: f64 },

    #[error("the two directions are parallel, so their lines have no single crossing")]
    ParallelDirections,

    #[error("the two circles are the same")]
    SameCircle,

    #[error("the radius is {0}, and it must be above zero")]
    NoRadius(f64),

    #[error("{0} is not a projected CRS on a geographic one")]
    NotProjected(String),

    #[error("{0}")]
    UnreadCrs(String),

    #[error("the axes of {0} do not point east and north")]
    AxesNotEastAndNorth(String),

    #[error("the CRS does not convert this point: {0}")]
    Conversion(String),

    #[error(
        "{crs} is not conformal, so its scale depends on the direction: at {easting}, {northing} it is {along_easting} along the easting and {along_northing} along the northing"
    )]
    NotConformal {
        crs: String,
        easting: f64,
        northing: f64,
        along_easting: f64,
        along_northing: f64,
    },

    #[error("the description has no \"thence\", so it has no courses to read")]
    NoThence,

    #[error("line {line}: {reason}")]
    TraverseFile { line: usize, reason: String },

    #[error("line {line}: {reason}")]
    StarNetFile { line: usize, reason: String },

    #[error("station {name} is in the network twice")]
    RepeatedStation { name: String },

    #[error("{measurement} has one station twice")]
    MeasurementToItself { measurement: String },

    #[error("{measurement}: {reason}")]
    Measurement { measurement: String, reason: String },

    #[error("station {station}: {reason}")]
    Station { station: String, reason: String },

    #[error("station {station} is measured and has no approximate coordinates")]
    NoApproximateCoordinates { station: String },

    #[error("station {station} is levelled and has no approximate height")]
    NoApproximateHeight { station: String },

    #[error("stations {first} and {second} have the same coordinates")]
    StationsAtOnePoint { first: String, second: String },

    #[error("the network has {unknowns} unknowns, and {largest} is the most this solver takes")]
    TooManyUnknowns { unknowns: usize, largest: usize },

    #[error("the network has no measurement or weighted coordinate to adjust")]
    NothingToAdjust,

    #[error(
        "nothing fixes the {} of {}, so the network needs fixed coordinates or measurements that do, or a free adjustment",
        joined(.missing),
        .stations.join(", ")
    )]
    IncompleteDatum {
        missing: Vec<DatumPart>,
        stations: Vec<String>,
    },

    #[error(
        "a free adjustment takes one connected network, and nothing ties the {} of {} to the other stations",
        joined(.missing),
        .stations.join(", ")
    )]
    SeparateFreeNetwork {
        missing: Vec<DatumPart>,
        stations: Vec<String>,
    },

    #[error("the measurements do not determine {}", .stations.join(", "))]
    Undetermined { stations: Vec<String> },

    #[error(
        "{measurement} is held fixed, and the fixed coordinates and other fixed measurements already give it a value"
    )]
    NothingLeftToFix { measurement: String },

    #[error(
        "the coordinates still move by {largest_shift_metres} m after {iterations} iterations, so the approximate coordinates are too far off or a measurement is wrong"
    )]
    NoConvergence {
        iterations: usize,
        largest_shift_metres: f64,
    },

    #[error("{0} is not a height")]
    NotAHeight(f64),

    #[error(
        "the network is in units of {metres_per_unit} m and {crs} in units of {grid_metres_per_unit} m, and ground measurements need the coordinates of the CRS"
    )]
    DifferentGridUnit {
        crs: String,
        grid_metres_per_unit: f64,
        metres_per_unit: f64,
    },

    #[error(
        "it is measured on the ground and station {station} has no height, so it needs an elevation there or one height for the whole project"
    )]
    NoHeightToReduceWith { station: String },

    #[error(
        "ground distances are reduced with the heights of the stations, and nothing fixes those heights: give an elevation or one height for the whole project"
    )]
    FreeHeights,

    #[error("ground measurements with an azimuth need its north, grid or geodetic")]
    NoAzimuthNorth,

    #[error("the traverse file has no {code} line")]
    MissingTraverseFileLine { code: &'static str },

    #[error(
        "{0:?} is not a length unit, the units are metre, foot, us-survey-foot, chain, rod and vara=<metres>"
    )]
    UnknownLengthUnit(String),
}

fn joined(parts: &[DatumPart]) -> String {
    let names: Vec<String> = parts.iter().map(DatumPart::to_string).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    }
}
