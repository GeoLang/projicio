use thiserror::Error;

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

    #[error("the traverse file has no {code} line")]
    MissingTraverseFileLine { code: &'static str },

    #[error(
        "{0:?} is not a length unit, the units are metre, foot, us-survey-foot, chain, rod and vara=<metres>"
    )]
    UnknownLengthUnit(String),
}
