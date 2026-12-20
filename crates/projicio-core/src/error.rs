use thiserror::Error;

use crate::{Bounds, Coord3d};

// proj.h's PROJ_ERR_ constants without their prefix
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjErrorCode {
    InvalidOpWrongSyntax,
    InvalidOpMissingArg,
    InvalidOpIllegalArgValue,
    InvalidOpMutuallyExclusiveArgs,
    InvalidOpFileNotFoundOrInvalid,
    CoordTransfmInvalidCoord,
    CoordTransfmOutsideProjectionDomain,
    CoordTransfmOutsideGrid,
    CoordTransfmMissingTime,
    Other,
    OtherNoInverseOp,
}

/// Errors that can occur during coordinate transformations.
#[derive(Debug, Error)]
pub enum Error {
    #[error("{kind} {code} is not in the registry")]
    NoSuchAuthorityCode { kind: &'static str, code: String },

    #[error("cannot build {kind} {code}: {reason}")]
    Factory {
        kind: &'static str,
        code: String,
        reason: String,
    },

    #[error("unsupported CRS: {0}")]
    UnsupportedCrs(String),

    #[error("invalid compound CRS: {0}")]
    InvalidCompoundCrs(String),

    #[error("invalid WKT: {0}")]
    InvalidWkt(String),

    #[error("cannot write WKT: {0}")]
    UnsupportedWkt(String),

    #[error("{reason} ({code:?})")]
    Proj { code: ProjErrorCode, reason: String },

    #[error("+proj={projection} does not read {}", parameters.iter().map(|key| format!("+{key}")).collect::<Vec<_>>().join(", "))]
    UnreadProjStringParameters {
        projection: String,
        parameters: Vec<String>,
    },

    #[error("projection error: {0}")]
    ProjectionError(String),

    #[error("grid error: {0}")]
    GridError(String),

    #[error("invalid PROJJSON: {0}")]
    InvalidProjJson(String),

    #[error("invalid saved transform: {0}")]
    InvalidSavedTransform(String),

    #[error("cannot write PROJ string: {0}")]
    UnsupportedProjString(String),

    #[error("invalid CF grid mapping: {0}")]
    InvalidCfGridMapping(String),

    #[error("cannot write CF grid mapping: {0}")]
    UnsupportedCfGridMapping(String),

    #[error("no coordinate operation from {source_crs} to {target_crs} covers the point")]
    NoOperation {
        source_crs: String,
        target_crs: String,
    },

    #[error("cannot run {operation}: {reason}")]
    OperationNotExecutable { operation: String, reason: String },

    #[error("column {column} has {length} values and column x has {x_length}")]
    ColumnLengthMismatch {
        column: &'static str,
        length: usize,
        x_length: usize,
    },

    #[error("the Jacobian at {point:?} needs {stencil_point:?}, which does not convert: {source}")]
    JacobianStencilPointFailed {
        point: Coord3d,
        stencil_point: Coord3d,
        source: Box<Error>,
    },

    #[error(
        "an approximation grid needs finite bounds with min below max and a finite maximum error above zero, got {bounds:?} and {maximum_error}"
    )]
    InvalidApproximationGridInput { bounds: Bounds, maximum_error: f64 },

    #[error(
        "approximation grid cell {cell:?} is at the smallest cell size and still fails: {reason}"
    )]
    ApproximationGridCellFailed { cell: Bounds, reason: String },

    #[error(
        "approximation grids are 2D and pass z through, and the transform changes the height at {point:?} to {height}"
    )]
    ApproximationGridHeightChanged { point: Coord3d, height: f64 },

    #[error("{point:?} is outside the approximation grid bounds {bounds:?}")]
    PointOutsideApproximationGrid { point: Coord3d, bounds: Bounds },
}
