// adapted from PROJ src/iso19111/operation/singleoperation.cpp, conversion.cpp, coordinateoperationfactory.cpp, src/iso19111/crs.cpp and src/transformations/vertoffset.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::deformation::{crs_ellipsoid, file_parameter, vertical_anchor_epoch};
use super::{
    GeographicAxes, GeographicAxisOrder, LONGITUDE_LATITUDE, MethodCode, NotExecutable,
    geographic_axes, grid_files, grid_not_executable, longitude_latitude, parameter_measure,
};
use crate::datum_transformation::{GeocentricConversion, GeodeticCoord};
use crate::horizontal_shift_grid::{
    DeformationTime, VelocityGridShift, VerticalGridShift, velocity_grid_shift,
    vertical_grid_transformation_from_epsg_method,
};
use crate::iso19111::coordinate_operation::PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE;
use crate::iso19111::coordinate_system::{AxisDirection, VerticalCs};
use crate::iso19111::method_and_parameter_codes::{
    PARAMETER_GEOID_HEIGHT, PARAMETER_ORDINATE_1_EVAL_POINT, PARAMETER_ORDINATE_2_EVAL_POINT,
    PARAMETER_VERTICAL_OFFSET,
};
use crate::iso19111::operation::{OperationParameterValue, Transformation};
use crate::iso19111::{Criterion, Crs, ProjBasedOperation, VerticalHorizontalCrs};
use crate::projection::epsg_method::math::{adjlon, prepare_angular_input};
use crate::{Ellipsoid, Error};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct HorizontalPosition {
    axis_order: GeographicAxisOrder,
    radians_per_unit: f64,
}

impl HorizontalPosition {
    // cct converts the degrees of an angular pipeline's input to radians, longitude first
    const LONGITUDE_LATITUDE_DEGREES: Self = Self {
        axis_order: LONGITUDE_LATITUDE,
        radians_per_unit: std::f64::consts::PI / 180.0,
    };

    fn from_geographic_axes(axes: &GeographicAxes) -> Self {
        // GeographicCRS::addAngularUnitConvertAndAxisSwap converts units and order and leaves the prime meridian
        Self {
            axis_order: axes.axis_order,
            radians_per_unit: axes.radians_per_unit,
        }
    }

