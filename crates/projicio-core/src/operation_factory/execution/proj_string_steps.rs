// adapted from PROJ src/iso19111/io.cpp (PROJStringFormatter::toString), src/iso19111/operation/singleoperation.cpp (setupPROJGeodeticSourceCRS, setupPROJGeodeticTargetCRS, Transformation::_exportToPROJString), src/iso19111/operation/conversion.cpp (Conversion::_exportToPROJString), src/iso19111/crs.cpp (GeodeticCRS::addAngularUnitConvertAndAxisSwap, GeographicCRS::_exportToPROJString, ProjectedCRS::addUnitConvertAndAxisSwap) and src/iso19111/operation/coordinateoperationfactory.cpp (FilterResults::sort) (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;

use super::deformation::{GeocentricShift, GeocentricShifts};
use super::vertical::VerticalStep;
use super::{
    CandidateOperation, CoordinateOperation, ExecutableStep, GeodeticEnd, GeographicAxes,
    GridPosition, INVERSE_OF, METHOD_GEOGRAPHIC_2D_OFFSETS,
    METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS, METHOD_GEOGRAPHIC_3D_OFFSETS,
    METHOD_LONGITUDE_ROTATION, METHOD_NADCON, METHOD_NADCON5_2D, METHOD_NTV1, METHOD_NTV2,
    NotExecutable, NotExecutableKind, PlanarAxes, compile_step, file_names, flattened_steps,
    general_shift_direction, geographic_axes, grid_files, method_code, proj_cart_pair_cancels,
    proj_step_back, si_parameters, transformation_method_code,
};
use crate::Ellipsoid;
use crate::datum_transformation::Helmert;
use crate::iso19111::coordinate_system::AxisDirection;
use crate::iso19111::method_and_parameter_codes::{
    METHOD_GEOCENTRIC_TRANSLATIONS_USING_NEU_VELOCITY_GRID_GTG,
    METHOD_GEOGRAPHIC3D_OFFSET_BY_VELOCITY_GRID_NTV2_VEL, METHOD_NEW_ZEALAND_DEFORMATION_MODEL,
    METHOD_POSITION_VECTOR_GEOCENTRIC_AND_NEU_VELOCITIES_GTG, PARAMETER_GEOID_CORRECTION_FILE,
    PARAMETER_LONGITUDE_OFFSET, is_geographic_3d_to_gravity_related_height,
};
use crate::iso19111::proj_pipeline::{PipelineStep, parse_pipeline};
use crate::iso19111::{
    Crs, ProjBasedOperation, VerticalHorizontalCrs, proj_named_ellipsoid,
    proj_well_known_prime_meridian,
};

const DEGREE: f64 = PI / 180.0;

// parammappings.cpp gives these projections an +axis= parameter, after which addUnitConvertAndAxisSwap writes no axisswap
const PROJECTIONS_WITH_AXIS_PARAMETER: [i32; 3] = [9808, 9819, 1042];

#[derive(Debug, Clone, Copy, PartialEq)]
enum ProjStringStep<'a> {
    SwapFirstTwoAxes,
    // each pair is the input then the output unit's factor to radians or metres
    UnitConvert {
        horizontal_input_output: Option<[f64; 2]>,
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
    GridShift {
        grid: &'a str,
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
        horizontal_input_output: Some(ordered(axes.radians_per_unit)),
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
        steps.push(ProjStringStep::NeverCancelled);
    }
    let reordered = planar.indices != [0, 1] || planar.signs != [1.0, 1.0];
    if reordered && !projection_writes_axis {
        steps.push(ProjStringStep::NeverCancelled);
    }
    steps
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
    let inverted = match general_shift_direction(&transformation.method) {
        Some(inverted) => inverted,
        None => {
            let method = transformation_method_code(&transformation.method).ok()?;
            let grid_method = matches!(
                method.code,
                METHOD_NTV1 | METHOD_NTV2 | METHOD_NADCON | METHOD_NADCON5_2D
            );
            if !grid_method {
                return None;
            }
            method.inverse
        }
    };
    Some(ProjStringStep::GridShift {
        grid: file_names(&transformation.parameter_values)
            .first()
            .copied()?,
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
    let method = transformation_method_code(&transformation.method).ok()?;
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
            match transformation_method_code(&transformation.method)
                .ok()?
                .code
            {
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

fn projection_writes_axis(operation: &CoordinateOperation) -> Option<bool> {
    let CoordinateOperation::Conversion { conversion, .. } = operation else {
        return None;
    };
    let method = method_code(&conversion.method.identifiers, &conversion.method.name).ok()?;
    Some(PROJECTIONS_WITH_AXIS_PARAMETER.contains(&method.code))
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
                inverse: false,
                ..
            } => {
                steps.extend(to_radians(geographic));
                steps.extend(prime_meridian_step(geographic, true));
                steps.push(ProjStringStep::NeverCancelled);
                steps.extend(planar_steps(planar, projection_writes_axis(operation)?));
            }
            ExecutableStep::Projection {
                geographic,
                planar,
                inverse: true,
                ..
            } => {
                steps.extend(planar_steps(planar, projection_writes_axis(operation)?));
                steps.push(ProjStringStep::NeverCancelled);
                steps.extend(prime_meridian_step(geographic, false));
                steps.extend(from_radians(geographic));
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
            ExecutableStep::Affine { .. }
            | ExecutableStep::CartesianGridOffsets { .. }
            | ExecutableStep::Vertical(_)
            | ExecutableStep::ProjBased { .. }
            | ExecutableStep::ProjPipeline(_)
            | ExecutableStep::TinShift { .. } => return None,
        }
    }
    Some(steps)
}

fn exact_inverse(previous: &ProjStringStep, current: &ProjStringStep) -> bool {
    use ProjStringStep::{Cart, GridShift, LongLat, Pop, Push, SwapFirstTwoAxes, UnitConvert};
    let reversed = |[input, output]: [f64; 2]| [output, input];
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
            *current_horizontal == previous_horizontal.map(reversed)
                && *current_height == previous_height.map(reversed)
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
                inverted: previous_inverted,
            },
            GridShift {
                grid: current_grid,
                inverted: current_inverted,
            },
        ) => previous_inverted != current_inverted && previous_grid == current_grid,
        _ => false,
    }
}

