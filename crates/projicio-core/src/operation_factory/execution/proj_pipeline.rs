// adapted from PROJ src/pipeline.cpp, src/4D_api.cpp (pj_fwd4d, pj_inv4d), src/conversions/axisswap.cpp, src/conversions/unitconvert.cpp, src/conversions/set.cpp, src/conversions/cart.cpp, src/transformations/helmert.cpp, src/transformations/gridshift.cpp, src/transformations/vgridshift.cpp, src/transformations/deformation.cpp, src/transformations/xyzgridshift.cpp and src/projections/krovak.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;

use super::{NotExecutable, grid_not_executable};
use crate::datum_transformation::{
    GeocentricConversion, Helmert, geocentric_transformation_from_epsg_method,
};
use crate::horizontal_shift_grid::{
    DeformationTime, GeocentricTranslationGrids, HeightOffset, VelocityGridShift,
    VerticalGridShift, general_shift_grid_transformation, geocentric_translation_grid,
    is_grid_list, proj_vertical_grid_shift, velocity_grid_shift,
};
use crate::iso19111::proj_named_ellipsoid;
use crate::iso19111::proj_pipeline::{PipelineStep, parse_pipeline};
use crate::{
    Coord, DatumTransformation, Ellipsoid, Error, GeocentricCoord, GeodeticCoord, Geographic,
    Projection, from_epsg_method,
};

// helmert.cpp ARCSEC_TO_RAD
const ARC_SECOND_TO_RADIAN: f64 = PI / 180.0 / 3600.0;
const METHOD_KROVAK_NORTH_ORIENTATED: u32 = 1041;
const METHOD_KROVAK_MODIFIED_NORTH_ORIENTATED: u32 = 1043;
const METHOD_COORDINATE_FRAME_GEOCENTRIC: u32 = 1032;
const METHOD_POSITION_VECTOR_GEOCENTRIC: u32 = 1033;
const PARAMETER_LATITUDE_OF_PROJECTION_CENTRE: u32 = 8811;
const PARAMETER_LONGITUDE_OF_ORIGIN: u32 = 8833;
const PARAMETER_COLATITUDE_OF_CONE_AXIS: u32 = 1036;
const PARAMETER_LATITUDE_OF_PSEUDO_STANDARD_PARALLEL: u32 = 8818;
const PARAMETER_SCALE_FACTOR_ON_PSEUDO_STANDARD_PARALLEL: u32 = 8819;
const PARAMETER_FALSE_EASTING: u32 = 8806;
const PARAMETER_FALSE_NORTHING: u32 = 8807;
const COORDINATE_INDEX_KEYS: [&str; 4] = ["v_1", "v_2", "v_3", "v_4"];

enum StepOperation {
    // axisswap.cpp's axis and sign of each output coordinate, for the first axes.len() coordinates
    AxisSwap { axes: Vec<usize>, signs: Vec<f64> },
    UnitConvert { horizontal_factor: f64 },
    Push([bool; 4]),
    Pop([bool; 4]),
    Set([Option<f64>; 4]),
    Projection(Box<dyn Projection + Send + Sync>),
    Cart(GeocentricConversion),
    Helmert(Box<Helmert>),
    GridShift(Box<dyn DatumTransformation + Send + Sync>),
    VerticalGridShift(VerticalGridShift),
    Deformation(VelocityGridShift),
    GeocentricTranslationGrid(GeocentricTranslationGrids),
}

struct CompiledStep {
    operation: StepOperation,
    inverted: bool,
    omit_forward: bool,
}

pub(super) struct ProjPipeline {
    steps: Vec<CompiledStep>,
}

fn unported(step: &PipelineStep, reason: &str) -> NotExecutable {
    NotExecutable::unported(format!("PROJ string step {}: {reason}", step.name))
}

fn check_keys(step: &PipelineStep, known: &[&str]) -> Result<(), NotExecutable> {
    let unknown = step.parameters.iter().find(|parameter| {
        !known.contains(&parameter.key.as_str())
            && parameter.key != "omit_fwd"
            && parameter.key != "omit_inv"
    });
    match unknown {
        Some(parameter) => Err(unported(
            step,
            &format!("parameter +{} is not ported", parameter.key),
        )),
        None => Ok(()),
    }
}

