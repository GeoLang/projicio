// adapted from PROJ src/iso19111/io.cpp (PROJStringFormatter::toString), src/iso19111/operation/singleoperation.cpp (setupPROJGeodeticSourceCRS, setupPROJGeodeticTargetCRS, Transformation::_exportToPROJString), src/iso19111/operation/conversion.cpp (Conversion::_exportToPROJString), src/iso19111/crs.cpp (GeodeticCRS::addAngularUnitConvertAndAxisSwap, GeographicCRS::_exportToPROJString, ProjectedCRS::addUnitConvertAndAxisSwap) and src/iso19111/operation/coordinateoperationfactory.cpp (FilterResults::sort) (MIT), see LICENSES/PROJ-MIT.txt

use std::borrow::Cow;
use std::f64::consts::PI;

use super::deformation::{GeocentricShift, GeocentricShifts};
use super::vertical::VerticalStep;
use super::{
    CandidateOperation, CoordinateOperation, ExecutableStep, GeodeticEnd, GeographicAxes,
    GridPosition, INVERSE_OF, METHOD_GEOGRAPHIC_2D_OFFSETS,
    METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS, METHOD_GEOGRAPHIC_3D_OFFSETS,
    METHOD_LONGITUDE_ROTATION, METHOD_NADCON, METHOD_NADCON5_2D, METHOD_NTV1, METHOD_NTV2,
    NotExecutable, NotExecutableKind, PlanarAxes, compile_step, degree_geographic_axis_swap,
    file_names, flattened_steps, general_shift_direction, geographic_axes, grid_files, method_code,
    planar_axes, proj_based_with_run_order_steps, proj_cart_pair_cancels, proj_step_back,
    si_parameters, transformation_method_code,
};
use crate::datum_transformation::Helmert;
use crate::horizontal_shift_grid::{VerticalGridMethod, vertical_method_and_grid_file};
use crate::iso19111::coordinate_operation::PARAMETER_TIN_OFFSET_FILE;
use crate::iso19111::coordinate_system::AxisDirection;
use crate::iso19111::method_and_parameter_codes::{
    METHOD_CARTESIAN_GRID_OFFSETS_BY_TIN_INTERPOLATION_JSON,
    METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG,
    METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON,
    METHOD_GEOGRAPHIC3D_OFFSET_BY_VELOCITY_GRID_NTV2_VEL, METHOD_NEW_ZEALAND_DEFORMATION_MODEL,
    METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG,
    METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON,
    METHOD_VERTICAL_OFFSET_USING_NEU_VELOCITY_GRID_NTV2_VEL, PARAMETER_LONGITUDE_OFFSET,
};
use crate::iso19111::operation::OperationParameterValue;
use crate::iso19111::proj_pipeline::{PipelineStep, parse_pipeline};
use crate::iso19111::{
    Crs, ProjBasedOperation, VerticalHorizontalCrs, proj_ellipsoid_parameters,
    proj_linear_unit_metres, proj_linear_unit_name, proj_named_ellipsoid,
    proj_prime_meridian_parameter, proj_string_number, proj_well_known_prime_meridian,
};
use crate::{Ellipsoid, Error};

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
    Tin,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ProjStringStep<'a> {
    SwapFirstTwoAxes,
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
        parameter_values: &'a [OperationParameterValue],
        ellipsoid: Ellipsoid,
        inverted: bool,
    },
    Affine {
        offsets: [f64; 2],
        matrix: [[f64; 2]; 2],
        inverted: bool,
    },
    NeverCancelled,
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
    if axes.latitude_first {
        steps.push(ProjStringStep::SwapFirstTwoAxes);
    }
    steps.push(unit_convert(axes, true));
    steps
}

fn from_radians(axes: &GeographicAxes) -> Vec<ProjStringStep<'static>> {
    let mut steps = vec![unit_convert(axes, false)];
    if axes.latitude_first {
        steps.push(ProjStringStep::SwapFirstTwoAxes);
    }
    steps
}

fn proj_prime_meridian(radians: f64) -> f64 {
    // PrimeMeridian::_exportToPROJString writes a well-known meridian by its name
    proj_well_known_prime_meridian(radians).unwrap_or(radians)
}

