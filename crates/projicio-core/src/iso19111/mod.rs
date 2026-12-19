pub mod authority_factory;
mod auto_identify_epsg;
mod cf_grid_mapping;
pub mod common;
pub mod coordinate_operation;
pub mod coordinate_system;
pub mod crs;
pub(crate) mod crs_proj_string;
pub mod datum;
mod geokeys;
mod identify;
pub mod metadata;
pub mod method_and_parameter_codes;
pub mod operation;
pub(crate) mod proj_init;
pub(crate) mod proj_pipeline;
mod proj_string;
mod projjson;
mod user_input;
pub(crate) use user_input::{CoordinateMetadata, coordinate_metadata_from_user_input};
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
pub use identify::IdentifiedCrs;
pub(crate) use identify::{
    DatumKind, NameSearch, NameTable, first_epsg_geographic_crs_named, objects_named,
};
use proj_string::utm_zone_conversion;
pub(crate) use proj_string::{
    ROTATED_GEOGRAPHIC_METHOD_PREFIXES, dmstor, proj_name_has_epsg_method,
    proj_prime_meridian_definition, proj_string_extension, remarks_with_proj_string_extension,
};
pub(crate) use proj_string::{words, words_with_whole_title};
pub(crate) use wkt::{
    METHOD_POLE_ROTATION_GRIB, METHOD_POLE_ROTATION_NETCDF, ProjectionByName, ProjectionStepCrs,
    UtmZone, as_double, mapping_for_method, method_epsg_code, nadgrids_filename,
    parameter_si_value, parameter_value_in_unit, projection_by_name, projection_step_text,
    utm_zone, web_mercator_extension,
};
pub use wkt::{WktDialect, WktLayout};
