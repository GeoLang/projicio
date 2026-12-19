// adapted from PROJ src/iso19111/io.cpp (PROJStringFormatter::toString), src/iso19111/operation/singleoperation.cpp (setupPROJGeodeticSourceCRS, setupPROJGeodeticTargetCRS, Transformation::_exportToPROJString, PointMotionOperation::_exportToPROJString, substitutePROJAlternativeGridNames), src/iso19111/operation/transformation.cpp (Transformation::inverseAsTransformation), src/iso19111/operation/conversion.cpp (Conversion::_exportToPROJString), src/iso19111/crs.cpp (GeodeticCRS::addAngularUnitConvertAndAxisSwap, GeographicCRS::_exportToPROJString, ProjectedCRS::addUnitConvertAndAxisSwap) and src/iso19111/operation/coordinateoperationfactory.cpp (FilterResults::sort) (MIT), see LICENSES/PROJ-MIT.txt

use std::borrow::Cow;
use std::f64::consts::PI;

use super::super::synthesized::geodetic_datum;
use super::deformation::{
    file_parameter, is_geographic_2d_crs, parameter_years, velocity_grid_offset,
};
use super::vertical::{
    PARAMETER_INCLINATION_IN_LATITUDE, PARAMETER_INCLINATION_IN_LONGITUDE, VerticalStep,
    vertical_velocity_grid,
};
use super::{
    CandidateOperation, ConversionEnd, ConversionTargetDatum, CoordinateOperation, ExecutableStep,
    GeodeticEnd, GeographicAxes, GeographicAxisOrder, GeoidModelGrid, GridPosition,
    LONGITUDE_LATITUDE, METHOD_AFFINE_PARAMETRIC, METHOD_AXIS_ORDER_REVERSAL_2D,
    METHOD_AXIS_ORDER_REVERSAL_3D, METHOD_CHANGE_VERTICAL_UNIT,
    METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN, METHOD_GEOGRAPHIC_2D_OFFSETS,
    METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS, METHOD_GEOGRAPHIC_3D_OFFSETS,
    METHOD_GEOGRAPHIC_GEOCENTRIC, METHOD_HEIGHT_DEPTH_REVERSAL, METHOD_LONGITUDE_ROTATION,
    METHOD_NADCON, METHOD_NADCON5_2D, METHOD_NTV1, METHOD_NTV2,
    METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_MINUS_90, METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_PLUS_90,
    METHOD_SIMILARITY, METHOD_VERTICAL_OFFSET, MethodCode, NotExecutable, NotExecutableKind,
    PlanarAxes, ProjectionStepParts, VerticalGridFile, compile_step, concatenated_step_position,
    conversion_method_code, conversion_target_datum, degree_geographic_axis_swap, exported_steps,
    flattened_steps, general_shift_direction, general_shift_file, geographic_axes, grid_files,
    method_code, method_code_with_proj_names, planar_axes, proj_based_with_run_order_steps,
    proj_cart_pair_cancels, proj_step_back, projected_component, si_parameters,
    transformation_method_code, vertical_grid_file,
};
use crate::datum_transformation::Helmert;
use crate::horizontal_shift_grid::{InterpolationCrs, interpolation_crs_side};
use crate::iso19111::common::UnitOfMeasure;
use crate::iso19111::coordinate_operation::{
    PARAMETER_GEOCENTRIC_TRANSLATION_FILE, PARAMETER_LATITUDE_DIFFERENCE_FILE,
    PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE, PARAMETER_POINT_MOTION_VELOCITY_NORTH_GRID_FILE,
    PARAMETER_SCALE_DIFFERENCE, PARAMETER_TIN_OFFSET_FILE, PARAMETER_X_AXIS_ROTATION,
    PARAMETER_X_AXIS_TRANSLATION, PARAMETER_Y_AXIS_ROTATION, PARAMETER_Y_AXIS_TRANSLATION,
    PARAMETER_Z_AXIS_ROTATION, PARAMETER_Z_AXIS_TRANSLATION,
};
use crate::iso19111::datum::Ellipsoid as DatumEllipsoid;
use crate::iso19111::method_and_parameter_codes::{
    METHOD_CARTESIAN_GRID_OFFSETS_BY_TIN_INTERPOLATION_JSON,
    METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_GTG_AND_NEU_VELOCITIES_GTG,
    METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG,
    METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON,
    METHOD_GEOGRAPHIC3D_OFFSET_BY_VELOCITY_GRID_NTV2_VEL, METHOD_NADCON5_3D,
    METHOD_NEW_ZEALAND_DEFORMATION_MODEL, METHOD_POINT_MOTION_BY_GRID_CANADA_NTV2_VEL,
    METHOD_POINT_MOTION_GEOCEN_DOMAIN_USING_NEU_VELOCITY_GRID_GRAVSOFT,
    METHOD_POINT_MOTION_GEOG3D_DOMAIN_USING_NEU_VELOCITY_GRID_NTV2_VEL,
    METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG,
    METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON,
    METHOD_VERTICAL_OFFSET_USING_NEU_VELOCITY_GRID_NTV2_VEL, PARAMETER_GEOID_HEIGHT,
    PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE, PARAMETER_LATITUDE_OFFSET,
    PARAMETER_LONGITUDE_OFFSET, PARAMETER_ORDINATE_1_EVAL_POINT, PARAMETER_ORDINATE_2_EVAL_POINT,
    PARAMETER_SOURCE_EPOCH, PARAMETER_TARGET_EPOCH, PARAMETER_VERTICAL_OFFSET,
};
use crate::iso19111::operation::{Conversion, OperationParameterValue, Transformation};
use crate::iso19111::proj_pipeline::{PipelineStep, parse_pipeline, step_text, written};
use crate::iso19111::{
    Crs, PointMotionOperation, ProjBasedOperation, ProjectionStepCrs, VerticalHorizontalCrs,
    defining_semi_minor_axis, parameter_si_value, parameter_value_in_unit,
    proj_datum_ellipsoid_parameters, proj_ellipsoid_parameters, proj_linear_unit_metres,
    proj_linear_unit_name, proj_named_ellipsoid, proj_prime_meridian_parameter, proj_string_number,
    proj_to_string, proj_well_known_prime_meridian, projection_step_text,
    rounded_epoch_in_decimal_year,
};
use crate::registry;
use crate::{Ellipsoid, Error};

mod proj4_extension;

pub(crate) use proj4_extension::{
    keeps_proj_string_extension, legacy_crs_steps, operation_through_proj_string_extensions,
};

const DEGREE: f64 = PI / 180.0;

// parammappings.cpp gives these projections an +axis= parameter, after which addUnitConvertAndAxisSwap writes no axisswap
const PROJECTIONS_WITH_AXIS_PARAMETER: [i32; 3] = [9808, 9819, 1042];

// io.cpp compares unitconvert units by their names, so a radian never equals a metre
#[derive(Debug, Clone, Copy, PartialEq)]
enum HorizontalUnit {
    RadiansPerUnit(f64),
    MetresPerUnit(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum GridStep {
    Horizontal,
    General,
    // singleoperation.cpp's +no_z_transform for a 2D source CRS and an ellipsoidal height difference file
    GeneralWithoutHeight,
    Tin,
    Vertical { multiplier: f64 },
}

#[derive(Debug, Clone, PartialEq)]
enum ProjStringStep<'a> {
    AxisSwap {
        order: GeographicAxisOrder,
        inverted: bool,
    },
    // each pair is the input then the output unit, heights in metres per unit
    UnitConvert {
        horizontal_input_output: Option<[HorizontalUnit; 2]>,
        height_input_output: Option<[f64; 2]>,
    },
    LongLat {
        ellipsoid: Ellipsoid,
        prime_meridian: f64,
        inverted: bool,
    },
    // GeodeticCRS::_exportToPROJString of a spherical planetocentric CRS
    Geoc {
        ellipsoid: Ellipsoid,
        prime_meridian: f64,
        inverted: bool,
    },
    Push,
    Pop,
    Cart {
        ellipsoid: Ellipsoid,
        inverted: bool,
    },
    Translation([f64; 3]),
    Helmert {
        helmert: &'a Helmert,
        inverted: bool,
    },
    // hgridshift, gridshift, vgridshift and tinshift steps, named by their file
    GridShift {
        grid: &'a str,
        step: GridStep,
        inverted: bool,
    },
    Projection {
        method_code: i32,
        conversion: &'a Conversion,
        forward_target_crs: &'a Crs,
        source_ellipsoid: Option<Ellipsoid>,
        inverted: bool,
    },
    Affine {
        offsets: [f64; 2],
        matrix: [[f64; 2]; 2],
        inverted: bool,
    },
    Affine3d {
        offsets: [f64; 3],
        matrix: [[f64; 3]; 3],
        inverted: bool,
    },
    // the PROJ string text of a step the step count never cancels, with +inv for an inverted step
    NeverCancelled(String),
}

fn inverted_text(text: &str) -> String {
    // io.cpp PROJStringFormatter::stopInversion toggles the inversion of each step
    match text.strip_prefix("+inv ") {
        Some(forward) => forward.to_string(),
        None => format!("+inv {text}"),
    }
}

const SWAP_FIRST_TWO_AXES: GeographicAxisOrder = [2, 1];

fn axis_swap(order: GeographicAxisOrder, inverted: bool) -> ProjStringStep<'static> {
    ProjStringStep::AxisSwap { order, inverted }
}

fn forward_axis_swap(order: GeographicAxisOrder, inverted: bool) -> (GeographicAxisOrder, bool) {
    // io.cpp PROJStringFormatter::toString writes these inverted axisswap steps forward before it compares any steps
    match order {
        [2, 1] | [1, -2] => (order, false),
        [2, -1] if inverted => ([-2, 1], false),
        _ => (order, inverted),
    }
}

fn unit_convert(axes: &GeographicAxes, into_radians: bool) -> ProjStringStep<'static> {
    let ordered = |unit: f64| {
        if into_radians {
            [unit, 1.0]
        } else {
            [1.0, unit]
        }
    };
    ProjStringStep::UnitConvert {
        horizontal_input_output: Some(
            ordered(axes.radians_per_unit).map(HorizontalUnit::RadiansPerUnit),
        ),
        height_input_output: axes.metres_per_height_unit.map(ordered),
    }
}

fn to_radians(axes: &GeographicAxes) -> Vec<ProjStringStep<'static>> {
    // the inverse of addAngularUnitConvertAndAxisSwap
    let mut steps = Vec::new();
    if axes.axis_order != LONGITUDE_LATITUDE {
        steps.push(axis_swap(axes.axis_order, true));
    }
    steps.push(unit_convert(axes, true));
    steps
}

fn from_radians(axes: &GeographicAxes) -> Vec<ProjStringStep<'static>> {
    let mut steps = vec![unit_convert(axes, false)];
    if axes.axis_order != LONGITUDE_LATITUDE {
        steps.push(axis_swap(axes.axis_order, false));
    }
    steps
}

fn proj_prime_meridian(radians: f64) -> f64 {
    // PrimeMeridian::_exportToPROJString writes a well-known meridian by its name
    proj_well_known_prime_meridian(radians).unwrap_or(radians)
}

fn geoc_step(axes: &GeographicAxes, inverted: bool) -> ProjStringStep<'static> {
    ProjStringStep::Geoc {
        ellipsoid: axes.ellipsoid,
        prime_meridian: proj_prime_meridian(axes.prime_meridian),
        inverted,
    }
}

fn prime_meridian_step(axes: &GeographicAxes, inverted: bool) -> Option<ProjStringStep<'static>> {
    // GeodeticCRS::_exportToPROJString leaves out the geoc step of a sphere on Greenwich under setOmitProjLongLatIfPossible
    if axes.geocentric_latitude {
        let omitted = axes.prime_meridian == 0.0 && axes.ellipsoid.f == 0.0;
        return (!omitted).then(|| geoc_step(axes, inverted));
    }
    // io.cpp PROJStringFormatter::toString removes a longlat step whose only parameter is the ellipsoid
    (axes.prime_meridian != 0.0).then(|| ProjStringStep::LongLat {
        ellipsoid: axes.ellipsoid,
        prime_meridian: proj_prime_meridian(axes.prime_meridian),
        inverted,
    })
}

fn longlat_step(axes: &GeographicAxes, inverted: bool) -> Option<ProjStringStep<'static>> {
    if axes.geocentric_latitude {
        return Some(geoc_step(axes, inverted));
    }
    // io.cpp PROJStringFormatter::toString removes an inner longlat step whose only parameter is +ellps=
    let ellipsoid_only = axes.prime_meridian == 0.0
        && proj_ellipsoid_parameters(&axes.ellipsoid, None).starts_with("+ellps=");
    (!ellipsoid_only).then(|| ProjStringStep::LongLat {
        ellipsoid: axes.ellipsoid,
        prime_meridian: proj_prime_meridian(axes.prime_meridian),
        inverted,
    })
}

fn geographic_source(axes: &GeographicAxes) -> Vec<ProjStringStep<'static>> {
    let mut steps = to_radians(axes);
    steps.extend(longlat_step(axes, true));
    steps
}

fn geographic_target(axes: &GeographicAxes) -> Vec<ProjStringStep<'static>> {
    let mut steps: Vec<ProjStringStep<'static>> = longlat_step(axes, false).into_iter().collect();
    steps.extend(from_radians(axes));
    steps
}

fn geocentric_unit(metres_per_unit: f64, inverted: bool) -> Vec<ProjStringStep<'static>> {
    // addGeocentricUnitConversionIntoPROJString writes a unitconvert step only for a unit other than the metre
    if metres_per_unit == 1.0 {
        return Vec::new();
    }
    let unit = linear_unit_text(metres_per_unit);
    let text = format!("+proj=unitconvert +xy_in=m +z_in=m +xy_out={unit} +z_out={unit}");
    let text = if inverted { inverted_text(&text) } else { text };
    vec![ProjStringStep::NeverCancelled(text)]
}

fn geodetic_source(end: &GeodeticEnd, push_height: bool) -> Vec<ProjStringStep<'static>> {
    match end {
        GeodeticEnd::Geographic { axes, .. } => {
            let mut steps = geographic_source(axes);
            if push_height {
                steps.push(ProjStringStep::Push);
            }
            steps.push(ProjStringStep::Cart {
                ellipsoid: axes.ellipsoid,
                inverted: false,
            });
            steps
        }
        GeodeticEnd::Geocentric { metres_per_unit } => geocentric_unit(*metres_per_unit, true),
    }
}

fn geodetic_target(end: &GeodeticEnd, pop_height: bool) -> Vec<ProjStringStep<'static>> {
    match end {
        GeodeticEnd::Geographic { axes, .. } => {
            let mut steps = vec![ProjStringStep::Cart {
                ellipsoid: axes.ellipsoid,
                inverted: true,
            }];
            if pop_height {
                steps.push(ProjStringStep::Pop);
            }
            steps.extend(geographic_target(axes));
            steps
        }
        GeodeticEnd::Geocentric { metres_per_unit } => geocentric_unit(*metres_per_unit, false),
    }
}

fn planar_steps(planar: &PlanarAxes, projection_writes_axis: bool) -> Vec<ProjStringStep<'static>> {
    // ProjectedCRS::addUnitConvertAndAxisSwap writes a unitconvert for units other than the metre and an axisswap for axes other than easting then northing
    let mut steps = Vec::new();
    let height_in_metres = planar
        .metres_per_height_unit
        .is_none_or(|metres| metres == 1.0);
    if planar.metres_per_unit != 1.0 || !height_in_metres {
        steps.push(ProjStringStep::UnitConvert {
            horizontal_input_output: Some([
                HorizontalUnit::MetresPerUnit(1.0),
                HorizontalUnit::MetresPerUnit(planar.metres_per_unit),
            ]),
            height_input_output: planar.metres_per_height_unit.map(|metres| [1.0, metres]),
        });
    }
    let order = std::array::from_fn(|axis| {
        let number = i8::try_from(planar.indices[axis] + 1).expect("an axis index is 0 or 1");
        if planar.signs[axis] < 0.0 {
            -number
        } else {
            number
        }
    });
    if order != LONGITUDE_LATITUDE && !projection_writes_axis {
        steps.push(axis_swap(order, false));
    }
    steps
}

