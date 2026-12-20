// adapted from PROJ src/iso19111/crs.cpp, operation/singleoperation.cpp, operation/conversion.cpp, operation/transformation.cpp, operation/concatenatedoperation.cpp, operation/coordinateoperationfactory.cpp, io.cpp and src/transformations/affine.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::*;
use crate::datum_transformation::is_at_reference_epoch;
use crate::iso19111::coordinate_operation::PARAMETER_TRANSFORMATION_REFERENCE_EPOCH;
use crate::iso19111::method_and_parameter_codes::{
    METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC, METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D,
    METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D,
};
use crate::iso19111::proj_pipeline::{PipelineStep, is_inverse_step};

const TIME_SPECIFIC_HELMERT_METHODS: [i32; 2] = [1065, 1066];

pub(crate) fn runs_at_coordinate_epoch(
    candidate: &CandidateOperation,
    coordinate_epoch: Option<f64>,
) -> bool {
    let Some(epoch) = coordinate_epoch else {
        return true;
    };
    flattened_steps(&candidate.operation).iter().all(|step| {
        let CoordinateOperation::Transformation(transformation) = step else {
            return true;
        };
        let time_specific = transformation_method_code(transformation)
            .is_ok_and(|method| TIME_SPECIFIC_HELMERT_METHODS.contains(&method.code));
        if !time_specific {
            return true;
        }
        parameter_measure(
            &transformation.parameter_values,
            PARAMETER_TRANSFORMATION_REFERENCE_EPOCH,
        )
        .is_ok_and(|reference| is_at_reference_epoch(reference.si_value(), epoch))
    })
}

pub(crate) fn pipeline_key(operation: &CoordinateOperation) -> Option<String> {
    // stands in for proj's exportToPROJString when removeDuplicateOps compares operations
    let step_keys = operations_step_keys(&flattened_steps(operation))?;
    Some(steps_key(step_keys))
}

pub(super) type AxisKey = (GeographicAxisOrder, f64, Option<f64>);

const LONGITUDE_LATITUDE_RADIANS: AxisKey = (LONGITUDE_LATITUDE, 1.0, None);

enum StepKey {
    Unchanged {
        source: AxisKey,
        target: AxisKey,
    },
    VerticalUnitChange {
        factor: f64,
    },
    Written(String),
    // io.cpp PROJStringFormatter::toString removes this affine step beside its inverse
    Affine {
        step: PipelineStep,
        written: String,
    },
    GeographicGeocentric {
        written: String,
        ellipsoid: Ellipsoid,
        to_geocentric: bool,
    },
}

#[derive(Clone, Copy)]
pub(super) enum AxisAndUnitConversion {
    Geographic { source: AxisKey, target: AxisKey },
    VerticalUnit { factor: f64 },
}

