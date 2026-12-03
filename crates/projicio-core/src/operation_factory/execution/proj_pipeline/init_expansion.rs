// adapted from PROJ src/init.cpp (get_init, get_init_string), src/internal.cpp (pj_chomp), src/iso19111/io.cpp (PROJStringParser::createFromPROJString, IPROJStringExportable::exportToPROJString), src/iso19111/crs.cpp (GeodeticCRS::_exportToPROJString, GeodeticCRS::addDatumInfoToPROJString, GeographicCRS::_exportToPROJString, ProjectedCRS::addUnitConvertAndAxisSwap) and src/iso19111/operation/conversion.cpp (Conversion::_exportToPROJString, createPROJ4WebMercator) (MIT), see LICENSES/PROJ-MIT.txt

use super::super::METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR;
use super::{NotExecutable, refused, unported};
use crate::Ellipsoid;
use crate::iso19111::authority_factory::create_coordinate_reference_system;
use crate::iso19111::common::UnitOfMeasure;
use crate::iso19111::datum::{GeodeticDatum, GeodeticReferenceFrame};
use crate::iso19111::proj_pipeline::PipelineStep;
use crate::iso19111::{
    Crs, ProjectedCrs, method_epsg_code, proj_datum_ellipsoid_parameters, proj_linear_unit_name,
    proj_prime_meridian_parameter, proj_string_number, projection_step_text,
    web_mercator_extension,
};
use crate::operation_factory::synthesized::prime_meridian;

// datum.cpp's EPSG_6326, EPSG_6267 and EPSG_6269, which crs.cpp GeodeticCRS::addDatumInfoToPROJString writes by these names
const PROJ_NAMED_DATUMS: [&str; 3] = ["WGS84", "NAD27", "NAD83"];

fn proj_named_datum(
    step: &PipelineStep,
    name: &str,
) -> Result<GeodeticReferenceFrame, NotExecutable> {
    // io.cpp's PROJ string reader builds datum.cpp's datum of the name
    match Crs::from_proj_string(&format!("+proj=longlat +datum={name}")) {
        Ok(Crs::Geographic(geographic)) => Ok(geographic.datum.as_reference_frame()),
        Ok(other) => Err(unported(
            step,
            &format!("+datum={name} reads as {}", other.name()),
        )),
        Err(error) => Err(unported(step, &error.to_string())),
    }
}

fn datum_parameters(step: &PipelineStep, datum: &GeodeticDatum) -> Result<String, NotExecutable> {
    // crs.cpp GeodeticCRS::addDatumInfoToPROJString in a CRS export, where an init CRS has no towgs84 or nadgrids
    let frame = datum.as_reference_frame();
    if frame.name != "unknown" {
        for name in PROJ_NAMED_DATUMS {
            if frame.is_equivalent_to(&proj_named_datum(step, name)?) {
                return Ok(format!("+datum={name}"));
            }
        }
    }
    let mut parameters = proj_datum_ellipsoid_parameters(datum.ellipsoid());
    let prime_meridian = prime_meridian(datum).longitude.si_value();
    // PrimeMeridian::_exportToPROJString writes no pm for Greenwich
    if prime_meridian != 0.0 {
        parameters.push(' ');
        parameters.push_str(&proj_prime_meridian_parameter(prime_meridian));
    }
    Ok(parameters)
}

fn projected_units(projected: &ProjectedCrs) -> String {
    // crs.cpp ProjectedCRS::addUnitConvertAndAxisSwap in a CRS export names a units.cpp unit and writes any other by its factor
    let metres = projected.coordinate_system.axes[0].unit.conversion_to_si;
    match proj_linear_unit_name(metres) {
        Some(name) => format!("+units={name}"),
        None => format!("+to_meter={}", proj_string_number(metres)),
    }
}

fn is_web_mercator(projected: &ProjectedCrs) -> bool {
    let conversion = &projected.conversion;
    u32::try_from(method_epsg_code(&conversion.method))
        == Ok(METHOD_POPULAR_VISUALISATION_PSEUDO_MERCATOR)
        || conversion
            .name
            .eq_ignore_ascii_case("Popular Visualisation Mercator")
}

fn crs_proj_string(step: &PipelineStep, crs: &Crs) -> Result<String, NotExecutable> {
    let definition = match crs {
        Crs::Geographic(geographic) => {
            format!(
                "+proj=longlat {}",
                datum_parameters(step, &geographic.datum)?
            )
        }
        Crs::Geodetic(geodetic) => {
            let unit = &geodetic.coordinate_system.axes[0].unit;
            if !unit.is_equivalent_to(&UnitOfMeasure::metre()) {
                return Err(refused(
                    step,
                    "GeodeticCRS::exportToPROJString() only supports metre unit",
                ));
            }
            format!(
                "+proj=geocent {} +units=m",
                datum_parameters(step, &geodetic.datum)?
            )
        }
        Crs::Projected(projected) if is_web_mercator(projected) => {
            // conversion.cpp writes createPROJ4WebMercator's string, which ends with +no_defs, in place of the datum and units
            let text = web_mercator_extension(projected).ok_or_else(|| {
                unported(
                    step,
                    "the PROJ.4 web mercator string in a unit other than the metre is not ported",
                )
            })?;
            return Ok(format!("{text} +type=crs"));
        }
        Crs::Projected(projected) => {
            let datum = datum_parameters(step, &projected.base_crs.datum)?;
            let source_ellipsoid = Ellipsoid::from(projected.base_crs.datum.ellipsoid());
            let projection =
                projection_step_text(&projected.conversion, projected, &source_ellipsoid, &datum)
                    .map_err(|error| unported(step, &error.to_string()))?;
            format!("{projection} {}", projected_units(projected))
        }
        other => {
            return Err(unported(
                step,
                &format!(
                    "{} is neither geographic, geocentric nor projected, and its PROJ string is not ported",
                    other.name()
                ),
            ));
        }
    };
    // io.cpp IPROJStringExportable::exportToPROJString ends a CRS with these
    Ok(format!("{definition} +no_defs +type=crs"))
}