fn inverted_steps(steps: Vec<ProjStringStep>) -> Vec<ProjStringStep> {
    // io.cpp PROJStringFormatter::stopInversion reverses the steps and toggles their inversion, and toString writes an inverted unitconvert with its units swapped and an inverted push as a pop
    steps
        .into_iter()
        .rev()
        .map(|step| match step {
            ProjStringStep::AxisSwap { order, inverted } => axis_swap(order, !inverted),
            ProjStringStep::UnitConvert {
                horizontal_input_output,
                height_input_output,
            } => ProjStringStep::UnitConvert {
                horizontal_input_output: horizontal_input_output
                    .map(|[input, output]| [output, input]),
                height_input_output: height_input_output.map(|[input, output]| [output, input]),
            },
            ProjStringStep::LongLat {
                ellipsoid,
                prime_meridian,
                inverted,
            } => ProjStringStep::LongLat {
                ellipsoid,
                prime_meridian,
                inverted: !inverted,
            },
            ProjStringStep::Geoc {
                ellipsoid,
                prime_meridian,
                inverted,
            } => ProjStringStep::Geoc {
                ellipsoid,
                prime_meridian,
                inverted: !inverted,
            },
            ProjStringStep::Push => ProjStringStep::Pop,
            ProjStringStep::Pop => ProjStringStep::Push,
            ProjStringStep::Cart {
                ellipsoid,
                inverted,
            } => ProjStringStep::Cart {
                ellipsoid,
                inverted: !inverted,
            },
            // Transformation::inverse writes the inverse of a geocentric translation as the negated translation
            ProjStringStep::Translation(translation) => {
                ProjStringStep::Translation(translation.map(|value| -value))
            }
            ProjStringStep::Helmert { helmert, inverted } => ProjStringStep::Helmert {
                helmert,
                inverted: !inverted,
            },
            ProjStringStep::GridShift {
                grid,
                step,
                inverted,
            } => ProjStringStep::GridShift {
                grid,
                step,
                inverted: !inverted,
            },
            ProjStringStep::Projection {
                method_code,
                conversion,
                forward_target_crs,
                source_ellipsoid,
                inverted,
            } => ProjStringStep::Projection {
                method_code,
                conversion,
                forward_target_crs,
                source_ellipsoid,
                inverted: !inverted,
            },
            ProjStringStep::Affine {
                offsets,
                matrix,
                inverted,
            } => ProjStringStep::Affine {
                offsets,
                matrix,
                inverted: !inverted,
            },
            ProjStringStep::Affine3d {
                offsets,
                matrix,
                inverted,
            } => ProjStringStep::Affine3d {
                offsets,
                matrix,
                inverted: !inverted,
            },
            ProjStringStep::NeverCancelled(text) => {
                ProjStringStep::NeverCancelled(inverted_text(&text))
            }
        })
        .collect()
}

fn conversion_source_steps(end: &ConversionEnd) -> Vec<ProjStringStep<'static>> {
    // conversion.cpp writes a geographic source CRS's export and a projected one's addUnitConvertAndAxisSwap between startInversion and stopInversion
    match end {
        ConversionEnd::Geographic(axes) => {
            let mut steps = to_radians(axes);
            steps.extend(prime_meridian_step(axes, true));
            steps
        }
        ConversionEnd::Planar(planar) => inverted_steps(planar_steps(planar, false)),
    }
}

fn conversion_target_steps(
    end: &ConversionEnd,
    method_writes_axis: bool,
) -> Vec<ProjStringStep<'static>> {
    match end {
        ConversionEnd::Planar(planar) => planar_steps(planar, method_writes_axis),
        // addAngularUnitConvertAndAxisSwap writes no longlat step for the prime meridian
        ConversionEnd::Geographic(axes) => from_radians(axes),
    }
}

fn conversion_datum_parameters(target_datum: &ConversionTargetDatum) -> String {
    let datum = target_datum.datum;
    let mut parameters = proj_datum_ellipsoid_parameters(datum.ellipsoid());
    let prime_meridian = datum.prime_meridian().longitude.si_value();
    // PrimeMeridian::_exportToPROJString writes no pm for Greenwich
    if target_datum.geographic && prime_meridian != 0.0 {
        parameters.push(' ');
        parameters.push_str(&proj_prime_meridian_parameter(prime_meridian));
    }
    parameters
}

fn forward_conversion_target(operation: &CoordinateOperation, inverse: bool) -> Option<&Crs> {
    // InverseConversion::_exportToPROJString writes its forward conversion, whose target is the step's source
    let CoordinateOperation::Conversion {
        source_crs,
        target_crs,
        ..
    } = operation
    else {
        return None;
    };
    Some(if inverse { source_crs } else { target_crs })
}

fn with_conversion_datum_parameters<'a>(
    step: ProjStringStep<'a>,
    operation: &CoordinateOperation,
    inverse: bool,
) -> Option<ProjStringStep<'a>> {
    // conversion.cpp appends the target CRS's ellipsoid to the last step SingleOperation::exportToPROJStringGeneric writes
    let Some(target_datum) =
        forward_conversion_target(operation, inverse).and_then(conversion_target_datum)
    else {
        return Some(step);
    };
    Some(ProjStringStep::NeverCancelled(format!(
        "{} {}",
        written_step(&step, &[]).ok()?,
        conversion_datum_parameters(&target_datum)
    )))
}

fn helmert_steps(helmert: &Helmert, inverted: bool) -> Vec<ProjStringStep<'_>> {
    if helmert.proj_removes_step() {
        return Vec::new();
    }
    // Transformation::inverse writes the inverse of a geocentric translation as the negated translation
    if let Some(translation) = helmert.proj_translation() {
        let sign = if inverted { -1.0 } else { 1.0 };
        return vec![ProjStringStep::Translation(
            translation.map(|value| sign * value),
        )];
    }
    vec![ProjStringStep::Helmert { helmert, inverted }]
}

struct ProjGrid<'a> {
    name: &'a str,
    format: Option<&'static str>,
    inverse_direction: bool,
}

fn proj_grid(file_name: &str) -> ProjGrid<'_> {
    // singleoperation.cpp substitutePROJAlternativeGridNames gives the operations createOperations returns proj.db's proj_grid_name
    let alternative = registry::grid_alternative(file_name).and_then(|alternative| {
        let name = alternative.proj_grid_name.filter(|name| !name.is_empty())?;
        Some((alternative, name))
    });
    match alternative {
        Some((alternative, name)) => ProjGrid {
            name,
            format: Some(alternative.format),
            inverse_direction: alternative.inverse_direction,
        },
        None => ProjGrid {
            name: file_name,
            format: None,
            inverse_direction: false,
        },
    }
}

fn has_2d_geographic_axes(crs: &Crs) -> bool {
    geographic_axes(crs).is_ok_and(|axes| axes.metres_per_height_unit.is_none())
}

fn grid_shift(operation: &CoordinateOperation) -> Option<ProjStringStep<'_>> {
    // singleoperation.cpp writes one hgridshift or gridshift step named by its grid, installed or not
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
    if let Some(inverted) = general_shift_direction(&transformation.method) {
        let file = general_shift_file(transformation)?;
        let forward_source = if inverted { target } else { source };
        let without_height =
            file.has_height_difference_file && has_2d_geographic_axes(forward_source);
        return Some(ProjStringStep::GridShift {
            grid: file.file_name,
            step: if without_height {
                GridStep::GeneralWithoutHeight
            } else {
                GridStep::General
            },
            inverted,
        });
    }
    let method = transformation_method_code(transformation).ok()?;
    let file_parameter = match method.code {
        METHOD_NTV1 | METHOD_NTV2 => PARAMETER_LATITUDE_LONGITUDE_DIFFERENCE_FILE,
        METHOD_NADCON | METHOD_NADCON5_2D | METHOD_NADCON5_3D => PARAMETER_LATITUDE_DIFFERENCE_FILE,
        _ => return None,
    };
    let file_name = grid_files(&transformation.parameter_values)
        .into_iter()
        .find(|(code, _)| *code == file_parameter)?
        .1;
    let grid = proj_grid(file_name);
    let nadcon = matches!(
        method.code,
        METHOD_NADCON | METHOD_NADCON5_2D | METHOD_NADCON5_3D
    );
    // singleoperation.cpp writes a NADCON method only through its proj.db alternative
    if nadcon && grid.format.is_none() {
        return None;
    }
    // substitutePROJAlternativeGridNames gives a NADCON5 method's GeoTIFF file the General Shift GTIFF method
    let general = matches!(method.code, METHOD_NADCON5_2D | METHOD_NADCON5_3D)
        && grid.format == Some("GTiff");
    // substitutePROJAlternativeGridNames builds an inverse_direction file's transformation from the target CRS
    let (forward_source, forward_target) = method.forward(source, target);
    let grid_source = if grid.inverse_direction {
        forward_target
    } else {
        forward_source
    };
    let step = if !general {
        GridStep::Horizontal
    } else if method.code == METHOD_NADCON5_3D && has_2d_geographic_axes(grid_source) {
        GridStep::GeneralWithoutHeight
    } else {
        GridStep::General
    };
    Some(ProjStringStep::GridShift {
        grid: grid.name,
        step,
        inverted: method.inverse != grid.inverse_direction,
    })
}

fn grid_shift_steps<'a>(
    operation: &'a CoordinateOperation,
    grid: ProjStringStep<'a>,
) -> Option<Vec<ProjStringStep<'a>>> {
    let mut steps = to_radians(&geographic_axes(operation.source_crs()).ok()?);
    steps.push(grid);
    steps.extend(from_radians(&geographic_axes(operation.target_crs()).ok()?));
    Some(steps)
}

fn longitude_rotation(source: &GeographicAxes, offset: f64) -> Vec<ProjStringStep<'static>> {
    // singleoperation.cpp writes a forward longlat when the negated offset is a well-known meridian, else an inverse one with the offset
    if offset == 0.0 {
        return Vec::new();
    }
    let step = match proj_well_known_prime_meridian(-offset) {
        Some(prime_meridian) => ProjStringStep::LongLat {
            ellipsoid: source.ellipsoid,
            prime_meridian,
            inverted: false,
        },
        None => ProjStringStep::LongLat {
            ellipsoid: source.ellipsoid,
            prime_meridian: proj_prime_meridian(offset),
            inverted: true,
        },
    };
    vec![step]
}

fn geographic_method_steps(
    operation: &CoordinateOperation,
    source: &GeographicAxes,
) -> Option<Vec<ProjStringStep<'static>>> {
    // singleoperation.cpp writes this step between two addAngularUnitConvertAndAxisSwap calls
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let values = &transformation.parameter_values;
    let parameters = si_parameters(values);
    let method = transformation_method_code(transformation).ok()?;
    match method.code {
        METHOD_GEOGRAPHIC_2D_OFFSETS
        | METHOD_GEOGRAPHIC_3D_OFFSETS
        | METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS => {
            // singleoperation.cpp writes no geogoffset step for zero offsets
            let zero = parameters.iter().all(|(_, value)| *value == 0.0);
            if zero {
                return Some(Vec::new());
            }
            let arc_seconds =
                |code: i32| parameter_value_in_unit(values, code, &UnitOfMeasure::arc_second());
            let mut text = format!(
                "+proj=geogoffset +dlat={} +dlon={}",
                proj_string_number(arc_seconds(PARAMETER_LATITUDE_OFFSET)),
                proj_string_number(arc_seconds(PARAMETER_LONGITUDE_OFFSET))
            );
            let height_parameter = match method.code {
                METHOD_GEOGRAPHIC_3D_OFFSETS => Some(PARAMETER_VERTICAL_OFFSET),
                METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS => Some(PARAMETER_GEOID_HEIGHT),
                _ => None,
            };
            if let Some(code) = height_parameter {
                text.push_str(&format!(
                    " +dh={}",
                    proj_string_number(parameter_si_value(values, code))
                ));
            }
            if method.inverse {
                text = inverted_text(&text);
            }
            Some(vec![ProjStringStep::NeverCancelled(text)])
        }
        METHOD_LONGITUDE_ROTATION => {
            let offset = parameters
                .iter()
                .find(|(code, _)| i64::from(*code) == i64::from(PARAMETER_LONGITUDE_OFFSET))
                .map(|(_, value)| *value)?;
            // Transformation::inverse negates the offset
            let sign = if method.inverse { -1.0 } else { 1.0 };
            Some(longitude_rotation(source, sign * offset))
        }
        _ => None,
    }
}

fn crs_ellipsoid_text(crs: &Crs) -> Option<String> {
    Some(proj_datum_ellipsoid_parameters(
        geodetic_datum(crs)?.ellipsoid(),
    ))
}

fn elapsed_years_text(years: f64) -> String {
    // io.cpp PROJStringFormatter::addParam writes dt with 7 significant digits
    proj_to_string(years, 7)
}

fn point_motion_steps(point_motion: &PointMotionOperation) -> Option<Vec<ProjStringStep<'static>>> {
    // singleoperation.cpp PointMotionOperation::_exportToPROJString
    let method = method_code(&point_motion.method).ok()?;
    let parameter_code = match method.code {
        METHOD_POINT_MOTION_GEOCEN_DOMAIN_USING_NEU_VELOCITY_GRID_GRAVSOFT => {
            PARAMETER_POINT_MOTION_VELOCITY_NORTH_GRID_FILE
        }
        METHOD_POINT_MOTION_BY_GRID_CANADA_NTV2_VEL
        | METHOD_POINT_MOTION_GEOG3D_DOMAIN_USING_NEU_VELOCITY_GRID_NTV2_VEL => {
            PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE
        }
        _ => return None,
    };
    let epochs = point_motion.coordinate_epochs?;
    let crs = &*point_motion.crs;
    let end = GeodeticEnd::new(crs).ok()?;
    let file_name = file_parameter(
        &point_motion.parameter_values,
        parameter_code,
        &point_motion.method.name,
    )
    .ok()?;
    let source_year = rounded_epoch_in_decimal_year(epochs.source);
    let target_year = rounded_epoch_in_decimal_year(epochs.target);
    let mut steps = geodetic_source(&end, false);
    steps.extend(
        [
            format!(
                "+proj=set +v_4={} +omit_fwd",
                proj_string_number(source_year)
            ),
            format!(
                "+proj=deformation +dt={} +grids={} {}",
                elapsed_years_text(target_year - source_year),
                proj_grid(file_name).name,
                crs_ellipsoid_text(crs)?
            ),
            format!(
                "+proj=set +v_4={} +omit_inv",
                proj_string_number(target_year)
            ),
        ]
        .map(ProjStringStep::NeverCancelled),
    );
    steps.extend(geodetic_target(&end, false));
    Some(steps)
}

fn velocity_grid_offset_steps<'a>(
    method: &MethodCode,
    transformation: &'a Transformation,
) -> Option<Vec<ProjStringStep<'a>>> {
    // singleoperation.cpp writes no longlat step around this method's cart steps
    let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
    let offset = velocity_grid_offset(method, transformation).ok()?;
    let source_axes = geographic_axes(source).ok()?;
    let target_axes = geographic_axes(target).ok()?;
    let keep_input_height = is_geographic_2d_crs(source) || is_geographic_2d_crs(target);
    let deformation = format!(
        "+proj=deformation +dt={} +grids={} {}",
        elapsed_years_text(offset.elapsed_years),
        proj_grid(offset.file_name).name,
        crs_ellipsoid_text(offset.grid_crs)?
    );
    let mut steps = to_radians(&source_axes);
    if keep_input_height {
        steps.push(ProjStringStep::Push);
    }
    steps.push(ProjStringStep::Cart {
        ellipsoid: source_axes.ellipsoid,
        inverted: false,
    });
    steps.push(ProjStringStep::NeverCancelled(if method.inverse {
        inverted_text(&deformation)
    } else {
        deformation
    }));
    steps.push(ProjStringStep::Cart {
        ellipsoid: target_axes.ellipsoid,
        inverted: true,
    });
    if keep_input_height {
        steps.push(ProjStringStep::Pop);
    }
    steps.extend(from_radians(&target_axes));
    Some(steps)
}

fn new_zealand_deformation_model_steps<'a>(
    method: &MethodCode,
    transformation: &'a Transformation,
) -> Option<Vec<ProjStringStep<'a>>> {
    let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
    if !matches!((source, target), (Crs::Geographic(_), Crs::Geographic(_))) {
        return None;
    }
    let file_name = file_parameter(
        &transformation.parameter_values,
        PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
        &transformation.method.name,
    )
    .ok()?;
    let grid = proj_grid(file_name);
    let model = format!("+proj=defmodel +model={}", grid.name);
    // proj.db registers the New Zealand Deformation Model operations in the inverse direction of defmodel
    let model = if method.inverse != grid.inverse_direction {
        model
    } else {
        inverted_text(&model)
    };
    let mut steps = to_radians(&geographic_axes(source).ok()?);
    steps.push(ProjStringStep::NeverCancelled(model));
    steps.extend(from_radians(&geographic_axes(target).ok()?));
    Some(steps)
}