fn steps_key(step_keys: Vec<StepKey>) -> String {
    // io.cpp PROJStringFormatter::toString merges or removes the axis swaps and unit conversions of adjacent unchanged steps and Change of Vertical Unit steps
    let mut key = String::new();
    let mut conversions: Vec<AxisAndUnitConversion> = Vec::new();
    let mut inverse_cart_to_cancel: Option<(usize, Ellipsoid)> = None;
    let mut previous_affine: Option<(usize, PipelineStep)> = None;
    for step_key in step_keys {
        let written = match step_key {
            StepKey::Unchanged { source, target } => {
                conversions.push(AxisAndUnitConversion::Geographic { source, target });
                continue;
            }
            StepKey::VerticalUnitChange { factor } => {
                let conversion = AxisAndUnitConversion::VerticalUnit { factor };
                // io.cpp removes a cart step beside its inverse only once every step between them is removed
                if !proj_string_steps::axis_and_unit_conversions_key(&[conversion]).is_empty() {
                    inverse_cart_to_cancel = None;
                }
                conversions.push(conversion);
                continue;
            }
            StepKey::Written(written) => {
                inverse_cart_to_cancel = None;
                written
            }
            StepKey::Affine { step, written } => {
                let between = proj_string_steps::axis_and_unit_conversions_key(&std::mem::take(
                    &mut conversions,
                ));
                let cancelled = previous_affine
                    .take()
                    .filter(|(_, previous)| between.is_empty() && is_inverse_step(previous, &step));
                if let Some((length_before_previous, _)) = cancelled {
                    key.truncate(length_before_previous);
                    continue;
                }
                inverse_cart_to_cancel = None;
                key.push_str(&between);
                previous_affine = Some((key.len(), step));
                key.push_str(&written);
                continue;
            }
            StepKey::GeographicGeocentric {
                written,
                ellipsoid,
                to_geocentric: false,
            } => {
                key.push_str(&proj_string_steps::axis_and_unit_conversions_key(
                    &std::mem::take(&mut conversions),
                ));
                inverse_cart_to_cancel = Some((key.len(), ellipsoid));
                written
            }
            StepKey::GeographicGeocentric {
                written,
                ellipsoid,
                to_geocentric: true,
            } => {
                // io.cpp cancels an inverse cart step and a later cart step when only unit conversions and axis swaps lie between them
                let cancelled = inverse_cart_to_cancel
                    .take()
                    .filter(|(_, inverse_ellipsoid)| {
                        proj_cart_pair_cancels(inverse_ellipsoid, &ellipsoid)
                    });
                if let Some((length_before_inverse_cart, _)) = cancelled {
                    key.truncate(length_before_inverse_cart);
                    conversions.clear();
                    continue;
                }
                written
            }
        };
        previous_affine = None;
        key.push_str(&proj_string_steps::axis_and_unit_conversions_key(
            &std::mem::take(&mut conversions),
        ));
        key.push_str(&written);
    }
    key.push_str(&proj_string_steps::axis_and_unit_conversions_key(
        &conversions,
    ));
    key
}

fn operations_step_keys(operations: &[&CoordinateOperation]) -> Option<Vec<StepKey>> {
    let mut step_keys = Vec::new();
    for operation in operations {
        step_keys.extend(operation_step_keys(operation)?);
    }
    Some(step_keys)
}

fn unchanged_coordinates_key(
    code: Option<i32>,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
) -> Option<StepKey> {
    // proj's PROJStringFormatter reduces these steps to the axis swaps and unit conversions of their two CRSs
    let all_zero = si_parameters(parameter_values)
        .iter()
        .all(|(_, value)| *value == 0.0);
    if !all_zero {
        return None;
    }
    let source_axes = geographic_axes(source).ok()?;
    let target_axes = geographic_axes(target).ok()?;
    let unchanged = match code? {
        // singleoperation.cpp writes no geogoffset step for zero offsets
        METHOD_GEOGRAPHIC_2D_OFFSETS
        | METHOD_GEOGRAPHIC_3D_OFFSETS
        | METHOD_GEOGRAPHIC_2D_WITH_HEIGHT_OFFSETS => true,
        // conversion.cpp writes an axis order reversal as one axisswap step
        METHOD_AXIS_ORDER_REVERSAL_2D | METHOD_AXIS_ORDER_REVERSAL_3D => true,
        // io.cpp drops a zero helmert step, then a cart step next to its inverse on the same ellipsoid, or on GRS80 and WGS84
        METHOD_GEOCENTRIC_TRANSLATION_GEOCENTRIC
        | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_2D
        | METHOD_GEOCENTRIC_TRANSLATION_GEOGRAPHIC_3D => {
            let ellipsoids = [source_axes.ellipsoid, target_axes.ellipsoid];
            let grs80_and_wgs84 = ellipsoids == [Ellipsoid::GRS80, Ellipsoid::WGS84]
                || ellipsoids == [Ellipsoid::WGS84, Ellipsoid::GRS80];
            source_axes.prime_meridian == target_axes.prime_meridian
                && (source_axes.ellipsoid == target_axes.ellipsoid
                    || (grs80_and_wgs84 && source_axes.prime_meridian == 0.0))
        }
        _ => false,
    };
    unchanged.then(|| StepKey::Unchanged {
        source: axis_key(&source_axes),
        target: axis_key(&target_axes),
    })
}

fn axis_key(axes: &GeographicAxes) -> AxisKey {
    (
        axes.axis_order,
        axes.radians_per_unit,
        axes.metres_per_height_unit,
    )
}

fn without_height_unit(axis_key: AxisKey) -> AxisKey {
    let (axis_order, radians_per_unit, _) = axis_key;
    (axis_order, radians_per_unit, None)
}

