// adapted from PROJ src/iso19111/crs.cpp, src/iso19111/operation/singleoperation.cpp, src/iso19111/c_api.cpp (proj_normalize_for_visualization) and src/trans.cpp (proj_trans) (MIT), see LICENSES/PROJ-MIT.txt

use std::sync::Arc;

use fearless_simd::{Level, Simd, dispatch, f64x4, prelude::*};

use crate::iso19111::common::{UnitOfMeasure, UnitType};
use crate::iso19111::coordinate_system::{
    AxisDirection, CartesianCs, CoordinateSystem, CoordinateSystemAxis, EllipsoidalCs,
};
use crate::iso19111::metadata::Identifier;
use crate::iso19111::{
    BoundCrs, CompoundCrs, Crs, DerivedEngineeringCrs, DerivedProjectedCrs, EngineeringCrs,
    GeographicCrs, ProjectedCrs,
};
use crate::operation_factory::{CandidateOperations, ProjectionLanes, axes_of_crs};
use crate::{Coord3d, Error};

#[cfg(feature = "registry")]
mod bounds;
#[cfg(feature = "registry")]
mod from_registry;
mod saved;

#[cfg(feature = "registry")]
pub use bounds::RECOMMENDED_DENSIFY_POINTS;
#[cfg(feature = "registry")]
pub use from_registry::{missing_grids, missing_grids_at};

fn in_native_order(point: Coord3d, swap_axes: bool) -> [f64; 3] {
    // CoordinateOperation::normalizeForVisualization swaps the first two axes and never the height
    let Coord3d { x, y, z } = point;
    if swap_axes { [y, x, z] } else { [x, y, z] }
}

#[inline(always)]
fn from_native_order(native: [f64; 3], swap_axes: bool) -> Coord3d {
    let [first, second, z] = native;
    let (x, y) = if swap_axes {
        (second, first)
    } else {
        (first, second)
    };
    Coord3d { x, y, z }
}

pub struct Transform {
    operations: CandidateOperations,
    swap_source_axes: bool,
    swap_target_axes: bool,
    simd_level: Option<Level>,
}

impl Transform {
    fn from_operations(operations: CandidateOperations, simd_level: Option<Level>) -> Self {
        let (source, target) = (operations.source_crs(), operations.target_crs());
        let (swap_source_axes, swap_target_axes) = axis_swaps_with_horizontal_pass_through(
            source,
            target,
            visualization_order_swaps_axes(source),
            visualization_order_swaps_axes(target),
        );
        Self {
            swap_source_axes,
            swap_target_axes,
            operations,
            simd_level,
        }
    }

    pub fn convert(&self, point: Coord3d) -> Result<Coord3d, Error> {
        let native = self
            .operations
            .convert(in_native_order(point, self.swap_source_axes))?;
        Ok(from_native_order(native, self.swap_target_axes))
    }

    pub fn convert_batch(&self, points: &[Coord3d]) -> Result<Vec<Coord3d>, Error> {
        let mut converted = points.to_vec();
        self.convert_in_place(&mut converted)?;
        Ok(converted)
    }

    pub fn convert_in_place(&self, points: &mut [Coord3d]) -> Result<(), Error> {
        if let Some(level) = self.simd_level
            && let Some(lanes) = self.operations.projection_lanes()
        {
            return dispatch!(level, simd => self.convert_in_lanes(simd, &lanes, points));
        }
        for point in points {
            *point = self.convert(*point)?;
        }
        Ok(())
    }

    #[inline(always)]
    fn convert_in_lanes<S: Simd>(
        &self,
        simd: S,
        lanes: &ProjectionLanes<'_>,
        points: &mut [Coord3d],
    ) -> Result<(), Error> {
        let mut chunks = points.chunks_exact_mut(4);
        for chunk in &mut chunks {
            let native: [[f64; 3]; 4] =
                std::array::from_fn(|lane| in_native_order(chunk[lane], self.swap_source_axes));
            let converted = lanes.run(
                simd,
                std::array::from_fn(|axis| f64x4::from_fn(simd, |lane| native[lane][axis])),
            );
            let valid = converted
                .valid
                .select(f64x4::splat(simd, 1.0), f64x4::splat(simd, 0.0));
            for (lane, point) in chunk.iter_mut().enumerate() {
                if valid.as_slice()[lane] == 0.0 {
                    *point = self.convert(*point)?;
                    continue;
                }
                *point = from_native_order(
                    converted.native.map(|axis| axis.as_slice()[lane]),
                    self.swap_target_axes,
                );
            }
        }
        for point in chunks.into_remainder() {
            *point = self.convert(*point)?;
        }
        Ok(())
    }

