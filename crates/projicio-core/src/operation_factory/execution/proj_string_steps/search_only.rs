// adapted from PROJ src/iso19111/io.cpp (PROJStringFormatter::toString), src/iso19111/operation/singleoperation.cpp (setupPROJGeodeticSourceCRS, setupPROJGeodeticTargetCRS, Transformation::_exportToPROJString, PointMotionOperation::_exportToPROJString, substitutePROJAlternativeGridNames), src/iso19111/operation/transformation.cpp (Transformation::inverseAsTransformation), src/iso19111/operation/conversion.cpp (Conversion::_exportToPROJString), src/iso19111/crs.cpp (GeodeticCRS::addAngularUnitConvertAndAxisSwap, GeographicCRS::_exportToPROJString, ProjectedCRS::addUnitConvertAndAxisSwap) and src/iso19111/operation/coordinateoperationfactory.cpp (FilterResults::sort) (MIT), see LICENSES/PROJ-MIT.txt

use super::super::{CandidateOperation, proj_cart_pair_cancels, proj_step_back};
use super::*;
use crate::iso19111::proj_named_ellipsoid;
use crate::iso19111::proj_pipeline::step_text;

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
                && super::super::affine_parameter_texts(previous_offsets, previous_matrix)
                    == super::super::affine_parameter_texts(current_offsets, current_matrix)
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
                && super::super::affine_3d_parameter_texts(previous_offsets, previous_matrix)
                    == super::super::affine_3d_parameter_texts(current_offsets, current_matrix)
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

pub(super) fn optimized(mut steps: Vec<ProjStringStep>) -> Vec<ProjStringStep> {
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

pub(crate) fn axis_and_unit_conversions_key(
    conversions: &[super::super::AxisAndUnitConversion],
) -> String {
    // io.cpp PROJStringFormatter::toString on the axis swaps and unit conversions these steps write, so the key holds only the steps PROJ keeps
    let axis_key_to_radians =
        |(axis_order, radians_per_unit, metres_per_height_unit): super::super::AxisKey| {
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
        |(axis_order, radians_per_unit, metres_per_height_unit): super::super::AxisKey| {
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
    let is_radians = |(axis_order, radians_per_unit, _): super::super::AxisKey| {
        axis_order == LONGITUDE_LATITUDE && radians_per_unit == 1.0
    };
    let mut steps = Vec::new();
    for conversion in conversions {
        match *conversion {
            super::super::AxisAndUnitConversion::Geographic { source, target } => {
                if !is_radians(source) {
                    steps.extend(axis_key_to_radians(source));
                }
                if !is_radians(target) {
                    steps.extend(axis_key_from_radians(target));
                }
            }
            super::super::AxisAndUnitConversion::VerticalUnit { factor } => {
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