// PROJ 9.9.0 installs these init files beside proj.db
const INIT_FILES: [(&str, &str); 10] = [
    ("CH", include_str!("../../../../data/proj-init/CH")),
    ("GL27", include_str!("../../../../data/proj-init/GL27")),
    (
        "ITRF2000",
        include_str!("../../../../data/proj-init/ITRF2000"),
    ),
    (
        "ITRF2008",
        include_str!("../../../../data/proj-init/ITRF2008"),
    ),
    (
        "ITRF2014",
        include_str!("../../../../data/proj-init/ITRF2014"),
    ),
    (
        "ITRF2020",
        include_str!("../../../../data/proj-init/ITRF2020"),
    ),
    ("nad27", include_str!("../../../../data/proj-init/nad27")),
    ("nad83", include_str!("../../../../data/proj-init/nad83")),
    (
        "other.extra",
        include_str!("../../../../data/proj-init/other.extra"),
    ),
    ("world", include_str!("../../../../data/proj-init/world")),
];

fn chomped(line: &str) -> &str {
    // internal.cpp pj_chomp drops a '#' comment, then whitespace and ';' at either end
    let uncommented = line.split_once('#').map_or(line, |(before, _)| before);
    uncommented.trim_matches(|character: char| character.is_ascii_whitespace() || character == ';')
}

fn init_file_section(
    step: &PipelineStep,
    file_name: &str,
    section: &str,
) -> Result<String, NotExecutable> {
    // init.cpp get_init_string
    let (_, text) = INIT_FILES
        .iter()
        .find(|(name, _)| *name == file_name)
        .ok_or_else(|| refused(step, &format!("Cannot open {file_name}")))?;
    let mut lines = text.lines().map(chomped);
    // a section starts at a line beginning with <section>, and runs to the next '<'
    let header = format!("<{section}>");
    let first_line = lines
        .find_map(|line| line.strip_prefix(header.as_str()))
        .ok_or_else(|| refused(step, &format!("Invalid content for {file_name}")))?;
    let mut definition = first_line.to_string();
    loop {
        if let Some(end) = definition.find('<') {
            definition.truncate(end);
            return Ok(definition);
        }
        let Some(line) = lines.next() else {
            return Ok(definition);
        };
        definition.push(' ');
        definition.push_str(line);
    }
}

pub(super) fn init_expansion(step: &PipelineStep, init: &str) -> Result<String, NotExecutable> {
    // init.cpp get_init_string splits the file name from the section at the last colon
    let Some((file, section)) = init.rsplit_once(':') else {
        return Err(refused(step, "Missing colon in +init"));
    };
    // init.cpp get_init expands epsg: and IGNF: from proj.db when there is no init file of that name, as in a PROJ 9.9.0 install
    match file {
        "epsg" => {}
        "IGNF" => {
            return Err(unported(
                step,
                &format!(
                    "+init={init} reads proj.db's IGNF objects, which the registry does not hold"
                ),
            ));
        }
        _ => return init_file_section(step, file, section),
    }
    let code: u32 = section
        .parse()
        .map_err(|_| refused(step, &format!("crs not found: EPSG:{section}")))?;
    let crs = create_coordinate_reference_system(code)
        .map_err(|error| unported(step, &format!("+init={init}: {error}")))?;
    crs_proj_string(step, &crs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expansion(code: &str) -> String {
        let init = format!("epsg:{code}");
        let step = PipelineStep {
            name: format!("init={init}"),
            inverted: false,
            parameters: Vec::new(),
        };
        init_expansion(&step, &init).unwrap()
    }

    #[test]
    fn geocentric_web_mercator_and_nad83_crs_expand_to_the_proj_string_proj_writes() {
        // PROJ_USE_PROJ4_INIT_RULES=YES projinfo -o PROJ -q +init=epsg:<code> prints the first two, and cct runs an +init=epsg:26915 step as the third, where projinfo adds +towgs84
        for (code, expected) in [
            (
                "4978",
                "+proj=geocent +datum=WGS84 +units=m +no_defs +type=crs",
            ),
            (
                "3857",
                "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +wktext +no_defs +type=crs",
            ),
            (
                "26915",
                "+proj=utm +zone=15 +datum=NAD83 +units=m +no_defs +type=crs",
            ),
        ] {
            assert_eq!(expansion(code), expected, "EPSG:{code}");
        }
    }
}