fn geocentric_velocity_texts(
    method: &MethodCode,
    transformation: &Transformation,
) -> Option<Vec<String>> {
    // singleoperation.cpp Transformation::_exportToPROJString for the geocentric velocity grid methods
    let values = &transformation.parameter_values;
    let method_name = &transformation.method.name;
    let (forward_source, forward_target) =
        method.forward(&transformation.source_crs, &transformation.target_crs);
    if !matches!(
        (forward_source, forward_target),
        (Crs::Geodetic(_), Crs::Geodetic(_))
    ) {
        return None;
    }
    let ellipsoid = crs_ellipsoid_text(forward_source)?;
    let velocity_file = file_parameter(
        values,
        PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
        method_name,
    )
    .ok()?;
    let velocity_grid = proj_grid(velocity_file).name;
    let source_year = parameter_years(values, PARAMETER_SOURCE_EPOCH);
    let target_year = parameter_years(values, PARAMETER_TARGET_EPOCH)?;
    let texts = match method.code {
        METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG => {
            if source_year.is_some() {
                return None;
            }
            vec![format!(
                "+inv +proj=deformation +t_epoch={} +grids={velocity_grid} {ellipsoid}",
                proj_string_number(target_year)
            )]
        }
        METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG => {
            let si = |code: i32| proj_string_number(parameter_si_value(values, code));
            let in_unit = |code: i32, unit: UnitOfMeasure| {
                proj_string_number(parameter_value_in_unit(values, code, &unit))
            };
            let time = match source_year {
                Some(source_year) => {
                    format!("+dt={}", elapsed_years_text(target_year - source_year))
                }
                None => format!("+t_epoch={}", proj_string_number(target_year)),
            };
            vec![
                format!(
                    "+proj=helmert +x={} +y={} +z={} +rx={} +ry={} +rz={} +s={} +convention=position_vector",
                    si(PARAMETER_X_AXIS_TRANSLATION),
                    si(PARAMETER_Y_AXIS_TRANSLATION),
                    si(PARAMETER_Z_AXIS_TRANSLATION),
                    in_unit(PARAMETER_X_AXIS_ROTATION, UnitOfMeasure::arc_second()),
                    in_unit(PARAMETER_Y_AXIS_ROTATION, UnitOfMeasure::arc_second()),
                    in_unit(PARAMETER_Z_AXIS_ROTATION, UnitOfMeasure::arc_second()),
                    in_unit(
                        PARAMETER_SCALE_DIFFERENCE,
                        UnitOfMeasure::parts_per_million()
                    ),
                ),
                format!("+proj=deformation {time} +grids={velocity_grid} {ellipsoid}"),
            ]
        }
        METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_GTG_AND_NEU_VELOCITIES_GTG => {
            let translation_file =
                file_parameter(values, PARAMETER_GEOCENTRIC_TRANSLATION_FILE, method_name).ok()?;
            // singleoperation.cpp substitutePROJAlternativeGridNames renames the two files only when proj.db has both
            let translation_grid = proj_grid(translation_file);
            let both_renamed =
                translation_grid.format.is_some() && proj_grid(velocity_file).format.is_some();
            let (translation_grid, velocity_grid) = if both_renamed {
                (translation_grid.name, velocity_grid)
            } else {
                (translation_file, velocity_file)
            };
            vec![
                format!("+proj=xyzgridshift +grids={translation_grid}"),
                format!(
                    "+proj=deformation +dt={} +grids={velocity_grid} {ellipsoid}",
                    elapsed_years_text(target_year - source_year?)
                ),
            ]
        }
        _ => return None,
    };
    if !method.inverse {
        return Some(texts);
    }
    Some(texts.iter().rev().map(|text| inverted_text(text)).collect())
}

fn geocentric_velocity_steps<'a>(
    method: &MethodCode,
    transformation: &'a Transformation,
) -> Option<Vec<ProjStringStep<'a>>> {
    let texts = geocentric_velocity_texts(method, transformation)?;
    let source = GeodeticEnd::new(&transformation.source_crs).ok()?;
    let target = GeodeticEnd::new(&transformation.target_crs).ok()?;
    let mut steps = geodetic_source(&source, false);
    steps.extend(texts.into_iter().map(ProjStringStep::NeverCancelled));
    steps.extend(geodetic_target(&target, false));
    Some(steps)
}

fn geocentric_translation_grid_steps<'a>(
    method: &MethodCode,
    transformation: &'a Transformation,
) -> Option<Vec<ProjStringStep<'a>>> {
    // singleoperation.cpp Transformation::_exportToPROJString for Geocentric translations by grid (IGN)
    let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
    if !matches!((source, target), (Crs::Geographic(_), Crs::Geographic(_))) {
        return None;
    }
    let (forward_source, forward_target) = method.forward(source, target);
    let interpolation = transformation.interpolation_crs.as_deref()?;
    let interpolation_side =
        interpolation_crs_side(interpolation, forward_source, forward_target).ok()?;
    let (grid_reference, grid_crs) = match interpolation_side {
        InterpolationCrs::Target => ("output_crs", forward_target),
        InterpolationCrs::Source => ("input_crs", forward_source),
    };
    let file_name = file_parameter(
        &transformation.parameter_values,
        PARAMETER_GEOCENTRIC_TRANSLATION_FILE,
        &transformation.method.name,
    )
    .ok()?;
    let grid_shift = format!(
        "+proj=xyzgridshift +grids={} +grid_ref={grid_reference} {}",
        proj_grid(file_name).name,
        crs_ellipsoid_text(grid_crs)?
    );
    let source_axes = geographic_axes(source).ok()?;
    let target_axes = geographic_axes(target).ok()?;
    let mut steps = to_radians(&source_axes);
    steps.push(ProjStringStep::Push);
    steps.push(ProjStringStep::Cart {
        ellipsoid: source_axes.ellipsoid,
        inverted: false,
    });
    steps.push(ProjStringStep::NeverCancelled(if method.inverse {
        inverted_text(&grid_shift)
    } else {
        grid_shift
    }));
    steps.push(ProjStringStep::Cart {
        ellipsoid: target_axes.ellipsoid,
        inverted: true,
    });
    steps.push(ProjStringStep::Pop);
    steps.extend(from_radians(&target_axes));
    Some(steps)
}

fn deformation_steps(operation: &CoordinateOperation) -> Option<Vec<ProjStringStep<'_>>> {
    // singleoperation.cpp writes the velocity grid, point motion, deformation model and geocentric translation grid pipelines whether or not their grids are installed
    let transformation = match operation {
        CoordinateOperation::PointMotion(point_motion) => return point_motion_steps(point_motion),
        CoordinateOperation::Transformation(transformation) => transformation,
        _ => return None,
    };
    let method = transformation_method_code(transformation).ok()?;
    match method.code {
        METHOD_GEOGRAPHIC3D_OFFSET_BY_VELOCITY_GRID_NTV2_VEL => {
            velocity_grid_offset_steps(&method, transformation)
        }
        METHOD_NEW_ZEALAND_DEFORMATION_MODEL => {
            new_zealand_deformation_model_steps(&method, transformation)
        }
        METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG
        | METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG
        | METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_GTG_AND_NEU_VELOCITIES_GTG => {
            geocentric_velocity_steps(&method, transformation)
        }
        METHOD_GEOCENTRIC_TRANSLATIONS_BY_GRID_IGN => {
            geocentric_translation_grid_steps(&method, transformation)
        }
        _ => None,
    }
}

fn projection_steps<'a>(parts: &ProjectionStepParts<'a>, inverse: bool) -> Vec<ProjStringStep<'a>> {
    let source_ellipsoid = match parts.forward_source {
        ConversionEnd::Geographic(axes) => Some(axes.ellipsoid),
        ConversionEnd::Planar(_) => None,
    };
    let mut steps = conversion_source_steps(&parts.forward_source);
    steps.push(ProjStringStep::Projection {
        method_code: parts.method_code,
        conversion: parts.conversion,
        forward_target_crs: parts.forward_target_crs,
        source_ellipsoid,
        inverted: false,
    });
    steps.extend(conversion_target_steps(
        &parts.forward_target,
        PROJECTIONS_WITH_AXIS_PARAMETER.contains(&parts.method_code),
    ));
    if inverse {
        inverted_steps(steps)
    } else {
        steps
    }
}

pub(super) fn projection_pipeline_text(
    parts: &ProjectionStepParts,
    inverse: bool,
) -> Result<String, Error> {
    // conversion.cpp Conversion::_exportToPROJString, for a method from_epsg_method does not run
    Ok(written(pipeline_steps(
        &projection_steps(parts, inverse),
        &[],
    )?))
}

fn proj_string_steps<'a>(
    operation: &'a CoordinateOperation,
    compiled: &'a [ExecutableStep],
) -> Option<Vec<ProjStringStep<'a>>> {
    let mut steps = Vec::new();
    for step in compiled {
        match step {
            // singleoperation.cpp writes no height unit for an axis order reversal, and the angular units only when they differ
            ExecutableStep::AxisOrder { source, target } => {
                steps.push(axis_swap(SWAP_FIRST_TWO_AXES, false));
                let (input, output) = (source.radians_per_unit, target.radians_per_unit);
                if (input - output).abs() > 1e-10 * input {
                    steps.push(ProjStringStep::UnitConvert {
                        horizontal_input_output: Some(
                            [input, output].map(HorizontalUnit::RadiansPerUnit),
                        ),
                        height_input_output: None,
                    });
                }
            }
            // conversion.cpp writes the source CRS inverted, then the target CRS, under setOmitProjLongLatIfPossible
            ExecutableStep::GeocentricLatitude { source, target } => {
                steps.extend(to_radians(source));
                steps.extend(prime_meridian_step(source, true));
                steps.extend(prime_meridian_step(target, false));
                steps.extend(from_radians(target));
            }
            ExecutableStep::Projection {
                forward_source,
                forward_target,
                inverse,
                ..
            } => {
                let CoordinateOperation::Conversion {
                    conversion,
                    source_crs,
                    target_crs,
                } = operation
                else {
                    return None;
                };
                let method = conversion_method_code(&conversion.method).ok()?;
                let parts = ProjectionStepParts {
                    conversion,
                    method_code: method.code,
                    forward_target_crs: method.forward(source_crs, target_crs).1,
                    forward_source: *forward_source,
                    forward_target: *forward_target,
                };
                steps.extend(projection_steps(&parts, *inverse));
            }
            ExecutableStep::GeographicGeocentric { source, target } => {
                steps.extend(geodetic_source(source, false));
                steps.extend(geodetic_target(target, false));
            }
            ExecutableStep::GeographicDatumShift { source, target, .. } => {
                steps.extend(to_radians(source));
                steps.extend(geographic_method_steps(operation, source)?);
                steps.extend(from_radians(target));
            }
            ExecutableStep::GeodeticFromNative(axes) => steps.extend(geographic_source(axes)),
            ExecutableStep::GeodeticToNative(axes) => steps.extend(geographic_target(axes)),
            ExecutableStep::PushHeight => steps.push(ProjStringStep::Push),
            ExecutableStep::PopHeight => steps.push(ProjStringStep::Pop),
            ExecutableStep::Cart { ellipsoid, .. } => steps.push(ProjStringStep::Cart {
                ellipsoid: *ellipsoid,
                inverted: false,
            }),
            ExecutableStep::InverseCart { ellipsoid, .. } => steps.push(ProjStringStep::Cart {
                ellipsoid: *ellipsoid,
                inverted: true,
            }),
            ExecutableStep::Helmert { helmert, inverse } => {
                steps.extend(helmert_steps(helmert, *inverse));
            }
            ExecutableStep::GeocentricHelmert {
                source,
                target,
                helmert,
                inverse,
                keep_input_height,
            } => {
                let (forward_source, forward_target) = if *inverse {
                    (target, source)
                } else {
                    (source, target)
                };
                let mut forward = geodetic_source(forward_source, *keep_input_height);
                forward.extend(helmert_steps(helmert, false));
                forward.extend(geodetic_target(forward_target, *keep_input_height));
                if let Some(last) = forward.pop() {
                    forward.push(with_conversion_datum_parameters(last, operation, *inverse)?);
                }
                steps.extend(if *inverse {
                    inverted_steps(forward)
                } else {
                    forward
                });
            }
            ExecutableStep::GeocentricShifts(_)
            | ExecutableStep::DeformationModel(_)
            | ExecutableStep::SetEpoch(_) => return None,
            // singleoperation.cpp exportToPROJStringGeneric writes unit conversions and axis swaps around the affine step only for a seismic bin grid's map grid
            ExecutableStep::Affine {
                offsets,
                matrix,
                forward_source_axes,
                inverse,
                ..
            } => {
                let affine = ProjStringStep::Affine {
                    offsets: *offsets,
                    matrix: *matrix,
                    inverted: *inverse,
                };
                if *inverse {
                    steps.push(affine);
                    steps.extend(planar_steps(forward_source_axes, false));
                } else {
                    steps.extend(inverted_steps(planar_steps(forward_source_axes, false)));
                    steps.push(affine);
                }
            }
            ExecutableStep::Affine3d {
                offsets,
                matrix,
                forward_source,
                forward_target,
                inverse,
                ..
            } => {
                let affine = ProjStringStep::Affine3d {
                    offsets: *offsets,
                    matrix: *matrix,
                    inverted: false,
                };
                let mut forward = conversion_source_steps(forward_source);
                forward.push(with_conversion_datum_parameters(
                    affine, operation, *inverse,
                )?);
                forward.extend(conversion_target_steps(forward_target, false));
                steps.extend(if *inverse {
                    inverted_steps(forward)
                } else {
                    forward
                });
            }
            ExecutableStep::CartesianGridOffsets {
                source,
                target,
                offsets,
            } => {
                steps.extend(inverted_steps(planar_steps(source, false)));
                // singleoperation.cpp writes the affine step only for a nonzero offset
                if *offsets != [0.0, 0.0] {
                    steps.push(ProjStringStep::NeverCancelled(format!(
                        "+proj=affine +xoff={} +yoff={}",
                        proj_string_number(offsets[0]),
                        proj_string_number(offsets[1])
                    )));
                }
                steps.extend(planar_steps(target, false));
            }
            ExecutableStep::Vertical(vertical) => {
                steps.extend(vertical_step_steps(vertical, operation)?);
            }
            ExecutableStep::ProjBased { .. }
            | ExecutableStep::ProjPipeline(_)
            | ExecutableStep::TinShift { .. } => return None,
        }
    }
    Some(steps)
}

fn exact_inverse(previous: &ProjStringStep, current: &ProjStringStep) -> bool {
    use ProjStringStep::{Cart, GridShift, LongLat, Pop, Push, UnitConvert};
    match (previous, current) {
        (Push, Pop) | (Pop, Push) => true,
        (
            UnitConvert {
                horizontal_input_output: previous_horizontal,
                height_input_output: previous_height,
            },
            UnitConvert {
                horizontal_input_output: current_horizontal,
                height_input_output: current_height,
            },
        ) => {
            *current_horizontal == previous_horizontal.map(|[input, output]| [output, input])
                && *current_height == previous_height.map(|[input, output]| [output, input])
        }
        (
            Cart {
                ellipsoid: previous_ellipsoid,
                inverted: previous_inverted,
            },
            Cart {
                ellipsoid: current_ellipsoid,
                inverted: current_inverted,
            },
        ) => {
            previous_inverted != current_inverted
                && proj_cart_pair_cancels(previous_ellipsoid, current_ellipsoid)
        }
        (
            ProjStringStep::Helmert {
                helmert: previous_helmert,
                inverted: previous_inverted,
            },
            ProjStringStep::Helmert {
                helmert: current_helmert,
                inverted: current_inverted,
            },
        ) => previous_inverted != current_inverted && previous_helmert == current_helmert,
        (
            LongLat {
                ellipsoid: previous_ellipsoid,
                prime_meridian: previous_meridian,
                inverted: previous_inverted,
            },
            LongLat {
                ellipsoid: current_ellipsoid,
                prime_meridian: current_meridian,
                inverted: current_inverted,
            },
        ) => {
            previous_inverted != current_inverted
                && previous_ellipsoid == current_ellipsoid
                && previous_meridian == current_meridian
        }
        (
            ProjStringStep::Geoc {
                ellipsoid: previous_ellipsoid,
                prime_meridian: previous_meridian,
                inverted: previous_inverted,
            },
            ProjStringStep::Geoc {
                ellipsoid: current_ellipsoid,
                prime_meridian: current_meridian,
                inverted: current_inverted,
            },
        ) => {
            previous_inverted != current_inverted
                && previous_ellipsoid == current_ellipsoid
                && previous_meridian == current_meridian
        }
        (
            GridShift {
                grid: previous_grid,
                step: previous_step,
                inverted: previous_inverted,
            },
            GridShift {
                grid: current_grid,
                step: current_step,
                inverted: current_inverted,
            },
        ) => {
            previous_inverted != current_inverted
                && previous_step == current_step
                && previous_grid == current_grid
        }
        (
            ProjStringStep::Projection {
                method_code: previous_method,
                conversion: previous_conversion,
                source_ellipsoid: previous_ellipsoid,
                inverted: previous_inverted,
                ..
            },
            ProjStringStep::Projection {
                method_code: current_method,
                conversion: current_conversion,
                source_ellipsoid: current_ellipsoid,
                inverted: current_inverted,
                ..
            },
        ) => {
            previous_inverted != current_inverted
                && previous_method == current_method
                && previous_conversion.parameter_values == current_conversion.parameter_values
                && previous_ellipsoid == current_ellipsoid
        }
        (
            ProjStringStep::Affine {
                offsets: previous_offsets,
                matrix: previous_matrix,
                inverted: previous_inverted,
            },
            ProjStringStep::Affine {
                offsets: current_offsets,
                matrix: current_matrix,
                inverted: current_inverted,
            },
        ) => {
            previous_inverted != current_inverted
                && super::affine_parameter_texts(previous_offsets, previous_matrix)
                    == super::affine_parameter_texts(current_offsets, current_matrix)
        }
        (
            ProjStringStep::Affine3d {
                offsets: previous_offsets,
                matrix: previous_matrix,
                inverted: previous_inverted,
            },
            ProjStringStep::Affine3d {
                offsets: current_offsets,
                matrix: current_matrix,
                inverted: current_inverted,
            },
        ) => {
            previous_inverted != current_inverted
                && super::affine_3d_parameter_texts(previous_offsets, previous_matrix)
                    == super::affine_3d_parameter_texts(current_offsets, current_matrix)
        }
        _ => false,
    }
}

