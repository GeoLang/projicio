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
    canonicalize_name, crs_aliases, geodetic_datum_aliases_of_code, geodetic_datum_aliases_of_name,
    geodetic_datum_official_name, geodetic_datum_rows,
};
#[cfg(feature = "registry")]
pub(super) use methods::{method_epsg_code, parameter_epsg_code};
#[cfg(feature = "registry")]
pub(super) use reader::{UtmZone, identified, utm_zone};
pub(super) use reader::{
    interpolation_crs_from_epsg_code_parameter, is_epsg_code_for_interpolation_parameter,
    transformation_for_bound_crs,
};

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
