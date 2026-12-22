#[cfg(feature = "registry")]
pub mod authority_factory;
#[cfg(not(feature = "registry"))]
pub(crate) use crate::without_registry::{authority_factory, identify};
#[cfg(feature = "registry")]
mod auto_identify_epsg;
mod cf_grid_mapping;
pub mod common;
pub mod coordinate_operation;
pub mod coordinate_system;
pub mod crs;
pub(crate) mod crs_dimensions;
pub(crate) mod crs_proj_string;
pub mod datum;
#[cfg(feature = "registry")]
mod geokeys;
#[cfg(feature = "registry")]
mod identify;
pub mod metadata;
pub mod method_and_parameter_codes;
pub mod operation;
pub(crate) mod proj_init;
pub(crate) use identify::{
    epsg_projected_crs_codes_named, first_datum_named, first_ellipsoid_named,
    first_epsg_geographic_crs_named, only_full_epsg_match,
};
pub(crate) mod proj_pipeline;
mod proj_string;
mod projjson;
pub(crate) mod saved;
#[cfg(feature = "registry")]
mod user_input;
#[cfg(feature = "registry")]
pub use user_input::CoordinateMetadata;
#[cfg(feature = "registry")]
pub(crate) use user_input::coordinate_metadata_from_user_input;
mod wkt;

pub(crate) use proj_string::{
    defining_semi_minor_axis, proj_datum_ellipsoid_parameters, proj_ellipsoid_parameters,
    proj_linear_unit_metres, proj_linear_unit_name, proj_named_ellipsoid,
    proj_prime_meridian_parameter, proj_string_number, proj_well_known_prime_meridian,
};
pub(crate) use projjson::{proj_to_string, rounded_epoch_in_decimal_year};

pub use cf_grid_mapping::{CfAttributeValue, CfGridMapping};
pub use coordinate_operation::{
    ConcatenatedOperation, CoordinateEpochs, CoordinateOperation, PointMotionOperation,
    ProjBasedOperation, ProjStringOperation, VerticalHorizontalCrs,
};
pub use crs::{
    BoundCrs, CompoundCrs, Criterion, Crs, DerivedEngineeringCrs, DerivedGeodeticBaseCrs,
    DerivedGeodeticCrs, DerivedGeographicCrs, DerivedParametricCrs, DerivedProjectedCrs,
    DerivedSingleBaseCrs, DerivedSingleCrs, DerivedTemporalCrs, DerivedVerticalCrs, EngineeringCrs,
    ExtractedGeographicCrs, ExtractedVerticalCrs, GeodeticBaseCrs, GeodeticCrs, GeographicCrs,
    GeoidModel, ParametricCrs, ProjectedCrs, SingleCrs, TemporalCrs, VerticalCrs,
};
pub use geotiff_reader::{GeoKey, GeoKeyDirectory, GeoKeyValue};
#[cfg(feature = "registry")]
pub use identify::IdentifiedCrs;
#[cfg(feature = "registry")]
pub(crate) use identify::{NameSearch, NameTable, objects_named};
#[cfg(feature = "registry")]
use proj_string::utm_zone_conversion;
pub(crate) use proj_string::{
    PARAMETERS_PROJ_ACCEPTS_UNREAD, PARAMETERS_PROJ_READS, ProjStringCrs,
    ROTATED_GEOGRAPHIC_METHOD_PREFIXES, dmstor, proj_name_has_epsg_method,
    proj_prime_meridian_definition, proj_string_extension, read_proj_string,
    remarks_with_proj_string_extension,
};
pub(crate) use proj_string::{words, words_with_whole_title};
pub(crate) use wkt::{
    METHOD_POLE_ROTATION_GRIB, METHOD_POLE_ROTATION_NETCDF, ProjectionByName, ProjectionStepCrs,
    UtmZone, as_double, mapping_for_method, method_epsg_code, nadgrids_filename,
    parameter_si_value, parameter_value_in_unit, projection_by_name, projection_step_text,
    utm_zone, web_mercator_extension,
};
pub use wkt::{WktDialect, WktLayout};
