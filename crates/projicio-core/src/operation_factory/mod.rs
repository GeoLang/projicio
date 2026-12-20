mod candidate;
mod context;
mod execution;
mod extent;
#[cfg(feature = "registry")]
mod filter;
#[cfg(feature = "registry")]
mod search;
mod selection;
mod synthesized;

pub use candidate::CandidateOperation;
#[cfg(feature = "registry")]
pub(crate) use candidate::{BALLPARK_GEOCENTRIC_TRANSLATION, NULL_GEOGRAPHIC_OFFSET, concatenate};
pub use context::{
    GridAvailabilityUse, IntermediateCrsUse, OperationAuthority, OperationContext, SpatialCriterion,
};
pub use execution::proj_string_text;
pub use execution::{CoordinateUnits, ProjPipeline};
pub(crate) use execution::{ProjectionLanes, RotatedProjection, rotated_projection};
pub use extent::{AreaOfUse, BoundingBox};
#[cfg(feature = "registry")]
pub use search::create_operations;
#[cfg(feature = "registry")]
pub(crate) use search::{
    RegistryAuthority, geodetic_crs_codes_with_datum, geodetic_crs_datum, geodetic_crs_type,
    records_named_ignoring_ascii_case, sqlite_code_order,
};
pub use selection::{
    CandidateOperations, ChosenOperation, CrsToCrsOptions, MissingGrid, OperationChoice,
    SkippedOperation,
};
#[cfg(feature = "registry")]
pub use selection::{
    crs_to_crs_operations, operations_with_known_grids_available,
    operations_with_known_grids_available_at,
};
#[cfg(feature = "registry")]
pub(crate) use synthesized::normalized_for_visualization;
pub(crate) use synthesized::{axes_of_crs, axis_count};