    pub fn convert_columns(
        &self,
        x: &mut [f64],
        y: &mut [f64],
        mut z: Option<&mut [f64]>,
    ) -> Result<(), Error> {
        let length_mismatch = |column, length| Error::ColumnLengthMismatch {
            column,
            length,
            x_length: x.len(),
        };
        if y.len() != x.len() {
            return Err(length_mismatch("y", y.len()));
        }
        if let Some(z) = z.as_deref()
            && z.len() != x.len()
        {
            return Err(length_mismatch("z", z.len()));
        }
        // POINTS_PER_BUFFER is a multiple of four so the SIMD chunks fall on the same points as in convert_in_place
        const POINTS_PER_BUFFER: usize = 4 * 64;
        let mut buffer = [Coord3d::new(0.0, 0.0, 0.0); POINTS_PER_BUFFER];
        for start in (0..x.len()).step_by(POINTS_PER_BUFFER) {
            let end = x.len().min(start + POINTS_PER_BUFFER);
            let points = &mut buffer[..end - start];
            for (offset, point) in points.iter_mut().enumerate() {
                let index = start + offset;
                let height = z.as_deref().map_or(0.0, |z| z[index]);
                *point = Coord3d::new(x[index], y[index], height);
            }
            self.convert_in_place(points)?;
            for (offset, point) in points.iter().enumerate() {
                let index = start + offset;
                x[index] = point.x;
                y[index] = point.y;
                if let Some(z) = z.as_deref_mut() {
                    z[index] = point.z;
                }
            }
        }
        Ok(())
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub fn convert_in_place_on_threads(
        &self,
        points: &mut [Coord3d],
        threads: std::num::NonZeroUsize,
    ) -> Result<(), Error> {
        let points_per_thread = points.len().div_ceil(threads.get()).max(1);
        std::thread::scope(|scope| {
            let running: Vec<_> = points
                .chunks_mut(points_per_thread)
                .map(|chunk| scope.spawn(|| self.convert_in_place(chunk)))
                .collect();
            running.into_iter().try_for_each(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
        })
    }

    pub fn source_crs(&self) -> &Crs {
        self.operations.source_crs()
    }

    pub fn target_crs(&self) -> &Crs {
        self.operations.target_crs()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Jacobian {
    pub x_per_x: f64,
    pub x_per_y: f64,
    pub x_per_z: f64,
    pub y_per_x: f64,
    pub y_per_y: f64,
    pub y_per_z: f64,
    pub z_per_x: f64,
    pub z_per_y: f64,
    pub z_per_z: f64,
}

// pj_factors' DEFAULT_H
const ANGULAR_STEP_RADIANS: f64 = 1e-5;
// the arc of ANGULAR_STEP_RADIANS on the WGS 84 equator, 63.78 metres
const LINEAR_STEP_METRES: f64 = ANGULAR_STEP_RADIANS * 6_378_137.0;

fn axis_step(crs: &Crs, unit: &UnitOfMeasure) -> Result<f64, Error> {
    match unit.unit_type {
        UnitType::Angular => Ok(ANGULAR_STEP_RADIANS / unit.conversion_to_si),
        UnitType::Linear => Ok(LINEAR_STEP_METRES / unit.conversion_to_si),
        _ => Err(Error::UnsupportedCrs(format!(
            "{} has an axis in {}, and Transform::jacobian steps only angular and linear axes",
            crs.name(),
            unit.name
        ))),
    }
}

fn native_input_steps(source: &Crs, target: &Crs) -> Result<[f64; 3], Error> {
    let source_axes = axes_of_crs(source);
    if !has_no_horizontal_axes(source) {
        return match source_axes[..] {
            // Transform::convert passes the z of a 2D CRS through as a height in metres
            [first, second] => Ok([
                axis_step(source, &first.unit)?,
                axis_step(source, &second.unit)?,
                LINEAR_STEP_METRES,
            ]),
            [first, second, third] => Ok([
                axis_step(source, &first.unit)?,
                axis_step(source, &second.unit)?,
                axis_step(source, &third.unit)?,
            ]),
            _ => Err(Error::UnsupportedCrs(format!(
                "{} has {} axes, and Transform::jacobian takes a CRS of two or three",
                source.name(),
                source_axes.len()
            ))),
        };
    }
    let height_step = axis_step(source, &source_axes[0].unit)?;
    if has_no_horizontal_axes(target) {
        // grids between two vertical CRSs take longitude and latitude in degrees
        let degrees = ANGULAR_STEP_RADIANS.to_degrees();
        return Ok([degrees, degrees, height_step]);
    }
    let target_axes = axes_of_crs(target);
    Ok([
        axis_step(target, &target_axes[0].unit)?,
        axis_step(target, &target_axes[1].unit)?,
        height_step,
    ])
}

impl Transform {
    pub fn jacobian(&self, point: Coord3d) -> Result<Jacobian, Error> {
        let candidate = self
            .operations
            .convert_choosing_candidate(in_native_order(point, self.swap_source_axes))?
            .candidate;
        let Coord3d { x, y, z } = from_native_order(
            native_input_steps(self.source_crs(), self.target_crs())?,
            self.swap_source_axes,
        );
        let steps = [x, y, z];
        let centre = [point.x, point.y, point.z];
        let converted_stencil_point = |[x, y, z]: [f64; 3]| -> Result<[f64; 3], Error> {
            let stencil_point = Coord3d { x, y, z };
            let native = self
                .operations
                .convert_with_candidate(
                    candidate,
                    in_native_order(stencil_point, self.swap_source_axes),
                )
                .map_err(|error| Error::JacobianStencilPointFailed {
                    point,
                    stencil_point,
                    source: Box::new(error),
                })?;
            let Coord3d { x, y, z } = from_native_order(native, self.swap_target_axes);
            Ok([x, y, z])
        };
        let derivatives_along = |axis: usize| -> Result<[f64; 3], Error> {
            let (mut upper, mut lower) = (centre, centre);
            upper[axis] += steps[axis];
            lower[axis] -= steps[axis];
            let upper_converted = converted_stencil_point(upper)?;
            let lower_converted = converted_stencil_point(lower)?;
            // the coordinate plus or minus the step rounds, so the width differs from twice the step
            let width = upper[axis] - lower[axis];
            Ok(std::array::from_fn(|output| {
                (upper_converted[output] - lower_converted[output]) / width
            }))
        };
        let [x_per_x, y_per_x, z_per_x] = derivatives_along(0)?;
        let [x_per_y, y_per_y, z_per_y] = derivatives_along(1)?;
        let [x_per_z, y_per_z, z_per_z] = derivatives_along(2)?;
        Ok(Jacobian {
            x_per_x,
            x_per_y,
            x_per_z,
            y_per_x,
            y_per_y,
            y_per_z,
            z_per_x,
            z_per_y,
            z_per_z,
        })
    }

    pub(crate) fn convert_choosing_candidate(
        &self,
        point: Coord3d,
    ) -> Result<(Coord3d, usize), Error> {
        let conversion = self
            .operations
            .convert_choosing_candidate(in_native_order(point, self.swap_source_axes))?;
        Ok((
            from_native_order(conversion.converted, self.swap_target_axes),
            conversion.candidate,
        ))
    }
}

impl std::fmt::Debug for Transform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transform")
            .field("source", &self.operations.source_crs().name())
            .field("target", &self.operations.target_crs().name())
            .finish()
    }
}

fn axes_list_north_first(axes: &[CoordinateSystemAxis]) -> bool {
    // crs.cpp mustAxisOrderBeSwitchedForVisualizationInternal
    let meridian_degrees = |axis: &CoordinateSystemAxis| {
        axis.meridian
            .as_ref()
            .map(|meridian| meridian.longitude.convert_to_unit(&UnitOfMeasure::degree()))
    };
    let meridians_are = |first: f64, second: f64| {
        matches!(
            (meridian_degrees(&axes[0]), meridian_degrees(&axes[1])),
            (Some(meridian0), Some(meridian1))
                if (meridian0 - first).abs() < 1e-10 && (meridian1 - second).abs() < 1e-10
        )
    };
    match (axes[0].direction, axes[1].direction) {
        (AxisDirection::North, AxisDirection::East) => true,
        // EPSG:32661, WGS 84 / UPS North (N,E)
        (AxisDirection::South, AxisDirection::South) => meridians_are(180.0, 90.0),
        // EPSG:32761, WGS 84 / UPS South (N,E), and EPSG:5482, RSRGD2000 / RSPS2000
        (AxisDirection::North, AxisDirection::North) => {
            meridians_are(0.0, 90.0) || meridians_are(180.0, -90.0)
        }
        _ => false,
    }
}

pub(crate) fn axis_order_must_be_switched(crs: &Crs) -> bool {
    // crs.cpp CRS::mustAxisOrderBeSwitchedForVisualization
    match crs {
        Crs::Geographic(geographic) => axes_list_north_first(&geographic.coordinate_system.axes),
        Crs::DerivedGeographic(derived) => axes_list_north_first(&derived.coordinate_system.axes),
        Crs::Projected(projected) => axes_list_north_first(&projected.coordinate_system.axes),
        Crs::DerivedProjected(derived) => {
            let axes = derived.coordinate_system.axes();
            axes.len() >= 2 && axes_list_north_first(axes)
        }
        Crs::Compound(compound) => compound
            .components
            .first()
            .is_some_and(axis_order_must_be_switched),
        Crs::Engineering(engineering) => cartesian_north_first(&engineering.coordinate_system),
        Crs::DerivedEngineering(derived) => cartesian_north_first(&derived.coordinate_system),
        Crs::Bound(_)
        | Crs::Geodetic(_)
        | Crs::Vertical(_)
        | Crs::DerivedGeodetic(_)
        | Crs::DerivedVertical(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => false,
    }
}

fn cartesian_north_first(coordinate_system: &CoordinateSystem) -> bool {
    matches!(coordinate_system, CoordinateSystem::Cartesian(cartesian) if axes_list_north_first(&cartesian.axes))
}

fn has_no_horizontal_axes(crs: &Crs) -> bool {
    // crs.cpp CRS::hasNoHorizontalAxes
    match crs {
        Crs::Vertical(_) | Crs::DerivedVertical(_) => true,
        Crs::Compound(compound) => compound
            .components
            .first()
            .is_some_and(has_no_horizontal_axes),
        _ => false,
    }
}

pub(crate) fn axis_swaps_with_horizontal_pass_through(
    source: &Crs,
    target: &Crs,
    swap_source: bool,
    swap_target: bool,
) -> (bool, bool) {
    // CoordinateOperation::normalizeForVisualization: horizontal coordinates pass through a CRS without horizontal axes in the other CRS's order
    match (
        has_no_horizontal_axes(source),
        has_no_horizontal_axes(target),
    ) {
        (false, true) => (swap_source, swap_source),
        (true, false) => (swap_target, swap_target),
        _ => (swap_source, swap_target),
    }
}

pub(crate) const NORMALIZED_AXIS_ORDER_SUFFIX: &str =
    " (with axis order normalized for visualization)";

fn axis_order_reversed_name(name: &str) -> String {
    // crs.cpp CRS::applyAxisOrderReversal drops the suffix an earlier reversal added
    let earlier_reversal = name
        .strip_suffix(NORMALIZED_AXIS_ORDER_SUFFIX)
        .or_else(|| name.strip_suffix(" (with axis order reversed)"));
    match earlier_reversal {
        Some(original) => original.to_string(),
        None => format!("{name}{NORMALIZED_AXIS_ORDER_SUFFIX}"),
    }
}

fn axis_order_reversed_remarks(identifiers: &[Identifier], remarks: &str) -> String {
    // crs.cpp CRS::applyAxisOrderReversal
    let prefix = "Axis order reversed compared to ";
    let [identifier] = identifiers else {
        return remarks.to_string();
    };
    if remarks.starts_with(prefix) {
        return String::new();
    }
    let reference = format!("{prefix}{}:{}", identifier.code_space, identifier.code);
    if remarks.is_empty() {
        return reference;
    }
    format!("{reference}. {remarks}")
}

fn axis_order_reversed_cartesian(
    coordinate_system: &CoordinateSystem,
    crs: &Crs,
) -> Result<CoordinateSystem, Error> {
    let CoordinateSystem::Cartesian(cartesian) = coordinate_system else {
        return Err(Error::UnsupportedCrs(format!(
            "axis order reversal not supported on {}, whose coordinate system is not Cartesian",
            crs.name()
        )));
    };
    let mut axes = cartesian.axes.clone();
    axes.swap(0, 1);
    Ok(CoordinateSystem::Cartesian(CartesianCs {
        identifiers: Vec::new(),
        axes,
    }))
}

fn axis_order_reversed(crs: &Crs) -> Result<Crs, Error> {
    // crs.cpp CRS::applyAxisOrderReversal
    match crs {
        Crs::Compound(compound) if !compound.components.is_empty() => {
            let mut components = vec![axis_order_reversed(&compound.components[0])?];
            components.extend(compound.components[1..].iter().cloned());
            let name = components
                .iter()
                .map(Crs::name)
                .collect::<Vec<_>>()
                .join(" + ");
            Ok(Crs::Compound(CompoundCrs {
                name,
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(&compound.identifiers, &compound.remarks),
                domains: compound.domains.clone(),
                components,
            }))
        }
        Crs::Geographic(geographic) => {
            let mut axes = geographic.coordinate_system.axes.clone();
            axes.swap(0, 1);
            Ok(Crs::Geographic(GeographicCrs {
                name: axis_order_reversed_name(&geographic.name),
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(&geographic.identifiers, &geographic.remarks),
                domains: geographic.domains.clone(),
                deprecated: false,
                datum: geographic.datum.clone(),
                coordinate_system: EllipsoidalCs {
                    identifiers: Vec::new(),
                    axes,
                },
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            }))
        }
        Crs::Projected(projected) => {
            let mut axes = projected.coordinate_system.axes.clone();
            axes.swap(0, 1);
            Ok(Crs::Projected(ProjectedCrs {
                name: axis_order_reversed_name(&projected.name),
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(&projected.identifiers, &projected.remarks),
                domains: projected.domains.clone(),
                deprecated: false,
                base_crs: projected.base_crs.clone(),
                conversion: projected.conversion.clone(),
                coordinate_system: CartesianCs {
                    identifiers: Vec::new(),
                    axes,
                },
                coordinate_system_is_implicit: false,
                wkt1_compound_form: None,
            }))
        }
        Crs::DerivedProjected(derived) => {
            let mut axes = derived.coordinate_system.axes().to_vec();
            axes.swap(0, 1);
            Ok(Crs::DerivedProjected(DerivedProjectedCrs {
                name: axis_order_reversed_name(&derived.name),
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(&derived.identifiers, &derived.remarks),
                domains: derived.domains.clone(),
                base_crs: derived.base_crs.clone(),
                deriving_conversion: derived.deriving_conversion.clone(),
                coordinate_system: CoordinateSystem::Cartesian(CartesianCs {
                    identifiers: Vec::new(),
                    axes,
                }),
            }))
        }
        Crs::DerivedEngineering(derived) => {
            let coordinate_system = axis_order_reversed_cartesian(&derived.coordinate_system, crs)?;
            Ok(Crs::DerivedEngineering(DerivedEngineeringCrs {
                name: axis_order_reversed_name(&derived.name),
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(&derived.identifiers, &derived.remarks),
                domains: derived.domains.clone(),
                base_crs: derived.base_crs.clone(),
                deriving_conversion: derived.deriving_conversion.clone(),
                coordinate_system,
            }))
        }
        Crs::Engineering(engineering) => {
            let coordinate_system =
                axis_order_reversed_cartesian(&engineering.coordinate_system, crs)?;
            Ok(Crs::Engineering(EngineeringCrs {
                name: axis_order_reversed_name(&engineering.name),
                identifiers: Vec::new(),
                remarks: axis_order_reversed_remarks(
                    &engineering.identifiers,
                    &engineering.remarks,
                ),
                domains: engineering.domains.clone(),
                datum: engineering.datum.clone(),
                coordinate_system,
            }))
        }
        _ => Err(Error::UnsupportedCrs(format!(
            "axis order reversal not supported on {}, which is not a geographic, projected, engineering or compound CRS",
            crs.name()
        ))),
    }
}

impl Crs {
    pub fn normalized_for_visualization(&self) -> Result<Crs, Error> {
        // crs.cpp CRS::normalizeForVisualization
        match self {
            Crs::Bound(bound) => {
                let base = bound.source_crs.normalized_for_visualization()?;
                // BoundCRS::create names the BoundCRS after its base CRS
                Ok(Crs::Bound(BoundCrs {
                    name: base.name().to_string(),
                    identifiers: Vec::new(),
                    remarks: String::new(),
                    domains: Vec::new(),
                    source_crs: Arc::new(base),
                    target_crs: Arc::clone(&bound.target_crs),
                    transformation: bound.transformation.clone(),
                }))
            }
            crs if axis_order_must_be_switched(crs) => axis_order_reversed(crs),
            crs => Ok(crs.clone()),
        }
    }
}

pub fn visualization_order_swaps_axes(crs: &Crs) -> bool {
    // crs.cpp CRS::normalizeForVisualization, which normalizes a BoundCRS's base CRS
    match crs {
        Crs::Bound(bound) => visualization_order_swaps_axes(&bound.source_crs),
        other => axis_order_must_be_switched(other),
    }
}

#[cfg(all(test, feature = "registry"))]
mod tests {
    use super::*;
    use crate::operation_factory::{
        ChosenOperation, CrsToCrsOptions, MissingGrid, SkippedOperation,
    };

    struct SimdPair {
        from: &'static str,
        to: &'static str,
        x_range: (f64, f64),
        y_range: (f64, f64),
        tolerance: f64,
    }

    // 1e-8 m and 1e-13 degrees are both about ten nanometres
    const SIMD_PAIRS: [SimdPair; 14] = [
        SimdPair {
            from: "EPSG:4326",
            to: "EPSG:32618",
            x_range: (-95.0, -55.0),
            y_range: (-89.0, 89.0),
            tolerance: 1e-8,
        },
        SimdPair {
            from: "EPSG:32618",
            to: "EPSG:4326",
            x_range: (100_000.0, 900_000.0),
            y_range: (-1_000_000.0, 9_900_000.0),
            tolerance: 1e-13,
        },
        SimdPair {
            from: "EPSG:4171",
            to: "EPSG:2154",
            x_range: (-5.0, 10.0),
            y_range: (41.0, 52.0),
            tolerance: 1e-8,
        },
        SimdPair {
            from: "EPSG:2154",
            to: "EPSG:4171",
            x_range: (100_000.0, 1_300_000.0),
            y_range: (6_000_000.0, 7_200_000.0),
            tolerance: 1e-13,
        },
        // n is negative south of the equator
        SimdPair {
            from: "EPSG:4283",
            to: "EPSG:3112",
            x_range: (110.0, 155.0),
            y_range: (-45.0, -10.0),
            tolerance: 1e-8,
        },
        SimdPair {
            from: "EPSG:3112",
            to: "EPSG:4283",
            x_range: (-2_500_000.0, 2_500_000.0),
            y_range: (-5_000_000.0, -1_000_000.0),
            tolerance: 1e-13,
        },
        // grads and the Paris meridian
        SimdPair {
            from: "EPSG:4807",
            to: "EPSG:27572",
            x_range: (-5.0, 6.0),
            y_range: (46.0, 57.0),
            tolerance: 1e-8,
        },
        SimdPair {
            from: "EPSG:27572",
            to: "EPSG:4807",
            x_range: (50_000.0, 1_200_000.0),
            y_range: (1_600_000.0, 2_700_000.0),
            tolerance: 1e-13,
        },
        // US survey feet
        SimdPair {
            from: "EPSG:4269",
            to: "EPSG:2263",
            x_range: (-74.3, -71.8),
            y_range: (40.4, 41.3),
            tolerance: 1e-8,
        },
        SimdPair {
            from: "EPSG:2263",
            to: "EPSG:4269",
            x_range: (0.0, 2_000_000.0),
            y_range: (-500_000.0, 800_000.0),
            tolerance: 1e-13,
        },
        SimdPair {
            from: "EPSG:4326",
            to: "EPSG:3857",
            x_range: (-180.0, 180.0),
            y_range: (-85.0, 85.0),
            tolerance: 1e-8,
        },
        SimdPair {
            from: "EPSG:3857",
            to: "EPSG:4326",
            x_range: (-2e7, 2e7),
            y_range: (-2e7, 2e7),
            tolerance: 1e-13,
        },
        SimdPair {
            from: "EPSG:4326",
            to: "EPSG:3395",
            x_range: (-180.0, 180.0),
            y_range: (-85.0, 85.0),
            tolerance: 1e-8,
        },
        SimdPair {
            from: "EPSG:3395",
            to: "EPSG:4326",
            x_range: (-2e7, 2e7),
            y_range: (-2e7, 2e7),
            tolerance: 1e-13,
        },
    ];

    #[test]
    fn simd_batches_agree_with_convert_within_ten_nanometres() {
        const SIDE: usize = 101;
        let step = |(low, high): (f64, f64), index: usize| {
            low + (high - low) * index as f64 / (SIDE - 1) as f64
        };
        for pair in &SIMD_PAIRS {
            let t = Transform::new(pair.from, pair.to).unwrap();
            assert!(
                t.operations.projection_lanes().is_some(),
                "{} to {} has no SIMD path",
                pair.from,
                pair.to
            );
            let points: Vec<Coord3d> = (0..SIDE * SIDE)
                .map(|index| {
                    Coord3d::new(
                        step(pair.x_range, index % SIDE),
                        step(pair.y_range, index / SIDE),
                        12.5,
                    )
                })
                .collect();
            let mut converted = points.clone();
            t.convert_in_place(&mut converted).unwrap();
            for (point, simd_point) in points.iter().zip(&converted) {
                let expected = t.convert(*point).unwrap();
                assert!(
                    (simd_point.x - expected.x).abs() < pair.tolerance
                        && (simd_point.y - expected.y).abs() < pair.tolerance,
                    "{} to {}, {point:?}: {simd_point:?} against {expected:?}",
                    pair.from,
                    pair.to
                );
                assert_eq!(simd_point.z, expected.z);
            }
        }
    }

    #[test]
    fn web_mercator_takes_longitude_and_latitude_in_that_order() {
        let t = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
        let Coord3d { x, y, .. } = t.convert(Coord3d::new(-74.006, 40.7128, 0.0)).unwrap();
        assert!((x - (-8_238_310.24)).abs() < 1.0, "{x}");
        assert!((y - 4_970_071.58).abs() < 1.0, "{y}");
    }

    #[test]
    fn crs_urns_convert_as_cs2cs_converts_them() {
        // cs2cs -d 9 "urn:ogc:def:crs,crs:EPSG::27700,crs:EPSG::5701" EPSG:4277 at 530000 180000 10 with PROJ_DATA holding proj.db and proj.ini
        let combined = Transform::new(
            "urn:ogc:def:crs,crs:EPSG::27700,crs:EPSG::5701",
            "EPSG:4277",
        )
        .unwrap();
        let Coord3d { x, y, z } = combined
            .convert(Coord3d::new(530_000.0, 180_000.0, 10.0))
            .unwrap();
        assert!((y - 51.503_480_037).abs() < 1e-9, "{y}");
        assert!((x - (-0.126_747_680)).abs() < 1e-9, "{x}");
        assert!((z - 10.0).abs() < 1e-6, "{z}");
        let single = Transform::new("urn:ogc:def:crs:EPSG::4326", "EPSG:3857").unwrap();
        let by_code = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
        let point = Coord3d::new(-74.006, 40.7128, 0.0);
        assert_eq!(
            single.convert(point).unwrap(),
            by_code.convert(point).unwrap()
        );
    }

    // the content of a typical ESRI .prj: NAD83 UTM zone 18N
    const UTM_18N_WKT: &str = r#"PROJCS["NAD_1983_UTM_Zone_18N",GEOGCS["GCS_North_American_1983",DATUM["D_North_American_1983",SPHEROID["GRS_1980",6378137.0,298.257222101]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",-75.0],PARAMETER["Scale_Factor",0.9996],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]"#;

    #[test]
    fn esri_wkt_without_a_code_matches_its_epsg_code() {
        let from_wkt = Transform::new(UTM_18N_WKT, "EPSG:4269").unwrap();
        let from_code = Transform::new("EPSG:26918", "EPSG:4269").unwrap();
        let point = Coord3d::new(585_000.0, 4_510_000.0, 0.0);
        let from_wkt = from_wkt.convert(point).unwrap();
        let from_code = from_code.convert(point).unwrap();
        assert!(
            (from_wkt.x - from_code.x).abs() < 1e-9 && (from_wkt.y - from_code.y).abs() < 1e-9,
            "{from_wkt:?} vs {from_code:?}"
        );
    }

    #[test]
    fn utm_round_trip_returns_the_start() {
        let forward = Transform::new("EPSG:4326", "EPSG:32618").unwrap();
        let inverse = Transform::new("EPSG:32618", "EPSG:4326").unwrap();
        let projected = forward
            .convert(Coord3d::new(-74.006, 40.7128, 0.0))
            .unwrap();
        let Coord3d { x: lon, y: lat, .. } = inverse.convert(projected).unwrap();
        assert!((lon - (-74.006)).abs() < 1e-9);
        assert!((lat - 40.7128).abs() < 1e-9);
    }

    #[test]
    fn osgb_1936_takes_the_helmert_operation_cs2cs_takes_without_grids() {
        // cs2cs -d 9 EPSG:4277 EPSG:4326 with PROJ_DATA holding proj.db and proj.ini, which runs EPSG:1314
        let osgb = Transform::new("EPSG:4277", "EPSG:4326").unwrap();
        let Coord3d { x: lon, y: lat, .. } =
            osgb.convert(Coord3d::new(-0.1275, 51.5072, 0.0)).unwrap();
        assert!((lat - 51.507_710_348).abs() < 1e-9, "{lat}");
        assert!((lon - (-0.129_106_327)).abs() < 1e-9, "{lon}");
    }

    #[test]
    fn explain_lists_the_ostn15_operation_skipped_for_its_unregistered_grid() {
        // PROJ_NETWORK=OFF projinfo -s EPSG:4277 -t EPSG:4326 --spatial-test intersects --grid-check none --summary --bbox -0.13,51.50,-0.12,51.51
        let osgb = Transform::new("EPSG:4277", "EPSG:4326").unwrap();
        let choice = osgb.explain(Coord3d::new(-0.1275, 51.5072, 0.0)).unwrap();
        assert_eq!(
            choice.chosen,
            ChosenOperation {
                name: "OSGB36 to WGS 84 (6)".to_string(),
                code: Some("EPSG:1314".to_string()),
                step_codes: vec!["EPSG:1314".to_string()],
                accuracy: Some(2.0),
                is_ballpark: false,
            }
        );
        assert_eq!(
            choice.skipped,
            [SkippedOperation {
                name: "OSGB36 to WGS 84 (9)".to_string(),
                code: Some("DERIVED_FROM(EPSG):7710".to_string()),
                step_codes: vec!["DERIVED_FROM(EPSG):7710".to_string()],
                accuracy: 1.0,
                missing_grids: vec![MissingGrid {
                    name: "uk_os_OSTN15_NTv2_OSGBtoETRS.tif".to_string(),
                    url: Some("https://cdn.proj.org/uk_os_OSTN15_NTv2_OSGBtoETRS.tif".to_string()),
                }],
            }]
        );
    }

    #[test]
    fn explain_gives_the_step_codes_of_a_concatenated_operation() {
        let choice = Transform::new("EPSG:27700", "EPSG:4326")
            .unwrap()
            .explain(Coord3d::new(530_000.0, 180_000.0, 0.0))
            .unwrap();
        assert_eq!(choice.chosen.code, None);
        assert_eq!(
            choice.chosen.step_codes,
            ["INVERSE(EPSG):19916", "EPSG:1314"]
        );
        let skipped_step_codes: Vec<&[String]> = choice
            .skipped
            .iter()
            .map(|skipped| skipped.step_codes.as_slice())
            .collect();
        assert_eq!(
            skipped_step_codes,
            [["INVERSE(EPSG):19916", "DERIVED_FROM(EPSG):7710"]]
        );
    }

    #[test]
    fn explain_skips_nothing_where_no_operation_needs_a_grid() {
        let choice = Transform::new("EPSG:4326", "EPSG:3857")
            .unwrap()
            .explain(Coord3d::new(-74.006, 40.7128, 0.0))
            .unwrap();
        assert_eq!(choice.chosen.name, "Popular Visualisation Pseudo-Mercator");
        assert!(choice.skipped.is_empty(), "{:?}", choice.skipped);
    }

    #[test]
    fn osgb_1936_to_etrs89_through_wgs84_matches_cs2cs_both_ways() {
        // cs2cs -d 12 with PROJ_DATA holding proj.db and proj.ini, which runs EPSG:1314 and the zero ETRS89 to WGS 84 (1)
        let to_etrs89 = Transform::new("EPSG:4277", "EPSG:4258").unwrap();
        let Coord3d { x: lon, y: lat, .. } = to_etrs89
            .convert(Coord3d::new(-0.1275, 51.5072, 0.0))
            .unwrap();
        assert!((lat - 51.507_710_349_028).abs() < 1e-10, "{lat}");
        assert!((lon - (-0.129_106_327_436)).abs() < 1e-10, "{lon}");
        let from_etrs89 = Transform::new("EPSG:4258", "EPSG:4277").unwrap();
        let Coord3d { x: lon, y: lat, .. } = from_etrs89
            .convert(Coord3d::new(-0.1275, 51.5072, 0.0))
            .unwrap();
        assert!((lat - 51.506_689_562_556).abs() < 1e-10, "{lat}");
        assert!((lon - (-0.125_893_498_175)).abs() < 1e-10, "{lon}");
    }

    #[test]
    fn itrf2014_to_itrf2008_at_an_epoch_matches_cs2cs() {
        // printf '50 10 0 2025.0\n-33.85 151.2 0 2025.0\n' | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:9000 EPSG:8999
        let t = Transform::at_epoch("EPSG:9000", "EPSG:8999", 2025.0).unwrap();
        for ((lon, lat), (expected_lon, expected_lat)) in [
            ((10.0, 50.0), (10.000_000_022_223, 49.999_999_991_995)),
            ((151.2, -33.85), (151.199_999_973_680, -33.849_999_995_629)),
        ] {
            let Coord3d {
                x: got_lon,
                y: got_lat,
                ..
            } = t.convert(Coord3d::new(lon, lat, 0.0)).unwrap();
            assert!(
                (got_lon - expected_lon).abs() < 1e-10 && (got_lat - expected_lat).abs() < 1e-10,
                "{got_lon} {got_lat}"
            );
        }
    }

    #[test]
    fn wgs72_at_an_epoch_runs_the_static_helmert_cs2cs_runs() {
        // printf '50 10 0 2025.0\n' | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4322 EPSG:4326
        let t = Transform::at_epoch("EPSG:4322", "EPSG:4326", 2025.0).unwrap();
        let Coord3d { x: lon, y: lat, .. } = t.convert(Coord3d::new(10.0, 50.0, 0.0)).unwrap();
        assert!((lat - 50.000_027_786_608).abs() < 1e-10, "{lat}");
        assert!((lon - 10.000_153_888_889).abs() < 1e-10, "{lon}");
    }

    #[test]
    fn time_dependent_helmert_without_an_epoch_runs_at_its_central_epoch_as_cs2cs() {
        // echo "-25 135 100" | cs2cs -d 6 EPSG:4979 EPSG:4938 with PROJ 9.9.0, which runs the inverse of GDA94 to WGS 84 (G1762) (1) at its t_epoch of 2020
        let t = Transform::new("EPSG:4979", "EPSG:4938").unwrap();
        let Coord3d { x, y, z } = t.convert(Coord3d::new(135.0, -25.0, 100.0)).unwrap();
        for (got, expected) in [
            (x, -4_089_978.713_721),
            (y, 4_089_979.879_754),
            (z, -2_679_118.143_295),
        ] {
            assert!((got - expected).abs() < 1e-5, "{x} {y} {z}");
        }
    }

    #[test]
    fn deprecated_geographic_crs_takes_the_operation_of_its_datum_as_cs2cs_does() {
        // echo "45.4215 -75.6972" | cs2cs -d 12 EPSG:4326 EPSG:4140 with only proj.db in PROJ_DATA, which runs the inverse of EPSG:1946 from NAD83(CSRS)
        let t = Transform::new("EPSG:4326", "EPSG:4140").unwrap();
        let Coord3d { x: lon, y: lat, .. } =
            t.convert(Coord3d::new(-75.6972, 45.4215, 0.0)).unwrap();
        assert!((lat - 45.421_490_951_876).abs() < 1e-10, "{lat}");
        assert!((lon - (-75.697_197_823_854)).abs() < 1e-10, "{lon}");
    }

    #[test]
    fn deprecated_projected_crs_converts_as_cs2cs_does() {
        // echo "21.3069 -157.8583" | cs2cs -d 9 EPSG:4326 EPSG:3349 with only proj.db in PROJ_DATA
        let t = Transform::new("EPSG:4326", "EPSG:3349").unwrap();
        let Coord3d { x, y, .. } = t.convert(Coord3d::new(-157.8583, 21.3069, 0.0)).unwrap();
        assert!((x - (-874_781.954_500_783)).abs() < 1e-6, "{x}");
        assert!((y - 2_412_991.636_293_301).abs() < 1e-6, "{y}");
    }

    #[test]
    fn deprecated_geographic_2d_crs_with_three_axes_converts_as_cs2cs_does() {
        // echo 40 -100 10 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4326 EPSG:8449
        let t = Transform::new("EPSG:4326", "EPSG:8449").unwrap();
        let converted = t.convert(Coord3d::new(-100.0, 40.0, 10.0)).unwrap();
        assert!(
            (converted.x - (-99.999_991_168_992)).abs() < 1e-10
                && (converted.y - 39.999_993_182_722).abs() < 1e-10
                && (converted.z - 10.0).abs() < 1e-6,
            "{converted:?}"
        );
    }

    #[test]
    fn null_towgs84_on_grs80_matches_cs2cs() {
        // cs2cs -f %.12f +proj=longlat +datum=WGS84 +no_defs +to the target string
        let t = Transform::new(
            "+proj=longlat +datum=WGS84 +no_defs",
            "+proj=utm +zone=33 +ellps=GRS80 +towgs84=0,0,0 +units=m +no_defs",
        )
        .unwrap();
        let Coord3d { x, y, .. } = t.convert(Coord3d::new(15.0, 52.0, 0.0)).unwrap();
        assert!((x - 500_000.0).abs() < 1e-6, "{x}");
        assert!((y - 5_761_038.212_466_6).abs() < 1e-6, "{y}");
    }

    #[test]
    fn projjson_and_proj_string_inputs_read() {
        let projjson = Crs::from_wkt(UTM_18N_WKT).unwrap().to_projjson();
        let from_projjson = Transform::new(&projjson, "EPSG:4269").unwrap();
        let from_proj_string = Transform::new(
            "+proj=utm +zone=18 +datum=NAD83 +units=m +no_defs",
            "EPSG:4269",
        )
        .unwrap();
        let point = Coord3d::new(585_000.0, 4_510_000.0, 0.0);
        let a = from_projjson.convert(point).unwrap();
        let b = from_proj_string.convert(point).unwrap();
        assert!(
            (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9,
            "{a:?} {b:?}"
        );
    }

    const INTERNATIONAL_ELLIPSOID_ONLY: &str = "+proj=longlat +ellps=intl +no_defs";

    #[test]
    fn a_datum_known_by_its_ellipsoid_alone_gets_the_ballpark_answer_as_cs2cs() {
        // echo 10 50 | cs2cs -d 12 +proj=longlat +ellps=intl +no_defs +to EPSG:4326 prints 50.000000000000 10.000000000000, and the same with --only-best
        let t = Transform::new(INTERNATIONAL_ELLIPSOID_ONLY, "EPSG:4326").unwrap();
        let Coord3d { x: lon, y: lat, .. } = t.convert(Coord3d::new(10.0, 50.0, 0.0)).unwrap();
        assert!((lon - 10.0).abs() < 1e-12 && (lat - 50.0).abs() < 1e-12);
        let only_best = CrsToCrsOptions {
            only_best: true,
            ..CrsToCrsOptions::default()
        };
        let t =
            Transform::with_options(INTERNATIONAL_ELLIPSOID_ONLY, "EPSG:4326", only_best).unwrap();
        let Coord3d { x: lon, y: lat, .. } = t.convert(Coord3d::new(10.0, 50.0, 0.0)).unwrap();
        assert!((lon - 10.0).abs() < 1e-12 && (lat - 50.0).abs() < 1e-12);
    }

    #[test]
    fn without_ballpark_a_datum_known_by_its_ellipsoid_alone_raises_naming_the_pair() {
        // cs2cs --no-ballpark +proj=longlat +ellps=intl +no_defs +to EPSG:4326 exits 3 with "cannot initialize transformation"
        let no_ballpark = CrsToCrsOptions {
            allow_ballpark: false,
            ..CrsToCrsOptions::default()
        };
        let error = Transform::with_options(INTERNATIONAL_ELLIPSOID_ONLY, "EPSG:4326", no_ballpark)
            .unwrap_err();
        assert!(matches!(error, Error::NoOperation { .. }), "{error}");
        assert!(error.to_string().contains("WGS 84"), "{error}");
    }

    fn assert_close_to(point: Coord3d, expected: [f64; 3], horizontal_tolerance: f64) {
        assert!(
            (point.x - expected[0]).abs() < horizontal_tolerance
                && (point.y - expected[1]).abs() < horizontal_tolerance
                && (point.z - expected[2]).abs() < 1e-6,
            "{point:?} is not {expected:?}"
        );
    }

    #[test]
    fn a_2d_source_and_target_pass_the_height_through_as_cs2cs() {
        // echo 51.5072 -0.1275 100 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4277 EPSG:4326
        let t = Transform::new("EPSG:4277", "EPSG:4326").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(-0.1275, 51.5072, 100.0)).unwrap(),
            [-0.129_106_299_460, 51.507_710_339_027, 100.0],
            1e-10,
        );
    }

    #[test]
    fn las_heights_in_wgs84_3d_reach_a_utm_zone_as_cs2cs() {
        // echo 51.05 3.72 45.5 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4979 EPSG:32631
        let t = Transform::new("EPSG:4979", "EPSG:32631").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(3.72, 51.05, 45.5)).unwrap(),
            [550_467.514_243_124_9, 5_655_631.711_398_396, 45.5],
            1e-6,
        );
    }

