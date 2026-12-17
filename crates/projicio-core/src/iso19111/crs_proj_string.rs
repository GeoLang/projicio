// adapted from PROJ src/iso19111/crs.cpp (GeodeticCRS::_exportToPROJString, GeodeticCRS::addDatumInfoToPROJString, ProjectedCRS::addUnitConvertAndAxisSwap, VerticalCRS::_exportToPROJString, CompoundCRS::_exportToPROJString), src/iso19111/io.cpp (IPROJStringExportable::exportToPROJString) and src/iso19111/operation/conversion.cpp (Conversion::_exportToPROJString, createPROJ4WebMercator) (MIT), see LICENSES/PROJ-MIT.txt

use super::common::UnitOfMeasure;
use super::coordinate_system::GeodeticCs;
use super::crs::{Crs, ProjectedCrs, VerticalCrs};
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

fn linear_unit_parameter(units_key: &str, to_metre_key: &str, metres: f64) -> String {
    // crs.cpp names a units.cpp unit and writes any other by its factor
    match proj_linear_unit_name(metres) {
        Some(name) => format!("+{units_key}={name}"),
        None => format!("+{to_metre_key}={}", proj_string_number(metres)),
    }
}

pub(crate) fn projected_unit_parameter(projected: &ProjectedCrs) -> String {
    // crs.cpp ProjectedCRS::addUnitConvertAndAxisSwap in a CRS export
    let unit = &projected.coordinate_system.axes[0].unit;
    linear_unit_parameter("units", "to_meter", unit.conversion_to_si)
}

pub(crate) fn vertical_unit_parameter(vertical: &VerticalCrs) -> String {
    // crs.cpp VerticalCRS::_exportToPROJString
    let unit = &vertical.coordinate_system.axes[0].unit;
    linear_unit_parameter("vunits", "vto_meter", unit.conversion_to_si)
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

pub(crate) fn web_mercator_text(projected: &ProjectedCrs) -> Result<String, Error> {
    // conversion.cpp writes createPROJ4WebMercator's string, which ends with +no_defs, in place of the datum and units
    web_mercator_extension(projected).ok_or_else(|| {
        Error::UnsupportedProjString(
            "Cannot export Popular Visualisation Pseudo Mercator as PROJ.4 string outside of a ProjectedCRS context"
                .to_string(),
        )
    })
}

fn definition_without_type(crs: &Crs) -> Result<String, Error> {
    let refused = |code: ProjErrorCode, reason: &str| {
        Err(Error::Proj {
            code,
            reason: reason.to_string(),
        })
    };
    match crs {
        Crs::Geographic(geographic) => Ok(format!(
            "+proj=longlat {}",
            crs_export_datum_parameters(&geographic.datum)
        )),
        Crs::Geodetic(geodetic) => {
            // GeodeticCRS::_exportToPROJString in a CRS export
            if let GeodeticCs::Spherical(_) = geodetic.coordinate_system {
                let reason = if geodetic.is_spherical_planetocentric() {
                    "GeodeticCRS::exportToPROJString() not supported on spherical planetocentric coordinate systems"
                } else {
                    "GeodeticCRS::exportToPROJString() only supports geocentric or spherical planetocentric coordinate systems"
                };
                return refused(ProjErrorCode::InvalidOpIllegalArgValue, reason);
            }
            let unit = &geodetic.coordinate_system.axes()[0].unit;
            if !unit.is_equivalent_to(&UnitOfMeasure::metre()) {
                return refused(
                    ProjErrorCode::InvalidOpIllegalArgValue,
                    "GeodeticCRS::exportToPROJString() only supports metre unit",
                );
            }
            Ok(format!(
                "+proj=geocent {} +units=m",
                crs_export_datum_parameters(&geodetic.datum)
            ))
        }
        Crs::Projected(projected) if is_web_mercator(projected) => web_mercator_text(projected),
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
            Ok(format!(
                "{projection} {}",
                projected_unit_parameter(projected)
            ))
        }
        Crs::Compound(compound) => {
            let [horizontal, Crs::Vertical(vertical)] = compound.components.as_slice() else {
                return refused(
                    ProjErrorCode::InvalidOpWrongSyntax,
                    "only a compound CRS of a horizontal and a vertical CRS has a PROJ string",
                );
            };
            Ok(format!(
                "{} {}",
                definition_without_type(horizontal)?,
                vertical_unit_parameter(vertical)
            ))
        }
        // init.cpp refuses a step whose expansion has no +proj= with this error code, as that of a vertical CRS
        Crs::Vertical(_) => refused(
            ProjErrorCode::InvalidOpMissingArg,
            "the PROJ string of a vertical CRS has no +proj=",
        ),
        // init.cpp refuses a step naming a CRS that has no PROJ string with this error code
        Crs::Bound(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedGeographic(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => refused(
            ProjErrorCode::InvalidOpWrongSyntax,
            "Object type not exportable to PROJ",
        ),
    }
}

pub(crate) fn crs_proj4_definition(crs: &Crs) -> Result<String, Error> {
    let definition = definition_without_type(crs)?;
    // io.cpp IPROJStringExportable::exportToPROJString ends a CRS with these, and writes +no_defs once
    if definition.contains(" +no_defs") {
        return Ok(format!("{definition} +type=crs"));
    }
    Ok(format!("{definition} +no_defs +type=crs"))
}
