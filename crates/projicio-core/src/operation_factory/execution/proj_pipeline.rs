// adapted from PROJ src/iso19111/c_api.cpp (proj_create, pj_obj_create), src/iso19111/io.cpp (PROJStringParser::createFromPROJString), src/create.cpp (pj_create_internal, cs2cs_emulation_setup), src/init.cpp (pj_init_ctx_with_allow_init_epsg, append_default_ellipsoid_to_paralist), src/pipeline.cpp, src/internal.cpp (pj_left, pj_right), src/fwd.cpp (pj_fwd4d, fwd_prepare, fwd_finalize), src/inv.cpp (pj_inv4d, inv_prepare, inv_finalize), src/conversions/axisswap.cpp, src/conversions/unitconvert.cpp, src/conversions/set.cpp, src/conversions/noop.cpp, src/conversions/cart.cpp, src/conversions/geocent.cpp, src/conversions/geoc.cpp, src/projections/latlong.cpp, src/projections/krovak.cpp, src/transformations/helmert.cpp, src/transformations/affine.cpp (geogoffset), src/transformations/gridshift.cpp, src/transformations/hgridshift.cpp, src/transformations/vgridshift.cpp, src/transformations/deformation.cpp, src/transformations/xyzgridshift.cpp, src/transformations/defmodel.cpp and src/transformations/tinshift.cpp (MIT), see LICENSES/PROJ-MIT.txt

mod cs2cs_datum_shift;
mod molodensky;
mod ob_tran_link;
mod planar_helmert;
mod topocentric;
mod vertical_offset;

use cs2cs_datum_shift::{
    Cs2csDatumShift, towgs84_values, with_datum_parameters, without_datum_parameters,
};
use molodensky::Molodensky;
pub(crate) use ob_tran_link::{RotatedProjection, rotated_projection};
use planar_helmert::PlanarHelmert;
use topocentric::Topocentric;
use vertical_offset::VerticalOffset;

use std::f64::consts::PI;
use std::sync::Arc;

use super::super::synthesized::prime_meridian;
use super::{
    NotExecutable, NotExecutableKind, conversion_projection, grid_not_executable, method_code,
};
use crate::datum_transformation::{
    GeocentricConversion, Helmert, SECONDS_PER_YEAR, geocentric_transformation_from_epsg_method,
    transformation_from_epsg_method,
};
use crate::horizontal_shift_grid::{
    DeformationModel, DeformationTime, GeocentricTranslationGrids, GridInterpolation, HeightOffset,
    InterpolationCrs, TinShift, VelocityGridShift, VerticalGridShift,
    grid_transformation_from_epsg_method, horizontal_and_vertical_velocity_grids, is_grid_list,
    proj_geocentric_translation_grid, proj_grid_shift, proj_vertical_grid_shift, velocity_grids,
};
use crate::iso19111::authority_factory::create_coordinate_operation_from_urn;
use crate::iso19111::proj_name_has_epsg_method;
use crate::iso19111::proj_pipeline::{PipelineStep, StepParameter, parse_pipeline, written};
use crate::iso19111::{Crs, proj_named_ellipsoid, words};
use crate::projection::by_proj_name::{
    ProjNamedProjection, ProjectionParameters, SetupError, latitude_of_origin_and_scale,
    proj_named_projection,
};
use crate::projection::epsg_method::Origin;
use crate::projection::epsg_method::math::{adjlon, prepare_angular_input};
use crate::{
    Coord, Coord3d, DatumTransformation, Ellipsoid, Error, GeocentricCoord, GeodeticCoord,
    Geographic, ProjErrorCode, Projection, from_epsg_method,
};

mod ellipsoid_set;

use ellipsoid_set::{SPHERIFICATION_PARAMETERS, step_ellipsoid};

