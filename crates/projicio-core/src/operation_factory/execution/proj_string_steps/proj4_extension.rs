// adapted from PROJ src/iso19111/operation/coordinateoperationfactory.cpp (createOperationsFromProj4Ext) and src/iso19111/crs.cpp (GeodeticCRS::_exportToPROJString, GeodeticCRS::addDatumInfoToPROJString, GeographicCRS::_exportToPROJString, ProjectedCRS::_exportToPROJString, ProjectedCRS::addUnitConvertAndAxisSwap, VerticalCRS::_exportToPROJString, CompoundCRS::_exportToPROJString, BoundCRS::_exportToPROJString, BoundCRS::getVDatumPROJ4GRIDS, DerivedGeographicCRS::_exportToPROJString) (MIT), see LICENSES/PROJ-MIT.txt

#[cfg(feature = "registry")]
use std::sync::Arc;

#[cfg(feature = "registry")]
use super::{
    GeographicAxes, ProjStringStep, from_radians, geographic_axes, pipeline_steps, to_radians,
};
use crate::iso19111::common::UnitOfMeasure;
#[cfg(feature = "registry")]
use crate::iso19111::coordinate_operation::build_operation_name;
use crate::iso19111::coordinate_system::{AxisDirection, CoordinateSystemAxis};
use crate::iso19111::crs_proj_string::{
    ProjNamedDatum, ellipsoid_and_prime_meridian_parameters, equivalent_proj_named_datum,
    is_web_mercator, proj_named_datum, projected_unit_parameter, vertical_unit_parameter,
    web_mercator_text,
};
use crate::iso19111::datum::GeodeticDatum;
use crate::iso19111::method_and_parameter_codes::PARAMETER_GEOID_CORRECTION_FILE;
use crate::iso19111::operation::ParameterValue;
#[cfg(feature = "registry")]
use crate::iso19111::proj_pipeline::written;
use crate::iso19111::proj_pipeline::{PipelineStep, parse_pipeline};
use crate::iso19111::{
    BoundCrs, Crs, ProjectedCrs, ProjectionStepCrs, nadgrids_filename, proj_string_extension,
    proj_string_number, projection_step_text,
};
#[cfg(feature = "registry")]
use crate::iso19111::{CoordinateOperation, ProjStringOperation};
use crate::operation_factory::execution::exports_its_deriving_conversion;
use crate::{Ellipsoid, Error};

fn bound_base(crs: &Crs) -> &Crs {
    match crs {
        Crs::Bound(bound) => &bound.source_crs,
        other => other,
    }
}

fn own_proj_string_extension(crs: &Crs) -> Option<&str> {
    let remarks = match crs {
        Crs::Geographic(geographic) => &geographic.remarks,
        Crs::Geodetic(geodetic) => &geodetic.remarks,
        Crs::Projected(projected) => &projected.remarks,
        _ => return None,
    };
    proj_string_extension(remarks)
}

pub(crate) fn keeps_proj_string_extension(crs: &Crs) -> bool {
    // coordinateoperationfactory.cpp createOperations reads the extension of a BoundCRS's base CRS
    own_proj_string_extension(bound_base(crs)).is_some()
}

enum DatumShift {
    None,
    Towgs84([f64; 7]),
    Nadgrids(String),
}

fn bound_datum_shift(bound: &BoundCrs) -> Result<DatumShift, Error> {
    // crs.cpp BoundCRS::getHDatumPROJ4GRIDS and isTOWGS84Compatible
    if !bound.target_crs.name().eq_ignore_ascii_case("WGS 84") {
        return Ok(DatumShift::None);
    }
    if let Some(grid) = nadgrids_filename(&bound.transformation) {
        // singleoperation.cpp substitutePROJAlternativeGridNames writes proj's name of an EPSG grid
        let proj_grid = crate::horizontal_shift_grid::grid_alternative(&grid)
            .and_then(|alternative| alternative.proj_grid_name)
            .map_or(grid.clone(), str::to_string);
        return Ok(DatumShift::Nadgrids(proj_grid));
    }
    if !matches!(&*bound.target_crs, Crs::Geographic(_) | Crs::Geodetic(_)) {
        return Ok(DatumShift::None);
    }
    let transformation = &bound.transformation;
    let values = transformation.towgs84_parameters().ok_or_else(|| {
        Error::UnsupportedProjString(format!(
            "{} cannot be formatted as TOWGS84 parameters",
            transformation.name
        ))
    })?;
    Ok(DatumShift::Towgs84(values))
}