fn number(step: &PipelineStep, key: &str) -> Result<Option<f64>, NotExecutable> {
    step.value(key)
        .map(|text| {
            text.parse::<f64>()
                .map_err(|_| unported(step, &format!("+{key}={text} is not a number")))
        })
        .transpose()
}

fn required_number(step: &PipelineStep, key: &str) -> Result<f64, NotExecutable> {
    number(step, key)?.ok_or_else(|| unported(step, &format!("+{key} is missing")))
}

fn named_ellipsoid(step: &PipelineStep) -> Result<Ellipsoid, NotExecutable> {
    let name = step
        .value("ellps")
        .ok_or_else(|| unported(step, "only an ellipsoid named by +ellps= is ported"))?;
    proj_named_ellipsoid(name).ok_or_else(|| unported(step, &format!("unknown ellipsoid {name}")))
}

fn axis_swap(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    // axisswap.cpp reads +order as up to four comma separated signed axis numbers
    check_keys(step, &["order"])?;
    let order = step
        .value("order")
        .ok_or_else(|| unported(step, "only +order is ported"))?;
    let mut axes = Vec::new();
    let mut signs = Vec::new();
    for entry in order.split(',').take(4) {
        let axis: i32 = entry
            .parse()
            .map_err(|_| unported(step, &format!("+order={order} is not a list of axes")))?;
        if axis == 0 || axis.abs() > 4 {
            return Err(unported(step, &format!("invalid axis {axis}")));
        }
        axes.push(axis.unsigned_abs() as usize - 1);
        signs.push(f64::from(axis.signum()));
    }
    let count = axes.len();
    let distinct = (0..count).all(|index| !axes[index + 1..].contains(&axes[index]));
    // axisswap.cpp maps a function only where every axis falls inside the coordinates it swaps
    if !distinct || count < 2 || axes.iter().any(|axis| *axis >= count) {
        return Err(unported(step, &format!("bad axis order {order}")));
    }
    Ok(StepOperation::AxisSwap { axes, signs })
}

fn radians_per_unit(step: &PipelineStep, unit: &str) -> Result<f64, NotExecutable> {
    // units.cpp pj_angular_units
    match unit {
        "rad" => Ok(1.0),
        "deg" => Ok(PI / 180.0),
        "grad" => Ok(PI / 200.0),
        other => Err(unported(step, &format!("unit {other} is not ported"))),
    }
}

fn unit_convert(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    // unitconvert.cpp divides the input unit's factor by the output unit's
    check_keys(step, &["xy_in", "xy_out"])?;
    let input = step
        .value("xy_in")
        .map_or(Ok(1.0), |unit| radians_per_unit(step, unit))?;
    let output = step
        .value("xy_out")
        .map_or(Ok(1.0), |unit| radians_per_unit(step, unit))?;
    Ok(StepOperation::UnitConvert {
        horizontal_factor: input / output,
    })
}

fn coordinate_indices(step: &PipelineStep) -> Result<[bool; 4], NotExecutable> {
    check_keys(step, &COORDINATE_INDEX_KEYS)?;
    Ok(COORDINATE_INDEX_KEYS.map(|key| step.has(key)))
}

fn set_values(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    check_keys(step, &COORDINATE_INDEX_KEYS)?;
    let mut values = [None; 4];
    for (value, key) in values.iter_mut().zip(COORDINATE_INDEX_KEYS) {
        *value = number(step, key)?;
    }
    Ok(StepOperation::Set(values))
}