fn prime_meridian_step(axes: &GeographicAxes, inverted: bool) -> Option<ProjStringStep<'static>> {
    // io.cpp PROJStringFormatter::toString removes a longlat step whose only parameter is the ellipsoid
    (axes.prime_meridian != 0.0).then(|| ProjStringStep::LongLat {
        ellipsoid: axes.ellipsoid,
        prime_meridian: proj_prime_meridian(axes.prime_meridian),
        inverted,
    })
}

fn geographic_source(axes: &GeographicAxes) -> Vec<ProjStringStep<'static>> {
    let mut steps = to_radians(axes);
    steps.extend(prime_meridian_step(axes, true));
    steps
}

fn geographic_target(axes: &GeographicAxes) -> Vec<ProjStringStep<'static>> {
    let mut steps: Vec<ProjStringStep<'static>> =
        prime_meridian_step(axes, false).into_iter().collect();
    steps.extend(from_radians(axes));
    steps
}

fn geocentric_unit(metres_per_unit: f64) -> Vec<ProjStringStep<'static>> {
    // addGeocentricUnitConversionIntoPROJString writes a unitconvert step only for a unit other than the metre
    if metres_per_unit == 1.0 {
        Vec::new()
    } else {
        vec![ProjStringStep::NeverCancelled]
    }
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
        GeodeticEnd::Geocentric { metres_per_unit } => geocentric_unit(*metres_per_unit),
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
        GeodeticEnd::Geocentric { metres_per_unit } => geocentric_unit(*metres_per_unit),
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
    let reordered = planar.indices != [0, 1] || planar.signs != [1.0, 1.0];
    if reordered && !projection_writes_axis {
        let swaps_first_two = planar.indices == [1, 0] && planar.signs == [1.0, 1.0];
        steps.push(if swaps_first_two {
            ProjStringStep::SwapFirstTwoAxes
        } else {
            ProjStringStep::NeverCancelled
        });
    }
    steps
}

fn inverse_planar_steps(
    planar: &PlanarAxes,
    projection_writes_axis: bool,
) -> Vec<ProjStringStep<'static>> {
    // proj's stopInversion reverses the order of the steps it inverts, and toString writes an inverted unitconvert with its units swapped
    planar_steps(planar, projection_writes_axis)
        .into_iter()
        .rev()
        .map(|step| match step {
            ProjStringStep::UnitConvert {
                horizontal_input_output,
                height_input_output,
            } => ProjStringStep::UnitConvert {
                horizontal_input_output: horizontal_input_output
                    .map(|[input, output]| [output, input]),
                height_input_output: height_input_output.map(|[input, output]| [output, input]),
            },
            step => step,
        })
        .collect()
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