enum UnitConvertMerge {
    RemoveBoth,
    ReplaceBoth(ProjStringStep<'static>),
}

fn merged_unit_convert(
    previous: (Option<[f64; 2]>, Option<[f64; 2]>),
    current: (Option<[f64; 2]>, Option<[f64; 2]>),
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

fn operation_steps<'a>(
    operation: &'a CoordinateOperation,
    compiled: &'a Result<Vec<ExecutableStep>, NotExecutable>,
) -> Option<Vec<ProjStringStep<'a>>> {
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

fn geoid_model_grid_shift(operation: &CoordinateOperation) -> Option<ProjStringStep<'_>> {
    // singleoperation.cpp writes a geoid model under pushOmitHorizontalConversionInVertTransformation as one vgridshift against EPSG's direction, installed or not
    let CoordinateOperation::Transformation(transformation) = operation else {
        return None;
    };
    let method = transformation_method_code(&transformation.method).ok()?;
    let method_name = transformation.method.name.as_str();
    let forward_method_name = method_name.strip_prefix(INVERSE_OF).unwrap_or(method_name);
    if !is_geographic_3d_to_gravity_related_height(method.code, forward_method_name) {
        return None;
    }
    let (_, forward_target) =
        method.forward(&transformation.source_crs, &transformation.target_crs);
    // singleoperation.cpp writes an axisswap before the vgridshift for a depth target
    let target_vertical = forward_target.extract_vertical_crs()?;
    if target_vertical.coordinate_system.axes[0].direction == AxisDirection::Down {
        return None;
    }
    let grid = grid_files(&transformation.parameter_values)
        .into_iter()
        .find(|(code, _)| *code == PARAMETER_GEOID_CORRECTION_FILE)?
        .1;
    Some(ProjStringStep::GridShift {
        grid,
        inverted: !method.inverse,
    })
}

fn vertical_steps<'a>(part: &'a ProjBasedPart) -> Option<Vec<ProjStringStep<'a>>> {
    let mut steps = Vec::new();
    for (operation, compiled) in part.operations.iter().zip(&part.compiled) {
        if let Some(grid_shift) = geoid_model_grid_shift(operation) {
            steps.push(grid_shift);
            continue;
        }
        // singleoperation.cpp exportToPROJStringChangeVerticalUnit writes no step for a factor of one
        let writes_no_step = matches!(compiled, Ok(steps) if steps.iter().all(|step| matches!(
            step,
            ExecutableStep::Vertical(VerticalStep::Scale { factor }) if *factor == 1.0
        )));
        if !writes_no_step {
            return None;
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
    let interpolation_axes = GeographicAxes {
        metres_per_height_unit: None,
        ..geographic_axes(proj_based.interpolation_crs.as_deref()?).ok()?
    };
    let mut steps = Vec::new();
    if proj_based.restores_horizontal {
        steps.push(ProjStringStep::NeverCancelled);
    }
    steps.extend(without_height_unit_conversion(part_steps(
        to_interpolation,
    )?));
    steps.extend(to_radians(&interpolation_axes));
    steps.extend(vertical_steps(vertical)?);
    steps.extend(from_radians(&interpolation_axes));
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

fn pipeline_unit(unit: &str) -> Option<f64> {
    // units.cpp pj_angular_units
    match unit {
        "rad" => Some(1.0),
        "deg" => Some(DEGREE),
        "grad" => Some(PI / 200.0),
        _ => None,
    }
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
                    horizontal_input_output: Some([input, output]),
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
    let parts: Vec<Vec<ProjBasedPart>> = operations
        .iter()
        .map(|operation| match operation {
            CoordinateOperation::ProjBased(proj_based) => proj_based_parts(proj_based),
            _ => Vec::new(),
        })
        .collect();
    let mut steps = Vec::new();
    for (((operation, compiled), parts), pipeline) in
        operations.iter().zip(compiled).zip(&parts).zip(&pipelines)
    {
        let operation_steps = match operation {
            CoordinateOperation::ProjBased(proj_based) => proj_based_steps(proj_based, parts),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datum_transformation::geocentric_transformation_from_epsg_method;
    use crate::iso19111::CoordinateEpochs;
    use crate::iso19111::authority_factory::create_coordinate_reference_system;
    use crate::operation_factory::{GridAvailabilityUse, OperationContext, create_operations};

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
            horizontal_input_output: Some([input, output]),
            height_input_output: None,
        }
    }

    fn horizontal_and_height(
        [input, output]: [f64; 2],
        [height_input, height_output]: [f64; 2],
    ) -> ProjStringStep<'static> {
        ProjStringStep::UnitConvert {
            horizontal_input_output: Some([input, output]),
            height_input_output: Some([height_input, height_output]),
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
                inverted: false,
            },
            ProjStringStep::GridShift {
                grid: "ca_nrc_ntv2_0.tif",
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
}