fn krovak(step: &PipelineStep, method_code: u32) -> Result<StepOperation, NotExecutable> {
    // krovak.cpp krovak_setup: Bessel always, defaults for lat_0, lon_0 and k, a pseudo standard parallel of 78.5 degrees whatever the string gives
    check_keys(
        step,
        &["lat_0", "lon_0", "alpha", "k", "x_0", "y_0", "ellps"],
    )?;
    let degrees = |key: &str, default: f64| -> Result<f64, NotExecutable> {
        Ok(number(step, key)?.map_or(default, f64::to_radians))
    };
    let parameters = [
        (
            PARAMETER_LATITUDE_OF_PROJECTION_CENTRE,
            degrees("lat_0", 0.863937979737193)?,
        ),
        (
            PARAMETER_LONGITUDE_OF_ORIGIN,
            degrees("lon_0", 0.7417649320975901 - 0.308341501185665)?,
        ),
        (
            PARAMETER_COLATITUDE_OF_CONE_AXIS,
            required_number(step, "alpha")?.to_radians(),
        ),
        (
            PARAMETER_LATITUDE_OF_PSEUDO_STANDARD_PARALLEL,
            78.5_f64.to_radians(),
        ),
        (
            PARAMETER_SCALE_FACTOR_ON_PSEUDO_STANDARD_PARALLEL,
            number(step, "k")?.unwrap_or(0.9999),
        ),
        (PARAMETER_FALSE_EASTING, number(step, "x_0")?.unwrap_or(0.0)),
        (
            PARAMETER_FALSE_NORTHING,
            number(step, "y_0")?.unwrap_or(0.0),
        ),
    ];
    let projection = from_epsg_method(method_code, &parameters, &named_ellipsoid(step)?)
        .map_err(|error| unported(step, &error.to_string()))?;
    Ok(StepOperation::Projection(projection))
}

fn cart(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    check_keys(step, &["ellps"])?;
    let conversion = GeocentricConversion::new(&named_ellipsoid(step)?)
        .map_err(|error| unported(step, &error.to_string()))?;
    Ok(StepOperation::Cart(conversion))
}

fn helmert(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    // helmert.cpp reads rotations in arc-seconds and the scale difference in parts per million, rotating by the small angle formula without +exact
    check_keys(step, &["x", "y", "z", "rx", "ry", "rz", "s", "convention"])?;
    let method_code = match step.value("convention") {
        Some("coordinate_frame") => METHOD_COORDINATE_FRAME_GEOCENTRIC,
        Some("position_vector") => METHOD_POSITION_VECTOR_GEOCENTRIC,
        _ => {
            return Err(unported(
                step,
                "only +convention=coordinate_frame or position_vector is ported",
            ));
        }
    };
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    let parameters = [
        (8605, value("x")?),
        (8606, value("y")?),
        (8607, value("z")?),
        (8608, value("rx")? * ARC_SECOND_TO_RADIAN),
        (8609, value("ry")? * ARC_SECOND_TO_RADIAN),
        (8610, value("rz")? * ARC_SECOND_TO_RADIAN),
        (8611, value("s")? * 1e-6),
    ];
    let helmert = geocentric_transformation_from_epsg_method(method_code, &parameters)
        .map_err(|error| unported(step, &error.to_string()))?;
    Ok(StepOperation::Helmert(Box::new(helmert)))
}

fn single_grid(step: &PipelineStep) -> Result<&str, NotExecutable> {
    let grids = step
        .value("grids")
        .ok_or_else(|| unported(step, "+grids parameter missing"))?;
    if is_grid_list(grids) {
        return Err(unported(step, "a list of grids is not ported"));
    }
    Ok(grids)
}

fn grid_shift(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    check_keys(step, &["grids"])?;
    let transformation =
        general_shift_grid_transformation(single_grid(step)?, HeightOffset::Applied)
            .map_err(grid_not_executable)?;
    Ok(StepOperation::GridShift(transformation))
}

fn vertical_grid_shift(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    // vgridshift.cpp multiplies by -1 unless +multiplier says otherwise
    check_keys(step, &["grids", "multiplier"])?;
    let multiplier = number(step, "multiplier")?.unwrap_or(-1.0);
    let shift =
        proj_vertical_grid_shift(single_grid(step)?, multiplier).map_err(grid_not_executable)?;
    Ok(StepOperation::VerticalGridShift(shift))
}