fn grid_shift(operation: &CoordinateOperation) -> Option<ProjStringStep<'_>> {
    // singleoperation.cpp writes one hgridshift or gridshift step named by its grid, installed or not
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let (step, inverted) = match general_shift_direction(&transformation.method) {
        Some(inverted) => (GridStep::General, inverted),
        None => {
            let method = transformation_method_code(transformation).ok()?;
            let grid_method = matches!(
                method.code,
                METHOD_NTV1 | METHOD_NTV2 | METHOD_NADCON | METHOD_NADCON5_2D
            );
            if !grid_method {
                return None;
            }
            (GridStep::Horizontal, method.inverse)
        }
    };
    Some(ProjStringStep::GridShift {
        grid: file_names(&transformation.parameter_values)
            .first()
            .copied()?,
        step,
        inverted,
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
    let parameters = si_parameters(&transformation.parameter_values);
    let method = transformation_method_code(transformation).ok()?;
    match method.code {
        METHOD_GEOGRAPHIC_2D_OFFSETS
        | METHOD_GEOGRAPHIC_3D_OFFSETS
        | METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS => {
            // singleoperation.cpp writes no geogoffset step for zero offsets
            let zero = parameters.iter().all(|(_, value)| *value == 0.0);
            Some(if zero {
                Vec::new()
            } else {
                vec![ProjStringStep::NeverCancelled]
            })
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

fn geocentric_shift_steps<'a>(
    operation: &CoordinateOperation,
    shifts: &'a GeocentricShifts,
) -> Option<Vec<ProjStringStep<'a>>> {
    // PointMotionOperation::_exportToPROJString writes a set step on each side of its deformation step
    let velocity_step_count = if matches!(operation, CoordinateOperation::PointMotion(_)) {
        3
    } else {
        1
    };
    let mut steps: Vec<ProjStringStep<'a>> =
        geodetic_source(&shifts.source, shifts.keep_input_height);
    let ordered: Vec<&GeocentricShift> = if shifts.inverse {
        shifts.shifts.iter().rev().collect()
    } else {
        shifts.shifts.iter().collect()
    };
    for shift in ordered {
        match shift {
            GeocentricShift::Helmert(helmert) => {
                steps.extend(helmert_steps(helmert, shifts.inverse));
            }
            // FilterResults::sort gives a pipeline with an xyzgridshift step no step count
            GeocentricShift::TranslationGrid(_) => return None,
            GeocentricShift::Velocity(_) | GeocentricShift::InverseVelocity(_) => steps.extend(
                std::iter::repeat_n(ProjStringStep::NeverCancelled, velocity_step_count),
            ),
        }
    }
    steps.extend(geodetic_target(&shifts.target, shifts.keep_input_height));
    Some(steps)
}

fn deformation_steps_without_grids(
    operation: &CoordinateOperation,
) -> Option<Vec<ProjStringStep<'static>>> {
    // singleoperation.cpp writes the velocity grid, point motion and deformation model pipelines whether or not their grids are installed
    let two_dimensional = |crs: &Crs| matches!(crs, Crs::Geographic(geographic) if geographic.coordinate_system.axes.len() == 2);
    let (source, target, deformation_step_count, keep_input_height) = match operation {
        CoordinateOperation::PointMotion(point_motion) => {
            (&*point_motion.crs, &*point_motion.crs, 3, false)
        }
        CoordinateOperation::Transformation(transformation) => {
            let (source, target) = (&*transformation.source_crs, &*transformation.target_crs);
            match transformation_method_code(transformation).ok()?.code {
                METHOD_NEW_ZEALAND_DEFORMATION_MODEL => {
                    let mut steps = to_radians(&geographic_axes(source).ok()?);
                    steps.push(ProjStringStep::NeverCancelled);
                    steps.extend(from_radians(&geographic_axes(target).ok()?));
                    return Some(steps);
                }
                METHOD_GEOGRAPHIC3D_OFFSET_BY_VELOCITY_GRID_NTV2_VEL => (
                    source,
                    target,
                    1,
                    two_dimensional(source) || two_dimensional(target),
                ),
                METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG => {
                    (source, target, 1, false)
                }
                METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG => {
                    (source, target, 2, false)
                }
                // 1142 writes an xyzgridshift step, and FilterResults::sort gives such a pipeline no step count
                _ => return None,
            }
        }
        _ => return None,
    };
    let mut steps = geodetic_source(&GeodeticEnd::new(source).ok()?, keep_input_height);
    steps.extend(std::iter::repeat_n(
        ProjStringStep::NeverCancelled,
        deformation_step_count,
    ));
    steps.extend(geodetic_target(
        &GeodeticEnd::new(target).ok()?,
        keep_input_height,
    ));
    Some(steps)
}

fn projection_steps<'a>(
    operation: &'a CoordinateOperation,
    geographic: &GeographicAxes,
    planar: &PlanarAxes,
    inverse: bool,
) -> Option<Vec<ProjStringStep<'a>>> {
    let CoordinateOperation::Conversion { conversion, .. } = operation else {
        return None;
    };
    let method = method_code(&conversion.method).ok()?;
    let projection = ProjStringStep::Projection {
        method_code: method.code,
        parameter_values: &conversion.parameter_values,
        ellipsoid: geographic.ellipsoid,
        inverted: inverse,
    };
    let projection_writes_axis = PROJECTIONS_WITH_AXIS_PARAMETER.contains(&method.code);
    let mut steps = Vec::new();
    if inverse {
        steps.extend(inverse_planar_steps(planar, projection_writes_axis));
        steps.push(projection);
        steps.extend(prime_meridian_step(geographic, false));
        steps.extend(from_radians(geographic));
    } else {
        steps.extend(to_radians(geographic));
        steps.extend(prime_meridian_step(geographic, true));
        steps.push(projection);
        steps.extend(planar_steps(planar, projection_writes_axis));
    }
    Some(steps)
}