fn vgridshift_step_key(grid_file: &VerticalGridFile<'_>) -> StepKey {
    // coordinateoperationfactory.cpp removeDuplicateOps exports with no database context, which keeps the operation's grid file name and the inverse_direction files
    let (file_name, multiplier, inverted, depth) = match grid_file {
        VerticalGridFile::GeoidModel(grid) => (grid.file_name, 1.0, grid.inverted, grid.depth),
        // singleoperation.cpp reads VERTCON's millimetres from a file other than a GeoTIFF
        VerticalGridFile::Vertcon { file_name, inverse } => {
            let multiplier = if file_name.contains(".tif") {
                1.0
            } else {
                0.001
            };
            (*file_name, multiplier, *inverse, false)
        }
        VerticalGridFile::VerticalOffset {
            file_name,
            inverse,
            multiplier,
        } => (*file_name, *multiplier, *inverse, false),
    };
    let vgridshift = format!(
        "+proj=vgridshift +grids={file_name} +multiplier={}",
        crate::iso19111::proj_string_number(multiplier)
    );
    // singleoperation.cpp writes an axisswap order=1,2,-3 before the vgridshift for a depth target, and the inversion reverses the two
    let depth_axis_swap = "+proj=axisswap +order=1,2,-3";
    let text = match (inverted, depth) {
        (false, false) => vgridshift,
        (true, false) => format!("+inv {vgridshift}"),
        (false, true) => format!("{depth_axis_swap} +step {vgridshift}"),
        (true, true) => format!("+inv {vgridshift} +step {depth_axis_swap}"),
    };
    StepKey::Written(format!("{text};"))
}

fn geographic_helmert_step_keys(transformation: &Transformation) -> Option<Vec<StepKey>> {
    // singleoperation.cpp writes a Helmert step between geographic CRSs inside the unitconvert and axisswap steps of both CRSs, which io.cpp then merges with the steps beside it
    let method = &transformation.method;
    let parameter_values = &transformation.parameter_values;
    let code = method_code(method).ok().map(|found| found.code);
    let (source_crs, target_crs) = (&*transformation.source_crs, &*transformation.target_crs);
    if !file_names(parameter_values).is_empty()
        || unchanged_coordinates_key(code, parameter_values, source_crs, target_crs).is_some()
    {
        return None;
    }
    let steps = compile_transformation(transformation, GridPosition::StepCrs).ok()?;
    let [
        ExecutableStep::GeodeticFromNative(source),
        between @ ..,
        ExecutableStep::GeodeticToNative(target),
    ] = steps.as_slice()
    else {
        return None;
    };
    let keeps_height = matches!(between.first(), Some(ExecutableStep::PushHeight));
    Some(vec![
        StepKey::Unchanged {
            source: axis_key(source),
            target: LONGITUDE_LATITUDE_RADIANS,
        },
        StepKey::Written(format!(
            "{:?}|{:?}|{:?}|{:?}|{}|{:?}|{}|{keeps_height};",
            method.identifiers,
            method.name,
            si_parameters(parameter_values),
            source.ellipsoid,
            source.prime_meridian,
            target.ellipsoid,
            target.prime_meridian,
        )),
        StepKey::Unchanged {
            source: LONGITUDE_LATITUDE_RADIANS,
            target: axis_key(target),
        },
    ])
}

