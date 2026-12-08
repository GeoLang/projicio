// adapted from PROJ src/iso19111/crs.cpp (GeodeticCRS::_exportToPROJString, GeodeticCRS::addDatumInfoToPROJString, ProjectedCRS::addUnitConvertAndAxisSwap), src/iso19111/io.cpp (IPROJStringExportable::exportToPROJString) and src/iso19111/operation/conversion.cpp (Conversion::_exportToPROJString, createPROJ4WebMercator) (MIT), see LICENSES/PROJ-MIT.txt

use super::common::UnitOfMeasure;
use super::coordinate_system::GeodeticCs;
use super::crs::{Crs, ProjectedCrs};
use super::datum::{GeodeticDatum, GeodeticReferenceFrame};
use super::{
    ProjectionStepCrs, method_epsg_code, proj_datum_ellipsoid_parameters, proj_linear_unit_name,
    proj_prime_meridian_parameter, proj_string_number, projection_step_text,
    web_mercator_extension,
};
use crate::{Error, ProjErrorCode};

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

pub(crate) fn crs_proj4_definition(crs: &Crs) -> Result<String, Error> {
    let definition = match crs {
        Crs::Geographic(geographic) => {
            format!(
                "+proj=longlat {}",
                crs_export_datum_parameters(&geographic.datum)
            )
        }
        Crs::Geodetic(geodetic) => {
            // GeodeticCRS::_exportToPROJString in a CRS export
            if let GeodeticCs::Spherical(_) = geodetic.coordinate_system {
                let reason = if geodetic.is_spherical_planetocentric() {
                    "GeodeticCRS::exportToPROJString() not supported on spherical planetocentric coordinate systems"
                } else {
                    "GeodeticCRS::exportToPROJString() only supports geocentric or spherical planetocentric coordinate systems"
                };
                return Err(Error::Proj {
                    code: ProjErrorCode::InvalidOpIllegalArgValue,
                    reason: reason.to_string(),
                });
            }
            let unit = &geodetic.coordinate_system.axes()[0].unit;
            if !unit.is_equivalent_to(&UnitOfMeasure::metre()) {
                return Err(Error::Proj {
                    code: ProjErrorCode::InvalidOpIllegalArgValue,
                    reason: "GeodeticCRS::exportToPROJString() only supports metre unit"
                        .to_string(),
                });
            }
            format!(
                "+proj=geocent {} +units=m",
                crs_export_datum_parameters(&geodetic.datum)
            )
        }
        Crs::Projected(projected) if is_web_mercator(projected) => {
            // conversion.cpp writes createPROJ4WebMercator's string, which ends with +no_defs, in place of the datum and units
            let text = web_mercator_extension(projected).ok_or_else(|| {
                Error::UnsupportedProjString(
                    "the PROJ.4 web mercator string in a unit other than the metre is not ported"
                        .to_string(),
                )
            })?;
            return Ok(format!("{text} +type=crs"));
        }
        Crs::Projected(projected) => {
            let datum = crs_export_datum_parameters(projected.base_crs.datum());
            let source_ellipsoid = crate::Ellipsoid::from(projected.base_crs.datum().ellipsoid());
            let projection = projection_step_text(
                &projected.conversion,
                Some(ProjectionStepCrs {
                    projected: Some(projected),
                    source_ellipsoid: Some(&source_ellipsoid),
                    target_datum_parameters: &datum,
                }),
            )?;
            format!("{projection} {}", projected_unit_parameter(projected))
        }
        other => {
            return Err(Error::UnsupportedProjString(format!(
                "{} is neither geographic, geocentric nor projected, and its PROJ string is not ported",
                other.name()
            )));
        }
    };
    // io.cpp IPROJStringExportable::exportToPROJString ends a CRS with these
    Ok(format!("{definition} +no_defs +type=crs"))
}