fn proj_string_steps<'a>(
    operation: &'a CoordinateOperation,
    compiled: &'a [ExecutableStep],
) -> Option<Vec<ProjStringStep<'a>>> {
    let mut steps = Vec::new();
    for step in compiled {
        match step {
            ExecutableStep::AxisOrder { source, target } => {
                steps.extend(to_radians(source));
                steps.extend(from_radians(target));
            }
            ExecutableStep::Projection {
                geographic,
                planar,
                inverse,
                ..
            } => {
                steps.extend(projection_steps(operation, geographic, planar, *inverse)?);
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
                steps.extend(geodetic_source(source, *keep_input_height));
                steps.extend(helmert_steps(helmert, *inverse));
                steps.extend(geodetic_target(target, *keep_input_height));
            }
            ExecutableStep::GeocentricShifts(shifts) => {
                steps.extend(geocentric_shift_steps(operation, shifts)?);
            }
            ExecutableStep::DeformationModel(model) => {
                steps.extend(to_radians(&model.source));
                steps.push(ProjStringStep::NeverCancelled);
                steps.extend(from_radians(&model.target));
            }
            ExecutableStep::SetEpoch(_) => {}
            // singleoperation.cpp exportToPROJStringGeneric writes the affine step without unit conversions or axis swaps
            ExecutableStep::Affine {
                offsets,
                matrix,
                inverse,
                ..
            } => steps.push(ProjStringStep::Affine {
                offsets: *offsets,
                matrix: *matrix,
                inverted: *inverse,
            }),
            ExecutableStep::CartesianGridOffsets {
                source,
                target,
                offsets,
            } => {
                steps.extend(inverse_planar_steps(source, false));
                // singleoperation.cpp writes the affine step only for a nonzero offset
                if *offsets != [0.0, 0.0] {
                    steps.push(ProjStringStep::NeverCancelled);
                }
                steps.extend(planar_steps(target, false));
            }
            ExecutableStep::Vertical(vertical) => steps.extend(vertical_step_steps(vertical)?),
            ExecutableStep::ProjBased { .. }
            | ExecutableStep::ProjPipeline(_)
            | ExecutableStep::TinShift { .. } => return None,
        }
    }
    Some(steps)
}