fn operation_step_keys(operation: &CoordinateOperation) -> Option<Vec<StepKey>> {
    let (method, parameter_values) = match operation {
        CoordinateOperation::Conversion { conversion, .. } => {
            (&conversion.method, &conversion.parameter_values)
        }
        CoordinateOperation::Transformation(transformation) => {
            (&transformation.method, &transformation.parameter_values)
        }
        CoordinateOperation::PointMotion(point_motion) => {
            (&point_motion.method, &point_motion.parameter_values)
        }
        CoordinateOperation::Concatenated(_) => return None,
        CoordinateOperation::ProjBased(proj_based) => return proj_based_step_keys(proj_based),
        CoordinateOperation::ProjString(operation) => {
            return Some(vec![StepKey::Written(format!(
                "PROJ string {};",
                operation.proj_string
            ))]);
        }
    };
    match &vertical_grid_file(operation) {
        Some(grid_file @ VerticalGridFile::GeoidModel(grid)) => {
            // singleoperation.cpp converts the geoid model's geographic CRS around the vgridshift under pushOmitZUnitConversion
            let axes = without_height_unit(axis_key(&geographic_axes(grid.geographic_crs).ok()?));
            return Some(vec![
                StepKey::Unchanged {
                    source: axes,
                    target: LONGITUDE_LATITUDE_RADIANS,
                },
                vgridshift_step_key(grid_file),
                StepKey::Unchanged {
                    source: LONGITUDE_LATITUDE_RADIANS,
                    target: axes,
                },
            ]);
        }
        Some(grid_file) => return Some(vec![vgridshift_step_key(grid_file)]),
        None => {}
    }
    if let CoordinateOperation::Transformation(transformation) = operation
        && let Some(step_keys) = geographic_helmert_step_keys(transformation)
    {
        return Some(step_keys);
    }
    if let Some(step_keys) = geographic_geocentric_step_keys(operation, method) {
        return Some(step_keys);
    }
    single_operation_key(operation, method, parameter_values).map(|step_key| vec![step_key])
}

fn single_operation_key(
    operation: &CoordinateOperation,
    method: &OperationMethod,
    parameter_values: &[OperationParameterValue],
) -> Option<StepKey> {
    let found = method_code(method).ok();
    let code = found.as_ref().map(|found| found.code);
    let writes_affine_step = matches!(
        code,
        Some(
            METHOD_AFFINE_PARAMETRIC
                | METHOD_SIMILARITY
                | METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_PLUS_90
                | METHOD_SEISMIC_BIN_GRID_I_EQUALS_J_MINUS_90
        )
    ) || affine_3d_inverse(method).is_some();
    let matched_by_code_or_exact_name = writes_affine_step
        || matches!(
            code,
            Some(METHOD_CHANGE_VERTICAL_UNIT | METHOD_HEIGHT_DEPTH_REVERSAL)
        );
    let method_is_inverse = affine_3d_inverse(method)
        .unwrap_or_else(|| found.as_ref().is_some_and(|found| found.inverse));
    let parsed_inverse_method = method_is_inverse
        && matches!(operation, CoordinateOperation::Transformation(transformation) if !transformation.is_inverse_transformation);
    if parsed_inverse_method && matched_by_code_or_exact_name {
        // singleoperation.cpp matches these methods by getEPSGCode or by the exact name, which an "Inverse of" method lacks, so removeDuplicateOps catches the export's Unimplemented and keeps the operation
        return None;
    }
    if writes_affine_step {
        // singleoperation.cpp writes the affine step from the parameters alone, whatever the method
        let written = proj_string_text(operation).ok()?;
        let steps = parse_pipeline(&written).ok()?;
        let written = format!("{written};");
        return Some(match <[PipelineStep; 1]>::try_from(steps) {
            Ok([step]) => StepKey::Affine { step, written },
            Err(_) => StepKey::Written(written),
        });
    }
    if let Some(MethodCode {
        code: METHOD_CHANGE_VERTICAL_UNIT,
        inverse,
    }) = found
    {
        // singleoperation.cpp exportToPROJStringChangeVerticalUnit writes the step from the factor alone, whatever the CRSs, and nothing for a factor of one
        let factor = parameter_measure(parameter_values, PARAMETER_UNIT_CONVERSION_SCALAR)
            .ok()?
            .si_value();
        return Some(StepKey::VerticalUnitChange {
            factor: if inverse { 1.0 / factor } else { factor },
        });
    }
    if code == Some(METHOD_HEIGHT_DEPTH_REVERSAL) {
        // singleoperation.cpp exportToPROJStringGeneric writes this step whatever the CRSs
        return Some(StepKey::Written(format!(
            "{:?}|{:?}|{:?};",
            method.identifiers,
            method.name,
            si_parameters(parameter_values),
        )));
    }
    if let Some(key) = unchanged_coordinates_key(
        code,
        parameter_values,
        operation.source_crs(),
        operation.target_crs(),
    ) {
        return Some(key);
    }
    let source = crs_key(operation.source_crs())?;
    let target = crs_key(operation.target_crs())?;
    let written = format!(
        "{:?}|{:?}|{:?}|{:?}|{source}|{target};",
        method.identifiers,
        method.name,
        si_parameters(parameter_values),
        file_names(parameter_values),
    );
    Some(StepKey::Written(written))
}

