mod database;
mod formatter;
mod mappings;
mod methods;
mod node;
mod other_method;
mod reader;
mod writer;

#[cfg(feature = "registry")]
pub(super) use database::{
    DatumSearchRow, canonicalize_name, ellipsoid_aliases, geodetic_datum_rows,
};
pub(super) use database::{
    geodetic_datum_aliases_of_code, geodetic_datum_aliases_of_name, geodetic_datum_official_name,
    geodetic_datums_named,
};
pub(super) use mappings::{
    MethodMapping, PARAM_NAME_CODES, PROJECTION_METHOD_MAPPINGS, ParamMapping,
};
pub(super) use methods::METHOD_TRANSVERSE_MERCATOR_SOUTH_ORIENTATED;
pub(super) use methods::{
    METHOD_ALBERS_EQUAL_AREA, METHOD_AZIMUTHAL_EQUIDISTANT, METHOD_LAMBERT_AZIMUTHAL_EQUAL_AREA,
    METHOD_LAMBERT_CONIC_CONFORMAL_1SP, METHOD_LAMBERT_CONIC_CONFORMAL_2SP,
    METHOD_LAMBERT_CYLINDRICAL_EQUAL_AREA, METHOD_MERCATOR_VARIANT_A, METHOD_MERCATOR_VARIANT_B,
    METHOD_ORTHOGRAPHIC, METHOD_POLAR_STEREOGRAPHIC_VARIANT_A,
    METHOD_POLAR_STEREOGRAPHIC_VARIANT_B, METHOD_TRANSVERSE_MERCATOR, mapping_by_code,
    mapping_by_wkt2_name,
};
pub(crate) use methods::{
    METHOD_POLE_ROTATION_GRIB, METHOD_POLE_ROTATION_NETCDF, ProjectionByName, ProjectionStepCrs,
    mapping_for_method, method_epsg_code, parameter_si_value, parameter_value_in_unit,
    projection_by_name, projection_step_text,
};
#[cfg(feature = "registry")]
pub(super) use methods::{
    METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR, PARAMETER_FALSE_EASTING, parameter_measure,
    parameter_value_by_name_or_code,
};
pub(crate) use node::as_double;
#[cfg(feature = "registry")]
pub(super) use node::is_space;
pub(super) use node::{WktNode, strip_quotes};
#[cfg(feature = "registry")]
pub(super) use other_method::PARAMETER_EASTING_FALSE_ORIGIN;
pub(super) use other_method::{
    conversion_from_mapping, conversion_from_method_code, conversion_from_method_name,
};
pub(crate) use reader::{UtmZone, utm_zone};
pub(super) use reader::{
    axis, bound_crs_from_geoid_grids, bound_crs_from_nadgrids, bound_crs_from_towgs84,
    correct_towgs84_rotation_signs, datum_with_greenwich_prime_meridian, easting_northing,
    epsg_identifier, geocentric, grad, identified, interpolation_crs_from_epsg_code_parameter,
    is_epsg_code_for_interpolation_parameter, north_pole_easting_south_northing_south,
    south_pole_easting_north_northing_north, transformation_for_bound_crs, wgs84_datum,
    wgs84_geographic_3d_crs, wgs84_geographic_crs, with_meridian,
};
#[cfg(feature = "registry")]
pub(super) use reader::{
    create_compound_crs_lax_named_by_components, create_compound_crs_named_by_components,
    starts_with_ignoring_case,
};
#[cfg(feature = "registry")]
pub(super) use writer::{demoted_projected_crs, esri_method_name_and_params};
pub(crate) use writer::{interpolation_crs_parameter, nadgrids_filename, web_mercator_extension};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WktDialect {
    Wkt2_2019,
    Wkt2_2015,
    Wkt1Gdal,
    Wkt1Esri,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WktLayout {
    MultiLine,
    SingleLine,
}

// OGC 01-009 CS_VD_Ellipsoidal, the WKT1 vertical datum type of ellipsoidal heights
const WKT1_ELLIPSOIDAL: &str = "2002";