fn exact_inverse(previous: &ProjStringStep, current: &ProjStringStep) -> bool {
    use ProjStringStep::{Cart, GridShift, LongLat, Pop, Push, SwapFirstTwoAxes, UnitConvert};
    match (previous, current) {
        (Push, Pop) | (Pop, Push) | (SwapFirstTwoAxes, SwapFirstTwoAxes) => true,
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
                parameter_values: previous_values,
                ellipsoid: previous_ellipsoid,
                inverted: previous_inverted,
            },
            ProjStringStep::Projection {
                method_code: current_method,
                parameter_values: current_values,
                ellipsoid: current_ellipsoid,
                inverted: current_inverted,
            },
        ) => {
            previous_inverted != current_inverted
                && previous_method == current_method
                && previous_values == current_values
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
                && previous_offsets == current_offsets
                && previous_matrix == current_matrix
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

fn optimized(mut steps: Vec<ProjStringStep>) -> Vec<ProjStringStep> {
    // io.cpp PROJStringFormatter::toString scans adjacent pairs from the left, stepping back one after each removal
    use ProjStringStep::{SwapFirstTwoAxes, Translation, UnitConvert};
    let mut current = 1;
    while current < steps.len() {
        let previous = current - 1;
        let next = steps.get(current + 1).copied();
        match (steps[previous], steps[current], next) {
            (first, second, _) if exact_inverse(&first, &second) => {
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
                (first_horizontal, first_height),
                (second_horizontal, second_height),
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
            (UnitConvert { .. }, SwapFirstTwoAxes, Some(UnitConvert { .. })) => {
                steps.swap(previous, current);
                current += 1;
            }
            (SwapFirstTwoAxes, UnitConvert { .. }, Some(SwapFirstTwoAxes)) => {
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

fn tin_shift_steps(operation: &CoordinateOperation) -> Option<Vec<ProjStringStep<'_>>> {
    // singleoperation.cpp writes tinshift whether or not its file is installed, between the unit conversions and axis swaps of method 1138's projected CRSs, between the axis swaps of method 1145's geographic CRSs and alone for method 1137's vertical CRSs
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let method = transformation_method_code(transformation).ok()?;
    let grid = grid_files(&transformation.parameter_values)
        .into_iter()
        .find(|(code, _)| *code == PARAMETER_TIN_OFFSET_FILE)?
        .1;
    let tin_shift = ProjStringStep::GridShift {
        grid,
        step: GridStep::Tin,
        inverted: method.inverse,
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
            planar_axes(&source.coordinate_system.axes),
            planar_axes(&target.coordinate_system.axes),
        ),
        (METHOD_GEOGRAPHIC2D_OFFSETS_BY_TIN_INTERPOLATION_JSON, source, target) => (
            degree_geographic_axis_swap(source)?,
            degree_geographic_axis_swap(target)?,
        ),
        (METHOD_VERTICAL_OFFSET_BY_TIN_INTERPOLATION_JSON, Crs::Vertical(_), Crs::Vertical(_)) => {
            return Some(vec![tin_shift]);
        }
        _ => return None,
    };
    let mut steps = inverse_planar_steps(&source, false);
    steps.push(tin_shift);
    steps.extend(planar_steps(&target, false));
    Some(steps)
}

fn vertical_velocity_steps(
    operation: &CoordinateOperation,
) -> Option<Vec<ProjStringStep<'static>>> {
    // singleoperation.cpp writes push v_1 v_2, cart, deformation, inverse cart and pop v_1 v_2 for this method, installed or not
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let method = transformation_method_code(transformation).ok()?;
    // io.cpp PROJStringFormatter::toString removes a push or pop step only when it has one parameter
    (method.code == METHOD_VERTICAL_OFFSET_USING_NEU_VELOCITY_GRID_NTV2_VEL)
        .then(|| vec![ProjStringStep::NeverCancelled; 5])
}

struct VerticalGridSteps<'a> {
    steps: Vec<ProjStringStep<'a>>,
    geoid_model_geographic_crs: Option<&'a Crs>,
}

fn vertical_grid_steps(operation: &CoordinateOperation) -> Option<VerticalGridSteps<'_>> {
    // singleoperation.cpp writes a geoid model, VERTCON or another vertical grid method under pushOmitHorizontalConversionInVertTransformation as one vgridshift, installed or not
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let method = transformation_method_code(transformation).ok()?;
    let method_name = transformation.method.name.as_str();
    let forward_method_name = method_name.strip_prefix(INVERSE_OF).unwrap_or(method_name);
    let (grid_method, grid) = vertical_method_and_grid_file(
        method.code,
        forward_method_name,
        &grid_files(&transformation.parameter_values),
    )
    .ok()?;
    if !matches!(grid_method, VerticalGridMethod::GeoidModel) {
        return Some(VerticalGridSteps {
            steps: vec![ProjStringStep::GridShift {
                grid,
                step: GridStep::Vertical,
                inverted: method.inverse,
            }],
            geoid_model_geographic_crs: None,
        });
    }
    // singleoperation.cpp inverts a geoid model's vgridshift against EPSG's direction
    let inverted = !method.inverse;
    let grid_shift = ProjStringStep::GridShift {
        grid,
        step: GridStep::Vertical,
        inverted,
    };
    let (forward_source, forward_target) =
        method.forward(&transformation.source_crs, &transformation.target_crs);
    let target_vertical = forward_target.extract_vertical_crs()?;
    // singleoperation.cpp writes an axisswap order=1,2,-3 before the vgridshift for a depth target, and the inversion reverses the two
    let depth_axis_swap = ProjStringStep::NeverCancelled;
    let steps = if target_vertical.coordinate_system.axes[0].direction != AxisDirection::Down {
        vec![grid_shift]
    } else if inverted {
        vec![grid_shift, depth_axis_swap]
    } else {
        vec![depth_axis_swap, grid_shift]
    };
    Some(VerticalGridSteps {
        steps,
        geoid_model_geographic_crs: Some(forward_source),
    })
}

fn vertical_grid_steps_with_horizontal_conversion(
    operation: &CoordinateOperation,
) -> Option<Vec<ProjStringStep<'_>>> {
    let grid = vertical_grid_steps(operation)?;
    let Some(geographic_crs) = grid.geoid_model_geographic_crs else {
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
) -> Option<Vec<ProjStringStep<'a>>> {
    let tin_or_vertical_steps = tin_shift_steps(operation)
        .or_else(|| vertical_velocity_steps(operation))
        .or_else(|| vertical_grid_steps_with_horizontal_conversion(operation));
    if let Some(steps) = tin_or_vertical_steps {
        return Some(steps);
    }
    match (grid_shift(operation), compiled) {
        (Some(grid), _) => grid_shift_steps(operation, grid),
        (None, Ok(compiled)) => proj_string_steps(operation, compiled),
        (None, Err(_)) => deformation_steps_without_grids(operation),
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
        steps.extend(operation_steps(operation, compiled)?);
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
    Some(ProjStringStep::NeverCancelled)
}

fn vertical_step_steps(step: &VerticalStep) -> Option<Vec<ProjStringStep<'static>>> {
    match step {
        VerticalStep::Scale { factor } => {
            Some(change_of_vertical_unit(*factor).into_iter().collect())
        }
        // singleoperation.cpp writes a geogoffset or affine step only for a nonzero offset
        VerticalStep::Offset(offset) => Some(between_vertical_units(
            offset.metres_per_source_unit,
            (offset.offset != 0.0).then_some(ProjStringStep::NeverCancelled),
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
                Some(ProjStringStep::NeverCancelled),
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
            steps.extend(vertical_step_steps(vertical)?);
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
            let planar = planar_axes(&projected.coordinate_system.axes);
            (
                inverse_planar_steps(&planar, false),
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
        steps.push(ProjStringStep::NeverCancelled);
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
        steps.push(ProjStringStep::NeverCancelled);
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
    match step.name.as_str() {
        "axisswap" if !step.inverted && step.has_only("order", "2,1") => {
            ProjStringStep::SwapFirstTwoAxes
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
                None => ProjStringStep::NeverCancelled,
            }
        }
        "push" if !step.inverted && step.has_only("v_3", "") => ProjStringStep::Push,
        "pop" if !step.inverted && step.has_only("v_3", "") => ProjStringStep::Pop,
        "cart" if alone("ellps") => step.value("ellps").and_then(proj_named_ellipsoid).map_or(
            ProjStringStep::NeverCancelled,
            |ellipsoid| ProjStringStep::Cart {
                ellipsoid,
                inverted: step.inverted,
            },
        ),
        "gridshift" => match (step.parameters.as_slice(), step.value("grids")) {
            ([_], Some(grid)) => ProjStringStep::GridShift {
                grid,
                step: GridStep::General,
                inverted: step.inverted,
            },
            _ => ProjStringStep::NeverCancelled,
        },
        _ => ProjStringStep::NeverCancelled,
    }
}

fn proj_string_step_count(
    operations: &[&CoordinateOperation],
    compiled: &[Result<Vec<ExecutableStep>, NotExecutable>],
) -> usize {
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
            _ => operation_steps(operation, compiled),
        };
        let Some(operation_steps) = operation_steps else {
            return 0;
        };
        steps.extend(operation_steps);
    }
    // toString writes +proj=noop when every step cancels, which counts as one
    optimized(steps).len().max(1)
}

pub(crate) struct ProjStringExport {
    pub(crate) exportable: bool,
    pub(crate) step_count: usize,
}

pub(crate) fn proj_string_export(candidate: &CandidateOperation) -> ProjStringExport {
    // FilterResults::sort counts the steps of the PROJ string an operation exports
    let operations = flattened_steps(&candidate.operation);
    let compiled: Vec<_> = operations
        .iter()
        .map(|operation| compile_step(operation, GridPosition::StepCrs))
        .collect();
    // proj writes a PROJ string for an operation whose grid is missing
    let exportable = compiled.iter().all(
        |step| !matches!(step, Err(error) if error.kind == NotExecutableKind::NoProjImplementation),
    );
    let step_count = if exportable {
        proj_string_step_count(&operations, &compiled)
    } else {
        0
    };
    ProjStringExport {
        exportable,
        step_count,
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

struct WrittenStep {
    inverted: bool,
    text: String,
}

fn written_step(step: &ProjStringStep) -> Result<WrittenStep, Error> {
    let (inverted, text) = match *step {
        ProjStringStep::SwapFirstTwoAxes => (false, "+proj=axisswap +order=2,1".to_string()),
        ProjStringStep::UnitConvert {
            horizontal_input_output,
            height_input_output,
        } => (
            false,
            unit_convert_text(horizontal_input_output, height_input_output),
        ),
        ProjStringStep::LongLat {
            ellipsoid,
            prime_meridian,
            inverted,
        } => {
            // PrimeMeridian::_exportToPROJString writes no pm for Greenwich
            let prime_meridian_text = if prime_meridian == 0.0 {
                String::new()
            } else {
                format!(" {}", proj_prime_meridian_parameter(prime_meridian))
            };
            (
                inverted,
                format!(
                    "+proj=longlat {}{prime_meridian_text}",
                    proj_ellipsoid_parameters(&ellipsoid)
                ),
            )
        }
        ProjStringStep::Push => (false, "+proj=push +v_3".to_string()),
        ProjStringStep::Pop => (false, "+proj=pop +v_3".to_string()),
        ProjStringStep::Cart {
            ellipsoid,
            inverted,
        } => (
            inverted,
            format!("+proj=cart {}", proj_ellipsoid_parameters(&ellipsoid)),
        ),
        ProjStringStep::Translation([x, y, z]) => (
            false,
            format!(
                "+proj=helmert +x={} +y={} +z={}",
                proj_string_number(x),
                proj_string_number(y),
                proj_string_number(z)
            ),
        ),
        ProjStringStep::Helmert { helmert, inverted } => (inverted, helmert_text(helmert)),
        ProjStringStep::GridShift {
            grid,
            step: GridStep::Horizontal,
            inverted,
        } => (inverted, format!("+proj=hgridshift +grids={grid}")),
        ProjStringStep::GridShift {
            grid,
            step: GridStep::Tin,
            inverted,
        } => (inverted, format!("+proj=tinshift +file={grid}")),
        ProjStringStep::GridShift {
            step: GridStep::General | GridStep::Vertical,
            ..
        }
        | ProjStringStep::Projection { .. }
        | ProjStringStep::Affine { .. }
        | ProjStringStep::NeverCancelled => {
            return Err(Error::UnsupportedCrs(
                "writing a PROJ string step other than axisswap order=2,1, unitconvert, longlat, push, pop, cart, helmert, molobadekas, hgridshift or tinshift is not ported".to_string(),
            ));
        }
    };
    Ok(WrittenStep { inverted, text })
}

fn pipeline_text(steps: &[WrittenStep]) -> String {
    // io.cpp PROJStringFormatter::toString writes a lone forward step without a pipeline, and noop for no step
    match steps {
        [] => "+proj=noop".to_string(),
        [
            WrittenStep {
                inverted: false,
                text,
            },
        ] => text.clone(),
        _ => {
            let mut text = "+proj=pipeline".to_string();
            for step in steps {
                text.push_str(" +step");
                if step.inverted {
                    text.push_str(" +inv");
                }
                text.push(' ');
                text.push_str(&step.text);
            }
            text
        }
    }
}

pub(crate) fn proj_string_text(operation: &CoordinateOperation) -> Result<String, Error> {
    // CoordinateOperation::exportToPROJString through a PROJStringFormatter without a database context
    let operations = flattened_steps(operation);
    let compiled: Vec<_> = operations
        .iter()
        .map(|operation| compile_step(operation, GridPosition::StepCrs))
        .collect();
    let without_proj_string = compiled.iter().find_map(|step| match step {
        Err(error) if error.kind == NotExecutableKind::NoProjImplementation => Some(error),
        _ => None,
    });
    if let Some(error) = without_proj_string {
        return Err(Error::UnsupportedProjString(error.reason.clone()));
    }
    let mut steps = Vec::new();
    for (operation, compiled) in operations.iter().zip(&compiled) {
        let written = operation_steps(operation, compiled).ok_or_else(|| {
            Error::UnsupportedCrs(format!(
                "writing the PROJ string of {} is not ported",
                operation.name()
            ))
        })?;
        steps.extend(written);
    }
    let written_steps = optimized(steps)
        .iter()
        .map(written_step)
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(pipeline_text(&written_steps))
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
            "N60 height to N2000 height (1) using KKJ / Finland Uniform Coordinate System to EUREF-FIN / TM35FIN(E,N) (1) + Inverse of TM35FIN + TM35FIN",
            5,
        );
        assert_step_count(
            &counts,
            "N60 height to N2000 height (1) using Inverse of Finland Uniform Coordinate System + KKJ to EUREF-FIN (2) + TM35FIN",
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
        // PROJ_DATA=<directory holding only proj.db> PROJ_NETWORK=OFF projinfo -s EPSG:5701 -t EPSG:5732 --spatial-test intersects --grid-check known_available -o PROJ
        assert_step_count(
            &step_counts(5701, 5732),
            "Inverse of ETRS89 to ODN height (2) + ETRS89 to Belfast height (2)",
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
            ProjStringStep::SwapFirstTwoAxes,
            horizontal(DEGREE, 1.0),
        ];
        assert_eq!(optimized(steps), vec![ProjStringStep::SwapFirstTwoAxes]);
        // projinfo "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +xy_out=grad +step +proj=axisswap +order=2,1" -o PROJ --single-line writes +proj=unitconvert +xy_in=deg +xy_out=grad
        let steps = vec![
            ProjStringStep::SwapFirstTwoAxes,
            horizontal(DEGREE, GRAD),
            ProjStringStep::SwapFirstTwoAxes,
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

    #[test]
    fn parsed_inverse_of_a_helmert_writes_the_forward_helmert_as_projinfo() {
        // projinfo -o PROJ -q --single-line "$(cat ig05_12_to_wgs84_transformation.json)"
        let parsed = CoordinateOperation::from_projjson(include_str!(
            "../../../tests/data/identify/ig05_12_to_wgs84_transformation.json"
        ))
        .unwrap();
        assert_eq!(
            proj_string_text(&parsed).unwrap(),
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +proj=push +v_3 +step +proj=cart +ellps=GRS80 +step +proj=helmert +x=-23.772 +y=-17.49 +z=-17.859 +rx=-0.3132 +ry=-1.85274 +rz=1.67299 +s=5.4262 +convention=coordinate_frame +step +inv +proj=cart +ellps=WGS84 +step +proj=pop +v_3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
        );
        // PROJ_NETWORK=OFF projinfo -s EPSG:6989 -t EPSG:4326 -o PROJ -q --single-line
        let registered = create_operations(
            &create_coordinate_reference_system(6989).unwrap(),
            &create_coordinate_reference_system(4326).unwrap(),
            &OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable),
        )
        .unwrap()
        .into_iter()
        .find(|operation| operation.name() == "Inverse of WGS 84 to IG05/12 Intermediate CRS")
        .unwrap();
        assert_eq!(
            proj_string_text(registered.operation()).unwrap(),
            "+proj=pipeline +step +proj=axisswap +order=2,1 +step +proj=unitconvert +xy_in=deg +z_in=m +xy_out=rad +z_out=m +step +proj=push +v_3 +step +proj=cart +ellps=GRS80 +step +inv +proj=helmert +x=-23.772 +y=-17.49 +z=-17.859 +rx=-0.3132 +ry=-1.85274 +rz=1.67299 +s=5.4262 +convention=coordinate_frame +step +inv +proj=cart +ellps=WGS84 +step +proj=pop +v_3 +step +proj=unitconvert +xy_in=rad +xy_out=deg +step +proj=axisswap +order=2,1"
        );
    }
}