enum UnitConvertMerge {
    RemoveBoth,
    ReplaceBoth(ProjStringStep<'static>),
}

fn merged_unit_convert(
    previous: (Option<[HorizontalUnit; 2]>, Option<[f64; 2]>),
    current: (Option<[HorizontalUnit; 2]>, Option<[f64; 2]>),
) -> Option<UnitConvertMerge> {
    // io.cpp PROJStringFormatter::toString's rules between an xy, a z and an xyz unitconvert
    let unit_convert = |horizontal, height| {
        Some(UnitConvertMerge::ReplaceBoth(ProjStringStep::UnitConvert {
            horizontal_input_output: horizontal,
            height_input_output: height,
        }))
    };
    match (previous, current) {
        ((Some(horizontal), None), (None, Some(height)))
        | ((None, Some(height)), (Some(horizontal), None)) => {
            unit_convert(Some(horizontal), Some(height))
        }
        ((Some(xy), None), (Some(xyz), Some(height)))
        | ((Some(xyz), Some(height)), (Some(xy), None))
            if xyz[0] == xy[1] && xyz[1] == xy[0] =>
        {
            if height[0] == height[1] {
                Some(UnitConvertMerge::RemoveBoth)
            } else {
                unit_convert(None, Some(height))
            }
        }
        ((Some(horizontal), Some(first_height)), (None, Some(second_height)))
            if first_height[1] == second_height[0] =>
        {
            unit_convert(Some(horizontal), Some([first_height[0], second_height[1]]))
        }
        ((None, Some(first_height)), (Some(horizontal), Some(second_height)))
            if first_height[1] == second_height[0] =>
        {
            unit_convert(Some(horizontal), Some([first_height[0], second_height[1]]))
        }
        ((Some(first_horizontal), Some(height)), (Some(second_horizontal), None))
            if first_horizontal[1] == second_horizontal[0] =>
        {
            unit_convert(
                Some([first_horizontal[0], second_horizontal[1]]),
                Some(height),
            )
        }
        (
            (Some(first_horizontal), Some(first_height)),
            (Some(second_horizontal), Some(second_height)),
        ) if first_horizontal[1] == second_horizontal[0]
            && second_height[0] == second_height[1] =>
        {
            unit_convert(
                Some([first_horizontal[0], second_horizontal[1]]),
                Some(first_height),
            )
        }
        (
            (Some(first_horizontal), Some(first_height)),
            (Some(second_horizontal), Some(second_height)),
        ) if first_height[0] == first_height[1] && second_horizontal[0] == first_horizontal[1] => {
            unit_convert(
                Some([first_horizontal[0], second_horizontal[1]]),
                Some(second_height),
            )
        }
        _ => None,
    }
}

enum AxisSwapMerge {
    RemoveBoth,
    ReplaceBoth(GeographicAxisOrder),
}

fn merged_axis_swaps(
    previous: (GeographicAxisOrder, bool),
    current: (GeographicAxisOrder, bool),
) -> Option<AxisSwapMerge> {
    // io.cpp PROJStringFormatter::toString's rules between two axisswap steps, which leave other pairs
    match (previous, current) {
        (([2, 1], _), ([2, 1], _)) | (([2, -1], false), ([-2, 1], false)) => {
            Some(AxisSwapMerge::RemoveBoth)
        }
        (([2, -1], false), ([1, -2], false)) => Some(AxisSwapMerge::ReplaceBoth([2, 1])),
        (([2, 1], _), ([2, -1], false)) | (([-2, 1], false), ([2, 1], _)) => {
            Some(AxisSwapMerge::ReplaceBoth([1, -2]))
        }
        _ => None,
    }
}

fn optimized(mut steps: Vec<ProjStringStep>) -> Vec<ProjStringStep> {
    // io.cpp PROJStringFormatter::toString scans adjacent pairs from the left, stepping back one after each removal
    use ProjStringStep::{AxisSwap, Translation, UnitConvert};
    for step in &mut steps {
        if let AxisSwap { order, inverted } = step {
            (*order, *inverted) = forward_axis_swap(*order, *inverted);
        }
    }
    let swaps_first_two = |step: &ProjStringStep| {
        matches!(
            step,
            AxisSwap {
                order: SWAP_FIRST_TWO_AXES,
                ..
            }
        )
    };
    let mut current = 1;
    while current < steps.len() {
        let previous = current - 1;
        match (&steps[previous], &steps[current], steps.get(current + 1)) {
            (first, second, _) if exact_inverse(first, second) => {
                steps.drain(previous..=current);
                current = proj_step_back(previous);
            }
            (
                UnitConvert {
                    horizontal_input_output: first_horizontal,
                    height_input_output: first_height,
                },
                UnitConvert {
                    horizontal_input_output: second_horizontal,
                    height_input_output: second_height,
                },
                _,
            ) => match merged_unit_convert(
                (*first_horizontal, *first_height),
                (*second_horizontal, *second_height),
            ) {
                Some(UnitConvertMerge::ReplaceBoth(merged)) => {
                    steps[current] = merged;
                    steps.remove(previous);
                    current = proj_step_back(previous);
                }
                Some(UnitConvertMerge::RemoveBoth) => {
                    steps.drain(previous..=current);
                    current = proj_step_back(previous);
                }
                None => current += 1,
            },
            (
                AxisSwap {
                    order: first_order,
                    inverted: first_inverted,
                },
                AxisSwap {
                    order: second_order,
                    inverted: second_inverted,
                },
                _,
            ) => match merged_axis_swaps(
                (*first_order, *first_inverted),
                (*second_order, *second_inverted),
            ) {
                Some(AxisSwapMerge::RemoveBoth) => {
                    steps.drain(previous..=current);
                    current = proj_step_back(previous);
                }
                Some(AxisSwapMerge::ReplaceBoth(order)) => {
                    steps[previous] = AxisSwap {
                        order,
                        inverted: false,
                    };
                    steps.remove(current);
                }
                None => current += 1,
            },
            (UnitConvert { .. }, swap, Some(UnitConvert { .. })) if swaps_first_two(swap) => {
                steps.swap(previous, current);
                current += 1;
            }
            (swap, UnitConvert { .. }, Some(next))
                if swaps_first_two(swap) && swaps_first_two(next) =>
            {
                steps.remove(current + 1);
                steps.remove(previous);
                current = proj_step_back(previous);
            }
            (Translation(first), Translation(second), _) => {
                let sum = [0, 1, 2].map(|axis| first[axis] + second[axis]);
                if sum == [0.0; 3] {
                    steps.drain(previous..=current);
                    current = proj_step_back(previous);
                } else {
                    steps[previous] = Translation(sum);
                    steps.remove(current);
                }
            }
            _ => current += 1,
        }
    }
    steps
}

pub(super) fn axis_and_unit_conversions_key(
    conversions: &[super::AxisAndUnitConversion],
) -> String {
    // io.cpp PROJStringFormatter::toString on the axis swaps and unit conversions these steps write, so the key holds only the steps PROJ keeps
    let axis_key_to_radians =
        |(axis_order, radians_per_unit, metres_per_height_unit): super::AxisKey| {
            let unit_convert = ProjStringStep::UnitConvert {
                horizontal_input_output: Some([
                    HorizontalUnit::RadiansPerUnit(radians_per_unit),
                    HorizontalUnit::RadiansPerUnit(1.0),
                ]),
                height_input_output: metres_per_height_unit.map(|unit| [unit, 1.0]),
            };
            if axis_order == LONGITUDE_LATITUDE {
                vec![unit_convert]
            } else {
                vec![axis_swap(axis_order, true), unit_convert]
            }
        };
    let axis_key_from_radians =
        |(axis_order, radians_per_unit, metres_per_height_unit): super::AxisKey| {
            let unit_convert = ProjStringStep::UnitConvert {
                horizontal_input_output: Some([
                    HorizontalUnit::RadiansPerUnit(1.0),
                    HorizontalUnit::RadiansPerUnit(radians_per_unit),
                ]),
                height_input_output: metres_per_height_unit.map(|unit| [1.0, unit]),
            };
            if axis_order == LONGITUDE_LATITUDE {
                vec![unit_convert]
            } else {
                vec![unit_convert, axis_swap(axis_order, false)]
            }
        };
    // proj.db has no geodetic CRS with radian axes, so an end in radians longitude first is the radians a PROJ step reads or writes, with no conversion of its own
    let is_radians = |(axis_order, radians_per_unit, _): super::AxisKey| {
        axis_order == LONGITUDE_LATITUDE && radians_per_unit == 1.0
    };
    let mut steps = Vec::new();
    for conversion in conversions {
        match *conversion {
            super::AxisAndUnitConversion::Geographic { source, target } => {
                if !is_radians(source) {
                    steps.extend(axis_key_to_radians(source));
                }
                if !is_radians(target) {
                    steps.extend(axis_key_from_radians(target));
                }
            }
            super::AxisAndUnitConversion::VerticalUnit { factor } => {
                steps.extend(change_of_vertical_unit(factor));
            }
        }
    }
    let kept = optimized(steps);
    if kept.is_empty() {
        return String::new();
    }
    format!("{kept:?};")
}

fn tin_shift_steps(operation: &CoordinateOperation) -> Option<Vec<ProjStringStep<'_>>> {
    // singleoperation.cpp writes tinshift whether or not its file is installed, between the unit conversions and axis swaps of method 1138's projected CRSs, between the axis swaps of method 1145's geographic CRSs and alone for method 1137's vertical CRSs
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let method = transformation_method_code(transformation).ok()?;
    let file_name = grid_files(&transformation.parameter_values)
        .into_iter()
        .find(|(code, _)| *code == PARAMETER_TIN_OFFSET_FILE)?
        .1;
    let grid = proj_grid(file_name);
    let tin_shift = ProjStringStep::GridShift {
        grid: grid.name,
        step: GridStep::Tin,
        inverted: method.inverse != grid.inverse_direction,
    };
    let (source, target) = match (
        method.code,
        &*transformation.source_crs,
        &*transformation.target_crs,
    ) {
        (
            METHOD_CARTESIAN_GRID_OFFSETS_BY_TIN_INTERPOLATION_JSON,
            Crs::Projected(source),
            Crs::Projected(target),
        ) => (
            planar_axes(&source.coordinate_system.axes).ok()?,
            planar_axes(&target.coordinate_system.axes).ok()?,
        ),
        (METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON, source, target) => (
            degree_geographic_axis_swap(source).ok().flatten()?,
            degree_geographic_axis_swap(target).ok().flatten()?,
        ),
        (METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON, Crs::Vertical(_), Crs::Vertical(_)) => {
            return Some(vec![tin_shift]);
        }
        _ => return None,
    };
    let mut steps = inverted_steps(planar_steps(&source, false));
    steps.push(tin_shift);
    steps.extend(planar_steps(&target, false));
    Some(steps)
}

fn vertical_velocity_steps(
    operation: &CoordinateOperation,
) -> Option<Vec<ProjStringStep<'static>>> {
    // singleoperation.cpp Transformation::_exportToPROJString for Vertical Offset using NEU velocity grid (NTv2_Vel), installed or not
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let method = transformation_method_code(transformation).ok()?;
    if method.code != METHOD_VERTICAL_OFFSET_USING_NEU_VELOCITY_GRID_NTV2_VEL {
        return None;
    }
    let grid = vertical_velocity_grid(&method, transformation).ok()?;
    let ellipsoid = crs_ellipsoid_text(grid.interpolation)?;
    let deformation = format!(
        "+proj=deformation +dt={} +grids={} {ellipsoid}",
        elapsed_years_text(grid.elapsed_years),
        proj_grid(grid.file_name).name
    );
    // io.cpp PROJStringFormatter::toString removes a push or pop step only when it has one parameter
    Some(
        [
            "+proj=push +v_1 +v_2".to_string(),
            format!("+proj=cart {ellipsoid}"),
            if method.inverse {
                inverted_text(&deformation)
            } else {
                deformation
            },
            format!("+inv +proj=cart {ellipsoid}"),
            "+proj=pop +v_1 +v_2".to_string(),
        ]
        .map(ProjStringStep::NeverCancelled)
        .into(),
    )
}

struct VerticalGridSteps<'a> {
    steps: Vec<ProjStringStep<'a>>,
    geoid_model_geographic_crs: Option<&'a Crs>,
}

fn geoid_model_grid_steps(geoid_model: GeoidModelGrid<'_>) -> Option<VerticalGridSteps<'_>> {
    let grid = proj_grid(geoid_model.file_name);
    // singleoperation.cpp substitutePROJAlternativeGridNames throws for a geoid model file proj.db marks as inverse_direction
    if grid.inverse_direction {
        return None;
    }
    let grid_shift = ProjStringStep::GridShift {
        grid: grid.name,
        step: GridStep::Vertical { multiplier: 1.0 },
        inverted: geoid_model.inverted,
    };
    // singleoperation.cpp writes an axisswap order=1,2,-3 before the vgridshift for a depth target, and the inversion reverses the two
    let depth_axis_swap =
        ProjStringStep::NeverCancelled("+proj=axisswap +order=1,2,-3".to_string());
    let steps = if !geoid_model.depth {
        vec![grid_shift]
    } else if geoid_model.inverted {
        vec![grid_shift, depth_axis_swap]
    } else {
        vec![depth_axis_swap, grid_shift]
    };
    Some(VerticalGridSteps {
        steps,
        geoid_model_geographic_crs: Some(geoid_model.geographic_crs),
    })
}

fn vertical_grid_steps(operation: &CoordinateOperation) -> Option<VerticalGridSteps<'_>> {
    // singleoperation.cpp writes a geoid model, VERTCON or another vertical grid method under pushOmitHorizontalConversionInVertTransformation as one vgridshift, installed or not
    let (grid, inverse, multiplier) = match vertical_grid_file(operation)? {
        VerticalGridFile::GeoidModel(geoid_model) => return geoid_model_grid_steps(geoid_model),
        VerticalGridFile::Vertcon { file_name, inverse } => {
            let grid = proj_grid(file_name);
            // singleoperation.cpp reads VERTCON's millimetres from a file other than a GeoTIFF
            let multiplier = if grid.name.contains(".tif") {
                1.0
            } else {
                0.001
            };
            (grid, inverse, multiplier)
        }
        VerticalGridFile::VerticalOffset {
            file_name,
            inverse,
            multiplier,
        } => (proj_grid(file_name), inverse, multiplier),
    };
    Some(VerticalGridSteps {
        steps: vec![ProjStringStep::GridShift {
            grid: grid.name,
            step: GridStep::Vertical { multiplier },
            inverted: inverse != grid.inverse_direction,
        }],
        geoid_model_geographic_crs: None,
    })
}

fn vertical_grid_steps_with_horizontal_conversion<'a>(
    operation: &'a CoordinateOperation,
    carried_geographic_crs: Option<&'a Crs>,
) -> Option<Vec<ProjStringStep<'a>>> {
    let grid = vertical_grid_steps(operation)?;
    let Some(geographic_crs) = grid.geoid_model_geographic_crs.or(carried_geographic_crs) else {
        return Some(grid.steps);
    };
    // singleoperation.cpp converts a geoid model's geographic CRS around the vgridshift under pushOmitZUnitConversion
    let axes = GeographicAxes {
        metres_per_height_unit: None,
        ..geographic_axes(geographic_crs).ok()?
    };
    let mut steps = to_radians(&axes);
    steps.extend(grid.steps);
    steps.extend(from_radians(&axes));
    Some(steps)
}

fn operation_steps<'a>(
    operation: &'a CoordinateOperation,
    compiled: &'a Result<Vec<ExecutableStep>, NotExecutable>,
    carried_geographic_crs: Option<&'a Crs>,
) -> Option<Vec<ProjStringStep<'a>>> {
    let steps_without_compilation = deformation_steps(operation)
        .or_else(|| tin_shift_steps(operation))
        .or_else(|| vertical_velocity_steps(operation))
        .or_else(|| {
            vertical_grid_steps_with_horizontal_conversion(operation, carried_geographic_crs)
        });
    if let Some(steps) = steps_without_compilation {
        return Some(steps);
    }
    match (grid_shift(operation), compiled) {
        (Some(grid), _) => grid_shift_steps(operation, grid),
        (None, Ok(compiled)) => proj_string_steps(operation, compiled),
        (None, Err(_)) => None,
    }
}

struct ProjBasedPart<'a> {
    operations: Vec<&'a CoordinateOperation>,
    compiled: Vec<Result<Vec<ExecutableStep>, NotExecutable>>,
}

fn proj_based_parts(proj_based: &ProjBasedOperation) -> Vec<ProjBasedPart<'_>> {
    proj_based
        .steps
        .iter()
        .map(|step| {
            let operations = flattened_steps(step);
            let compiled = operations
                .iter()
                .map(|operation| compile_step(operation, GridPosition::ProjBased(proj_based)))
                .collect();
            ProjBasedPart {
                operations,
                compiled,
            }
        })
        .collect()
}

fn part_steps<'a>(part: &'a ProjBasedPart) -> Option<Vec<ProjStringStep<'a>>> {
    let mut steps = Vec::new();
    for (operation, compiled) in part.operations.iter().zip(&part.compiled) {
        steps.extend(operation_steps(operation, compiled, None)?);
    }
    Some(steps)
}

fn height_unit_convert(input_output: [f64; 2]) -> ProjStringStep<'static> {
    ProjStringStep::UnitConvert {
        horizontal_input_output: None,
        height_input_output: Some(input_output),
    }
}

