mod candidate;
mod context;
mod execution;
mod extent;
mod filter;
mod search;
mod selection;
mod synthesized;

pub use candidate::CandidateOperation;
pub(crate) use candidate::{BALLPARK_GEOCENTRIC_TRANSLATION, NULL_GEOGRAPHIC_OFFSET, concatenate};
pub use context::{
    GridAvailabilityUse, IntermediateCrsUse, OperationAuthority, OperationContext, SpatialCriterion,
};
pub use execution::proj_string_text;
pub use execution::{CoordinateUnits, ProjPipeline};
pub(crate) use execution::{ProjectionLanes, RotatedProjection, rotated_projection};
pub use extent::{AreaOfUse, BoundingBox};
pub use search::create_operations;
pub(crate) use search::{
    RegistryAuthority, geodetic_crs_codes_with_datum, geodetic_crs_datum, geodetic_crs_type,
    promote_to_3d, records_named_ignoring_ascii_case, sqlite_code_order,
};
pub use selection::{
    CandidateOperations, CrsToCrsOptions, crs_to_crs_operations,
    operations_with_known_grids_available, operations_with_known_grids_available_at,
};
pub(crate) use synthesized::{axis_count, normalized_for_visualization};