    #[test]
    fn dutch_compound_without_grids_keeps_the_height_as_cs2cs() {
        // echo 52.155 5.387 50 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4979 EPSG:7415
        let t = Transform::new("EPSG:4979", "EPSG:7415").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(5.387, 52.155, 50.0)).unwrap(),
            [154_986.073_151_309_42, 462_980.829_371_939_4, 50.0],
            1e-6,
        );
    }

    #[test]
    fn wgs84_3d_to_geocentric_matches_cs2cs() {
        // echo 52.155 5.387 50 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4979 EPSG:4978
        let t = Transform::new("EPSG:4979", "EPSG:4978").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(5.387, 52.155, 50.0)).unwrap(),
            [
                3_904_066.617_404_649,
                368_149.249_541_406_17,
                5_013_442.542_134_495,
            ],
            1e-6,
        );
    }

    #[test]
    fn a_vertical_offset_between_vertical_crss_changes_only_the_height_as_cs2cs() {
        // echo 3.0501 -0.6432 10 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 EPSG:4440 EPSG:5759 prints 3.0501 -0.6432 10.34 for 174.76 -36.85 in radians
        let t = Transform::new("EPSG:4440", "EPSG:5759").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(174.76, -36.85, 10.0)).unwrap(),
            [174.76, -36.85, 10.34],
            1e-12,
        );
    }

    #[test]
    fn a_geocentric_proj_string_reaches_wgs84_3d_as_cs2cs() {
        // echo 3904066.617404649034 368149.249541406170 5013442.542134495452 | PROJ_DATA=<proj.db and proj.ini> PROJ_NETWORK=OFF cs2cs -d 12 +proj=geocent +datum=WGS84 +to EPSG:4979
        let t = Transform::new("+proj=geocent +datum=WGS84", "EPSG:4979").unwrap();
        assert_close_to(
            t.convert(Coord3d::new(
                3_904_066.617_404_649,
                368_149.249_541_406_17,
                5_013_442.542_134_495,
            ))
            .unwrap(),
            [5.387, 52.155, 49.999_999_998_137],
            1e-10,
        );
    }

    #[test]
    fn unknown_codes_and_specs_raise() {
        assert!(Transform::new("EPSG:4326", "EPSG:99999").is_err());
        assert!(Transform::new("not_a_crs", "EPSG:4326").is_err());
        assert!(Transform::new("PROJCS[\"broken\"", "EPSG:4326").is_err());
    }

    #[test]
    fn a_grid_list_reports_every_unregistered_name_as_missing() {
        let missing = missing_grids(
            "+proj=longlat +ellps=clrk66 +nadgrids=@projicio-unit-a.gsb,@projicio-unit-b.gsb",
        )
        .unwrap();
        assert_eq!(missing, ["projicio-unit-a.gsb", "projicio-unit-b.gsb"]);
        assert!(missing_grids("EPSG:32618").unwrap().is_empty());
    }

    #[test]
    fn missing_grids_at_lists_the_grids_of_operations_whose_area_holds_a_point() {
        // projinfo -s EPSG:4608 -t EPSG:4326 --spatial-test intersects --grid-check known_available lists ca_nrc_MAY76V20.tif for --bbox -79.4,43.6,-79.3,43.7 and only the ballpark operation for --bbox -123.2,49.2,-123.1,49.3
        let toronto = Coord3d::new(-79.38, 43.65, 0.0);
        let vancouver = Coord3d::new(-123.12, 49.28, 0.0);
        assert_eq!(
            missing_grids_at("EPSG:4608", &[toronto]).unwrap(),
            ["ca_nrc_MAY76V20.tif", "MAY76V20.gsb"]
        );
        assert!(
            missing_grids_at("EPSG:4608", &[vancouver])
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            missing_grids_at("EPSG:4608", &[vancouver, toronto]).unwrap(),
            ["ca_nrc_MAY76V20.tif", "MAY76V20.gsb"]
        );
        // echo 43.65 -79.38 | cs2cs EPSG:4608 EPSG:2029, NAD27(76) / UTM zone 17N, prints 630647.726 4834059.575
        assert_eq!(
            missing_grids_at(
                "EPSG:2029",
                &[Coord3d::new(630_647.726, 4_834_059.575, 0.0)]
            )
            .unwrap(),
            ["ca_nrc_MAY76V20.tif", "MAY76V20.gsb"]
        );
    }

    #[test]
    fn missing_grids_at_keeps_the_order_of_missing_grids() {
        // projinfo -s EPSG:4267 -t EPSG:4326 --spatial-test intersects --grid-check known_available lists us_noaa_conus.tif and us_noaa_okhpgn.tif for --bbox -99.5001,34.9999,-99.4999,35.0001, and us_noaa_conus.tif, us_noaa_nyhpgn.tif and ca_nrc_ntv2_0.tif for --bbox -79.3801,43.6499,-79.3799,43.6501
        let cases = [
            (
                Coord3d::new(-99.5, 35.0, 0.0),
                vec![
                    "us_noaa_conus.tif",
                    "conus",
                    "us_noaa_okhpgn.tif",
                    "okhpgn.gsb",
                ],
            ),
            (
                Coord3d::new(-79.38, 43.65, 0.0),
                vec![
                    "us_noaa_conus.tif",
                    "conus",
                    "us_noaa_nyhpgn.tif",
                    "nyhpgn.gsb",
                    "ca_nrc_ntv2_0.tif",
                    "ntv2_0.gsb",
                ],
            ),
        ];
        let everywhere = missing_grids("EPSG:4267").unwrap();
        for (point, names) in cases {
            let expected: Vec<&String> = everywhere
                .iter()
                .filter(|name| names.contains(&name.as_str()))
                .collect();
            assert_eq!(expected.len(), names.len(), "{names:?} in {everywhere:?}");
            let at_point = missing_grids_at("EPSG:4267", &[point]).unwrap();
            assert_eq!(at_point.iter().collect::<Vec<_>>(), expected, "{point:?}");
        }
    }

    #[test]
    fn engineering_crss_run_through_the_crs_of_their_registered_operation_as_cs2cs() {
        // echo 19000 61000 | cs2cs 9.9.1 -d 8 EPSG:6715 EPSG:32748, and echo 15000 9500 | cs2cs 9.9.1 -d 8 EPSG:5817 EPSG:32639
        for (source, target, input, expected) in [
            (
                "EPSG:6715",
                "EPSG:32748",
                (19_000.0, 61_000.0),
                (569_014.999_999_96, 8_841_000.999_962_41),
            ),
            (
                "EPSG:5817",
                "EPSG:32639",
                (15_000.0, 9_500.0),
                (615_155.392_123_85, 3_063_886.662_278_05),
            ),
        ] {
            let converted = Transform::new(source, target)
                .unwrap()
                .convert(Coord3d::new(input.0, input.1, 0.0))
                .unwrap();
            assert!(
                (converted.x - expected.0).abs() < 1e-6 && (converted.y - expected.1).abs() < 1e-6,
                "{source} to {target}: {converted:?}"
            );
        }
    }

    #[test]
    fn geographic_3d_to_vertical_keeps_longitude_before_latitude() {
        let converted = Transform::new("EPSG:4979", "EPSG:5703")
            .unwrap()
            .convert(Coord3d::new(-100.0, 40.0, 50.0))
            .unwrap();
        assert_eq!((converted.x, converted.y), (-100.0, 40.0));
    }
}