fn deformation(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    // deformation.cpp takes +dt or +t_epoch, not both, and its cart step inherits the step's ellipsoid, GRS80 when the string names none
    check_keys(step, &["grids", "dt", "t_epoch", "ellps"])?;
    let time = match (number(step, "dt")?, number(step, "t_epoch")?) {
        (Some(years), None) => DeformationTime::Elapsed(years),
        (None, Some(epoch)) => DeformationTime::SinceEpoch(epoch),
        (Some(_), Some(_)) => {
            return Err(unported(step, "+dt or +t_epoch are mutually exclusive."));
        }
        (None, None) => return Err(unported(step, "either +dt or +t_epoch needs to be set.")),
    };
    let ellipsoid = if step.has("ellps") {
        named_ellipsoid(step)?
    } else {
        Ellipsoid::GRS80
    };
    let shift =
        velocity_grid_shift(single_grid(step)?, &ellipsoid, time).map_err(grid_not_executable)?;
    Ok(StepOperation::Deformation(shift))
}

fn geocentric_translation(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    // xyzgridshift.cpp without +grid_ref, +multiplier or an ellipsoid reads the grid on GRS80 at the input point
    check_keys(step, &["grids"])?;
    let grids = geocentric_translation_grid(single_grid(step)?).map_err(grid_not_executable)?;
    Ok(StepOperation::GeocentricTranslationGrid(grids))
}

fn compiled(step: &PipelineStep) -> Result<CompiledStep, NotExecutable> {
    let operation = match step.name.as_str() {
        "axisswap" => axis_swap(step)?,
        "unitconvert" => unit_convert(step)?,
        "push" => StepOperation::Push(coordinate_indices(step)?),
        "pop" => StepOperation::Pop(coordinate_indices(step)?),
        "set" => set_values(step)?,
        "krovak" => krovak(step, METHOD_KROVAK_NORTH_ORIENTATED)?,
        "mod_krovak" => krovak(step, METHOD_KROVAK_MODIFIED_NORTH_ORIENTATED)?,
        "cart" => cart(step)?,
        "helmert" => helmert(step)?,
        "gridshift" => grid_shift(step)?,
        "vgridshift" => vertical_grid_shift(step)?,
        "deformation" => deformation(step)?,
        "xyzgridshift" => geocentric_translation(step)?,
        _ => return Err(unported(step, "the step is not ported")),
    };
    Ok(CompiledStep {
        operation,
        inverted: step.inverted,
        omit_forward: step.has("omit_fwd"),
    })
}

impl ProjPipeline {
    pub(super) fn compile(proj_string: &str) -> Result<Self, NotExecutable> {
        let steps = parse_pipeline(proj_string)
            .map_err(|error| NotExecutable::unported(error.to_string()))?;
        Ok(Self {
            steps: steps.iter().map(compiled).collect::<Result<_, _>>()?,
        })
    }

    pub(super) fn run(&self, native: [f64; 3], epoch: Option<f64>) -> Result<[f64; 3], Error> {
        // pipeline.cpp pipeline_forward_4d, with its four stacks of the push and pop steps
        let mut stacks: [Vec<f64>; 4] = Default::default();
        let mut point = [
            native[0],
            native[1],
            native[2],
            epoch.unwrap_or(f64::INFINITY),
        ];
        for step in self.steps.iter().filter(|step| !step.omit_forward) {
            point = step.operation.apply(point, !step.inverted, &mut stacks)?;
        }
        Ok([point[0], point[1], point[2]])
    }
}

fn geodetic([longitude, latitude, height, _]: [f64; 4]) -> GeodeticCoord {
    GeodeticCoord {
        longitude,
        latitude,
        height,
    }
}

fn push(point: [f64; 4], indices: &[bool; 4], stacks: &mut [Vec<f64>; 4]) -> [f64; 4] {
    for index in (0..4).filter(|index| indices[*index]) {
        stacks[index].push(point[index]);
    }
    point
}

fn pop(mut point: [f64; 4], indices: &[bool; 4], stacks: &mut [Vec<f64>; 4]) -> [f64; 4] {
    // pipeline.cpp pop leaves a coordinate whose stack is empty
    for index in (0..4).filter(|index| indices[*index]) {
        if let Some(value) = stacks[index].pop() {
            point[index] = value;
        }
    }
    point
}