fn between_vertical_units(
    metres_per_input_unit: f64,
    middle: Option<ProjStringStep<'static>>,
    metres_per_output_unit: f64,
) -> Vec<ProjStringStep<'static>> {
    // VerticalCRS::addLinearUnitConvert writes a unitconvert only for a unit other than the metre
    let mut steps = Vec::new();
    if metres_per_input_unit != 1.0 {
        steps.push(height_unit_convert([metres_per_input_unit, 1.0]));
    }
    steps.extend(middle);
    if metres_per_output_unit != 1.0 {
        steps.push(height_unit_convert([1.0, metres_per_output_unit]));
    }
    steps
}

fn change_of_vertical_unit(factor: f64) -> Option<ProjStringStep<'static>> {
    // singleoperation.cpp exportToPROJStringChangeVerticalUnit writes nothing for the metre, a unitconvert for a unit pj_units names, and an affine step otherwise
    if let Some(unit) = proj_linear_unit_metres(factor) {
        return (unit != 1.0).then(|| height_unit_convert([unit, 1.0]));
    }
    if let Some(unit) = proj_linear_unit_metres(1.0 / factor) {
        return Some(height_unit_convert([1.0, unit]));
    }
    // pj_units names the international foot ft and the US survey foot us-ft
    let (foot, us_foot) = (0.3048, 1200.0 / 3937.0);
    for (input, output) in [(foot, us_foot), (us_foot, foot)] {
        if (factor - input / output).abs() < 1e-10 {
            return Some(height_unit_convert([input, output]));
        }
    }
    Some(ProjStringStep::NeverCancelled(format!(
        "+proj=affine +s33={}",
        proj_string_number(factor)
    )))
}

fn vertical_offset_text(method: &MethodCode, offset: f64) -> String {
    // transformation.cpp inverts Vertical Offset by negating its offset
    if method.code == METHOD_VERTICAL_OFFSET {
        return format!("+proj=geogoffset +dh={}", proj_string_number(offset));
    }
    // transformation.cpp InverseTransformation writes a constant geoid height's forward affine step inverted
    if method.inverse {
        return format!("+inv +proj=affine +zoff={}", proj_string_number(-offset));
    }
    format!("+proj=affine +zoff={}", proj_string_number(offset))
}

fn vertical_offset_and_slope_text(values: &[OperationParameterValue], inverse: bool) -> String {
    let in_unit = |code: i32, unit: UnitOfMeasure| {
        proj_string_number(parameter_value_in_unit(values, code, &unit))
    };
    let text = format!(
        "+proj=vertoffset +lat_0={} +lon_0={} +dh={} +slope_lat={} +slope_lon={}",
        in_unit(PARAMETER_ORDINATE_1_EVAL_POINT, UnitOfMeasure::degree()),
        in_unit(PARAMETER_ORDINATE_2_EVAL_POINT, UnitOfMeasure::degree()),
        proj_string_number(parameter_si_value(values, PARAMETER_VERTICAL_OFFSET)),
        in_unit(
            PARAMETER_INCLINATION_IN_LATITUDE,
            UnitOfMeasure::arc_second()
        ),
        in_unit(
            PARAMETER_INCLINATION_IN_LONGITUDE,
            UnitOfMeasure::arc_second()
        ),
    );
    if inverse { inverted_text(&text) } else { text }
}

fn vertical_step_steps(
    step: &VerticalStep,
    operation: &CoordinateOperation,
) -> Option<Vec<ProjStringStep<'static>>> {
    let (method, values) = match operation {
        CoordinateOperation::Conversion { conversion, .. } => (
            method_code_with_proj_names(&conversion.method, conversion.parameter_values.len()),
            &conversion.parameter_values,
        ),
        CoordinateOperation::Transformation(transformation) => (
            transformation_method_code(transformation),
            &transformation.parameter_values,
        ),
        _ => return None,
    };
    let method = method.ok()?;
    match step {
        // singleoperation.cpp writes Height Depth Reversal as an axisswap
        VerticalStep::Scale { .. } if method.code == METHOD_HEIGHT_DEPTH_REVERSAL => {
            Some(vec![ProjStringStep::NeverCancelled(
                "+proj=axisswap +order=1,2,-3".to_string(),
            )])
        }
        VerticalStep::Scale { factor } => {
            Some(change_of_vertical_unit(*factor).into_iter().collect())
        }
        // singleoperation.cpp writes a geogoffset or affine step only for a nonzero offset
        VerticalStep::Offset(offset) => Some(between_vertical_units(
            offset.metres_per_source_unit,
            (offset.offset != 0.0).then(|| {
                ProjStringStep::NeverCancelled(vertical_offset_text(&method, offset.offset))
            }),
            offset.metres_per_target_unit,
        )),
        VerticalStep::OffsetAndSlope { offset, inverse } => {
            let (input, output) = if *inverse {
                (offset.metres_per_target_unit, offset.metres_per_source_unit)
            } else {
                (offset.metres_per_source_unit, offset.metres_per_target_unit)
            };
            Some(between_vertical_units(
                input,
                Some(ProjStringStep::NeverCancelled(
                    vertical_offset_and_slope_text(values, *inverse),
                )),
                output,
            ))
        }
        VerticalStep::Grid { .. } | VerticalStep::Velocity { .. } => None,
    }
}

fn vertical_steps<'a>(part: &'a ProjBasedPart) -> Option<Vec<ProjStringStep<'a>>> {
    let mut steps = Vec::new();
    for (operation, compiled) in part.operations.iter().zip(&part.compiled) {
        let grid_steps = vertical_grid_steps(operation)
            .map(|grid| grid.steps)
            .or_else(|| vertical_velocity_steps(operation))
            .or_else(|| tin_shift_steps(operation));
        if let Some(grid_steps) = grid_steps {
            steps.extend(grid_steps);
            continue;
        }
        let Ok(compiled) = compiled else {
            return None;
        };
        for step in compiled {
            let ExecutableStep::Vertical(vertical) = step else {
                return None;
            };
            steps.extend(vertical_step_steps(vertical, operation)?);
        }
    }
    Some(steps)
}

fn without_height_unit_conversion(steps: Vec<ProjStringStep>) -> Vec<ProjStringStep> {
    // crs.cpp GeodeticCRS::addAngularUnitConvertAndAxisSwap writes no z_in or z_out under pushOmitZUnitConversion
    steps
        .into_iter()
        .map(|step| match step {
            ProjStringStep::UnitConvert {
                horizontal_input_output,
                ..
            } => ProjStringStep::UnitConvert {
                horizontal_input_output,
                height_input_output: None,
            },
            step => step,
        })
        .collect()
}

fn horizontal_vertical_horizontal_steps<'a>(
    proj_based: &ProjBasedOperation,
    parts: &'a [ProjBasedPart],
) -> Option<Vec<ProjStringStep<'a>>> {
    // coordinateoperationfactory.cpp MyPROJStringExportableHorizVerticalHorizPROJBased::_exportToPROJString
    let [to_interpolation, vertical, from_interpolation] = parts else {
        return None;
    };
    let interpolation = proj_based.interpolation_crs.as_deref()?;
    // ProjectedCRS::addUnitConvertAndAxisSwap converts a projected CRS's height unit even under pushOmitZUnitConversion
    let (into_interpolation, out_of_interpolation) = match interpolation {
        Crs::Projected(projected) => {
            let planar = planar_axes(&projected.coordinate_system.axes).ok()?;
            (
                inverted_steps(planar_steps(&planar, false)),
                planar_steps(&planar, false),
            )
        }
        _ => {
            let axes = GeographicAxes {
                metres_per_height_unit: None,
                ..geographic_axes(interpolation).ok()?
            };
            (to_radians(&axes), from_radians(&axes))
        }
    };
    let mut steps = Vec::new();
    if proj_based.restores_horizontal {
        steps.push(ProjStringStep::NeverCancelled(
            "+proj=push +v_1 +v_2".to_string(),
        ));
    }
    steps.extend(without_height_unit_conversion(part_steps(
        to_interpolation,
    )?));
    steps.extend(into_interpolation);
    steps.extend(vertical_steps(vertical)?);
    steps.extend(out_of_interpolation);
    steps.extend(without_height_unit_conversion(part_steps(
        from_interpolation,
    )?));
    if proj_based.restores_horizontal {
        steps.push(ProjStringStep::NeverCancelled(
            "+proj=pop +v_1 +v_2".to_string(),
        ));
    }
    Some(steps)
}

fn proj_based_steps<'a>(
    proj_based: &ProjBasedOperation,
    parts: &'a [ProjBasedPart],
) -> Option<Vec<ProjStringStep<'a>>> {
    // coordinateoperationfactory.cpp MyPROJStringExportableHorizNullVertical writes the horizontal operation alone
    if let [horizontal] = parts {
        return part_steps(horizontal);
    }
    if matches!(
        proj_based.horizontal_crs,
        VerticalHorizontalCrs::Interpolation
    ) {
        return horizontal_vertical_horizontal_steps(proj_based, parts);
    }
    let [first, second] = parts else {
        return None;
    };
    // proj's PROJBasedOperation::inverse writes the pipeline of the operation from the compound CRS to geogDst inverted
    let (geographic, inverted) = match (&*proj_based.source_crs, &*proj_based.target_crs) {
        (_, target @ Crs::Geographic(_)) => (target, false),
        (source @ Crs::Geographic(_), _) => (source, true),
        _ => return None,
    };
    let (horizontal, vertical) = if inverted {
        (second, first)
    } else {
        (first, second)
    };
    let vertical_steps = vertical_steps(vertical)?;
    let axes = geographic_axes(geographic).ok()?;
    // MyPROJStringExportableHorizVertical writes the conversion back to geogDst under pushOmitZUnitConversion
    let without_height = GeographicAxes {
        metres_per_height_unit: None,
        ..axes
    };
    let horizontal_steps = part_steps(horizontal)?;
    let mut steps = Vec::new();
    if inverted {
        steps.extend(to_radians(&without_height));
        steps.extend(vertical_steps);
        steps.extend(from_radians(&axes));
        steps.extend(horizontal_steps);
    } else {
        steps.extend(horizontal_steps);
        steps.extend(to_radians(&axes));
        steps.extend(vertical_steps);
        steps.extend(from_radians(&without_height));
    }
    Some(steps)
}

// units.cpp pj_angular_units
const PROJ_ANGULAR_UNITS: [(&str, f64); 3] = [("rad", 1.0), ("deg", DEGREE), ("grad", PI / 200.0)];

fn pipeline_unit(unit: &str) -> Option<f64> {
    PROJ_ANGULAR_UNITS
        .iter()
        .find(|(name, _)| *name == unit)
        .map(|(_, radians)| *radians)
}

fn two_axis_order(text: &str) -> Option<GeographicAxisOrder> {
    let (first, second) = text.split_once(',')?;
    Some([first.parse().ok()?, second.parse().ok()?])
}

fn pipeline_step(step: &PipelineStep) -> ProjStringStep<'_> {
    // the steps of a PROJ string as io.cpp PROJStringFormatter::toString compares them, other steps never cancelling
    let alone = |key: &str| step.parameters.len() == 1 && step.has(key);
    let keys_are = |keys: &[&str]| {
        step.parameters.len() == keys.len()
            && step
                .parameters
                .iter()
                .zip(keys)
                .all(|(parameter, key)| parameter.key == *key)
    };
    let never_cancelled = || ProjStringStep::NeverCancelled(step_text(step));
    match step.name.as_str() {
        "axisswap" if step.parameters.len() == 1 => {
            match step.value("order").and_then(two_axis_order) {
                Some(order) => axis_swap(order, step.inverted),
                None => never_cancelled(),
            }
        }
        "unitconvert" if !step.inverted && keys_are(&["xy_in", "xy_out"]) => {
            let units = step
                .value("xy_in")
                .and_then(pipeline_unit)
                .zip(step.value("xy_out").and_then(pipeline_unit));
            match units {
                Some((input, output)) => ProjStringStep::UnitConvert {
                    horizontal_input_output: Some(
                        [input, output].map(HorizontalUnit::RadiansPerUnit),
                    ),
                    height_input_output: None,
                },
                None => never_cancelled(),
            }
        }
        "push" if !step.inverted && step.has_only("v_3", "") => ProjStringStep::Push,
        "pop" if !step.inverted && step.has_only("v_3", "") => ProjStringStep::Pop,
        "cart" if alone("ellps") => step
            .value("ellps")
            .and_then(proj_named_ellipsoid)
            .map_or_else(never_cancelled, |ellipsoid| ProjStringStep::Cart {
                ellipsoid,
                inverted: step.inverted,
            }),
        "gridshift" => match (step.parameters.as_slice(), step.value("grids")) {
            ([_], Some(grid)) => ProjStringStep::GridShift {
                grid,
                step: GridStep::General,
                inverted: step.inverted,
            },
            _ => never_cancelled(),
        },
        _ => never_cancelled(),
    }
}

#[derive(Default)]
struct PipelineStepCount {
    step_count: usize,
    has_xyz_gridshift: bool,
}

fn proj_string_step_count(
    operations: &[&CoordinateOperation],
    compiled: &[Result<Vec<ExecutableStep>, NotExecutable>],
) -> PipelineStepCount {
    // FilterResults::sort counts the steps of the PROJ string whether or not its grids are installed, and projbasedoperation.cpp writes a database PROJ string as it is
    let pipelines: Vec<Option<Vec<PipelineStep>>> = operations
        .iter()
        .map(|operation| match operation {
            CoordinateOperation::ProjString(proj_string) => {
                parse_pipeline(&proj_string.proj_string).ok()
            }
            _ => None,
        })
        .collect();
    let proj_based_operations: Vec<Option<Cow<ProjBasedOperation>>> = operations
        .iter()
        .map(|operation| match operation {
            CoordinateOperation::ProjBased(proj_based) => {
                proj_based_with_run_order_steps(proj_based).ok()
            }
            _ => None,
        })
        .collect();
    let parts: Vec<Vec<ProjBasedPart>> = proj_based_operations
        .iter()
        .map(|proj_based| match proj_based {
            Some(proj_based) => proj_based_parts(proj_based),
            None => Vec::new(),
        })
        .collect();
    let mut steps = Vec::new();
    for ((((operation, compiled), parts), pipeline), proj_based) in operations
        .iter()
        .zip(compiled)
        .zip(&parts)
        .zip(&pipelines)
        .zip(&proj_based_operations)
    {
        let operation_steps = match operation {
            CoordinateOperation::ProjBased(_) => proj_based
                .as_deref()
                .and_then(|proj_based| proj_based_steps(proj_based, parts)),
            CoordinateOperation::ProjString(_) => pipeline
                .as_ref()
                .map(|steps| steps.iter().map(pipeline_step).collect()),
            // FilterResults::sort counts the steps of PROJ's own string, which has no conversion around a carried grid step
            _ => operation_steps(operation, compiled, None),
        };
        let Some(operation_steps) = operation_steps else {
            return PipelineStepCount::default();
        };
        steps.extend(operation_steps);
    }
    // FilterResults::sort gives a pipeline with an xyzgridshift step no step count
    let with_xyzgridshift = steps.iter().any(|step| {
        matches!(step, ProjStringStep::NeverCancelled(text) if text.contains("+proj=xyzgridshift"))
    });
    if with_xyzgridshift {
        return PipelineStepCount {
            step_count: 0,
            has_xyz_gridshift: true,
        };
    }
    PipelineStepCount {
        // toString writes +proj=noop when every step cancels, which counts as one
        step_count: optimized(steps).len().max(1),
        has_xyz_gridshift: false,
    }
}

pub(crate) struct ProjStringExport {
    pub(crate) exportable: bool,
    pub(crate) step_count: usize,
    pub(crate) has_xyz_gridshift: bool,
}

pub(crate) fn proj_string_export(candidate: &CandidateOperation) -> ProjStringExport {
    // FilterResults::sort counts the steps of the PROJ string an operation exports
    let Ok(exported) = exported_steps(&candidate.operation) else {
        return ProjStringExport {
            exportable: false,
            step_count: 0,
            has_xyz_gridshift: false,
        };
    };
    let operations: Vec<&CoordinateOperation> = exported.iter().map(|step| &**step).collect();
    let compiled: Vec<_> = operations
        .iter()
        .map(|operation| compile_step(operation, GridPosition::StepCrs))
        .collect();
    // proj writes a PROJ string for an operation whose grid is missing
    let exportable = compiled.iter().all(
        |step| !matches!(step, Err(error) if error.kind == NotExecutableKind::NoProjImplementation),
    );
    let count = if exportable {
        proj_string_step_count(&operations, &compiled)
    } else {
        PipelineStepCount::default()
    };
    ProjStringExport {
        exportable,
        step_count: count.step_count,
        has_xyz_gridshift: count.has_xyz_gridshift,
    }
}

fn unit_text(unit: HorizontalUnit) -> String {
    // common.cpp UnitOfMeasure::exportToPROJString names a unit within a relative 1e-10 of a units.cpp factor, and PROJ writes other units by their factor
    match unit {
        HorizontalUnit::RadiansPerUnit(radians) => PROJ_ANGULAR_UNITS
            .iter()
            .find(|(_, factor)| (factor - radians).abs() < 1e-10 * radians)
            .map_or_else(
                || proj_string_number(radians),
                |(name, _)| (*name).to_string(),
            ),
        HorizontalUnit::MetresPerUnit(metres) => linear_unit_text(metres),
    }
}