fn datum_info(datum: &GeodeticDatum, shift: &DatumShift) -> String {
    // crs.cpp GeodeticCRS::addDatumInfoToPROJString in a legacy CRS to CRS export
    let named = match shift {
        DatumShift::None => proj_named_datum(datum),
        DatumShift::Towgs84(_) | DatumShift::Nadgrids(_) => None,
    };
    let mut text = match named {
        Some(ProjNamedDatum::Wgs84) => "+datum=WGS84".to_string(),
        Some(ProjNamedDatum::Nad27) => "+datum=NAD27".to_string(),
        // crs.cpp writes NAD83 as its ellipsoid so that it gets no towgs84 of zeros
        Some(ProjNamedDatum::Nad83) => "+ellps=GRS80".to_string(),
        None => ellipsoid_and_prime_meridian_parameters(datum),
    };
    match shift {
        DatumShift::None => {}
        DatumShift::Towgs84(values) => {
            let values: Vec<String> = values
                .iter()
                .map(|value| proj_string_number(*value))
                .collect();
            text.push_str(&format!(" +towgs84={}", values.join(",")));
        }
        DatumShift::Nadgrids(grids) => text.push_str(&format!(" +nadgrids={grids}")),
    }
    text
}

fn longlat_text(datum: &GeodeticDatum, shift: &DatumShift) -> String {
    // crs.cpp GeographicCRS::_exportToPROJString writes WGS 84 and NAD83 as their ellipsoid in a legacy CRS to CRS context
    let ellipsoid_only = match (shift, equivalent_proj_named_datum(datum)) {
        (DatumShift::None, Some(ProjNamedDatum::Wgs84)) => Some("WGS84"),
        (DatumShift::None, Some(ProjNamedDatum::Nad83)) => Some("GRS80"),
        _ => None,
    };
    match ellipsoid_only {
        Some(ellipsoid) => format!("+proj=longlat +ellps={ellipsoid}"),
        None => format!("+proj=longlat {}", datum_info(datum, shift)),
    }
}

fn axis_order_value(direction: AxisDirection) -> Option<&'static str> {
    match direction {
        AxisDirection::West => Some("-1"),
        AxisDirection::East => Some("1"),
        AxisDirection::South => Some("-2"),
        AxisDirection::North => Some("2"),
        _ => None,
    }
}

fn projected_axis_swap(axes: &[CoordinateSystemAxis]) -> Option<String> {
    // crs.cpp ProjectedCRS::addUnitConvertAndAxisSwap writes an axisswap in a legacy CRS to CRS export
    let (first, second) = (axes[0].direction, axes[1].direction);
    if (first, second) == (AxisDirection::East, AxisDirection::North) {
        return None;
    }
    if first != second {
        let order = axis_order_value(first).zip(axis_order_value(second))?;
        return Some(format!("+proj=axisswap +order={},{}", order.0, order.1));
    }
    // crs.cpp swaps the northing, easting axes of EPSG:32661 and EPSG:32761, which both point north or south
    let northing_easting = axes[0].name.to_ascii_lowercase().starts_with("northing")
        && axes[1].name.to_ascii_lowercase().starts_with("easting");
    let polar = matches!(first, AxisDirection::North | AxisDirection::South);
    (polar && northing_easting).then(|| "+proj=axisswap +order=2,1".to_string())
}

fn projected_texts(projected: &ProjectedCrs, shift: &DatumShift) -> Result<Vec<String>, Error> {
    if is_web_mercator(projected) {
        return Ok(vec![web_mercator_text(projected)?]);
    }
    let datum = datum_info(projected.base_crs.datum(), shift);
    let source_ellipsoid = Ellipsoid::from(projected.base_crs.datum().ellipsoid());
    let mut projection = projection_step_text(
        &projected.conversion,
        Some(ProjectionStepCrs {
            projected: Some(projected),
            source_ellipsoid: Some(&source_ellipsoid),
            target_datum_parameters: &datum,
        }),
    )?;
    let axes = &projected.coordinate_system.axes;
    let metre = UnitOfMeasure::metre();
    let in_metres = axes.iter().all(|axis| axis.unit.is_equivalent_to(&metre));
    if !in_metres {
        projection.push(' ');
        projection.push_str(&projected_unit_parameter(projected));
    }
    let axis_written = projection.contains("+axis=");
    let mut texts = vec![projection];
    if !axis_written {
        texts.extend(projected_axis_swap(axes));
    }
    Ok(texts)
}

