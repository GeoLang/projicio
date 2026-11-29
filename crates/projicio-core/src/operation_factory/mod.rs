mod candidate;
mod context;
mod execution;
mod extent;
mod filter;
mod search;
mod selection;
mod synthesized;

pub use candidate::CandidateOperation;
pub use context::{
    GridAvailabilityUse, IntermediateCrsUse, OperationAuthority, OperationContext, SpatialCriterion,
};
pub use extent::{AreaOfUse, BoundingBox};
pub use search::create_operations;
pub use selection::{
    CandidateOperations, CrsToCrsOptions, crs_to_crs_operations,
    operations_with_known_grids_available,
};