fn linear_unit_text(metres: f64) -> String {
    proj_linear_unit_name(metres).map_or_else(|| proj_string_number(metres), str::to_string)
}

fn unit_convert_text(
    horizontal_input_output: Option<[HorizontalUnit; 2]>,
    height_input_output: Option<[f64; 2]>,
) -> String {
    // io.cpp writes xy_in, z_in, xy_out and z_out in that order
    let mut text = "+proj=unitconvert".to_string();
    if let Some([input, _]) = horizontal_input_output {
        text.push_str(&format!(" +xy_in={}", unit_text(input)));
    }
    if let Some([input, _]) = height_input_output {
        text.push_str(&format!(" +z_in={}", linear_unit_text(input)));
    }
    if let Some([_, output]) = horizontal_input_output {
        text.push_str(&format!(" +xy_out={}", unit_text(output)));
    }
    if let Some([_, output]) = height_input_output {
        text.push_str(&format!(" +z_out={}", linear_unit_text(output)));
    }
    text
}

fn helmert_text(helmert: &Helmert) -> String {
    let step = helmert.proj_step();
    let mut text = format!("+proj={}", step.name);
    if step.exact {
        text.push_str(" +exact");
    }
    for (key, value) in &step.values {
        text.push_str(&format!(" +{key}={}", proj_string_number(*value)));
    }
    text.push_str(&format!(" +convention={}", step.convention));
    text
}

fn ellipsoids_of<'a>(crs: &'a Crs, ellipsoids: &mut Vec<&'a DatumEllipsoid>) {
    match crs {
        Crs::Geographic(geographic) => ellipsoids.push(geographic.datum.ellipsoid()),
        Crs::Geodetic(geodetic) => ellipsoids.push(geodetic.datum.ellipsoid()),
        Crs::Projected(projected) => ellipsoids.push(projected.base_crs.datum().ellipsoid()),
        Crs::DerivedProjected(derived) => {
            ellipsoids.push(derived.base_crs.base_crs.datum().ellipsoid())
        }
        Crs::DerivedGeographic(derived) => ellipsoids.push(derived.base_crs.datum().ellipsoid()),
        Crs::DerivedGeodetic(derived) => ellipsoids.push(derived.base_crs.datum().ellipsoid()),
        Crs::Bound(bound) => {
            ellipsoids_of(&bound.source_crs, ellipsoids);
            ellipsoids_of(&bound.target_crs, ellipsoids);
        }
        Crs::Compound(compound) => {
            for component in &compound.components {
                ellipsoids_of(component, ellipsoids);
            }
        }
        Crs::Vertical(_)
        | Crs::Engineering(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => {}
    }
}

fn operation_ellipsoids<'a>(
    operation: &'a CoordinateOperation,
    ellipsoids: &mut Vec<&'a DatumEllipsoid>,
) {
    ellipsoids_of(operation.source_crs(), ellipsoids);
    ellipsoids_of(operation.target_crs(), ellipsoids);
    match operation {
        CoordinateOperation::Transformation(transformation) => {
            if let Some(interpolation) = &transformation.interpolation_crs {
                ellipsoids_of(interpolation, ellipsoids);
            }
        }
        CoordinateOperation::ProjBased(proj_based) => {
            for step in proj_based.steps.iter().flat_map(flattened_steps) {
                operation_ellipsoids(step, ellipsoids);
            }
        }
        _ => {}
    }
}

struct SemiMinorAxisDefinition {
    ellipsoid: Ellipsoid,
    semi_minor_axis: f64,
}

fn semi_minor_axis_definitions(
    operations: &[&CoordinateOperation],
) -> Vec<SemiMinorAxisDefinition> {
    // datum.cpp Ellipsoid::_exportToPROJString writes +b for an ellipsoid defined by its semi-minor axis, which crate::Ellipsoid does not record
    let mut ellipsoids = Vec::new();
    for operation in operations {
        operation_ellipsoids(operation, &mut ellipsoids);
    }
    ellipsoids
        .into_iter()
        .filter_map(|ellipsoid| {
            Some(SemiMinorAxisDefinition {
                ellipsoid: Ellipsoid::from(ellipsoid),
                semi_minor_axis: defining_semi_minor_axis(ellipsoid)?,
            })
        })
        .collect()
}

fn ellipsoid_text(ellipsoid: &Ellipsoid, definitions: &[SemiMinorAxisDefinition]) -> String {
    let semi_minor_axis = definitions
        .iter()
        .find(|definition| definition.ellipsoid == *ellipsoid)
        .map(|definition| definition.semi_minor_axis);
    proj_ellipsoid_parameters(ellipsoid, semi_minor_axis)
}

fn projection_text(
    conversion: &Conversion,
    forward_target_crs: &Crs,
    source_ellipsoid: Option<&Ellipsoid>,
    inverted: bool,
) -> Result<String, Error> {
    // conversion.cpp InverseConversion::_exportToPROJString writes the forward conversion inverted
    let forward = if inverted {
        Cow::Owned(conversion.inverse()?)
    } else {
        Cow::Borrowed(conversion)
    };
    let target_datum = conversion_target_datum(forward_target_crs).ok_or_else(|| {
        Error::UnsupportedCrs(format!(
            "{} has no geodetic CRS for the projection",
            forward_target_crs.name()
        ))
    })?;
    projection_step_text(
        &forward,
        Some(ProjectionStepCrs {
            projected: projected_component(forward_target_crs),
            source_ellipsoid,
            target_datum_parameters: &conversion_datum_parameters(&target_datum),
        }),
    )
}

fn written_step(
    step: &ProjStringStep,
    definitions: &[SemiMinorAxisDefinition],
) -> Result<String, Error> {
    let (inverted, text) = match step {
        ProjStringStep::AxisSwap { order, inverted } => {
            let (order, inverted) = forward_axis_swap(*order, *inverted);
            (
                inverted,
                format!("+proj=axisswap +order={},{}", order[0], order[1]),
            )
        }
        ProjStringStep::UnitConvert {
            horizontal_input_output,
            height_input_output,
        } => (
            false,
            unit_convert_text(*horizontal_input_output, *height_input_output),
        ),
        ProjStringStep::LongLat {
            ellipsoid,
            prime_meridian,
            inverted,
        } => {
            // PrimeMeridian::_exportToPROJString writes no pm for Greenwich
            let prime_meridian_text = if *prime_meridian == 0.0 {
                String::new()
            } else {
                format!(" {}", proj_prime_meridian_parameter(*prime_meridian))
            };
            (
                *inverted,
                format!(
                    "+proj=longlat {}{prime_meridian_text}",
                    ellipsoid_text(ellipsoid, definitions)
                ),
            )
        }
        ProjStringStep::Geoc {
            ellipsoid,
            prime_meridian,
            inverted,
        } => {
            let prime_meridian_text = if *prime_meridian == 0.0 {
                String::new()
            } else {
                format!(" {}", proj_prime_meridian_parameter(*prime_meridian))
            };
            (
                *inverted,
                format!(
                    "+proj=geoc {}{prime_meridian_text}",
                    ellipsoid_text(ellipsoid, definitions)
                ),
            )
        }
        ProjStringStep::Push => (false, "+proj=push +v_3".to_string()),
        ProjStringStep::Pop => (false, "+proj=pop +v_3".to_string()),
        ProjStringStep::Cart {
            ellipsoid,
            inverted,
        } => (
            *inverted,
            format!("+proj=cart {}", ellipsoid_text(ellipsoid, definitions)),
        ),
        ProjStringStep::Translation([x, y, z]) => (
            false,
            format!(
                "+proj=helmert +x={} +y={} +z={}",
                proj_string_number(*x),
                proj_string_number(*y),
                proj_string_number(*z)
            ),
        ),
        ProjStringStep::Helmert { helmert, inverted } => (*inverted, helmert_text(helmert)),
        ProjStringStep::GridShift {
            grid,
            step,
            inverted,
        } => {
            let text = match step {
                GridStep::Horizontal => format!("+proj=hgridshift +grids={grid}"),
                GridStep::General => format!("+proj=gridshift +grids={grid}"),
                GridStep::GeneralWithoutHeight => {
                    format!("+proj=gridshift +no_z_transform +grids={grid}")
                }
                GridStep::Tin => format!("+proj=tinshift +file={grid}"),
                GridStep::Vertical { multiplier } => format!(
                    "+proj=vgridshift +grids={grid} +multiplier={}",
                    proj_string_number(*multiplier)
                ),
            };
            (*inverted, text)
        }
        ProjStringStep::Projection {
            conversion,
            forward_target_crs,
            source_ellipsoid,
            inverted,
            ..
        } => (
            *inverted,
            projection_text(
                conversion,
                forward_target_crs,
                source_ellipsoid.as_ref(),
                *inverted,
            )?,
        ),
        ProjStringStep::Affine {
            offsets,
            matrix,
            inverted,
        } => (
            *inverted,
            format!(
                "+proj=affine +xoff={} +s11={} +s12={} +yoff={} +s21={} +s22={}",
                proj_string_number(offsets[0]),
                proj_string_number(matrix[0][0]),
                proj_string_number(matrix[0][1]),
                proj_string_number(offsets[1]),
                proj_string_number(matrix[1][0]),
                proj_string_number(matrix[1][1])
            ),
        ),
        ProjStringStep::Affine3d {
            offsets,
            matrix,
            inverted,
        } => {
            let keys = [
                "xoff", "s11", "s12", "s13", "yoff", "s21", "s22", "s23", "zoff", "s31", "s32",
                "s33",
            ];
            let parameters: Vec<String> = keys
                .iter()
                .zip(super::affine_3d_parameter_texts(offsets, matrix))
                .map(|(key, value)| format!("+{key}={value}"))
                .collect();
            (*inverted, format!("+proj=affine {}", parameters.join(" ")))
        }
        ProjStringStep::NeverCancelled(text) => (false, text.clone()),
    };
    Ok(if inverted { inverted_text(&text) } else { text })
}

fn pipeline_steps(
    steps: &[ProjStringStep],
    definitions: &[SemiMinorAxisDefinition],
) -> Result<Vec<PipelineStep>, Error> {
    let mut text = "+proj=pipeline".to_string();
    for step in steps {
        text.push_str(" +step ");
        text.push_str(&written_step(step, definitions)?);
    }
    parse_pipeline(&text)
}

fn no_proj_string<'a>(
    operation: &CoordinateOperation,
    mut compiled: impl Iterator<Item = &'a Result<Vec<ExecutableStep>, NotExecutable>>,
) -> Error {
    let reason = compiled
        .find_map(|compiled| compiled.as_ref().err())
        .map_or("no step of its PROJ string is known", |error| {
            error.reason.as_str()
        });
    Error::UnsupportedProjString(format!("{}: {reason}", operation.name()))
}

fn written_operation_steps(
    operation: &CoordinateOperation,
    compiled: &Result<Vec<ExecutableStep>, NotExecutable>,
    position: GridPosition<'_>,
    definitions: &[SemiMinorAxisDefinition],
) -> Result<Vec<PipelineStep>, Error> {
    // projbasedoperation.cpp PROJBasedOperation::_exportToPROJString ingests a database PROJ string as it is
    match operation {
        CoordinateOperation::ProjString(proj_string) => parse_pipeline(&proj_string.proj_string),
        CoordinateOperation::ProjBased(proj_based) => {
            let run_order = proj_based_with_run_order_steps(proj_based)?;
            let parts = proj_based_parts(&run_order);
            let steps = proj_based_steps(&run_order, &parts).ok_or_else(|| {
                no_proj_string(operation, parts.iter().flat_map(|part| &part.compiled))
            })?;
            pipeline_steps(&steps, definitions)
        }
        _ => {
            let carried_geographic_crs = match position {
                GridPosition::CarriedGeographic(crs) => Some(crs),
                GridPosition::StepCrs | GridPosition::ProjBased(_) => None,
            };
            let steps = operation_steps(operation, compiled, carried_geographic_crs)
                .ok_or_else(|| no_proj_string(operation, std::iter::once(compiled)))?;
            pipeline_steps(&steps, definitions)
        }
    }
}

// singleoperation.cpp SingleOperation::exportToPROJStringGeneric writes these methods before it turns on the coordinate operation optimizations
const METHODS_WITHOUT_COORDINATE_OPERATION_OPTIMIZATIONS: [i32; 9] = [
    METHOD_AFFINE_PARAMETRIC,
    METHOD_SIMILARITY,
    METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_PLUS_90,
    METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_MINUS_90,
    METHOD_AXIS_ORDER_REVERSAL_2D,
    METHOD_AXIS_ORDER_REVERSAL_3D,
    METHOD_GEOGRAPHIC_GEOCENTRIC,
    METHOD_CHANGE_VERTICAL_UNIT,
    METHOD_HEIGHT_DEPTH_REVERSAL,
];

fn turns_on_coordinate_operation_optimizations(operation: &CoordinateOperation) -> bool {
    match operation {
        CoordinateOperation::Transformation(transformation)
            if super::affine_3d_inverse(&transformation.method).is_some() =>
        {
            false
        }
        CoordinateOperation::Transformation(transformation) => {
            transformation_method_code(transformation).map_or(true, |method| {
                !METHODS_WITHOUT_COORDINATE_OPERATION_OPTIMIZATIONS.contains(&method.code)
            })
        }
        CoordinateOperation::ProjBased(proj_based) => proj_based
            .steps
            .iter()
            .flat_map(flattened_steps)
            .any(turns_on_coordinate_operation_optimizations),
        _ => false,
    }
}

fn is_unitconvert_to_the_same_unit(step: &PipelineStep) -> bool {
    matches!(
        step.parameters.as_slice(),
        [input, output] if step.name == "unitconvert"
            && input.key == "xy_in"
            && output.key == "xy_out"
            && input.value == output.value
    )
}