// helmert.cpp ARCSEC_TO_RAD
const ARC_SECOND_TO_RADIAN: f64 = PI / 180.0 / 3600.0;
const METHOD_KROVAK_NORTH_ORIENTATED: u32 = 1041;
const METHOD_KROVAK_MODIFIED_NORTH_ORIENTATED: u32 = 1043;
const METHOD_COORDINATE_FRAME_GEOCENTRIC: u32 = 1032;
const METHOD_POSITION_VECTOR_GEOCENTRIC: u32 = 1033;
const METHOD_TIME_DEPENDENT_POSITION_VECTOR_GEOCENTRIC: u32 = 1053;
const METHOD_TIME_DEPENDENT_COORDINATE_FRAME_GEOCENTRIC: u32 = 1056;
const METHOD_MOLODENSKY_BADEKAS_POSITION_VECTOR_GEOCENTRIC: u32 = 1061;
const METHOD_MOLODENSKY_BADEKAS_COORDINATE_FRAME_GEOCENTRIC: u32 = 1034;
const METHOD_NTV2: u32 = 9615;
const METHOD_GEOGRAPHIC3D_OFFSETS: u32 = 9660;
const PARAMETER_LATITUDE_OFFSET: u32 = 8601;
const PARAMETER_LONGITUDE_OFFSET: u32 = 8602;
const PARAMETER_VERTICAL_OFFSET: u32 = 8603;
const PARAMETER_LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE: u32 = 8656;
const PARAMETER_LATITUDE_OF_PROJECTION_CENTRE: u32 = 8811;
const PARAMETER_LONGITUDE_OF_ORIGIN: u32 = 8833;
const PARAMETER_COLATITUDE_OF_CONE_AXIS: u32 = 1036;
const PARAMETER_LATITUDE_OF_PSEUDO_STANDARD_PARALLEL: u32 = 8818;
const PARAMETER_SCALE_FACTOR_ON_PSEUDO_STANDARD_PARALLEL: u32 = 8819;
const PARAMETER_FALSE_EASTING: u32 = 8806;
const PARAMETER_FALSE_NORTHING: u32 = 8807;
const COORDINATE_INDEX_KEYS: [&str; 4] = ["v_1", "v_2", "v_3", "v_4"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoordinateUnits {
    Whatever,
    Projected,
    Cartesian,
    Radians,
    Degrees,
}

use CoordinateUnits::{Cartesian, Degrees, Projected, Radians, Whatever};

pub(super) mod affine;
mod projection_options_without_epsg_method;
mod time_units;

use crate::projection::epsg_method::options_without_epsg_method::{
    KrovakAxes, czech_krovak, new_zealand_map_grid,
};
use projection_options_without_epsg_method::{
    chooses_transverse_mercator_algorithm, is_oblique_mercator_without_epsg_method,
    is_polar_stereographic, oblique_mercator_step, stereographic_step, transverse_mercator_step,
};
use time_units::{TimeConversion, TimeUnit, decimal_year_now};

// axisswap.cpp's axis and sign of each output coordinate, for the first axes.len() coordinates
struct AxisSwap {
    axes: Vec<usize>,
    signs: Vec<f64>,
}

impl AxisSwap {
    fn forward(&self, point: [f64; 4]) -> [f64; 4] {
        let mut output = point;
        for (index, (axis, sign)) in self.axes.iter().zip(&self.signs).enumerate() {
            output[index] = point[*axis] * sign;
        }
        output
    }

    fn inverse(&self, point: [f64; 4]) -> [f64; 4] {
        let mut output = point;
        for (index, (axis, sign)) in self.axes.iter().zip(&self.signs).enumerate() {
            output[*axis] = point[index] * sign;
        }
        output
    }
}

enum StepOperation {
    AxisSwap(AxisSwap),
    UnitConvert {
        horizontal_factor: f64,
        vertical_factor: f64,
        time: TimeConversion,
    },
    Affine(affine::Affine),
    Push([bool; 4]),
    Pop([bool; 4]),
    Set([Option<f64>; 4]),
    Noop,
    LongitudeLatitude,
    Projection(Box<dyn Projection + Send + Sync>),
    ProjNamedProjection(ProjNamedProjection),
    Cart(GeocentricConversion),
    Helmert {
        helmert: Box<Helmert>,
        // helmert.cpp evaluates the rates at t_epoch for a point without a time
        reference_epoch: Option<f64>,
    },
    PlanarHelmert(PlanarHelmert),
    GridShift(Box<dyn DatumTransformation + Send + Sync>),
    VerticalGridShift(VerticalGridShift),
    Deformation(VelocityGridShift),
    GeocentricTranslationGrid(GeocentricTranslationGrids),
    DeformationModel(Box<DeformationModel>),
    TinShift {
        tin: Arc<TinShift>,
        reversed: bool,
    },
    // hgridshift.cpp and vgridshift.cpp with +t_epoch and +t_final
    TimeRestricted {
        operation: Box<StepOperation>,
        epoch: f64,
        final_epoch: f64,
    },
    GeocentricLatitude(GeocentricLatitude),
    Molodensky(Molodensky),
    VerticalOffset(VerticalOffset),
    Topocentric(Topocentric),
}

impl StepOperation {
    fn skips_prepare(&self) -> bool {
        // axisswap.cpp and unitconvert.cpp set skip_fwd_prepare and skip_inv_prepare
        matches!(
            self,
            StepOperation::AxisSwap(_) | StepOperation::UnitConvert { .. }
        )
    }

    fn skips_finalize(&self) -> bool {
        // axisswap.cpp alone also sets skip_fwd_finalize and skip_inv_finalize
        matches!(self, StepOperation::AxisSwap(_))
    }
}

struct StepOperator {
    operation: StepOperation,
    left: CoordinateUnits,
    right: CoordinateUnits,
}

// init.cpp's parameters of every step, which fwd.cpp and inv.cpp apply around the operator
struct CommonParameters {
    longitude_origin: f64,
    prime_meridian: f64,
    longitude_wrap_centre: Option<f64>,
    metres_per_unit: f64,
    metres_per_vertical_unit: f64,
    vertical_origin: f64,
    // create.cpp cs2cs_emulation_setup's axisswap of a step given +axis
    axis_swap: Option<AxisSwap>,
    // init.cpp's +over, which leaves longitudes outside -180 to 180 degrees as they are
    over: bool,
    // init.cpp's +geoc on an ellipsoid
    geocentric_latitude: Option<GeocentricLatitude>,
}

fn has_huge_value(point: &[f64; 4]) -> bool {
    point[..3].contains(&f64::INFINITY)
}

fn has_nan(point: &[f64; 4]) -> bool {
    point.iter().any(|value| value.is_nan())
}

// geoc.cpp leaves a latitude beyond this unchanged, the last centimetre before a pole
const GEOCENTRIC_LATITUDE_LIMIT: f64 = PI / 2.0 - 1e-9;

// geoc.cpp pj_geocentric_latitude, with the squared eccentricity of the step's ellipsoid
#[derive(Clone, Copy)]
struct GeocentricLatitude {
    es: f64,
}

impl GeocentricLatitude {
    fn converted(&self, latitude: f64, factor: f64) -> f64 {
        // geoc.cpp leaves every latitude on a sphere unchanged
        if latitude.abs() > GEOCENTRIC_LATITUDE_LIMIT || self.es == 0.0 {
            return latitude;
        }
        (factor * latitude.tan()).atan()
    }

    fn geocentric_latitude_of(&self, geographic_latitude: f64) -> f64 {
        self.converted(geographic_latitude, 1.0 - self.es)
    }

    fn geographic_latitude_of(&self, geocentric_latitude: f64) -> f64 {
        self.converted(geocentric_latitude, 1.0 / (1.0 - self.es))
    }
}

impl CommonParameters {
    fn forward_prepared(&self, point: [f64; 4], input: CoordinateUnits) -> Result<[f64; 4], Error> {
        // fwd.cpp fwd_prepare fails a HUGE_VAL coordinate without an error code
        if has_huge_value(&point) {
            return Err(Error::ProjectionError("HUGE_VAL coordinate".to_string()));
        }
        if input != Radians {
            return Ok(point);
        }
        let [longitude, latitude, z, t] = point;
        let prepared = prepare_angular_input(longitude, latitude)?;
        let longitude = if self.over {
            longitude
        } else {
            prepared.lambda
        };
        Ok([
            self.adjusted_longitude(longitude - self.prime_meridian - self.longitude_origin),
            self.geographic_latitude(prepared.phi),
            z,
            t,
        ])
    }

    fn adjusted_longitude(&self, longitude: f64) -> f64 {
        if self.over {
            longitude
        } else {
            adjlon(longitude)
        }
    }

    fn geographic_latitude(&self, geocentric_latitude: f64) -> f64 {
        match self.geocentric_latitude {
            Some(conversion) => conversion.geographic_latitude_of(geocentric_latitude),
            None => geocentric_latitude,
        }
    }

    fn geocentric_latitude(&self, geographic_latitude: f64) -> f64 {
        match self.geocentric_latitude {
            Some(conversion) => conversion.geocentric_latitude_of(geographic_latitude),
            None => geographic_latitude,
        }
    }

    fn forward_finalized(&self, point: [f64; 4], output: CoordinateUnits) -> [f64; 4] {
        // fwd.cpp fwd_finalize, the projection having already scaled by the semi-major axis and added the false easting and northing
        let [x, y, z, t] = point;
        let from_metres = 1.0 / self.metres_per_unit;
        let from_vertical_metres = 1.0 / self.metres_per_vertical_unit;
        let finalized = match output {
            Cartesian => [x * from_metres, y * from_metres, z * from_metres, t],
            Projected => [
                from_metres * x,
                from_metres * y,
                from_vertical_metres * (z + self.vertical_origin),
                t,
            ],
            Radians => [
                self.wrapped_longitude(x),
                y,
                from_vertical_metres * (z + self.vertical_origin),
                t,
            ],
            Whatever | Degrees => point,
        };
        match &self.axis_swap {
            Some(axis_swap) => axis_swap.forward(finalized),
            None => finalized,
        }
    }

    fn wrapped_longitude(&self, longitude: f64) -> f64 {
        match self.longitude_wrap_centre {
            Some(centre) if longitude != f64::INFINITY => centre + adjlon(longitude - centre),
            _ => longitude,
        }
    }

    fn inverse_prepared(&self, point: [f64; 4], input: CoordinateUnits) -> Result<[f64; 4], Error> {
        // inv.cpp inv_prepare, the projection taking off the false easting and northing itself
        if has_huge_value(&point) {
            return Err(Error::Proj {
                code: ProjErrorCode::CoordTransfmOutsideProjectionDomain,
                reason: "HUGE_VAL coordinate".to_string(),
            });
        }
        let point = match &self.axis_swap {
            Some(axis_swap) => axis_swap.inverse(point),
            None => point,
        };
        let [x, y, z, t] = point;
        let to_metres = self.metres_per_unit;
        let to_vertical_metres = self.metres_per_vertical_unit;
        Ok(match input {
            Cartesian => [x * to_metres, y * to_metres, z * to_metres, t],
            Projected => [
                to_metres * x,
                to_metres * y,
                to_vertical_metres * z - self.vertical_origin,
                t,
            ],
            Radians => [x, y, to_vertical_metres * z - self.vertical_origin, t],
            Whatever | Degrees => point,
        })
    }

    fn inverse_finalized(&self, point: [f64; 4], output: CoordinateUnits) -> [f64; 4] {
        // inv.cpp inv_finalize
        if output != Radians {
            return point;
        }
        let [longitude, latitude, z, t] = point;
        [
            self.adjusted_longitude(longitude + self.prime_meridian + self.longitude_origin),
            self.geocentric_latitude(latitude),
            z,
            t,
        ]
    }
}

struct CompiledStep {
    operation: StepOperation,
    inverted: bool,
    omit_forward: bool,
    omit_inverse: bool,
    left: CoordinateUnits,
    right: CoordinateUnits,
    common: CommonParameters,
    datum_shift: Cs2csDatumShift,
}

impl CompiledStep {
    fn input_units(&self) -> CoordinateUnits {
        // internal.cpp pj_left
        if self.inverted { self.right } else { self.left }
    }

    fn output_units(&self) -> CoordinateUnits {
        // internal.cpp pj_right
        if self.inverted { self.left } else { self.right }
    }

    fn forward(&self, point: [f64; 4], stacks: &mut [Vec<f64>; 4]) -> Result<[f64; 4], Error> {
        // fwd.cpp pj_fwd4d
        let point = if self.operation.skips_prepare() {
            point
        } else {
            let point = self.datum_shift.forward_prepared(point, self.left)?;
            self.common.forward_prepared(point, self.left)?
        };
        let point = self.operation.apply(point, true, stacks)?;
        if self.operation.skips_finalize() {
            return Ok(point);
        }
        Ok(self.common.forward_finalized(point, self.right))
    }

    fn inverse(&self, point: [f64; 4], stacks: &mut [Vec<f64>; 4]) -> Result<[f64; 4], Error> {
        // inv.cpp pj_inv4d
        let point = if self.operation.skips_prepare() {
            point
        } else {
            let point = self.datum_shift.time_for_helmert(point);
            self.common.inverse_prepared(point, self.right)?
        };
        let point = self.operation.apply(point, false, stacks)?;
        if self.operation.skips_finalize() {
            return Ok(point);
        }
        let point = self.common.inverse_finalized(point, self.left);
        self.datum_shift.inverse_finalized(point, self.left)
    }
}

pub struct ProjPipeline {
    steps: Vec<CompiledStep>,
    ellipsoid: Ellipsoid,
}

fn unported(step: &PipelineStep, reason: &str) -> NotExecutable {
    NotExecutable::unported(format!("PROJ string step {}: {reason}", step.name))
}

fn refused_with(step: &PipelineStep, code: ProjErrorCode, reason: &str) -> NotExecutable {
    NotExecutable {
        kind: NotExecutableKind::Refused(code),
        reason: format!("PROJ string step {}: {reason}", step.name),
    }
}

fn refused(step: &PipelineStep, reason: &str) -> NotExecutable {
    // PROJ's setup functions refuse nearly every parameter with this error code
    refused_with(step, ProjErrorCode::InvalidOpIllegalArgValue, reason)
}

fn parsed_number(step: &PipelineStep, key: &str, text: &str) -> Result<f64, NotExecutable> {
    text.parse::<f64>()
        .map_err(|_| unported(step, &format!("+{key}={text} is not a number")))
}

fn number(step: &PipelineStep, key: &str) -> Result<Option<f64>, NotExecutable> {
    step.value(key)
        .map(|text| parsed_number(step, key, text))
        .transpose()
}

fn degrees_in_radians(step: &PipelineStep, key: &str) -> Result<Option<f64>, NotExecutable> {
    Ok(number(step, key)?.map(f64::to_radians))
}

fn append_parameter(definition: &mut String, parameter: &StepParameter) {
    definition.push_str(" +");
    definition.push_str(&parameter.key);
    if !parameter.value.is_empty() {
        definition.push('=');
        definition.push_str(&parameter.value);
    }
}

// init.cpp append_default_ellipsoid_to_paralist adds ellps=GRS80 without one of these, and ell_set.cpp makes +R a sphere whatever ellps says
const PARAMETERS_SUPPRESSING_DEFAULT_ELLIPSOID: [&str; 9] =
    ["datum", "ellps", "a", "b", "rf", "f", "e", "es", "R"];

fn linear_unit_metres(step: &PipelineStep, name: &str) -> Result<f64, NotExecutable> {
    // init.cpp looks the name up in units.cpp pj_units, the table io.cpp's PROJ string reader takes a geocentric CRS's unit from
    let Ok(Crs::Geodetic(geocentric)) =
        Crs::from_proj_string(&format!("+proj=geocent +ellps=GRS80 +units={name}"))
    else {
        return Err(refused(step, &format!("Invalid value for units {name}")));
    };
    Ok(geocentric.coordinate_system.axes[0].unit.conversion_to_si)
}

fn linear_unit(
    step: &PipelineStep,
    units_key: &str,
    to_metre_key: &str,
) -> Result<Option<f64>, NotExecutable> {
    if let Some(name) = step.value(units_key) {
        return linear_unit_metres(step, name).map(Some);
    }
    let Some(text) = step.value(to_metre_key) else {
        return Ok(None);
    };
    // init.cpp reads a ratio such as 1/3
    let metres = match text.split_once('/') {
        Some((numerator, denominator)) => {
            let denominator = parsed_number(step, to_metre_key, denominator)?;
            if denominator == 0.0 {
                return Err(refused(
                    step,
                    &format!("Invalid value for {to_metre_key} donominator"),
                ));
            }
            parsed_number(step, to_metre_key, numerator)? / denominator
        }
        None => parsed_number(step, to_metre_key, text)?,
    };
    if metres.is_nan() || metres <= 0.0 {
        return Err(refused(step, &format!("Invalid value for {to_metre_key}")));
    }
    Ok(Some(metres))
}

fn prime_meridian_radians(step: &PipelineStep) -> Result<f64, NotExecutable> {
    let Some(value) = step.value("pm") else {
        return Ok(0.0);
    };
    // init.cpp reads +pm as a datums.cpp prime meridian name or an angle, as io.cpp's PROJ string reader does
    let Ok(Crs::Geographic(geographic)) =
        Crs::from_proj_string(&format!("+proj=longlat +ellps=GRS80 +pm={value}"))
    else {
        return Err(refused(step, "Invalid value for pm"));
    };
    Ok(prime_meridian(&geographic.datum).longitude.si_value())
}

fn setup_failure(step: &PipelineStep, error: SetupError) -> NotExecutable {
    match error {
        SetupError::Refused(reason) => refused(step, &reason),
        SetupError::MissingArgument(reason) => {
            refused_with(step, ProjErrorCode::InvalidOpMissingArg, &reason)
        }
        SetupError::Unported(reason) => unported(step, &reason),
    }
}

fn step_flag(step: &PipelineStep, key: &str) -> Result<bool, NotExecutable> {
    ProjectionParameters::new(&step.parameters)
        .flag(key)
        .map_err(|error| setup_failure(step, error))
}

fn common_parameters(
    step: &PipelineStep,
    operation: &StepOperation,
) -> Result<CommonParameters, NotExecutable> {
    let over = match operation {
        // calcofi.cpp sets over in its setup function, after init.cpp reads +over
        StepOperation::ProjNamedProjection(projection) => projection.over,
        _ => step_flag(step, "over")?,
    };
    // the EPSG method projections wrap longitudes themselves
    if over && matches!(operation, StepOperation::Projection(_)) {
        return Err(unported(
            step,
            "+over on a projection with an EPSG method is not ported",
        ));
    }
    let geocentric = step_flag(step, "geoc")?;
    let projection_step = matches!(
        operation,
        StepOperation::Projection(_) | StepOperation::ProjNamedProjection(_)
    );
    // pj_geocentric_latitude reads es after the projection's setup function, which sets it to zero for spherical projections
    if geocentric && projection_step {
        return Err(unported(step, "+geoc on a projection is not ported"));
    }
    let geocentric_latitude = if geocentric {
        Some(GeocentricLatitude {
            es: step_ellipsoid(step)?.e2(),
        })
    } else {
        None
    };
    let longitude_wrap_centre = degrees_in_radians(step, "lon_wrap")?;
    // init.cpp refuses a wrapping centre this far out
    if longitude_wrap_centre
        .is_some_and(|centre| centre.is_nan() || centre.abs() >= 10.0 * 2.0 * PI)
    {
        return Err(refused(step, "Invalid value for lon_wrap"));
    }
    let metres_per_unit = linear_unit(step, "units", "to_meter")?.unwrap_or(1.0);
    let step_prime_meridian = prime_meridian_radians(step)?;
    let prime_meridian = match operation {
        StepOperation::ProjNamedProjection(projection) => {
            projection.from_greenwich.unwrap_or(step_prime_meridian)
        }
        _ => step_prime_meridian,
    };
    Ok(CommonParameters {
        longitude_origin: match operation {
            // the projection takes lon_0 off itself
            StepOperation::Projection(_) => 0.0,
            StepOperation::ProjNamedProjection(projection) => projection.lam0,
            _ => degrees_in_radians(step, "lon_0")?.unwrap_or(0.0),
        },
        prime_meridian,
        longitude_wrap_centre,
        metres_per_unit,
        metres_per_vertical_unit: linear_unit(step, "vunits", "vto_meter")?
            .unwrap_or(metres_per_unit),
        vertical_origin: number(step, "z_0")?.unwrap_or(0.0),
        axis_swap: step
            .value("axis")
            .map(|axis| axes_of_axis(step, axis))
            .transpose()?,
        over,
        geocentric_latitude,
    })
}

fn axes_of_order(step: &PipelineStep, order: &str) -> Result<AxisSwap, NotExecutable> {
    // axisswap.cpp reads +order as up to four comma separated signed axis numbers
    let mut axes = Vec::new();
    let mut signs = Vec::new();
    for entry in order.split(',').take(4) {
        let axis: i32 = entry
            .parse()
            .map_err(|_| refused(step, &format!("+order={order} is not a list of axes")))?;
        if axis == 0 || axis.abs() > 4 {
            return Err(refused(step, &format!("invalid axis {axis}")));
        }
        axes.push(axis.unsigned_abs() as usize - 1);
        signs.push(f64::from(axis.signum()));
    }
    let count = axes.len();
    let distinct = (0..count).all(|index| !axes[index + 1..].contains(&axes[index]));
    // axisswap.cpp maps a function only where every axis falls inside the coordinates it swaps
    if !distinct || count < 2 || axes.iter().any(|axis| *axis >= count) {
        return Err(refused(step, &format!("bad axis order {order}")));
    }
    Ok(AxisSwap { axes, signs })
}

fn axes_of_axis(step: &PipelineStep, axis: &str) -> Result<AxisSwap, NotExecutable> {
    // init.cpp takes +axis as three of e, w, n, s, u and d, which axisswap.cpp reads as the axis and sign of each output coordinate
    let letters: Vec<char> = axis.chars().collect();
    if letters.len() != 3 {
        return Err(refused(step, &format!("Invalid value for axis {axis}")));
    }
    let mut axes = Vec::new();
    let mut signs = Vec::new();
    for letter in letters {
        let (index, sign) = match letter {
            'e' => (0, 1.0),
            'w' => (0, -1.0),
            'n' => (1, 1.0),
            's' => (1, -1.0),
            'u' => (2, 1.0),
            'd' => (2, -1.0),
            _ => return Err(refused(step, &format!("unknown axis '{letter}'"))),
        };
        if axes.contains(&index) {
            return Err(refused(step, "axisswap: duplicate axes specified"));
        }
        axes.push(index);
        signs.push(sign);
    }
    Ok(AxisSwap { axes, signs })
}

fn axis_swap(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let axis_swap = match (step.value("order"), step.value("axis")) {
        (Some(order), None) => axes_of_order(step, order)?,
        (None, Some(axis)) => axes_of_axis(step, axis)?,
        _ => {
            return Err(refused_with(
                step,
                ProjErrorCode::InvalidOpMutuallyExclusiveArgs,
                "must provide EITHER 'order' OR 'axis' parameter.",
            ));
        }
    };
    let units = if step.has("angularunits") {
        Radians
    } else {
        Whatever
    };
    Ok(StepOperator {
        operation: StepOperation::AxisSwap(axis_swap),
        left: units,
        right: units,
    })
}

struct UnitFactor {
    factor: f64,
    linear: Option<bool>,
    units: CoordinateUnits,
}

fn unit_factor(step: &PipelineStep, key: &str) -> Result<Option<UnitFactor>, NotExecutable> {
    let Some(name) = step.value(key) else {
        return Ok(None);
    };
    // unitconvert.cpp get_unit_conversion_factor tries units.cpp's linear units, then its angular units, then a number
    if let Ok(metres) = linear_unit_metres(step, name) {
        return Ok(Some(UnitFactor {
            factor: metres,
            linear: Some(true),
            units: Whatever,
        }));
    }
    // units.cpp pj_angular_units, of which unitconvert.cpp marks Radian and Degree in the step's units
    let angular = match name {
        "rad" => Some((1.0, Radians)),
        "deg" => Some((PI / 180.0, Degrees)),
        "grad" => Some((PI / 200.0, Whatever)),
        _ => None,
    };
    if let Some((factor, units)) = angular {
        return Ok(Some(UnitFactor {
            factor,
            linear: Some(false),
            units,
        }));
    }
    let factor: f64 = name
        .parse()
        .map_err(|_| refused(step, &format!("unknown {key} unit")))?;
    if factor == 0.0 || factor.is_infinite() {
        return Err(refused(step, &format!("unknown {key} unit")));
    }
    Ok(Some(UnitFactor {
        factor,
        linear: None,
        units: Whatever,
    }))
}

fn unit_ratio(
    step: &PipelineStep,
    input: Option<&UnitFactor>,
    output: Option<&UnitFactor>,
    pair: &str,
) -> Result<f64, NotExecutable> {
    if let (Some(input), Some(output)) = (input, output) {
        let inconsistent =
            matches!((input.linear, output.linear), (Some(input), Some(output)) if input != output);
        if inconsistent {
            return Err(refused(
                step,
                &format!("inconsistent unit type between {pair}_in and {pair}_out"),
            ));
        }
    }
    // unitconvert.cpp divides the input unit's factor by the output unit's
    Ok(input.map_or(1.0, |unit| unit.factor) / output.map_or(1.0, |unit| unit.factor))
}

fn time_unit(step: &PipelineStep, key: &str) -> Result<Option<TimeUnit>, NotExecutable> {
    step.value(key)
        .map(|name| {
            TimeUnit::named(name).ok_or_else(|| refused(step, &format!("unknown {key} unit")))
        })
        .transpose()
}

fn unit_convert(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let horizontal_input = unit_factor(step, "xy_in")?;
    let horizontal_output = unit_factor(step, "xy_out")?;
    let vertical_input = unit_factor(step, "z_in")?;
    let vertical_output = unit_factor(step, "z_out")?;
    Ok(StepOperator {
        operation: StepOperation::UnitConvert {
            horizontal_factor: unit_ratio(
                step,
                horizontal_input.as_ref(),
                horizontal_output.as_ref(),
                "xy",
            )?,
            vertical_factor: unit_ratio(
                step,
                vertical_input.as_ref(),
                vertical_output.as_ref(),
                "z",
            )?,
            time: TimeConversion {
                input: time_unit(step, "t_in")?,
                output: time_unit(step, "t_out")?,
            },
        },
        left: horizontal_input
            .as_ref()
            .map_or(Whatever, |unit| unit.units),
        right: horizontal_output
            .as_ref()
            .map_or(Whatever, |unit| unit.units),
    })
}

fn coordinate_indices(step: &PipelineStep) -> [bool; 4] {
    COORDINATE_INDEX_KEYS.map(|key| step.has(key))
}

fn set_values(step: &PipelineStep) -> Result<StepOperation, NotExecutable> {
    let mut values = [None; 4];
    for (value, key) in values.iter_mut().zip(COORDINATE_INDEX_KEYS) {
        *value = number(step, key)?;
    }
    Ok(StepOperation::Set(values))
}

// io.cpp writes this cone axis colatitude for krovak, whose value krovak.cpp hardcodes
const KROVAK_COLATITUDE_OF_CONE_AXIS_DEGREES: f64 = 30.288139752777777;

struct KrovakFromProjString {
    projection: Box<dyn Projection + Send + Sync>,
    x0: f64,
    y0: f64,
    bessel_over_string_semi_major_axis: f64,
}

impl Projection for KrovakFromProjString {
    fn forward(&self, geo: Geographic) -> Result<Coord, Error> {
        self.projection.forward(geo)
    }

    fn inverse(&self, coord: Coord) -> Result<Geographic, Error> {
        // ell_set.cpp sets ra from the string's ellipsoid before krovak_setup replaces a with Bessel's, so inv.cpp divides by the string's a
        let ratio = self.bessel_over_string_semi_major_axis;
        self.projection.inverse(Coord::new(
            self.x0 + (coord.x - self.x0) * ratio,
            self.y0 + (coord.y - self.y0) * ratio,
        ))
    }

    fn ellipsoid(&self) -> &Ellipsoid {
        self.projection.ellipsoid()
    }
}

// krovak.cpp krovak_setup's latitude of origin, longitude of origin and scale factor for a string without lat_0, lon_0, k or k_0
const KROVAK_DEFAULT_LATITUDE_OF_ORIGIN: f64 = 0.863937979737193;
const KROVAK_DEFAULT_LONGITUDE_OF_ORIGIN: f64 = 0.7417649320975901 - 0.308341501185665;
const KROVAK_DEFAULT_SCALE_FACTOR: f64 = 0.9999;

struct KrovakSetup {
    latitude_of_origin: f64,
    scale_factor: f64,
    origin: Origin,
}

fn krovak_setup(step: &PipelineStep) -> Result<KrovakSetup, NotExecutable> {
    let degrees = |key: &str, default: f64| -> Result<f64, NotExecutable> {
        Ok(number(step, key)?.map_or(default, f64::to_radians))
    };
    let scale_factor = match number(step, "k_0")? {
        Some(scale) => scale,
        None => number(step, "k")?.unwrap_or(KROVAK_DEFAULT_SCALE_FACTOR),
    };
    Ok(KrovakSetup {
        latitude_of_origin: degrees("lat_0", KROVAK_DEFAULT_LATITUDE_OF_ORIGIN)?,
        scale_factor,
        origin: Origin {
            lam0: degrees("lon_0", KROVAK_DEFAULT_LONGITUDE_OF_ORIGIN)?,
            x0: number(step, "x_0")?.unwrap_or(0.0),
            y0: number(step, "y_0")?.unwrap_or(0.0),
        },
    })
}

fn krovak_axes(step: &PipelineStep) -> KrovakAxes {
    if step.has("czech") {
        KrovakAxes::WestingSouthing
    } else {
        KrovakAxes::EastingNorthing
    }
}

fn krovak(step: &PipelineStep, method_code: u32) -> Result<StepOperator, NotExecutable> {
    // krovak.cpp krovak_setup: Bessel always, and a pseudo standard parallel of 78.5 degrees whatever the string gives
    let setup = krovak_setup(step)?;
    let colatitude_of_cone_axis = number(step, "alpha")?.map_or(
        KROVAK_COLATITUDE_OF_CONE_AXIS_DEGREES.to_radians(),
        f64::to_radians,
    );
    let parameters = [
        (
            PARAMETER_LATITUDE_OF_PROJECTION_CENTRE,
            setup.latitude_of_origin,
        ),
        (PARAMETER_LONGITUDE_OF_ORIGIN, setup.origin.lam0),
        (PARAMETER_COLATITUDE_OF_CONE_AXIS, colatitude_of_cone_axis),
        (
            PARAMETER_LATITUDE_OF_PSEUDO_STANDARD_PARALLEL,
            78.5_f64.to_radians(),
        ),
        (
            PARAMETER_SCALE_FACTOR_ON_PSEUDO_STANDARD_PARALLEL,
            setup.scale_factor,
        ),
        (PARAMETER_FALSE_EASTING, setup.origin.x0),
        (PARAMETER_FALSE_NORTHING, setup.origin.y0),
    ];
    let bessel = proj_named_ellipsoid("bessel")
        .ok_or_else(|| unported(step, "ellps.cpp has no bessel ellipsoid"))?;
    let projection = match krovak_axes(step) {
        KrovakAxes::WestingSouthing => czech_krovak(method_code, &parameters, &bessel),
        KrovakAxes::EastingNorthing => from_epsg_method(method_code, &parameters, &bessel),
    }
    .map_err(|error| match error {
        Error::Proj { code, reason } => refused_with(step, code, &reason),
        other => unported(step, &other.to_string()),
    })?;
    let projection = KrovakFromProjString {
        projection,
        x0: setup.origin.x0,
        y0: setup.origin.y0,
        bessel_over_string_semi_major_axis: bessel.a / step_ellipsoid(step)?.a,
    };
    Ok(StepOperator {
        operation: StepOperation::Projection(Box::new(projection)),
        left: Radians,
        right: Projected,
    })
}

// init.cpp, fwd.cpp and inv.cpp handle these around the projection, so the projection's own definition leaves them out
const PARAMETERS_OUTSIDE_THE_CONVERSION: [&str; 9] = [
    "units",
    "to_meter",
    "vunits",
    "vto_meter",
    "pm",
    "axis",
    "lon_wrap",
    "z_0",
    "t_0",
];

// the setups of these never read the phi0 init.cpp sets from +lat_0, which io.cpp's PROJ string reader refuses for their EPSG methods
const PROJECTIONS_IGNORING_LATITUDE_OF_ORIGIN: [&str; 5] =
    ["merc", "webmerc", "cea", "eqearth", "tmerczoned"];

fn projection(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let ellipsoid = step_ellipsoid(step)?;
    if !proj_name_has_epsg_method(&step.name) {
        let projection = proj_named_projection(&step.name, &step.parameters, &ellipsoid)
            .map_err(|error| setup_failure(step, error))?;
        return Ok(StepOperator {
            left: Radians,
            right: projection.right,
            operation: StepOperation::ProjNamedProjection(projection),
        });
    }
    latitude_of_origin_and_scale(&ProjectionParameters::new(&step.parameters))
        .map_err(|error| setup_failure(step, error))?;
    // io.cpp's PROJ string reader maps the projection and its parameters to an EPSG conversion, which from_epsg_method runs on the ellipsoid ell_set.cpp gives, spherification included
    let mut definition = format!("+proj={}", step.name);
    let ignores_latitude_of_origin =
        PROJECTIONS_IGNORING_LATITUDE_OF_ORIGIN.contains(&step.name.as_str());
    let kept = step.parameters.iter().filter(|parameter| {
        let key = parameter.key.as_str();
        !PARAMETERS_OUTSIDE_THE_CONVERSION.contains(&key)
            && !SPHERIFICATION_PARAMETERS.contains(&key)
            && !(ignores_latitude_of_origin && key == "lat_0")
    });
    for parameter in kept {
        append_parameter(&mut definition, parameter);
    }
    let suppressed = PARAMETERS_SUPPRESSING_DEFAULT_ELLIPSOID
        .iter()
        .any(|key| step.has(key));
    if !suppressed {
        definition.push_str(" +ellps=GRS80");
    }
    let crs =
        Crs::from_proj_string(&definition).map_err(|error| unported(step, &error.to_string()))?;
    let projected = match crs {
        Crs::Projected(projected) => projected,
        other => {
            return Err(unported(
                step,
                &format!("{definition} reads as {}, not a projection", other.name()),
            ));
        }
    };
    let method = method_code(&projected.conversion.method)?;
    // the PROJ setups of these methods refuse the definitions from_epsg_method refuses
    let projection = conversion_projection(&projected.conversion, &method, &ellipsoid)
        .map_err(|error| refused(step, &error.reason))?;
    Ok(StepOperator {
        operation: StepOperation::Projection(projection),
        left: Radians,
        right: Projected,
    })
}

fn cart(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    // geocent.cpp runs cart.cpp in fwd_finalize and inv_prepare, around the units of the step
    let conversion = GeocentricConversion::new(&step_ellipsoid(step)?)
        .map_err(|error| refused(step, &error.to_string()))?;
    Ok(StepOperator {
        operation: StepOperation::Cart(conversion),
        left: Radians,
        right: Cartesian,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HelmertConvention {
    PositionVector,
    CoordinateFrame,
}

fn helmert_convention(
    step: &PipelineStep,
    required: bool,
) -> Result<HelmertConvention, NotExecutable> {
    // helmert.cpp read_convention reads +convention only for rotation terms, and then refuses +towgs84 with coordinate_frame
    let convention = match step.value("convention") {
        Some("position_vector") => HelmertConvention::PositionVector,
        Some("coordinate_frame") => HelmertConvention::CoordinateFrame,
        Some(_) if required => {
            return Err(refused(
                step,
                "helmert: invalid value for 'convention' argument",
            ));
        }
        None if required => {
            return Err(refused_with(
                step,
                ProjErrorCode::InvalidOpMissingArg,
                "helmert: missing 'convention' argument",
            ));
        }
        _ => HelmertConvention::CoordinateFrame,
    };
    if required && convention == HelmertConvention::CoordinateFrame && step.has("towgs84") {
        return Err(refused(
            step,
            "helmert: towgs84 should only be used with convention=position_vector",
        ));
    }
    Ok(convention)
}

const HELMERT_RATE_KEYS: [&str; 7] = ["dx", "dy", "dz", "drx", "dry", "drz", "ds"];

fn helmert_parameters(step: &PipelineStep) -> Result<Vec<(u32, f64)>, NotExecutable> {
    // helmert.cpp reads rotations in arc-seconds and the scale difference in parts per million
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    Ok(vec![
        (8605, value("x")?),
        (8606, value("y")?),
        (8607, value("z")?),
        (8608, value("rx")? * ARC_SECOND_TO_RADIAN),
        (8609, value("ry")? * ARC_SECOND_TO_RADIAN),
        (8610, value("rz")? * ARC_SECOND_TO_RADIAN),
        (8611, value("s")? * 1e-6),
    ])
}

fn helmert_values(step: &PipelineStep) -> Result<[f64; 7], NotExecutable> {
    // helmert.cpp reads x, y, z, rx, ry, rz and s, with +towgs84 in place of the first six, and of s when +s is not given
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    let mut values = if step.has("towgs84") {
        towgs84_values(step)?
    } else {
        [
            value("x")?,
            value("y")?,
            value("z")?,
            value("rx")?,
            value("ry")?,
            value("rz")?,
            0.0,
        ]
    };
    if let Some(scale) = number(step, "s")? {
        values[6] = scale;
    }
    Ok(values)
}

fn helmert_rotates(step: &PipelineStep, rotation: [f64; 3]) -> Result<bool, NotExecutable> {
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    let rotation_rates = [value("drx")?, value("dry")?, value("drz")?];
    Ok(rotation
        .iter()
        .chain(&rotation_rates)
        .any(|angle| *angle != 0.0))
}

fn planar_helmert(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    // helmert.cpp's four parameter form for +theta works on projected coordinates and takes +s as the scale factor itself
    let [x, y, _, rx, ry, rz, _] = helmert_values(step)?;
    helmert_convention(step, helmert_rotates(step, [rx, ry, rz])?)?;
    let scale_factor = number(step, "s")?.unwrap_or(1.0);
    if scale_factor == 0.0 || scale_factor <= -1.0e6 {
        return Err(refused(step, "helmert: invalid value for s."));
    }
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    Ok(StepOperator {
        operation: StepOperation::PlanarHelmert(PlanarHelmert {
            translation: [x, y],
            rotation_radians: value("theta")? * ARC_SECOND_TO_RADIAN,
            rotation_radians_per_year: value("dtheta")? * ARC_SECOND_TO_RADIAN,
            scale_factor,
            scale_factor_per_year: value("ds")?,
            reference_epoch: value("t_epoch")?,
        }),
        left: Projected,
        right: Projected,
    })
}

fn geocentric_helmert(step: &PipelineStep) -> Result<Helmert, NotExecutable> {
    // helmert.cpp rotates by the small angle formula without +exact, and evaluates rates per year from t_epoch
    let [x, y, z, rx, ry, rz, scale] = helmert_values(step)?;
    let rotates = helmert_rotates(step, [rx, ry, rz])?;
    let convention = helmert_convention(step, rotates)?;
    let has_rates = HELMERT_RATE_KEYS.iter().any(|key| step.has(key));
    let method_code = match (convention, has_rates) {
        (HelmertConvention::CoordinateFrame, false) => METHOD_COORDINATE_FRAME_GEOCENTRIC,
        (HelmertConvention::PositionVector, false) => METHOD_POSITION_VECTOR_GEOCENTRIC,
        (HelmertConvention::CoordinateFrame, true) => {
            METHOD_TIME_DEPENDENT_COORDINATE_FRAME_GEOCENTRIC
        }
        (HelmertConvention::PositionVector, true) => {
            METHOD_TIME_DEPENDENT_POSITION_VECTOR_GEOCENTRIC
        }
    };
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    let mut parameters = vec![
        (8605, x),
        (8606, y),
        (8607, z),
        (8608, rx * ARC_SECOND_TO_RADIAN),
        (8609, ry * ARC_SECOND_TO_RADIAN),
        (8610, rz * ARC_SECOND_TO_RADIAN),
        (8611, scale * 1e-6),
    ];
    if has_rates {
        parameters.extend([
            (1040, value("dx")? / SECONDS_PER_YEAR),
            (1041, value("dy")? / SECONDS_PER_YEAR),
            (1042, value("dz")? / SECONDS_PER_YEAR),
            (
                1043,
                value("drx")? * ARC_SECOND_TO_RADIAN / SECONDS_PER_YEAR,
            ),
            (
                1044,
                value("dry")? * ARC_SECOND_TO_RADIAN / SECONDS_PER_YEAR,
            ),
            (
                1045,
                value("drz")? * ARC_SECOND_TO_RADIAN / SECONDS_PER_YEAR,
            ),
            (1046, value("ds")? * 1e-6 / SECONDS_PER_YEAR),
            (1047, value("t_epoch")? * SECONDS_PER_YEAR),
        ]);
    }
    let helmert = geocentric_transformation_from_epsg_method(method_code, &parameters)
        .map_err(|error| refused(step, &error.to_string()))?;
    // helmert.cpp builds the exact rotation matrix for +exact in either convention, at the time of the point
    if step.has("exact") && rotates {
        return Ok(helmert.with_exact_rotation());
    }
    Ok(helmert)
}

fn helmert(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    if step.has("transpose") {
        return Err(refused(
            step,
            "helmert: 'transpose' argument is no longer valid. Use convention=position_vector/coordinate_frame",
        ));
    }
    if step.has("theta") {
        return planar_helmert(step);
    }
    let has_rates = HELMERT_RATE_KEYS.iter().any(|key| step.has(key));
    let reference_epoch = number(step, "t_epoch")?.unwrap_or(0.0);
    Ok(StepOperator {
        operation: StepOperation::Helmert {
            helmert: Box::new(geocentric_helmert(step)?),
            reference_epoch: has_rates.then_some(reference_epoch),
        },
        left: Cartesian,
        right: Cartesian,
    })
}

fn molodensky_badekas(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    // helmert.cpp's molobadekas reads +convention whatever its rotations, and its reference point as px, py and pz
    if step.has("exact") {
        return Err(unported(step, "+exact is not ported"));
    }
    let method_code = match helmert_convention(step, true)? {
        HelmertConvention::PositionVector => METHOD_MOLODENSKY_BADEKAS_POSITION_VECTOR_GEOCENTRIC,
        HelmertConvention::CoordinateFrame => METHOD_MOLODENSKY_BADEKAS_COORDINATE_FRAME_GEOCENTRIC,
    };
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    let mut parameters = helmert_parameters(step)?;
    parameters.extend([
        (8617, value("px")?),
        (8618, value("py")?),
        (8667, value("pz")?),
    ]);
    let helmert = geocentric_transformation_from_epsg_method(method_code, &parameters)
        .map_err(|error| refused(step, &error.to_string()))?;
    Ok(StepOperator {
        operation: StepOperation::Helmert {
            helmert: Box::new(helmert),
            reference_epoch: None,
        },
        left: Cartesian,
        right: Cartesian,
    })
}

fn grids_parameter(step: &PipelineStep) -> Result<&str, NotExecutable> {
    step.value("grids").ok_or_else(|| {
        refused_with(
            step,
            ProjErrorCode::InvalidOpMissingArg,
            "+grids parameter missing.",
        )
    })
}

fn single_grid(step: &PipelineStep) -> Result<&str, NotExecutable> {
    let grids = grids_parameter(step)?;
    if is_grid_list(grids) {
        return Err(unported(step, "a list of grids is not ported"));
    }
    Ok(grids)
}

fn grid_shift(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let grids = grids_parameter(step)?;
    let interpolation = match step.value("interpolation") {
        None => None,
        Some("bilinear") => Some(GridInterpolation::Bilinear),
        Some("biquadratic") => Some(GridInterpolation::Biquadratic),
        Some(_) => return Err(refused(step, "Unsupported value for +interpolation.")),
    };
    let height_offset = if step.has("no_z_transform") {
        HeightOffset::Skipped
    } else {
        HeightOffset::Applied
    };
    let grid_shift =
        proj_grid_shift(grids, height_offset, interpolation).map_err(grid_not_executable)?;
    // gridshift.cpp checks +coord_type against the grids it opened
    match step.value("coord_type") {
        None | Some("projected") if grid_shift.is_projected => {}
        None | Some("geographic") if !grid_shift.is_projected => {}
        Some("projected") => {
            return Err(refused(
                step,
                "+coord_type=projected specified, but the grid is known to not be projected",
            ));
        }
        Some("geographic") => {
            return Err(refused(
                step,
                "+coord_type=geographic specified, but the grid is known to be projected",
            ));
        }
        _ => {
            return Err(refused(
                step,
                "Unsupported value for +coord_type: valid values are 'geographic' or 'projected'",
            ));
        }
    }
    // gridshift.cpp sets radians or projected units from gKnownGrids, which io.cpp createFromPROJString fills before proj_create builds the step again
    let units = if grid_shift.is_projected {
        Projected
    } else {
        Radians
    };
    Ok(StepOperator {
        operation: StepOperation::GridShift(grid_shift.transformation),
        left: units,
        right: units,
    })
}

fn final_epoch(step: &PipelineStep) -> Result<f64, NotExecutable> {
    // param.cpp pj_parse_t_final gives 0 without +t_final, and the current decimal year for +t_final=now
    match step.value("t_final") {
        None => Ok(0.0),
        Some("now") => decimal_year_now().map_err(|error| refused(step, &error)),
        Some(text) => parsed_number(step, "t_final", text),
    }
}

fn restricted_in_time(
    step: &PipelineStep,
    operation: StepOperation,
) -> Result<StepOperation, NotExecutable> {
    // hgridshift.cpp and vgridshift.cpp shift every point unless +t_epoch and +t_final are both set and not 0
    let epoch = number(step, "t_epoch")?.unwrap_or(0.0);
    let final_epoch = final_epoch(step)?;
    if epoch == 0.0 || final_epoch == 0.0 {
        return Ok(operation);
    }
    Ok(StepOperation::TimeRestricted {
        operation: Box::new(operation),
        epoch,
        final_epoch,
    })
}

fn horizontal_grid_shift(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let grids = grids_parameter(step)?;
    // horizontal_shift_grid serves hgridshift.cpp's NTv1, NTv2, CTable2 and GeoTIFF grids and grid lists through the NTv2 method
    let transformation = grid_transformation_from_epsg_method(
        METHOD_NTV2,
        &[(PARAMETER_LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE, grids)],
        &Ellipsoid::GRS80,
        &Ellipsoid::GRS80,
        None,
    )
    .map_err(grid_not_executable)?;
    Ok(StepOperator {
        operation: restricted_in_time(step, StepOperation::GridShift(transformation))?,
        left: Radians,
        right: Radians,
    })
}

fn vertical_grid_shift(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    // vgridshift.cpp multiplies by -1 unless +multiplier says otherwise
    let multiplier = number(step, "multiplier")?.unwrap_or(-1.0);
    let shift = proj_vertical_grid_shift(grids_parameter(step)?, multiplier)
        .map_err(grid_not_executable)?;
    Ok(StepOperator {
        operation: restricted_in_time(step, StepOperation::VerticalGridShift(shift))?,
        left: Radians,
        right: Radians,
    })
}

fn deformation(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    // deformation.cpp opens its grids before it reads +dt or +t_epoch, which exclude each other, and its cart step inherits the step's ellipsoid
    let ellipsoid = step_ellipsoid(step)?;
    let grids = match (
        step.has("grids"),
        step.value("xy_grids"),
        step.value("z_grids"),
    ) {
        (true, _, _) => velocity_grids(single_grid(step)?),
        (false, Some(horizontal), Some(vertical)) => {
            horizontal_and_vertical_velocity_grids(horizontal, vertical)
        }
        _ => {
            return Err(refused_with(
                step,
                ProjErrorCode::InvalidOpMissingArg,
                "Either +grids or (+xy_grids and +z_grids) should be specified.",
            ));
        }
    }
    .map_err(grid_not_executable)?;
    if step.has("t_obs") {
        return Err(refused_with(
            step,
            ProjErrorCode::InvalidOpMissingArg,
            "+t_obs parameter is deprecated. Use +dt instead.",
        ));
    }
    let time = match (number(step, "dt")?, number(step, "t_epoch")?) {
        (Some(years), None) => DeformationTime::Elapsed(years),
        (None, Some(epoch)) => DeformationTime::SinceEpoch(epoch),
        (Some(_), Some(_)) => {
            return Err(refused_with(
                step,
                ProjErrorCode::InvalidOpMutuallyExclusiveArgs,
                "+dt or +t_epoch are mutually exclusive.",
            ));
        }
        (None, None) => {
            return Err(refused_with(
                step,
                ProjErrorCode::InvalidOpMissingArg,
                "either +dt or +t_epoch needs to be set.",
            ));
        }
    };
    let shift = VelocityGridShift::new(grids, &ellipsoid, time).map_err(grid_not_executable)?;
    Ok(StepOperator {
        operation: StepOperation::Deformation(shift),
        left: Cartesian,
        right: Cartesian,
    })
}

fn geocentric_translation(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let grid_reference = match step.value("grid_ref") {
        None | Some("input_crs") => InterpolationCrs::Source,
        Some("output_crs") => InterpolationCrs::Target,
        Some(_) => return Err(refused(step, "unusupported value for grid_ref")),
    };
    let file_name = single_grid(step)?;
    let multiplier = number(step, "multiplier")?.unwrap_or(1.0);
    let grids = proj_geocentric_translation_grid(
        file_name,
        &step_ellipsoid(step)?,
        grid_reference,
        multiplier,
    )
    .map_err(grid_not_executable)?;
    Ok(StepOperator {
        operation: StepOperation::GeocentricTranslationGrid(grids),
        left: Cartesian,
        right: Cartesian,
    })
}

fn deformation_model(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    // defmodel.cpp reads its master file from +model, on the step's ellipsoid
    let file_name = step.value("model").ok_or_else(|| {
        refused_with(
            step,
            ProjErrorCode::InvalidOpMissingArg,
            "+model= should be specified.",
        )
    })?;
    let model = crate::horizontal_shift_grid::deformation_model(file_name, &step_ellipsoid(step)?)
        .map_err(grid_not_executable)?;
    // defmodel.cpp runs in radians on a geographic definition CRS and in projected units otherwise
    let units = if model.is_geographic() {
        Radians
    } else {
        Projected
    };
    Ok(StepOperator {
        operation: StepOperation::DeformationModel(Box::new(model)),
        left: units,
        right: units,
    })
}

fn tin_shift(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let file_name = step.value("file").ok_or_else(|| {
        refused_with(
            step,
            ProjErrorCode::InvalidOpMissingArg,
            "+file= should be specified.",
        )
    })?;
    let registered =
        crate::horizontal_shift_grid::tin_shift(file_name).map_err(grid_not_executable)?;
    Ok(StepOperator {
        operation: StepOperation::TinShift {
            tin: registered.tin,
            reversed: registered.file_applies_in_reverse,
        },
        left: Whatever,
        right: Whatever,
    })
}

fn geographic_offsets(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    // affine.cpp's geogoffset reads +dlon and +dlat in arc-seconds and +dh in metres
    let value = |key: &str| Ok::<f64, NotExecutable>(number(step, key)?.unwrap_or(0.0));
    let parameters = [
        (
            PARAMETER_LATITUDE_OFFSET,
            value("dlat")? * ARC_SECOND_TO_RADIAN,
        ),
        (
            PARAMETER_LONGITUDE_OFFSET,
            value("dlon")? * ARC_SECOND_TO_RADIAN,
        ),
        (PARAMETER_VERTICAL_OFFSET, value("dh")?),
    ];
    let transformation = transformation_from_epsg_method(
        METHOD_GEOGRAPHIC3D_OFFSETS,
        &parameters,
        &Ellipsoid::GRS80,
        &Ellipsoid::GRS80,
    )
    .map_err(|error| refused(step, &error.to_string()))?;
    Ok(StepOperator {
        operation: StepOperation::GridShift(transformation),
        left: Radians,
        right: Radians,
    })
}

fn step_operator(step: &PipelineStep) -> Result<StepOperator, NotExecutable> {
    let unitless = |operation: StepOperation| StepOperator {
        operation,
        left: Whatever,
        right: Whatever,
    };
    Ok(match step.name.as_str() {
        "axisswap" => axis_swap(step)?,
        "unitconvert" => unit_convert(step)?,
        "affine" => unitless(StepOperation::Affine(affine::affine(step)?)),
        "push" => unitless(StepOperation::Push(coordinate_indices(step))),
        "pop" => unitless(StepOperation::Pop(coordinate_indices(step))),
        "set" => unitless(set_values(step)?),
        "noop" => unitless(StepOperation::Noop),
        "latlong" | "longlat" | "latlon" | "lonlat" => StepOperator {
            operation: StepOperation::LongitudeLatitude,
            left: Radians,
            right: Radians,
        },
        "cart" | "geocent" => cart(step)?,
        "geoc" => StepOperator {
            operation: StepOperation::GeocentricLatitude(GeocentricLatitude {
                es: step_ellipsoid(step)?.e2(),
            }),
            left: Radians,
            right: Radians,
        },
        "topocentric" => StepOperator {
            operation: StepOperation::Topocentric(topocentric::topocentric(step)?),
            left: Cartesian,
            right: Cartesian,
        },
        "helmert" => helmert(step)?,
        "molobadekas" => molodensky_badekas(step)?,
        "molodensky" => StepOperator {
            operation: StepOperation::Molodensky(molodensky::molodensky(step)?),
            left: Radians,
            right: Radians,
        },
        "vertoffset" => StepOperator {
            operation: StepOperation::VerticalOffset(vertical_offset::vertical_offset(step)?),
            left: Radians,
            right: Radians,
        },
        "krovak" => krovak(step, METHOD_KROVAK_NORTH_ORIENTATED)?,
        "mod_krovak" => krovak(step, METHOD_KROVAK_MODIFIED_NORTH_ORIENTATED)?,
        "nzmg" => StepOperator {
            operation: StepOperation::Projection(new_zealand_map_grid(&step_ellipsoid(step)?)),
            left: Radians,
            right: Projected,
        },
        // tmerc.cpp's utm setup refuses a sphere and a zone that is not all digits, which the EPSG conversion io.cpp reads does not
        "utm" => transverse_mercator_step(step)?,
        "tmerc" if chooses_transverse_mercator_algorithm(step) => transverse_mercator_step(step)?,
        "stere" if !is_polar_stereographic(step) => stereographic_step(step)?,
        "omerc" if is_oblique_mercator_without_epsg_method(step) => oblique_mercator_step(step)?,
        "gridshift" => grid_shift(step)?,
        "hgridshift" => horizontal_grid_shift(step)?,
        "vgridshift" => vertical_grid_shift(step)?,
        "deformation" => deformation(step)?,
        "xyzgridshift" => geocentric_translation(step)?,
        "defmodel" => deformation_model(step)?,
        "tinshift" => tin_shift(step)?,
        "geogoffset" => geographic_offsets(step)?,
        _ => projection(step)?,
    })
}

fn compiled(step: &PipelineStep) -> Result<CompiledStep, NotExecutable> {
    let step = with_datum_parameters(step)?;
    let datum_shift = Cs2csDatumShift::new(&step)?;
    let without_datum = without_datum_parameters(&step);
    // helmert.cpp reads +towgs84 as its own terms as well
    let operator_step = if step.name == "helmert" {
        &step
    } else {
        &without_datum
    };
    let StepOperator {
        operation,
        left,
        right,
    } = step_operator(operator_step)?;
    let common = common_parameters(&without_datum, &operation)?;
    Ok(CompiledStep {
        operation,
        inverted: step.inverted,
        omit_forward: step.has("omit_fwd"),
        omit_inverse: step.has("omit_inv"),
        left,
        right,
        common,
        datum_shift,
    })
}

fn with_resolved_units(mut steps: Vec<CompiledStep>) -> Result<Vec<CompiledStep>, NotExecutable> {
    // pipeline.cpp gives a step with WHATEVER units the units of its right neighbour, then of its left neighbour, and refuses neighbours whose units differ
    let is_unitless = |step: &CompiledStep| step.left == Whatever && step.right == Whatever;
    for index in (0..steps.len().saturating_sub(1)).rev() {
        let (input, output) = (
            steps[index + 1].input_units(),
            steps[index + 1].output_units(),
        );
        if is_unitless(&steps[index]) && (input != output || input != Whatever) {
            steps[index].left = input;
            steps[index].right = input;
        }
    }
    for index in 1..steps.len() {
        let (input, output) = (
            steps[index - 1].input_units(),
            steps[index - 1].output_units(),
        );
        if is_unitless(&steps[index]) && (input != output || output != Whatever) {
            steps[index].left = output;
            steps[index].right = output;
        }
    }
    for (index, pair) in steps.windows(2).enumerate() {
        let (output, input) = (pair[0].output_units(), pair[1].input_units());
        if output != Whatever && input != Whatever && output != input {
            return Err(NotExecutable {
                kind: NotExecutableKind::Refused(ProjErrorCode::InvalidOpWrongSyntax),
                reason: format!(
                    "Pipeline: Mismatched units between step {} and {}",
                    index + 1,
                    index + 2
                ),
            });
        }
    }
    Ok(steps)
}

fn top_level_ellipsoid(
    is_pipeline: bool,
    steps: &[PipelineStep],
    global_parameters: &[StepParameter],
) -> Result<Ellipsoid, NotExecutable> {
    // dist.cpp proj_lp_dist measures on the PJ's ellipsoid, which pipeline.cpp set_ellipsoid reads from the parameters before the first +step
    let pipeline = PipelineStep {
        name: "pipeline".to_string(),
        inverted: false,
        parameters: global_parameters.to_vec(),
    };
    let step = match steps {
        [single] if !is_pipeline => single,
        _ => &pipeline,
    };
    let ellipsoid = step_ellipsoid(step)?;
    GeocentricConversion::new(&ellipsoid).map_err(|error| refused(step, &error.to_string()))?;
    Ok(ellipsoid)
}

struct GlobalParameters {
    text_without_them: String,
    parameters: Vec<StepParameter>,
}

fn global_parameters(text: &str, words: &[String]) -> Result<GlobalParameters, NotExecutable> {
    // io.cpp PROJStringSyntaxParser keeps the words of a pipeline before its first +step, other than +inv and +proj=pipeline, as parameters pipeline.cpp gives every step
    if !words.iter().any(|word| word == "proj=pipeline") {
        return Ok(GlobalParameters {
            text_without_them: text.to_string(),
            parameters: Vec::new(),
        });
    }
    let first_step = words
        .iter()
        .position(|word| word == "step")
        .unwrap_or(words.len());
    let mut text_without_them = String::new();
    let mut parameters = Vec::new();
    for (index, word) in words.iter().enumerate() {
        if word.contains(char::is_whitespace) {
            return Err(NotExecutable::unported(format!(
                "quoted value {word} is not ported"
            )));
        }
        let global = index < first_step
            && word != "proj=pipeline"
            && word != "inv"
            && !word.starts_with("title=");
        if !global {
            text_without_them.push_str(" +");
            text_without_them.push_str(word);
            continue;
        }
        if word.starts_with("proj=") || word.starts_with("o_proj=") {
            return Err(NotExecutable {
                kind: NotExecutableKind::Refused(ProjErrorCode::InvalidOpWrongSyntax),
                reason: "Pipeline: proj= operator before first step not allowed".to_string(),
            });
        }
        let (key, value) = word.split_once('=').unwrap_or((word.as_str(), ""));
        parameters.push(StepParameter {
            key: key.to_string(),
            value: value.to_string(),
        });
    }
    Ok(GlobalParameters {
        text_without_them,
        parameters,
    })
}

mod init_expansion;

// io.cpp PROJStringSyntaxParser names a step by its +init= as by a +proj=
const INIT_STEP_NAME_PREFIX: &str = "init=";

fn init_steps_named_as_proj_steps(words: Vec<String>) -> Result<Vec<String>, NotExecutable> {
    // io.cpp PROJStringFormatter::toString writes a step named by its +init= as one step, which pipeline.cpp expands when it builds the step
    if !words
        .iter()
        .any(|word| word.starts_with(INIT_STEP_NAME_PREFIX))
    {
        return Ok(words);
    }
    if !words.iter().any(|word| word == "proj=pipeline") {
        return Err(NotExecutable::unported(
            "+init= outside a pipeline reads as a CRS, which is not ported".to_string(),
        ));
    }
    for (index, step_words) in words.split(|word| word == "step").enumerate() {
        let init_count = step_words
            .iter()
            .filter(|word| word.starts_with(INIT_STEP_NAME_PREFIX))
            .count();
        let name_count = init_count
            + step_words
                .iter()
                .filter(|word| word.starts_with("proj="))
                .count();
        if init_count > 0 && (index == 0 || name_count > 1) {
            return Err(NotExecutable::unported(
                "+init= before the first +step or beside another +init= or +proj= is not ported"
                    .to_string(),
            ));
        }
    }
    Ok(words
        .into_iter()
        .map(|word| {
            if word.starts_with(INIT_STEP_NAME_PREFIX) {
                format!("proj={word}")
            } else {
                word
            }
        })
        .collect())
}

fn expanded_init_step(step: PipelineStep) -> Result<PipelineStep, NotExecutable> {
    let Some(init) = step
        .name
        .strip_prefix(INIT_STEP_NAME_PREFIX)
        .map(str::to_string)
    else {
        return Ok(step);
    };
    let expansion = init_expansion::init_expansion(&step, &init)?;
    let crs_steps =
        parse_pipeline(&expansion).map_err(|error| unported(&step, &error.to_string()))?;
    let [crs_step]: [PipelineStep; 1] = crs_steps
        .try_into()
        .map_err(|_| unported(&step, &format!("{expansion} is not one step")))?;
    // init.cpp pj_expand_init_internal appends the expansion after the step's own parameters and the pipeline's, so pj_param finds those first
    let mut parameters = step.parameters;
    parameters.extend(crs_step.parameters);
    Ok(PipelineStep {
        name: crs_step.name,
        inverted: step.inverted,
        parameters,
    })
}

impl ProjPipeline {
    pub fn new(text: &str) -> Result<Self, Error> {
        // c_api.cpp proj_create builds the operation an OGC URN names, and pj_obj_create runs the PROJ string exportToPROJString writes for it
        let is_urn = text
            .trim_start()
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("urn:"));
        if is_urn {
            let operation = create_coordinate_operation_from_urn(text)?;
            return Self::new(&super::proj_string_text(&operation)?);
        }
        // projicio's own unported operators raise OperationNotExecutable, and definitions PROJ refuses raise its error code
        let not_executable = |error: NotExecutable| match error.kind {
            NotExecutableKind::Refused(code) => Error::Proj {
                code,
                reason: format!("{text}: {}", error.reason),
            },
            // grids.cpp sets this error code for a grid it cannot open or read
            NotExecutableKind::MissingGrid => Error::Proj {
                code: ProjErrorCode::InvalidOpFileNotFoundOrInvalid,
                reason: format!("{text}: {}", error.reason),
            },
            NotExecutableKind::NoProjImplementation => Error::Factory {
                kind: "PROJ string operation",
                code: text.to_string(),
                reason: error.reason,
            },
            NotExecutableKind::Unported => error.into_error(text),
        };
        let words = init_steps_named_as_proj_steps(words(text)?).map_err(not_executable)?;
        let globals = global_parameters(text, &words).map_err(not_executable)?;
        let parsed = parse_pipeline(&globals.text_without_them)?;
        if parsed.is_empty() {
            return Err(Error::Proj {
                code: ProjErrorCode::InvalidOpWrongSyntax,
                reason: format!("{text}: a pipeline needs a +step"),
            });
        }
        // c_api.cpp pj_obj_create runs the PROJ string io.cpp PROJStringFormatter::toString writes
        let executed_text = written(parsed);
        let mut executed = parse_pipeline(&executed_text)?;
        for step in &mut executed {
            step.parameters.extend(globals.parameters.iter().cloned());
        }
        let executed = executed
            .into_iter()
            .map(expanded_init_step)
            .collect::<Result<Vec<_>, _>>()
            .map_err(not_executable)?;
        let steps = executed
            .iter()
            .map(compiled)
            .collect::<Result<Vec<_>, _>>()
            .map_err(not_executable)?;
        let ellipsoid = top_level_ellipsoid(
            executed_text.starts_with("+proj=pipeline"),
            &executed,
            &globals.parameters,
        )
        .map_err(not_executable)?;
        Ok(Self {
            steps: with_resolved_units(steps).map_err(not_executable)?,
            ellipsoid,
        })
    }

    pub(super) fn compile(proj_string: &str) -> Result<Self, NotExecutable> {
        let steps = parse_pipeline(proj_string)
            .map_err(|error| NotExecutable::unported(error.to_string()))?;
        let ellipsoid = top_level_ellipsoid(proj_string.contains("proj=pipeline"), &steps, &[])?;
        let compiled_steps = steps.iter().map(compiled).collect::<Result<_, _>>()?;
        Ok(Self {
            steps: with_resolved_units(compiled_steps)?,
            ellipsoid,
        })
    }

    pub(super) fn run(&self, native: [f64; 3], epoch: Option<f64>) -> Result<[f64; 3], Error> {
        let [x, y, z, _] = self.forward([
            native[0],
            native[1],
            native[2],
            epoch.unwrap_or(f64::INFINITY),
        ])?;
        Ok([x, y, z])
    }

    pub fn forward(&self, point: [f64; 4]) -> Result<[f64; 4], Error> {
        // trans.cpp proj_trans answers NaN in every coordinate of a point with a NaN, without running the operation
        if has_nan(&point) {
            return Ok([f64::NAN; 4]);
        }
        // pipeline.cpp pipeline_forward_4d, with its four stacks of the push and pop steps
        let mut stacks: [Vec<f64>; 4] = Default::default();
        let mut point = point;
        for step in self.steps.iter().filter(|step| !step.omit_forward) {
            point = if step.inverted {
                step.inverse(point, &mut stacks)?
            } else {
                step.forward(point, &mut stacks)?
            };
        }
        Ok(point)
    }

    pub fn inverse(&self, point: [f64; 4]) -> Result<[f64; 4], Error> {
        if has_nan(&point) {
            return Ok([f64::NAN; 4]);
        }
        // pipeline.cpp pipeline_reverse_4d
        let mut stacks: [Vec<f64>; 4] = Default::default();
        let mut point = point;
        for step in self.steps.iter().rev().filter(|step| !step.omit_inverse) {
            point = if step.inverted {
                step.forward(point, &mut stacks)?
            } else {
                step.inverse(point, &mut stacks)?
            };
        }
        Ok(point)
    }

    pub fn input_units(&self) -> CoordinateUnits {
        self.steps
            .first()
            .map_or(Whatever, CompiledStep::input_units)
    }

    pub fn output_units(&self) -> CoordinateUnits {
        self.steps
            .last()
            .map_or(Whatever, CompiledStep::output_units)
    }

    pub fn ellipsoid(&self) -> Ellipsoid {
        self.ellipsoid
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
            StepOperation::AxisSwap(axis_swap) if forward => Ok(axis_swap.forward(point)),
            StepOperation::AxisSwap(axis_swap) => Ok(axis_swap.inverse(point)),
            StepOperation::UnitConvert {
                horizontal_factor,
                vertical_factor,
                time,
            } if forward => Ok([
                x * horizontal_factor,
                y * horizontal_factor,
                z * vertical_factor,
                time.forward(t)?,
            ]),
            StepOperation::UnitConvert {
                horizontal_factor,
                vertical_factor,
                time,
            } => Ok([
                x / horizontal_factor,
                y / horizontal_factor,
                z / vertical_factor,
                time.inverse(t)?,
            ]),
            StepOperation::Affine(affine) if forward => Ok(affine.forward(point)),
            StepOperation::Affine(affine) => affine.inverse(point),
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
            StepOperation::Noop | StepOperation::LongitudeLatitude => Ok(point),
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
            StepOperation::ProjNamedProjection(projection) if forward => {
                let projected = projection.forward(geodetic(point))?;
                Ok([projected.x, projected.y, projected.z, t])
            }
            StepOperation::ProjNamedProjection(projection) => {
                let geodetic = projection.inverse(Coord3d { x, y, z })?;
                Ok([geodetic.longitude, geodetic.latitude, geodetic.height, t])
            }
            StepOperation::Cart(conversion) if forward => {
                let geocentric = conversion.forward(geodetic(point))?;
                Ok([geocentric.x, geocentric.y, geocentric.z, t])
            }
            StepOperation::Cart(conversion) => {
                let geodetic = conversion.inverse(GeocentricCoord { x, y, z });
                Ok([geodetic.longitude, geodetic.latitude, geodetic.height, t])
            }
            StepOperation::Helmert {
                helmert,
                reference_epoch,
            } => {
                let epoch =
                    reference_epoch.map(|reference| if t == f64::INFINITY { reference } else { t });
                let geocentric = GeocentricCoord { x, y, z };
                let shifted = if forward {
                    helmert.forward(geocentric, epoch)?
                } else {
                    helmert.inverse(geocentric, epoch)?
                };
                Ok([shifted.x, shifted.y, shifted.z, t])
            }
            StepOperation::PlanarHelmert(helmert) => {
                let [x, y] = if forward {
                    helmert.forward([x, y], t)
                } else {
                    helmert.inverse([x, y], t)
                };
                Ok([x, y, z, t])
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
            StepOperation::DeformationModel(model) => {
                // defmodel.cpp refuses a point without a time
                if t == f64::INFINITY {
                    return Err(Error::Proj {
                        code: ProjErrorCode::CoordTransfmMissingTime,
                        reason: "defmodel needs a coordinate time".to_string(),
                    });
                }
                let [x, y, z] = if forward {
                    model.forward([x, y, z], t)?
                } else {
                    model.inverse([x, y, z], t)?
                };
                Ok([x, y, z, t])
            }
            StepOperation::TinShift { tin, reversed } => {
                // a file proj.db marks as reversed runs the other way
                let [x, y, z] = if forward != *reversed {
                    tin.forward([x, y, z])?
                } else {
                    tin.inverse([x, y, z])?
                };
                Ok([x, y, z, t])
            }
            StepOperation::TimeRestricted {
                operation,
                epoch,
                final_epoch,
            } => {
                // hgridshift.cpp and vgridshift.cpp shift only points before t_epoch, and none when t_final is not after t_epoch
                if t < *epoch && final_epoch > epoch {
                    operation.apply(point, forward, stacks)
                } else {
                    Ok(point)
                }
            }
            StepOperation::GeocentricLatitude(conversion) if forward => {
                Ok([x, conversion.geocentric_latitude_of(y), z, t])
            }
            StepOperation::GeocentricLatitude(conversion) => {
                Ok([x, conversion.geographic_latitude_of(y), z, t])
            }
            StepOperation::Molodensky(molodensky) if forward => molodensky.forward(point),
            StepOperation::Molodensky(molodensky) => molodensky.inverse(point),
            StepOperation::VerticalOffset(offset) if forward => Ok(offset.forward(point)),
            StepOperation::VerticalOffset(offset) => Ok(offset.inverse(point)),
            StepOperation::Topocentric(topocentric) if forward => Ok(topocentric.forward(point)),
            StepOperation::Topocentric(topocentric) => Ok(topocentric.inverse(point)),
        }
    }
}