    fn longitude_latitude(&self, native: [f64; 3]) -> (f64, f64) {
        let [longitude, latitude] = longitude_latitude(
            self.axis_order,
            [native[0], native[1]].map(|value| value * self.radians_per_unit),
        );
        (longitude, latitude)
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum GridPosition<'a> {
    // grids are read at the horizontal coordinates of the step's CRS
    StepCrs,
    // with proj's pushOmitHorizontalConversionInVertTransformation, the vertical step runs on the coordinates of the PROJ-based operation's horizontal CRS
    ProjBased(&'a ProjBasedOperation),
    // a grid step between two vertical CRSs in a concatenated operation reads its grid at the horizontal coordinates of the geographic CRS of a step before it
    CarriedGeographic(&'a Crs),
}

impl GridPosition<'_> {
    fn resolve(
        self,
        step_position: HorizontalPosition,
    ) -> Result<HorizontalPosition, NotExecutable> {
        let proj_based = match self {
            GridPosition::StepCrs => return Ok(step_position),
            GridPosition::CarriedGeographic(crs) => {
                return Ok(HorizontalPosition::from_geographic_axes(&geographic_axes(
                    crs,
                )?));
            }
            GridPosition::ProjBased(proj_based) => proj_based,
        };
        let crs = match proj_based.horizontal_crs {
            VerticalHorizontalCrs::Interpolation => {
                proj_based.interpolation_crs.as_deref().ok_or_else(|| {
                    NotExecutable::unported(format!("{} has no interpolation CRS", proj_based.name))
                })?
            }
            VerticalHorizontalCrs::Target => [&*proj_based.target_crs, &*proj_based.source_crs]
                .into_iter()
                .find(|crs| matches!(crs, Crs::Geographic(_)))
                .ok_or_else(|| {
                    NotExecutable::unported(format!(
                        "{} runs between no geographic CRS",
                        proj_based.name
                    ))
                })?,
        };
        if !matches!(crs, Crs::Geographic(_)) {
            return Err(NotExecutable::unported(format!(
                "{} reads its vertical grid in {}, which is not a geographic CRS",
                proj_based.name,
                crs.name()
            )));
        }
        Ok(HorizontalPosition::from_geographic_axes(&geographic_axes(
            crs,
        )?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct VerticalAxis {
    metres_per_unit: f64,
    down: bool,
}

pub(super) fn vertical_axis(coordinate_system: &VerticalCs) -> VerticalAxis {
    let axis = &coordinate_system.axes[0];
    VerticalAxis {
        metres_per_unit: axis.unit.conversion_to_si,
        down: axis.direction == AxisDirection::Down,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct LinearOffset {
    pub(super) metres_per_source_unit: f64,
    pub(super) offset: f64,
    pub(super) metres_per_target_unit: f64,
}

impl LinearOffset {
    fn directed(self, inverse: bool) -> Self {
        if !inverse {
            return self;
        }
        LinearOffset {
            metres_per_source_unit: self.metres_per_target_unit,
            offset: -self.offset,
            metres_per_target_unit: self.metres_per_source_unit,
        }
    }

    fn apply(&self, height: f64) -> f64 {
        (height * self.metres_per_source_unit + self.offset) / self.metres_per_target_unit
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SlopedOffset {
    position: HorizontalPosition,
    pub(super) metres_per_source_unit: f64,
    pub(super) metres_per_target_unit: f64,
    latitude_origin: f64,
    longitude_origin: f64,
    offset: f64,
    latitude_slope: f64,
    longitude_slope: f64,
    meridian_radius: f64,
    normal_radius: f64,
}

impl SlopedOffset {
    fn at(&self, latitude: f64, longitude_from_origin: f64) -> f64 {
        // vertoffset.cpp get_forward_offset
        self.offset
            + self.latitude_slope * self.meridian_radius * (latitude - self.latitude_origin)
            + self.longitude_slope * self.normal_radius * longitude_from_origin * latitude.cos()
    }

    fn forward(&self, native: [f64; 3]) -> Result<f64, Error> {
        let (longitude, latitude) = self.position.longitude_latitude(native);
        // fwd.cpp fwd_prepare checks and wraps the input, then takes lon_0 off the longitude
        let prepared = prepare_angular_input(longitude, latitude)?;
        let longitude_from_origin = adjlon(prepared.lambda - self.longitude_origin);
        let height = native[2] * self.metres_per_source_unit;
        Ok((height + self.at(prepared.phi, longitude_from_origin)) / self.metres_per_target_unit)
    }

    fn inverse(&self, native: [f64; 3]) -> f64 {
        let (longitude, latitude) = self.position.longitude_latitude(native);
        let height = native[2] * self.metres_per_target_unit;
        // vertoffset.cpp reverse_3d takes lon_0 off without wrapping
        (height - self.at(latitude, longitude - self.longitude_origin))
            / self.metres_per_source_unit
    }
}

pub(super) enum VerticalStep {
    Scale {
        factor: f64,
    },
    Offset(LinearOffset),
    OffsetAndSlope {
        offset: SlopedOffset,
        inverse: bool,
    },
    Grid {
        position: HorizontalPosition,
        grid: VerticalGridShift,
        target_is_depth: bool,
        inverse: bool,
    },
    // singleoperation.cpp's push v_1 v_2, cart, deformation, inverse cart and pop v_1 v_2 on the interpolation CRS's ellipsoid
    Velocity {
        position: HorizontalPosition,
        cart: GeocentricConversion,
        shift: Box<VelocityGridShift>,
        inverse: bool,
    },
}

impl VerticalStep {
    pub(super) fn run(&self, native: [f64; 3]) -> Result<[f64; 3], Error> {
        let height = match self {
            VerticalStep::Scale { factor } => native[2] * factor,
            VerticalStep::Offset(offset) => offset.apply(native[2]),
            VerticalStep::OffsetAndSlope {
                offset,
                inverse: false,
            } => offset.forward(native)?,
            VerticalStep::OffsetAndSlope {
                offset,
                inverse: true,
            } => offset.inverse(native),
            VerticalStep::Grid {
                position,
                grid,
                target_is_depth,
                inverse: false,
            } => {
                let (longitude, latitude) = position.longitude_latitude(native);
                let height = grid.forward(longitude, latitude, native[2])?;
                if *target_is_depth { -height } else { height }
            }
            VerticalStep::Grid {
                position,
                grid,
                target_is_depth,
                inverse: true,
            } => {
                let (longitude, latitude) = position.longitude_latitude(native);
                let height = if *target_is_depth {
                    -native[2]
                } else {
                    native[2]
                };
                grid.inverse(longitude, latitude, height)?
            }
            VerticalStep::Velocity {
                position,
                cart,
                shift,
                inverse,
            } => {
                let (longitude, latitude) = position.longitude_latitude(native);
                let geocentric = cart.forward(GeodeticCoord {
                    longitude,
                    latitude,
                    height: native[2],
                })?;
                let shifted = if *inverse {
                    shift.inverse(geocentric, None)?
                } else {
                    shift.forward(geocentric, None)?
                };
                cart.inverse(shifted).height
            }
        };
        Ok([native[0], native[1], height])
    }
}

pub(super) fn vertical_scale(factor: f64, inverse: bool) -> Result<VerticalStep, NotExecutable> {
    if !inverse {
        return Ok(VerticalStep::Scale { factor });
    }
    // conversion.cpp Conversion::inverse refuses a zero factor
    if factor == 0.0 {
        return Err(NotExecutable::unported(
            "Change of Vertical Unit has a zero factor, which has no inverse".to_string(),
        ));
    }
    Ok(VerticalStep::Scale {
        factor: 1.0 / factor,
    })
}

fn vertical_coordinate_system(crs: &Crs) -> Option<&VerticalCs> {
    // proj's DerivedVerticalCRS is a VerticalCRS
    match crs {
        Crs::Vertical(vertical) => Some(&vertical.coordinate_system),
        Crs::DerivedVertical(derived) => Some(&derived.coordinate_system),
        _ => None,
    }
}

pub(super) fn vertical_unit_change_from_crs(
    method: &MethodCode,
    source: &Crs,
    target: &Crs,
) -> Result<VerticalStep, NotExecutable> {
    let (forward_source, forward_target) = method.forward(source, target);
    let (Some(source_vertical), Some(target_vertical)) = (
        vertical_coordinate_system(forward_source),
        vertical_coordinate_system(forward_target),
    ) else {
        return Err(NotExecutable::without_proj(format!(
            "conversion.cpp exports Change of Vertical Unit without a factor only between two vertical CRSs, not {} and {}",
            forward_source.name(),
            forward_target.name()
        )));
    };
    vertical_scale(
        vertical_axis(source_vertical).metres_per_unit
            / vertical_axis(target_vertical).metres_per_unit,
        method.inverse,
    )
}

fn vertical_pair<'a, Part>(
    source: &'a Crs,
    target: &'a Crs,
    method_name: &str,
    vertical_part: impl Fn(&'a Crs) -> Option<Part>,
) -> Result<(Part, Part), NotExecutable> {
    // singleoperation.cpp runs these methods between the vertical components of two compound CRSs with an equivalent horizontal CRS
    let (source, target) = match (source, target) {
        (Crs::Compound(source_compound), Crs::Compound(target_compound))
            if source_compound.components[0].is_equivalent_without_aliases_to(
                &target_compound.components[0],
                Criterion::Equivalent,
            ) =>
        {
            (
                &source_compound.components[1],
                &target_compound.components[1],
            )
        }
        _ => (source, target),
    };
    match (vertical_part(source), vertical_part(target)) {
        (Some(source_vertical), Some(target_vertical)) => Ok((source_vertical, target_vertical)),
        _ => Err(NotExecutable::without_proj(format!(
            "singleoperation.cpp applies {method_name} only to vertical CRSs, not {} and {}",
            source.name(),
            target.name()
        ))),
    }
}

pub(super) fn vertical_offset(
    method: &MethodCode,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
) -> Result<VerticalStep, NotExecutable> {
    let (forward_source, forward_target) = method.forward(source, target);
    let (source_vertical, target_vertical) = vertical_pair(
        forward_source,
        forward_target,
        "Vertical Offset",
        vertical_coordinate_system,
    )?;
    let offset = LinearOffset {
        metres_per_source_unit: vertical_axis(source_vertical).metres_per_unit,
        offset: parameter_measure(parameter_values, PARAMETER_VERTICAL_OFFSET)?.si_value(),
        metres_per_target_unit: vertical_axis(target_vertical).metres_per_unit,
    };
    Ok(VerticalStep::Offset(offset.directed(method.inverse)))
}

pub(super) fn constant_geoid_height(
    method: &MethodCode,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
) -> Result<VerticalStep, NotExecutable> {
    let (_, forward_target) = method.forward(source, target);
    let target_component = match forward_target {
        Crs::Compound(compound) => &compound.components[1],
        other => other,
    };
    let Crs::Vertical(target_vertical) = target_component else {
        return Err(NotExecutable::without_proj(format!(
            "singleoperation.cpp applies Geographic3D to GravityRelatedHeight only to a vertical CRS, not {}",
            forward_target.name()
        )));
    };
    // singleoperation.cpp subtracts the geoid height in the forward direction and converts no source height unit
    let offset = LinearOffset {
        metres_per_source_unit: 1.0,
        offset: -parameter_measure(parameter_values, PARAMETER_GEOID_HEIGHT)?.si_value(),
        metres_per_target_unit: vertical_axis(&target_vertical.coordinate_system).metres_per_unit,
    };
    Ok(VerticalStep::Offset(offset.directed(method.inverse)))
}

pub(super) const PARAMETER_INCLINATION_IN_LATITUDE: i32 = 8730;
pub(super) const PARAMETER_INCLINATION_IN_LONGITUDE: i32 = 8731;

pub(super) fn vertical_offset_and_slope(
    method: &MethodCode,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
    position: GridPosition<'_>,
) -> Result<VerticalStep, NotExecutable> {
    let (forward_source, forward_target) = method.forward(source, target);
    let (source_vertical, target_vertical) = vertical_pair(
        forward_source,
        forward_target,
        "Vertical Offset and Slope",
        vertical_coordinate_system,
    )?;
    let si = |code: i32| -> Result<f64, NotExecutable> {
        Ok(parameter_measure(parameter_values, code)?.si_value())
    };
    let latitude_origin = si(PARAMETER_ORDINATE_1_EVAL_POINT)?;
    // proj's pipeline gives vertoffset no ellipsoid, so pj_init's default GRS80 applies
    let ellipsoid = Ellipsoid::GRS80;
    let eccentricity_squared = ellipsoid.e2();
    let sine_origin = latitude_origin.sin();
    let one_minus_es_sine_squared = 1.0 - eccentricity_squared * (sine_origin * sine_origin);
    let offset = SlopedOffset {
        position: position.resolve(HorizontalPosition::LONGITUDE_LATITUDE_DEGREES)?,
        metres_per_source_unit: vertical_axis(source_vertical).metres_per_unit,
        metres_per_target_unit: vertical_axis(target_vertical).metres_per_unit,
        latitude_origin,
        longitude_origin: si(PARAMETER_ORDINATE_2_EVAL_POINT)?,
        offset: si(PARAMETER_VERTICAL_OFFSET)?,
        latitude_slope: si(PARAMETER_INCLINATION_IN_LATITUDE)?,
        longitude_slope: si(PARAMETER_INCLINATION_IN_LONGITUDE)?,
        meridian_radius: ellipsoid.a * (1.0 - eccentricity_squared)
            / (one_minus_es_sine_squared * one_minus_es_sine_squared.sqrt()),
        normal_radius: ellipsoid.a / one_minus_es_sine_squared.sqrt(),
    };
    Ok(VerticalStep::OffsetAndSlope {
        offset,
        inverse: method.inverse,
    })
}

pub(super) fn vertical_grid(
    method: &MethodCode,
    method_name: &str,
    parameter_values: &[OperationParameterValue],
    source: &Crs,
    target: &Crs,
    position: GridPosition<'_>,
) -> Result<VerticalStep, NotExecutable> {
    let (forward_source, forward_target) = method.forward(source, target);
    let (step_position, target_is_depth) = if matches!(forward_source, Crs::Vertical(_)) {
        // singleoperation.cpp exports VERTCON and the regular vertical grid methods as a bare vgridshift
        (HorizontalPosition::LONGITUDE_LATITUDE_DEGREES, false)
    } else {
        let source_axes = geographic_axes(forward_source)?;
        let target_vertical = forward_target.extract_vertical_crs().ok_or_else(|| {
            NotExecutable::without_proj(format!(
                "singleoperation.cpp applies {method_name} only to a target CRS that has a vertical CRS, not {}",
                forward_target.name()
            ))
        })?;
        // singleoperation.cpp reverses the height for a depth target whatever the method
        (
            HorizontalPosition::from_geographic_axes(&source_axes),
            vertical_axis(target_vertical.coordinate_system()).down,
        )
    };
    let position = position.resolve(step_position)?;
    let grid = vertical_grid_transformation_from_epsg_method(
        method.code,
        method_name,
        &grid_files(parameter_values),
    )
    .map_err(grid_not_executable)?;
    Ok(VerticalStep::Grid {
        position,
        grid,
        target_is_depth,
        inverse: method.inverse,
    })
}

pub(super) struct VerticalVelocityGrid<'a> {
    pub(super) interpolation: &'a Crs,
    pub(super) file_name: &'a str,
    pub(super) elapsed_years: f64,
}

pub(super) fn vertical_velocity_grid<'a>(
    method: &MethodCode,
    transformation: &'a Transformation,
) -> Result<VerticalVelocityGrid<'a>, NotExecutable> {
    // singleoperation.cpp Transformation::_exportToPROJString for Vertical Offset using NEU velocity grid (NTv2_Vel)
    let method_name = &transformation.method.name;
    let (forward_source, forward_target) =
        method.forward(&transformation.source_crs, &transformation.target_crs);
    let (source_vertical, target_vertical) = vertical_pair(
        forward_source,
        forward_target,
        method_name,
        |crs| match crs {
            Crs::Vertical(vertical) => Some(vertical),
            _ => None,
        },
    )?;
    let interpolation = transformation.interpolation_crs.as_deref().ok_or_else(|| {
        NotExecutable::without_proj(format!("InterpolationCRS required for {method_name}"))
    })?;
    if !matches!(interpolation, Crs::Geographic(_)) {
        return Err(NotExecutable::without_proj(format!(
            "Can apply {method_name} only to a GeographicCRS interpolation CRS"
        )));
    }
    let missing_epoch = |side: &str| {
        NotExecutable::without_proj(format!("For {method_name}, missing epoch for {side} CRS"))
    };
    let source_year =
        vertical_anchor_epoch(source_vertical).ok_or_else(|| missing_epoch("source"))?;
    let target_year =
        vertical_anchor_epoch(target_vertical).ok_or_else(|| missing_epoch("target"))?;
    let file_name = file_parameter(
        &transformation.parameter_values,
        PARAMETER_POINT_MOTION_VELOCITY_GRID_FILE,
        method_name,
    )?;
    Ok(VerticalVelocityGrid {
        interpolation,
        file_name,
        elapsed_years: target_year - source_year,
    })
}

pub(super) fn vertical_offset_by_velocity_grid(
    method: &MethodCode,
    transformation: &Transformation,
    position: GridPosition<'_>,
) -> Result<VerticalStep, NotExecutable> {
    let grid = vertical_velocity_grid(method, transformation)?;
    let ellipsoid = crs_ellipsoid(grid.interpolation)?;
    let shift = velocity_grid_shift(
        grid.file_name,
        &ellipsoid,
        DeformationTime::Elapsed(grid.elapsed_years),
    )
    .map_err(grid_not_executable)?;
    Ok(VerticalStep::Velocity {
        position: position.resolve(HorizontalPosition::LONGITUDE_LATITUDE_DEGREES)?,
        cart: GeocentricConversion::new(&ellipsoid)
            .map_err(|error| NotExecutable::unported(error.to_string()))?,
        shift: Box::new(shift),
        inverse: method.inverse,
    })
}