pub fn proj_string_text(operation: &CoordinateOperation) -> Result<String, Error> {
    // CoordinateOperation::exportToPROJString through a PROJStringFormatter without a database context, with the grid names createOperations gives its operations
    let exported = exported_steps(operation)?;
    let operations: Vec<&CoordinateOperation> = exported.iter().map(|step| &**step).collect();
    let positions: Vec<_> = (0..operations.len())
        .map(|index| concatenated_step_position(&operations, index))
        .collect();
    let compiled: Vec<_> = operations
        .iter()
        .zip(&positions)
        .map(|(operation, position)| compile_step(operation, *position))
        .collect();
    let without_proj_string = compiled.iter().find_map(|step| match step {
        Err(error) if error.kind == NotExecutableKind::NoProjImplementation => Some(error),
        _ => None,
    });
    if let Some(error) = without_proj_string {
        return Err(Error::UnsupportedProjString(error.reason.clone()));
    }
    let definitions = semi_minor_axis_definitions(&operations);
    let mut steps = Vec::new();
    for ((operation, compiled), position) in operations.iter().zip(&compiled).zip(positions) {
        steps.extend(written_operation_steps(
            operation,
            compiled,
            position,
            &definitions,
        )?);
    }
    // io.cpp PROJStringFormatter::toString drops a unitconvert to the same unit once the coordinate operation optimizations are on
    if operations
        .iter()
        .any(|operation| turns_on_coordinate_operation_optimizations(operation))
    {
        steps.retain(|step| !is_unitconvert_to_the_same_unit(step));
    }
    Ok(written(steps))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datum_transformation::geocentric_transformation_from_epsg_method;
    use crate::iso19111::authority_factory::{
        create_coordinate_operation, create_coordinate_reference_system,
    };
    use crate::iso19111::{ConcatenatedOperation, CoordinateEpochs};
    use crate::operation_factory::{GridAvailabilityUse, OperationContext, create_operations};
    use crate::registry::OperationCode;
    use std::sync::Arc;

    const GRAD: f64 = PI / 200.0;
    const FOOT: f64 = 0.3048;

    fn step_counts(source: u32, target: u32) -> Vec<(String, usize)> {
        step_counts_in(
            source,
            target,
            &OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable),
        )
    }

    fn step_counts_in(
        source: u32,
        target: u32,
        context: &OperationContext,
    ) -> Vec<(String, usize)> {
        create_operations(
            &create_coordinate_reference_system(source).unwrap(),
            &create_coordinate_reference_system(target).unwrap(),
            context,
        )
        .unwrap()
        .iter()
        .map(|operation| {
            (
                operation.name().to_string(),
                proj_string_export(operation).step_count,
            )
        })
        .collect()
    }

    fn assert_step_count(counts: &[(String, usize)], name: &str, expected: usize) {
        assert!(
            counts.contains(&(name.to_string(), expected)),
            "{name} should have {expected} steps: {counts:?}"
        );
    }

    fn horizontal(input: f64, output: f64) -> ProjStringStep<'static> {
        ProjStringStep::UnitConvert {
            horizontal_input_output: Some([input, output].map(HorizontalUnit::RadiansPerUnit)),
            height_input_output: None,
        }
    }

    fn horizontal_and_height(
        horizontal_input_output: [f64; 2],
        height_input_output: [f64; 2],
    ) -> ProjStringStep<'static> {
        ProjStringStep::UnitConvert {
            horizontal_input_output: Some(
                horizontal_input_output.map(HorizontalUnit::RadiansPerUnit),
            ),
            height_input_output: Some(height_input_output),
        }
    }

    #[test]
    fn step_counts_match_the_pipelines_projinfo_writes() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4326 -t EPSG:28350 --spatial-test intersects --grid-check known_available -o PROJ
        let counts = step_counts(4326, 28350);
        assert_step_count(
            &counts,
            "Inverse of GDA94 to WGS 84 (1) + Map Grid of Australia zone 50",
            3,
        );
        assert_step_count(
            &counts,
            "Inverse of GDA94 to WGS 84 (2) + Map Grid of Australia zone 50",
            8,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4326 -t EPSG:7844 --spatial-test intersects --grid-check known_available -o PROJ
        let counts = step_counts(4326, 7844);
        assert_step_count(&counts, "Inverse of GDA2020 to WGS 84 (2)", 1);
        assert_step_count(&counts, "WGS 84 to GDA2020 (3)", 9);
        assert_step_count(&counts, "WGS 84 to GDA2020 (4)", 5);
    }

    #[test]
    fn grid_operations_count_whether_or_not_the_grid_is_installed() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4269 -t EPSG:4152 --spatial-test intersects --grid-check known_available -o PROJ
        let counts = step_counts(4269, 4152);
        assert_step_count(&counts, "NAD83 to NAD83(HARN) (47)", 5);
        assert_step_count(&counts, "NAD83 to NAD83(HARN) (38)", 5);
    }

    #[test]
    fn deformation_operations_count_whether_or_not_the_grid_is_installed() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:8235 -t EPSG:8244 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(8235, 8244),
            "NAD83(CSRS)v2 to NAD83(CSRS)v4 (4)",
            7,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:8254@2010 -t EPSG:8254@2020 --spatial-test intersects --grid-check known_available -o PROJ
        let context = OperationContext {
            coordinate_epochs: Some(CoordinateEpochs {
                source: 2010.0,
                target: 2020.0,
            }),
            ..OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable)
        };
        assert_step_count(
            &step_counts_in(8254, 8254, &context),
            "Canada velocity grid v7 from epoch 2010 to epoch 2020",
            9,
        );
    }

    #[test]
    fn prime_meridian_steps_count_as_projinfo_writes_them() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4807 -t EPSG:27572 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(&step_counts(4807, 27572), "Lambert zone II", 4);
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:27572 -t EPSG:4326 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(27572, 4326),
            "Inverse of Lambert zone II + NTF (Paris) to NTF (1) + NTF to WGS 84 (1)",
            8,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4326 -t EPSG:2065 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(4326, 2065),
            "Inverse of S-JTSK to WGS 84 (5) + Inverse of S-JTSK (Ferro) to S-JTSK (1) + Krovak",
            8,
        );
    }

    #[test]
    fn proj_string_operations_count_the_steps_of_their_pipelines() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4156 -t EPSG:5228 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(4156, 5228),
            "S-JTSK (EPSG:4156) to S-JTSK/05 (EPSG:5228)",
            7,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:5513 -t EPSG:5515 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(5513, 5515),
            "S-JTSK / Krovak (EPSG:5513) to S-JTSK/05 / Modified Krovak (EPSG:5515)",
            3,
        );
    }

    #[test]
    fn projected_crs_units_count_as_a_step() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4269 -t EPSG:2264 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(4269, 2264),
            "SPCS83 North Carolina zone (US survey foot)",
            4,
        );
    }

    #[test]
    fn vertcon_and_its_vertical_unit_change_count_as_projinfo_writes_them() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:7406 -t EPSG:5498 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(7406, 5498),
            "NGVD29 height (ftUS) to NAVD88 height (3) + NAD27 to NAD83 (7)",
            6,
        );
    }

    #[test]
    fn vertical_offset_counts_as_projinfo_writes_it() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:9450 -t EPSG:9449 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(9450, 9449),
            "Belfast height to Malin Head height (1)",
            5,
        );
    }

    #[test]
    fn vertical_tin_in_a_projected_interpolation_crs_counts_as_projinfo_writes_it() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:3902 -t EPSG:3903 --spatial-test intersects --grid-check known_available -o PROJ
        let counts = step_counts(3902, 3903);
        assert_step_count(
            &counts,
            "N60 height to N2000 height (1) using YKJ to ETRS89-FIN [EUREF-FIN] / TM35FIN(E,N) (1) + Inverse of TM35FIN + TM35FIN",
            5,
        );
        assert_step_count(
            &counts,
            "N60 height to N2000 height (1) using Inverse of Finland Uniform Coordinate System + KKJ to ETRS89-FIN [EUREF-FIN] (2) + TM35FIN",
            17,
        );
    }

    #[test]
    fn vertical_velocity_grid_counts_as_projinfo_writes_it() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:9245 -t EPSG:20034 --spatial-test intersects --grid-check known_available -o PROJ writes push v_1 v_2, cart, deformation, inverse cart and pop v_1 v_2 for both
        let counts = step_counts(9245, 20034);
        assert_step_count(
            &counts,
            "CGVD2013a(2010) height to CGVD2013a(2002) height (1)",
            5,
        );
        assert_step_count(
            &counts,
            "Inverse of CGVD2013a(2002) height to CGVD2013a(2010) height (2)",
            5,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:9715 -t EPSG:20037 --spatial-test intersects --grid-check known_available -o PROJ
        let counts = step_counts(9715, 20037);
        assert_step_count(
            &counts,
            "Inverse of UTM zone 15N + Ballpark geographic offset from NAD83(CSRS) to NAD83(CSRS)v7 + Inverse of CGVD2013a(2002) height to CGVD2013a(2010) height (2) + Ballpark geographic offset from NAD83(CSRS)v7 to NAD83(CSRS)v4",
            8,
        );
        assert_step_count(
            &counts,
            "Inverse of UTM zone 15N + Ballpark geographic offset from NAD83(CSRS) to NAD83(CSRS)v7 + CGVD2013a(2010) height to CGVD2013a(2002) height (1) + Inverse of NAD83(CSRS)v4 to NAD83(CSRS)v7 (2)",
            13,
        );
    }

    #[test]
    fn geographic_tin_counts_as_projinfo_writes_it() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:10875 -t EPSG:4273 --spatial-test intersects --grid-check known_available -o PROJ writes +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=tinshift +file=no_kv_ETRS89NO_NGO48_TIN.json +step +proj=axisswap +order=2,1
        assert_step_count(
            &step_counts(10875, 4273),
            "ETRS89-NOR [EUREF89] to NGO 1948 (2)",
            3,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:10875 -t EPSG:4817 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(10875, 4817),
            "ETRS89-NOR [EUREF89] to NGO 1948 (2) + Inverse of NGO 1948 (Oslo) to NGO1948 (1)",
            6,
        );
    }

    #[test]
    fn vertical_transformations_outside_proj_based_operations_count_as_projinfo_writes_them() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:5702 -t EPSG:5703 --spatial-test intersects --grid-check known_available -o PROJ writes +proj=pipeline +step +proj=unitconvert +z_in=us-ft +z_out=m +step +proj=vgridshift +grids=us_noaa_vertcone.tif +multiplier=1
        assert_step_count(
            &step_counts(5702, 5703),
            "NGVD29 height (ftUS) to NAVD88 height (3)",
            2,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4979 -t EPSG:5773 --spatial-test intersects --grid-check known_available -o PROJ writes +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids=us_nga_egm96_15.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1
        assert_step_count(&step_counts(4979, 5773), "WGS 84 to EGM96 height (1)", 5);
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4440 -t EPSG:7839 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(4440, 7839),
            "Inverse of NZGD2000 to NZVD2009 height (2) + NZGD2000 to NZVD2016 height (2)",
            6,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:10364 -t EPSG:10349 --spatial-test intersects --grid-check known_available -o PROJ writes +proj=geogoffset +dh=-2
        assert_step_count(
            &step_counts(10364, 10349),
            "Cascais depth to ZH Portugal depth (1)",
            1,
        );
    }

    #[test]
    fn geoid_model_to_a_depth_counts_its_axis_swap_as_projinfo_writes_it() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4937 -t EPSG:10547 --spatial-test intersects --grid-check known_available -o PROJ writes +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids=dk_sdfi_dkmsl_2022.tif +multiplier=1 +step +proj=axisswap +order=1,2,-3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1
        assert_step_count(
            &step_counts(4937, 10547),
            "ETRS89 to DKMSL(2022) depth (1)",
            6,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:10547 -t EPSG:4937 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(10547, 4937),
            "Inverse of ETRS89 to DKMSL(2022) depth (1)",
            6,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:10553 -t EPSG:4937 --spatial-test intersects --grid-check known_available -o PROJ writes +proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=axisswap +order=1,2,-3 +step +proj=vgridshift +grids=dk_sdfi_dkmsl_2022.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1
        assert_step_count(
            &step_counts(10553, 4937),
            "Inverse of ETRS89 to DKMSL(2022) depth (1)",
            6,
        );
    }

    #[test]
    fn non_metre_projected_crs_beside_its_inverse_is_no_step() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:10516 -t EPSG:8162 --spatial-test intersects --grid-check known_available -o PROJ writes +proj=noop for the Cartesian grid offsets of zero between two US survey foot CRSs
        assert_step_count(
            &step_counts(10516, 8162),
            "NAD83(2011) / Adjusted Jackson (ftUS) to NAD83(HARN) / WISCRS Jackson (ftUS) (1)",
            1,
        );
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:24100 -t EPSG:24200 --spatial-test intersects --grid-check known_available -o PROJ writes +proj=affine +xoff=82357.457 +s11=0.304794369 +s12=1.5417425e-05 +yoff=28091.324 +s21=-1.5417425e-05 +s22=0.304794369
        assert_step_count(
            &step_counts(24100, 24200),
            "Jamaica 1875 / Jamaica (Old Grid) to JAD69 / Jamaica National Grid (1)",
            1,
        );
    }

    #[test]
    fn geoid_model_counts_the_axis_order_of_its_registered_source() {
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:4979 -t EPSG:9351 --spatial-test intersects --grid-check known_available -o PROJ writes +proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids=nc_dittt_RANC15.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg for EPSG:10319 from RGNC15 (lon-lat), and the same between two axisswap +order=2,1 for EPSG:9352 from RGNC91-93
        let counts = step_counts(4979, 9351);
        assert_step_count(&counts, "RGNC15 to NGNC08 height (1)", 3);
        assert_step_count(&counts, "RGNC91-93 to NGNC08 height (1)", 5);
    }

    #[test]
    fn affine_beside_its_inverse_is_no_step() {
        // projinfo "+proj=pipeline +step +proj=affine +xoff=82357.457 +s11=0.304794369 +s12=1.5417425e-05 +yoff=28091.324 +s21=-1.5417425e-05 +s22=0.304794369 +step +inv +proj=affine +xoff=82357.457 +s11=0.304794369 +s12=1.5417425e-05 +yoff=28091.324 +s21=-1.5417425e-05 +s22=0.304794369" -o PROJ --single-line writes +proj=noop
        let forward = create_coordinate_operation(OperationCode::Epsg(10087)).unwrap();
        let inverse = CandidateOperation::new(forward.clone())
            .inverse()
            .unwrap()
            .operation;
        let round_trip =
            CandidateOperation::new(CoordinateOperation::Concatenated(ConcatenatedOperation {
                name: format!("{} + {}", forward.name(), inverse.name()),
                identifiers: Vec::new(),
                remarks: String::new(),
                domains: Vec::new(),
                source_crs: Arc::new(forward.source_crs().clone()),
                target_crs: Arc::new(inverse.target_crs().clone()),
                steps: vec![forward, inverse],
                accuracies: Vec::new(),
            }));
        assert_eq!(proj_string_export(&round_trip).step_count, 1);
        // projinfo "+proj=pipeline +step +proj=affine +xoff=1 +s11=2 +s12=0 +yoff=3 +s21=0 +s22=2 +step +inv +proj=affine +xoff=1 +s11=2 +s12=0 +yoff=4 +s21=0 +s22=2" -o PROJ --single-line keeps both steps
        let affine = |yoff: f64, inverted: bool| ProjStringStep::Affine {
            offsets: [1.0, yoff],
            matrix: [[2.0, 0.0], [0.0, 2.0]],
            inverted,
        };
        assert_eq!(
            optimized(vec![affine(3.0, false), affine(4.0, true)]).len(),
            2
        );
    }

    #[test]
    fn translations_beside_each_other_sum_into_one_step() {
        // projinfo "+proj=pipeline +step +proj=helmert +x=1 +y=2 +z=3 +step +proj=helmert +x=-1 +y=-2 +z=-3" -o PROJ --single-line writes +proj=noop
        let steps = vec![
            ProjStringStep::Translation([1.0, 2.0, 3.0]),
            ProjStringStep::Translation([-1.0, -2.0, -3.0]),
        ];
        assert!(optimized(steps).is_empty());
        // projinfo "+proj=pipeline +step +proj=helmert +x=1 +y=2 +z=3 +step +proj=helmert +x=1 +y=0 +z=0" -o PROJ --single-line writes +proj=helmert +x=2 +y=2 +z=3
        let steps = vec![
            ProjStringStep::Translation([1.0, 2.0, 3.0]),
            ProjStringStep::Translation([1.0, 0.0, 0.0]),
        ];
        assert_eq!(
            optimized(steps),
            vec![ProjStringStep::Translation([2.0, 2.0, 3.0])]
        );
    }

    #[test]
    fn helmert_beside_its_inverse_is_no_step() {
        // projinfo "+proj=pipeline +step +proj=helmert +x=1 +y=2 +z=3 +rx=1 +ry=2 +rz=3 +s=1 +convention=position_vector +step +inv +proj=helmert +x=1 +y=2 +z=3 +rx=1 +ry=2 +rz=3 +s=1 +convention=position_vector" -o PROJ --single-line writes +proj=noop
        let parameters = [
            (8605, 1.0),
            (8606, 2.0),
            (8607, 3.0),
            (8608, 1e-6),
            (8609, 2e-6),
            (8610, 3e-6),
            (8611, 1e-6),
        ];
        let helmert = geocentric_transformation_from_epsg_method(1033, &parameters).unwrap();
        let steps = vec![
            ProjStringStep::Helmert {
                helmert: &helmert,
                inverted: false,
            },
            ProjStringStep::Helmert {
                helmert: &helmert,
                inverted: true,
            },
        ];
        assert!(optimized(steps).is_empty());
    }

    #[test]
    fn grid_shift_and_longlat_beside_their_inverses_are_no_step() {
        // projinfo "+proj=pipeline +step +proj=hgridshift +grids=ca_nrc_ntv2_0.tif +step +inv +proj=hgridshift +grids=ca_nrc_ntv2_0.tif" -o PROJ --single-line writes +proj=noop
        let steps = vec![
            ProjStringStep::GridShift {
                grid: "ca_nrc_ntv2_0.tif",
                step: GridStep::Horizontal,
                inverted: false,
            },
            ProjStringStep::GridShift {
                grid: "ca_nrc_ntv2_0.tif",
                step: GridStep::Horizontal,
                inverted: true,
            },
        ];
        assert!(optimized(steps).is_empty());
        // projinfo "+proj=pipeline +step +inv +proj=longlat +ellps=clrk80ign +pm=paris +step +proj=longlat +ellps=clrk80ign +pm=paris" -o PROJ --single-line writes +proj=noop
        let paris = proj_prime_meridian(2.337_229_17 * DEGREE);
        let ellipsoid = Ellipsoid::new(6_378_249.2, 1.0 / 293.466_021_293_626_5);
        let steps = vec![
            ProjStringStep::LongLat {
                ellipsoid,
                prime_meridian: paris,
                inverted: true,
            },
            ProjStringStep::LongLat {
                ellipsoid,
                prime_meridian: paris,
                inverted: false,
            },
        ];
        assert!(optimized(steps).is_empty());
    }

    #[test]
    fn cart_pair_between_wgs84_and_grs80_and_push_beside_pop_are_no_step() {
        // projinfo "+proj=pipeline +step +proj=cart +ellps=WGS84 +step +inv +proj=cart +ellps=GRS80 +step +proj=push +v_3 +step +proj=pop +v_3" -o PROJ --single-line writes +proj=noop
        let steps = vec![
            ProjStringStep::Cart {
                ellipsoid: Ellipsoid::WGS84,
                inverted: false,
            },
            ProjStringStep::Cart {
                ellipsoid: Ellipsoid::GRS80,
                inverted: true,
            },
            ProjStringStep::Push,
            ProjStringStep::Pop,
        ];
        assert!(optimized(steps).is_empty());
    }

    #[test]
    fn axis_swaps_move_and_cancel_around_unit_conversions() {
        // projinfo "+proj=pipeline +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad" -o PROJ --single-line writes +proj=axisswap +order=2,1
        let steps = vec![
            horizontal(1.0, DEGREE),
            axis_swap(SWAP_FIRST_TWO_AXES, false),
            horizontal(DEGREE, 1.0),
        ];
        assert_eq!(
            optimized(steps),
            vec![axis_swap(SWAP_FIRST_TWO_AXES, false)]
        );
        // projinfo "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=grad +step +proj=axisswap +order=2,1" -o PROJ --single-line writes +proj=unitconvert +xy_in=deg +xy_out=grad
        let steps = vec![
            axis_swap(SWAP_FIRST_TWO_AXES, false),
            horizontal(DEGREE, GRAD),
            axis_swap(SWAP_FIRST_TWO_AXES, false),
        ];
        assert_eq!(optimized(steps), vec![horizontal(DEGREE, GRAD)]);
    }

    #[test]
    fn unit_conversions_between_2d_and_3d_merge_as_projinfo_writes_them() {
        // projinfo "+proj=pipeline +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m" -o PROJ --single-line writes +proj=noop
        let steps = vec![
            horizontal(1.0, DEGREE),
            horizontal_and_height([DEGREE, 1.0], [1.0, 1.0]),
        ];
        assert!(optimized(steps).is_empty());
        // projinfo "+proj=pipeline +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=m +step +proj=unitconvert +xy_in=deg +xy_out=grad" -o PROJ --single-line writes +proj=unitconvert +xy_in=rad +z_in=m +xy_out=grad +z_out=m
        let steps = vec![
            horizontal_and_height([1.0, DEGREE], [1.0, 1.0]),
            horizontal(DEGREE, GRAD),
        ];
        assert_eq!(
            optimized(steps),
            vec![horizontal_and_height([1.0, GRAD], [1.0, 1.0])]
        );
        // projinfo "+proj=pipeline +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=ft +step +proj=unitconvert +xy_in=rad +xy_out=grad" -o PROJ --single-line writes +proj=unitconvert +xy_in=rad +z_in=m +xy_out=grad +z_out=ft
        let steps = vec![
            horizontal(1.0, DEGREE),
            horizontal_and_height([DEGREE, 1.0], [1.0, FOOT]),
            horizontal(1.0, GRAD),
        ];
        assert_eq!(
            optimized(steps),
            vec![horizontal_and_height([1.0, GRAD], [1.0, FOOT])]
        );
    }

    fn operation_proj_string(code: u32) -> String {
        proj_string_text(&create_coordinate_operation(OperationCode::Epsg(code)).unwrap()).unwrap()
    }

    fn proj_strings_in(
        source: u32,
        target: u32,
        context: &OperationContext,
    ) -> Vec<(String, String)> {
        create_operations(
            &create_coordinate_reference_system(source).unwrap(),
            &create_coordinate_reference_system(target).unwrap(),
            context,
        )
        .unwrap()
        .iter()
        .map(|operation| {
            let text = proj_string_text(operation.operation())
                .unwrap_or_else(|error| format!("error {error}"));
            (operation.name().to_string(), text)
        })
        .collect()
    }

    fn proj_strings(source: u32, target: u32) -> Vec<(String, String)> {
        proj_strings_in(
            source,
            target,
            &OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable),
        )
    }

    fn assert_proj_string(strings: &[(String, String)], name: &str, expected: &str) {
        let found = strings.iter().find(|(operation, _)| operation == name);
        assert_eq!(
            found.map(|(_, text)| text.as_str()),
            Some(expected),
            "{name} in {strings:?}"
        );
    }

    #[test]
    fn horizontal_grid_steps_are_written_as_projinfo_writes_them() {
        // projinfo -k operation EPSG:<code> -o PROJ -q --single-line
        let cases = [
            (
                8546,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=gridshift +grids=us_noaa_nadcon5_sg1952_nad83_1986_stgeorge.tif +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
            (
                8551,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=gridshift +no_z_transform +grids=us_noaa_nadcon5_nad83_1992_nad83_2007_alaska.tif +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
            (
                1068,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=hgridshift +grids=us_noaa_guhpgn.tif +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
            (
                1312,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=hgridshift +grids=ca_nrc_ntv1_can.tif +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
            (
                1295,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=hgridshift +grids=RGNC1991_NEA74Noumea.gsb +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
        ];
        for (code, expected) in cases {
            assert_eq!(operation_proj_string(code), expected, "EPSG:{code}");
        }
        // projinfo -s EPSG:4269 -t EPSG:4267 -o PROJ --single-line --spatial-test intersects
        let strings = proj_strings(4269, 4267);
        assert_proj_string(
            &strings,
            "Inverse of NAD27 to NAD83 (3)",
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=hgridshift +grids=ca_nrc_ntv1_can.tif +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
        );
        assert_proj_string(
            &strings,
            "Inverse of NAD27 to NAD83 (1)",
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=hgridshift +grids=us_noaa_conus.tif +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
        );
        assert_proj_string(
            &strings,
            "Inverse of NAD27 to NAD83 (7)",
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=gridshift +grids=us_noaa_nadcon5_nad27_nad83_1986_conus.tif +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
        );
    }

    #[test]
    fn vertical_grid_steps_are_written_as_projinfo_writes_them() {
        // projinfo -k operation EPSG:<code> -o PROJ -q --single-line
        let cases = [
            (
                7969,
                "+proj=vgridshift +grids=us_noaa_vertconw.tif +multiplier=1",
            ),
            (
                9124,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids=ca_nrc_CGG2013i08.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
            (
                9312,
                "+proj=vgridshift +grids=nz_linz_auckht1946-nzvd2016.tif +multiplier=1",
            ),
            (
                12218,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids=nl_nsgi_nllat2018.tif +multiplier=1 +step +proj=axisswap +order=1,2,-3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
        ];
        for (code, expected) in cases {
            assert_eq!(operation_proj_string(code), expected, "EPSG:{code}");
        }
    }

    #[test]
    fn offsets_and_affine_steps_are_written_as_projinfo_writes_them() {
        // projinfo -k operation EPSG:<code> -o PROJ -q --single-line
        let cases = [
            (
                4651,
                "+proj=vertoffset +lat_0=54.5833333333333 +lon_0=-2.25 +dh=0.07 +slope_lat=0.044 +slope_lon=0",
            ),
            (4441, "+proj=geogoffset +dh=0.06"),
            (
                15596,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=geogoffset +dlat=7.94 +dlon=-13.97 +dh=26.9 +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=m +step +proj=axisswap +order=2,1",
            ),
            (
                1447,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=geogoffset +dlat=-18 +dlon=4.4 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
            (
                1035,
                "+proj=affine +xoff=2610200.48 +s11=0.0190520248964033 +s12=-0.999818493701405 +yoff=4905282.73 +s21=0.999818493701405 +s22=0.0190520248964033",
            ),
            (
                10087,
                "+proj=affine +xoff=82357.457 +s11=0.304794369 +s12=1.5417425e-05 +yoff=28091.324 +s21=-1.5417425e-05 +s22=0.304794369",
            ),
            (1072, "+proj=affine +xoff=50000 +yoff=-500000"),
        ];
        for (code, expected) in cases {
            assert_eq!(operation_proj_string(code), expected, "EPSG:{code}");
        }
    }

    #[test]
    fn deformation_steps_are_written_as_projinfo_writes_them() {
        // projinfo -k operation EPSG:<code> -o PROJ -q --single-line
        let cases = [
            (
                9084,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +inv +proj=defmodel +model=nz_linz_nzgd2000-20000101.json +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=m +step +proj=axisswap +order=2,1",
            ),
            (
                10540,
                "+proj=pipeline +step +proj=push +v_1 +v_2 +step +proj=cart +ellps=GRS80 +step +proj=deformation +dt=5 +grids=ca_nrc_NAD83v70VG.tif +ellps=GRS80 +step +inv +proj=cart +ellps=GRS80 +step +proj=pop +v_1 +v_2",
            ),
            (
                10521,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +proj=cart +ellps=GRS80 +step +proj=deformation +dt=5 +grids=ca_nrc_NAD83v6VG.tif +ellps=GRS80 +step +inv +proj=cart +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=m +step +proj=axisswap +order=2,1",
            ),
            (
                10811,
                "+proj=pipeline +step +proj=xyzgridshift +grids=no_kv_NKGETRF14_EPSG7922_2000.tif +step +proj=deformation +dt=-5 +grids=eur_nkg_nkgrf17vel.tif +ellps=GRS80",
            ),
            (
                10809,
                "+proj=pipeline +step +inv +proj=deformation +t_epoch=2000 +grids=eur_nkg_nkgrf17vel.tif +ellps=GRS80",
            ),
            (
                9327,
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=push +v_3 +step +proj=cart +ellps=clrk80ign +step +proj=xyzgridshift +grids=fr_ign_gr3df97a.tif +grid_ref=output_crs +ellps=GRS80 +step +inv +proj=cart +ellps=GRS80 +step +proj=pop +v_3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
        ];
        for (code, expected) in cases {
            assert_eq!(operation_proj_string(code), expected, "EPSG:{code}");
        }
        // projinfo -s EPSG:8244 -t EPSG:8235 -o PROJ --single-line --spatial-test intersects
        assert_proj_string(
            &proj_strings(8244, 8235),
            "Inverse of NAD83(CSRS)v2 to NAD83(CSRS)v4 (4)",
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +proj=cart +ellps=GRS80 +step +inv +proj=deformation +dt=5 +grids=ca_nrc_NAD83v70VG.tif +ellps=GRS80 +step +inv +proj=cart +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=m +step +proj=axisswap +order=2,1",
        );
        // projinfo -s EPSG:8254@2010 -t EPSG:8254@2020 -o PROJ --single-line --spatial-test intersects
        let context = OperationContext {
            coordinate_epochs: Some(CoordinateEpochs {
                source: 2010.0,
                target: 2020.0,
            }),
            ..OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable)
        };
        assert_proj_string(
            &proj_strings_in(8254, 8254, &context),
            "Canada velocity grid v7 from epoch 2010 to epoch 2020",
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +proj=cart +ellps=GRS80 +step +proj=set +v_4=2010 +omit_fwd +step +proj=deformation +dt=10 +grids=ca_nrc_NAD83v70VG.tif +ellps=GRS80 +step +proj=set +v_4=2020 +omit_inv +step +inv +proj=cart +ellps=GRS80 +step +proj=unitconvert +xy_in=rad +z_in=m +xy_out=deg +z_out=m +step +proj=axisswap +order=2,1",
        );
    }

    #[test]
    fn projections_are_written_as_projinfo_writes_them() {
        // projinfo -s EPSG:<source> -t EPSG:<target> -o PROJ --single-line --spatial-test intersects
        let cases = [
            (
                4326,
                32631,
                "UTM zone 31N",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=utm +zone=31 +ellps=WGS84",
            ),
            (
                4326,
                32731,
                "UTM zone 31S",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=utm +zone=31 +south +ellps=WGS84",
            ),
            (
                32631,
                4326,
                "Inverse of UTM zone 31N",
                "+proj=pipeline +step +inv +proj=utm +zone=31 +ellps=WGS84 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
            ),
            (
                4277,
                27700,
                "British National Grid",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +lat_0=49 +lon_0=-2 +k=0.9996012717 +x_0=400000 +y_0=-100000 +ellps=airy",
            ),
            (
                4807,
                27572,
                "Lambert zone II",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=grad +xy_out=rad +step +inv +proj=longlat +ellps=clrk80ign +pm=paris +step +proj=lcc +lat_1=46.8 +lat_0=46.8 +lon_0=0 +k_0=0.99987742 +x_0=600000 +y_0=2200000 +ellps=clrk80ign +pm=paris",
            ),
            (
                4156,
                5514,
                "Krovak East North (Greenwich)",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=krovak +lat_0=49.5 +lon_0=24.8333333333333 +alpha=30.2881397527778 +k=0.9999 +x_0=0 +y_0=0 +ellps=bessel",
            ),
            (
                4156,
                5513,
                "Krovak (Greenwich)",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=krovak +axis=swu +lat_0=49.5 +lon_0=24.8333333333333 +alpha=30.2881397527778 +k=0.9999 +x_0=0 +y_0=0 +ellps=bessel",
            ),
            (
                4326,
                3857,
                "Popular Visualisation Pseudo-Mercator",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=webmerc +lat_0=0 +lon_0=0 +x_0=0 +y_0=0 +ellps=WGS84",
            ),
            (
                4258,
                3035,
                "Europe Equal Area 2001",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=laea +lat_0=52 +lon_0=10 +x_0=4321000 +y_0=3210000 +ellps=GRS80 +step +proj=axisswap +order=2,1",
            ),
            (
                4326,
                3413,
                "US NSIDC Sea Ice polar stereographic north",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=stere +lat_0=90 +lat_ts=70 +lon_0=-45 +x_0=0 +y_0=0 +ellps=WGS84",
            ),
            (
                4150,
                21781,
                "Ballpark geographic offset from CH1903+ to CH1903 + Swiss Oblique Mercator 1903M",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=somerc +lat_0=46.9524055555556 +lon_0=7.43958333333333 +k_0=1 +x_0=600000 +y_0=200000 +ellps=bessel",
            ),
            (
                4269,
                2264,
                "SPCS83 North Carolina zone (US survey foot)",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=lcc +lat_0=33.75 +lon_0=-79 +lat_1=36.1666666666667 +lat_2=34.3333333333333 +x_0=609601.219202438 +y_0=0 +ellps=GRS80 +step +proj=unitconvert +xy_in=m +xy_out=us-ft",
            ),
            (
                4326,
                3395,
                "World Mercator",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=merc +lon_0=0 +k=1 +x_0=0 +y_0=0 +ellps=WGS84",
            ),
            (
                4148,
                2046,
                "South African Survey Grid zone 15",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=tmerc +axis=wsu +lat_0=0 +lon_0=15 +k=1 +x_0=0 +y_0=0 +ellps=WGS84",
            ),
            (
                4326,
                32661,
                "Universal Polar Stereographic North",
                "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=stere +lat_0=90 +lon_0=0 +k=0.994 +x_0=2000000 +y_0=2000000 +ellps=WGS84 +step +proj=axisswap +order=2,1",
            ),
        ];
        for (source, target, name, expected) in cases {
            assert_proj_string(&proj_strings(source, target), name, expected);
        }
    }

    #[test]
    fn ellipsoid_defined_by_its_semi_minor_axis_is_written_with_b() {
        // projinfo -s EPSG:4302 -t EPSG:2314 -o PROJ --single-line --spatial-test intersects
        assert_proj_string(
            &proj_strings(4302, 2314),
            "Trinidad Grid (Clarke's foot)",
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +proj=cass +lat_0=10.4416666666667 +lon_0=-61.3333333333333 +x_0=86501.46392052 +y_0=65379.0134283 +a=6378293.64520876 +b=6356617.98767984 +step +proj=unitconvert +xy_in=m +xy_out=0.3047972654",
        );
        // projinfo -s EPSG:4302 -t EPSG:4326 -o PROJ --single-line --spatial-test intersects
        assert_proj_string(
            &proj_strings(4302, 4326),
            "Trinidad 1903 to WGS 84 (1)",
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=longlat +a=6378293.64520876 +b=6356617.98767984 +step +proj=push +v_3 +step +proj=cart +a=6378293.64520876 +b=6356617.98767984 +step +proj=helmert +x=-61.702 +y=284.488 +z=472.052 +step +inv +proj=cart +ellps=WGS84 +step +proj=pop +v_3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1",
        );
    }

    #[test]
    fn parsed_inverse_of_a_helmert_writes_the_inverse_helmert_of_the_registered_operation() {
        let parsed = CoordinateOperation::from_projjson(include_str!(
            "../../../tests/data/identify/ig05_12_to_wgs84_transformation.json"
        ))
        .unwrap();
        // PROJ_NETWORK=OFF projinfo -s EPSG:6989 -t EPSG:4326 -o PROJ -q --single-line, where projinfo -o PROJ -q --single-line "$(cat ig05_12_to_wgs84_transformation.json)" writes the helmert step without +inv
        let expected = "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +proj=push +v_3 +step +proj=cart +ellps=GRS80 +step +inv +proj=helmert +x=-23.772 +y=-17.49 +z=-17.859 +rx=-0.3132 +ry=-1.85274 +rz=1.67299 +s=5.4262 +convention=coordinate_frame +step +inv +proj=cart +ellps=WGS84 +step +proj=pop +v_3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1";
        assert_eq!(proj_string_text(&parsed).unwrap(), expected);
        let registered = create_operations(
            &create_coordinate_reference_system(6989).unwrap(),
            &create_coordinate_reference_system(4326).unwrap(),
            &OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable),
        )
        .unwrap()
        .into_iter()
        .find(|operation| operation.name() == "Inverse of WGS 84 to IG05/12 Intermediate CRS")
        .unwrap();
        assert_eq!(proj_string_text(registered.operation()).unwrap(), expected);
    }

    #[test]
    fn parsed_geoid_model_keys_on_its_file_name_and_writes_proj_grid_name() {
        // EPSG:4459 as projinfo -k operation EPSG:4459 -o PROJJSON writes it, with EPSG's file name nzgeoid09.sid in place of nz_linz_nzgeoid2009.tif
        let parsed = CoordinateOperation::from_projjson(include_str!(
            "../../../tests/data/vertical_operations/nzgd2000_to_nzvd2009_nzgeoid09_sid.json"
        ))
        .unwrap();
        let key = super::super::pipeline_key(&parsed).unwrap();
        assert!(
            key.contains("+inv +proj=vgridshift +grids=nzgeoid09.sid +multiplier=1;"),
            "{key}"
        );
        // projinfo -o PROJ -q --single-line @nzgd2000_to_nzvd2009_nzgeoid09_sid.json
        assert_eq!(
            proj_string_text(&parsed).unwrap(),
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids=nz_linz_nzgeoid2009.tif +multiplier=1 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
        );
    }
}