impl StepOperation {
    fn apply(
        &self,
        point: [f64; 4],
        forward: bool,
        stacks: &mut [Vec<f64>; 4],
    ) -> Result<[f64; 4], Error> {
        let [x, y, z, t] = point;
        match self {
            StepOperation::AxisSwap { axes, signs } => {
                let mut output = point;
                for (index, (axis, sign)) in axes.iter().zip(signs).enumerate() {
                    if forward {
                        output[index] = point[*axis] * sign;
                    } else {
                        output[*axis] = point[index] * sign;
                    }
                }
                Ok(output)
            }
            StepOperation::UnitConvert { horizontal_factor } if forward => {
                Ok([x * horizontal_factor, y * horizontal_factor, z, t])
            }
            StepOperation::UnitConvert { horizontal_factor } => {
                Ok([x / horizontal_factor, y / horizontal_factor, z, t])
            }
            StepOperation::Push(indices) if forward => Ok(push(point, indices, stacks)),
            StepOperation::Push(indices) => Ok(pop(point, indices, stacks)),
            StepOperation::Pop(indices) if forward => Ok(pop(point, indices, stacks)),
            StepOperation::Pop(indices) => Ok(push(point, indices, stacks)),
            StepOperation::Set(values) => {
                let mut output = point;
                for (coordinate, value) in output.iter_mut().zip(values) {
                    if let Some(value) = value {
                        *coordinate = *value;
                    }
                }
                Ok(output)
            }
            StepOperation::Projection(projection) if forward => {
                let projected =
                    projection.forward(Geographic::new(x.to_degrees(), y.to_degrees()))?;
                Ok([projected.x, projected.y, z, t])
            }
            StepOperation::Projection(projection) => {
                let geographic = projection.inverse(Coord::new(x, y))?;
                Ok([
                    geographic.lon.to_radians(),
                    geographic.lat.to_radians(),
                    z,
                    t,
                ])
            }
            StepOperation::Cart(conversion) if forward => {
                let geocentric = conversion.forward(geodetic(point))?;
                Ok([geocentric.x, geocentric.y, geocentric.z, t])
            }
            StepOperation::Cart(conversion) => {
                let geodetic = conversion.inverse(GeocentricCoord { x, y, z });
                Ok([geodetic.longitude, geodetic.latitude, geodetic.height, t])
            }
            StepOperation::Helmert(helmert) => {
                let geocentric = GeocentricCoord { x, y, z };
                let shifted = if forward {
                    helmert.forward(geocentric, None)?
                } else {
                    helmert.inverse(geocentric, None)?
                };
                Ok([shifted.x, shifted.y, shifted.z, t])
            }
            StepOperation::GridShift(transformation) => {
                let shifted = if forward {
                    transformation.forward(geodetic(point), None)?
                } else {
                    transformation.inverse(geodetic(point), None)?
                };
                Ok([shifted.longitude, shifted.latitude, shifted.height, t])
            }
            StepOperation::Deformation(shift) => {
                // deformation.cpp reads the time from the fourth coordinate, HUGE_VAL when the point has none
                let epoch = (t != f64::INFINITY).then_some(t);
                let geocentric = GeocentricCoord { x, y, z };
                let shifted = if forward {
                    shift.forward(geocentric, epoch)?
                } else {
                    shift.inverse(geocentric, epoch)?
                };
                Ok([shifted.x, shifted.y, shifted.z, t])
            }
            StepOperation::GeocentricTranslationGrid(grids) => {
                let geocentric = GeocentricCoord { x, y, z };
                let shifted = if forward {
                    grids.forward_geocentric(geocentric)?
                } else {
                    grids.inverse_geocentric(geocentric)?
                };
                Ok([shifted.x, shifted.y, shifted.z, t])
            }
            StepOperation::VerticalGridShift(shift) => {
                let height = if forward {
                    shift.forward(x, y, z)?
                } else {
                    shift.inverse(x, y, z)?
                };
                Ok([x, y, height, t])
            }
        }
    }
}