fn geographic_geocentric_step_keys(
    operation: &CoordinateOperation,
    method: &OperationMethod,
) -> Option<Vec<StepKey>> {
    // conversion.cpp writes a geographic/geocentric conversion as a cart step inside the unitconvert and axisswap steps of the geographic CRS, which io.cpp merges with the steps beside it
    let code = method_code(method).ok().map(|found| found.code);
    if code != Some(METHOD_GEOGRAPHIC_GEOCENTRIC) {
        return None;
    }
    let cart = |axes: &GeographicAxes, metres_per_unit: f64, to_geocentric: bool| {
        StepKey::GeographicGeocentric {
            written: format!(
                "{:?}|{:?}|{:?}|{}|{metres_per_unit}|{to_geocentric};",
                method.identifiers, method.name, axes.ellipsoid, axes.prime_meridian,
            ),
            ellipsoid: axes.ellipsoid,
            to_geocentric,
        }
    };
    match (
        crs_coordinates(operation.source_crs()).ok()?,
        crs_coordinates(operation.target_crs()).ok()?,
    ) {
        (CrsCoordinates::Geographic(axes), CrsCoordinates::Geocentric { metres_per_unit }) => {
            Some(vec![
                StepKey::Unchanged {
                    source: axis_key(&axes),
                    target: LONGITUDE_LATITUDE_RADIANS,
                },
                cart(&axes, metres_per_unit, true),
            ])
        }
        (CrsCoordinates::Geocentric { metres_per_unit }, CrsCoordinates::Geographic(axes)) => {
            Some(vec![
                cart(&axes, metres_per_unit, false),
                StepKey::Unchanged {
                    source: LONGITUDE_LATITUDE_RADIANS,
                    target: axis_key(&axes),
                },
            ])
        }
        _ => None,
    }
}

fn proj_based_step_keys(proj_based: &ProjBasedOperation) -> Option<Vec<StepKey>> {
    let run_order = proj_based_with_run_order_steps(proj_based).ok()?;
    let proj_based = &*run_order;
    match (proj_based.horizontal_crs, proj_based.steps.as_slice()) {
        // coordinateoperationfactory.cpp MyPROJStringExportableHorizNullVertical writes the horizontal operation alone
        (_, [horizontal]) => operations_step_keys(&flattened_steps(horizontal)),
        (VerticalHorizontalCrs::Target, [first, second]) => {
            horizontal_vertical_step_keys(proj_based, first, second)
        }
        (
            VerticalHorizontalCrs::Interpolation,
            [to_interpolation, vertical, from_interpolation],
        ) => horizontal_vertical_horizontal_step_keys(
            proj_based,
            to_interpolation,
            vertical,
            from_interpolation,
        ),
        _ => None,
    }
}

fn vertical_step_keys(vertical: &CoordinateOperation) -> Option<Vec<StepKey>> {
    // singleoperation.cpp writes a geoid model's vgridshift without its geographic CRS's axis swaps and unit conversions under pushOmitHorizontalConversionInVertTransformation
    let mut step_keys = Vec::new();
    for operation in flattened_steps(vertical) {
        match vertical_grid_file(operation) {
            Some(grid_file) => step_keys.push(vgridshift_step_key(&grid_file)),
            None => step_keys.extend(operation_step_keys(operation)?),
        }
    }
    Some(step_keys)
}

fn horizontal_step_keys_without_height_unit(
    horizontal: &CoordinateOperation,
) -> Option<Vec<StepKey>> {
    // crs.cpp GeodeticCRS::addAngularUnitConvertAndAxisSwap writes no z_in or z_out under pushOmitZUnitConversion
    let step_keys = operations_step_keys(&flattened_steps(horizontal))?;
    let without_height = step_keys
        .into_iter()
        .map(|step_key| match step_key {
            StepKey::Unchanged { source, target } => StepKey::Unchanged {
                source: without_height_unit(source),
                target: without_height_unit(target),
            },
            step_key => step_key,
        })
        .collect();
    Some(without_height)
}