fn vertical_parameters(vertical: &Crs, horizontal: &Crs) -> Result<String, Error> {
    let bound = match vertical {
        Crs::Vertical(vertical) => return Ok(vertical_unit_parameter(vertical)),
        Crs::Bound(bound) => bound,
        other => {
            return Err(Error::UnsupportedProjString(format!(
                "{} cannot be exported to PROJ string",
                other.name()
            )));
        }
    };
    // crs.cpp BoundCRS::getVDatumPROJ4GRIDS takes the grid of a hub CRS named WGS 84 or as the horizontal CRS
    let hub = bound.target_crs.name();
    let hub_is_horizontal = || {
        horizontal
            .extract_geographic_crs()
            .is_some_and(|geographic| geographic.name().eq_ignore_ascii_case(hub))
    };
    let geoid_crs = if hub.eq_ignore_ascii_case("WGS 84") {
        Some("WGS84")
    } else if hub_is_horizontal() {
        Some("horizontal_crs")
    } else {
        None
    };
    let grid = bound
        .transformation
        .parameter_values
        .iter()
        .find_map(|value| match &value.value {
            ParameterValue::Filename(file_name)
                if value.parameter.epsg_code() == PARAMETER_GEOID_CORRECTION_FILE =>
            {
                Some(file_name)
            }
            _ => None,
        });
    match (&*bound.source_crs, geoid_crs, grid) {
        (Crs::Vertical(vertical), Some(geoid_crs), Some(grid)) => Ok(format!(
            "+geoidgrids={grid} +geoid_crs={geoid_crs} {}",
            vertical_unit_parameter(vertical)
        )),
        _ => Err(Error::UnsupportedProjString(format!(
            "{} cannot be formatted as +geoidgrids",
            bound.transformation.name
        ))),
    }
}

