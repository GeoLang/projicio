// adapted from PROJ src/iso19111/crs.cpp (GeodeticCRS::addDatumInfoToPROJString, ProjectedCRS::addUnitConvertAndAxisSwap) and src/iso19111/operation/conversion.cpp (Conversion::_exportToPROJString) (MIT), see LICENSES/PROJ-MIT.txt

use super::crs::{Crs, ProjectedCrs};
use super::datum::{GeodeticDatum, GeodeticReferenceFrame};
use super::{
    method_epsg_code, proj_datum_ellipsoid_parameters, proj_linear_unit_name,
    proj_prime_meridian_parameter, proj_string_number,
};

const METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR: i32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjNamedDatum {
    Wgs84,
    Nad27,
    Nad83,
}

impl ProjNamedDatum {
    pub(crate) fn proj_name(self) -> &'static str {
        match self {
            Self::Wgs84 => "WGS84",
            Self::Nad27 => "NAD27",
            Self::Nad83 => "NAD83",
        }
    }
}

fn proj_named_datum_frame(datum: ProjNamedDatum) -> GeodeticReferenceFrame {
    // datum.cpp's EPSG_6326, EPSG_6267 and EPSG_6269 are the datums io.cpp's PROJ string reader builds for these names
    let text = format!("+proj=longlat +datum={}", datum.proj_name());
    match Crs::from_proj_string(&text) {
        Ok(Crs::Geographic(geographic)) => geographic.datum.as_reference_frame(),
        other => panic!("{text} reads as a geographic CRS, got {other:?}"),
    }
}

pub(crate) fn equivalent_proj_named_datum(datum: &GeodeticDatum) -> Option<ProjNamedDatum> {
    let frame = datum.as_reference_frame();
    [
        ProjNamedDatum::Wgs84,
        ProjNamedDatum::Nad27,
        ProjNamedDatum::Nad83,
    ]
    .into_iter()
    .find(|named| frame.is_equivalent_to(&proj_named_datum_frame(*named)))
}

pub(crate) fn proj_named_datum(datum: &GeodeticDatum) -> Option<ProjNamedDatum> {
    // crs.cpp GeodeticCRS::addDatumInfoToPROJString names these three datums when a CRS export has no towgs84 or nadgrids
    if datum.as_reference_frame().name == "unknown" {
        return None;
    }
    equivalent_proj_named_datum(datum)
}

pub(crate) fn ellipsoid_and_prime_meridian_parameters(datum: &GeodeticDatum) -> String {
    let mut parameters = proj_datum_ellipsoid_parameters(datum.ellipsoid());
    let prime_meridian = datum.prime_meridian().longitude.si_value();
    // PrimeMeridian::_exportToPROJString writes no pm for Greenwich
    if prime_meridian != 0.0 {
        parameters.push(' ');
        parameters.push_str(&proj_prime_meridian_parameter(prime_meridian));
    }
    parameters
}

pub(crate) fn projected_unit_parameter(projected: &ProjectedCrs) -> String {
    // crs.cpp ProjectedCRS::addUnitConvertAndAxisSwap in a CRS export names a units.cpp unit and writes any other by its factor
    let metres = projected.coordinate_system.axes[0].unit.conversion_to_si;
    match proj_linear_unit_name(metres) {
        Some(name) => format!("+units={name}"),
        None => format!("+to_meter={}", proj_string_number(metres)),
    }
}

pub(crate) fn is_web_mercator(projected: &ProjectedCrs) -> bool {
    let conversion = &projected.conversion;
    method_epsg_code(&conversion.method) == METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR
        || conversion
            .name
            .eq_ignore_ascii_case("Popular Visualisation Mercator")
}

pub(crate) fn crs_export_datum_parameters(datum: &GeodeticDatum) -> String {
    // crs.cpp GeodeticCRS::addDatumInfoToPROJString in a CRS export, where an init CRS has no towgs84 or nadgrids
    match proj_named_datum(datum) {
        Some(named) => format!("+datum={}", named.proj_name()),
        None => ellipsoid_and_prime_meridian_parameters(datum),
    }
}