fn horizontal_vertical_horizontal_step_keys(
    proj_based: &ProjBasedOperation,
    to_interpolation: &CoordinateOperation,
    vertical: &CoordinateOperation,
    from_interpolation: &CoordinateOperation,
) -> Option<Vec<StepKey>> {
    // coordinateoperationfactory.cpp MyPROJStringExportableHorizVerticalHorizPROJBased::_exportToPROJString
    let interpolation = proj_based.interpolation_crs.as_deref()?;
    let (into_interpolation, out_of_interpolation) = match interpolation {
        Crs::Geographic(_) => {
            let axes = without_height_unit(axis_key(&geographic_axes(interpolation).ok()?));
            (
                StepKey::Unchanged {
                    source: axes,
                    target: LONGITUDE_LATITUDE_RADIANS,
                },
                StepKey::Unchanged {
                    source: LONGITUDE_LATITUDE_RADIANS,
                    target: axes,
                },
            )
        }
        Crs::Projected(_) => {
            let axes = crs_key(interpolation)?;
            (
                StepKey::Written(format!("into {axes};")),
                StepKey::Written(format!("out of {axes};")),
            )
        }
        _ => return None,
    };
    let mut step_keys = Vec::new();
    if proj_based.restores_horizontal {
        step_keys.push(StepKey::Written("push v_1 v_2;".to_string()));
    }
    step_keys.extend(horizontal_step_keys_without_height_unit(to_interpolation)?);
    step_keys.push(into_interpolation);
    step_keys.extend(vertical_step_keys(vertical)?);
    step_keys.push(out_of_interpolation);
    step_keys.extend(horizontal_step_keys_without_height_unit(
        from_interpolation,
    )?);
    if proj_based.restores_horizontal {
        step_keys.push(StepKey::Written("pop v_1 v_2;".to_string()));
    }
    Some(step_keys)
}

fn horizontal_vertical_step_keys(
    proj_based: &ProjBasedOperation,
    first: &CoordinateOperation,
    second: &CoordinateOperation,
) -> Option<Vec<StepKey>> {
    // coordinateoperationfactory.cpp MyPROJStringExportableHorizVertical::_exportToPROJString, which PROJBasedOperation::inverse writes backwards from a geographic source
    let (geographic, inverted) = match (&*proj_based.source_crs, &*proj_based.target_crs) {
        (_, target @ Crs::Geographic(_)) => (target, false),
        (source @ Crs::Geographic(_), _) => (source, true),
        _ => return None,
    };
    let axes = axis_key(&geographic_axes(geographic).ok()?);
    // GeodeticCRS::addAngularUnitConvertAndAxisSwap writes z_in and z_out outside pushOmitZUnitConversion
    let radians_with_height = (LONGITUDE_LATITUDE, 1.0, axes.2.map(|_| 1.0));
    let mut step_keys = Vec::new();
    if inverted {
        step_keys.push(StepKey::Unchanged {
            source: without_height_unit(axes),
            target: LONGITUDE_LATITUDE_RADIANS,
        });
        step_keys.extend(vertical_step_keys(first)?);
        step_keys.push(StepKey::Unchanged {
            source: radians_with_height,
            target: axes,
        });
        step_keys.extend(operations_step_keys(&flattened_steps(second))?);
    } else {
        step_keys.extend(operations_step_keys(&flattened_steps(first))?);
        step_keys.push(StepKey::Unchanged {
            source: axes,
            target: radians_with_height,
        });
        step_keys.extend(vertical_step_keys(second)?);
        step_keys.push(StepKey::Unchanged {
            source: LONGITUDE_LATITUDE_RADIANS,
            target: without_height_unit(axes),
        });
    }
    Some(step_keys)
}

fn crs_key(crs: &Crs) -> Option<String> {
    match crs {
        Crs::Vertical(vertical) => Some(format!(
            "{:?}",
            vertical::vertical_axis(&vertical.coordinate_system)
        )),
        Crs::DerivedVertical(derived) => Some(format!(
            "{:?}",
            vertical::vertical_axis(&derived.coordinate_system)
        )),
        Crs::Compound(compound) => {
            let components: Option<Vec<String>> = compound.components.iter().map(crs_key).collect();
            Some(components?.join("+"))
        }
        _ => Some(format!("{:?}", crs_coordinates(crs).ok()?)),
    }
}