fn legacy_crs_texts(crs: &Crs, shift: &DatumShift) -> Result<Vec<String>, Error> {
    // crs.cpp ingests the PROJ string a CRS keeps in place of its own export
    if let Some(extension) = own_proj_string_extension(crs) {
        return Ok(vec![extension.replace(" +type=crs", "")]);
    }
    match crs {
        Crs::Geographic(geographic) => Ok(vec![longlat_text(&geographic.datum, shift)]),
        Crs::Geodetic(geodetic) => {
            let metre = UnitOfMeasure::metre();
            if !geodetic.coordinate_system.axes()[0]
                .unit
                .is_equivalent_to(&metre)
            {
                return Err(Error::UnsupportedProjString(
                    "GeodeticCRS::exportToPROJString() only supports metre unit".to_string(),
                ));
            }
            Ok(vec![format!(
                "+proj=geocent {} +units=m",
                datum_info(&geodetic.datum, shift)
            )])
        }
        Crs::Projected(projected) => projected_texts(projected, shift),
        Crs::Bound(bound) => legacy_crs_texts(&bound.source_crs, &bound_datum_shift(bound)?),
        Crs::Compound(compound) => {
            let [horizontal, vertical] = compound.components.as_slice() else {
                return Err(Error::UnsupportedProjString(format!(
                    "{} has more than a horizontal and a vertical component",
                    compound.name
                )));
            };
            let mut texts = legacy_crs_texts(horizontal, &DatumShift::None)?;
            // crs.cpp writes these after an axisswap step too, which reads no +vunits
            texts[0].push(' ');
            texts[0].push_str(&vertical_parameters(vertical, horizontal)?);
            Ok(texts)
        }
        Crs::DerivedGeographic(derived) if exports_its_deriving_conversion(derived) => {
            let datum = derived.base_crs.datum();
            let source_ellipsoid = Ellipsoid::from(datum.ellipsoid());
            Ok(vec![projection_step_text(
                &derived.deriving_conversion,
                Some(ProjectionStepCrs {
                    projected: None,
                    source_ellipsoid: Some(&source_ellipsoid),
                    target_datum_parameters: &datum_info(datum, shift),
                }),
            )?])
        }
        // init.cpp refuses the step crs.cpp writes for a vertical CRS alone, which has no +proj=
        Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedGeographic(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => Err(Error::UnsupportedProjString(format!(
            "{} cannot be exported to PROJ string",
            crs.name()
        ))),
    }
}

pub(crate) fn legacy_crs_steps(crs: &Crs) -> Result<Vec<PipelineStep>, Error> {
    let mut steps = Vec::new();
    for text in legacy_crs_texts(crs, &DatumShift::None)? {
        steps.extend(parse_pipeline(&text)?);
    }
    Ok(steps)
}

#[cfg(feature = "registry")]
fn geographic_unit_steps(
    crs: &Crs,
    unit_steps: fn(&GeographicAxes) -> Vec<ProjStringStep<'static>>,
) -> Result<Vec<PipelineStep>, Error> {
    // createOperationsFromProj4Ext adds addAngularUnitConvertAndAxisSwap for a geographic CRS or the geographic base of a BoundCRS, and reads the degrees of a compound CRS as radians
    let horizontal = match bound_base(crs) {
        Crs::Compound(compound) => bound_base(&compound.components[0]),
        other => other,
    };
    if !matches!(horizontal, Crs::Geographic(_) | Crs::DerivedGeographic(_)) {
        return Ok(Vec::new());
    }
    let axes = geographic_axes(horizontal).map_err(|error| error.into_error(crs.name()))?;
    pipeline_steps(&unit_steps(&axes), &[])
}

#[cfg(feature = "registry")]
pub(crate) fn operation_through_proj_string_extensions(
    source: &Crs,
    target: &Crs,
) -> Result<CoordinateOperation, Error> {
    // coordinateoperationfactory.cpp createOperationsFromProj4Ext writes the source CRS between startInversion and stopInversion
    let mut steps = geographic_unit_steps(source, to_radians)?;
    let mut inverted_source = legacy_crs_steps(source)?;
    inverted_source.reverse();
    for step in &mut inverted_source {
        step.inverted = !step.inverted;
    }
    steps.extend(inverted_source);
    steps.extend(legacy_crs_steps(target)?);
    steps.extend(geographic_unit_steps(target, from_radians)?);
    Ok(CoordinateOperation::ProjString(ProjStringOperation {
        name: build_operation_name("Transformation", source, target),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        source_crs: Arc::new(source.clone()),
        target_crs: Arc::new(target.clone()),
        proj_string: written(steps),
        accuracies: Vec::new(),
    }))
}

#[cfg(all(test, feature = "registry"))]
mod tests {
    use super::*;
    use crate::iso19111::authority_factory::{
        create_coordinate_operation, create_coordinate_reference_system,
    };
    use crate::registry::OperationCode;

    #[test]
    fn bound_crs_by_an_inverse_helmert_writes_the_negated_towgs84() {
        let CoordinateOperation::Transformation(wgs84_to_ig05_12) =
            create_coordinate_operation(OperationCode::Epsg(9189)).unwrap()
        else {
            panic!("EPSG:9189 is a transformation");
        };
        let source_crs = create_coordinate_reference_system(6990).unwrap();
        let crs = Crs::Bound(BoundCrs {
            name: source_crs.name().to_string(),
            identifiers: Vec::new(),
            remarks: String::new(),
            domains: Vec::new(),
            source_crs: Arc::new(source_crs),
            target_crs: Arc::new(create_coordinate_reference_system(4326).unwrap()),
            transformation: wgs84_to_ig05_12.inverse().unwrap(),
        });
        // projinfo EPSG:6990 --boundcrs-to-wgs84 -o PROJ -q with PROJ 9.9.1, without +no_defs +type=crs
        assert_eq!(
            legacy_crs_texts(&crs, &DatumShift::None).unwrap(),
            [
                "+proj=longlat +ellps=GRS80 +towgs84=23.772,17.49,17.859,-0.3132,-1.85274,1.67299,-5.4262"
            ]
        );
    }
}
