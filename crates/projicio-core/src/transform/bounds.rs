// adapted from PROJ src/trans_bounds.cpp (proj_trans_bounds and proj_trans_bounds_3D) (MIT), see LICENSES/PROJ-MIT.txt

use super::Transform;
use crate::iso19111::Crs;
use crate::iso19111::common::UnitOfMeasure;
use crate::iso19111::coordinate_system::{AxisDirection, CoordinateSystemAxis, GeodeticCs};
use crate::operation_factory::proj_string_text;
use crate::{Bounds, Bounds3d, Coord3d, Error, ProjErrorCode};

// proj_trans_bounds documents 21 as the densify_pts to use
pub const RECOMMENDED_DENSIFY_POINTS: usize = 21;

const MAXIMUM_DENSIFY_POINTS: usize = 10_000;

#[derive(Clone, Copy)]
struct AxisExtent {
    min: f64,
    max: f64,
}

const EMPTY_AXIS: AxisExtent = AxisExtent {
    min: f64::INFINITY,
    max: f64::NEG_INFINITY,
};

const EMPTY_BOUNDS: Bounds3d = Bounds3d {
    min_x: f64::INFINITY,
    min_y: f64::INFINITY,
    min_z: f64::INFINITY,
    max_x: f64::NEG_INFINITY,
    max_y: f64::NEG_INFINITY,
    max_z: f64::NEG_INFINITY,
};

fn bounds_of_axes(x: AxisExtent, y: AxisExtent, z: AxisExtent) -> Bounds3d {
    Bounds3d {
        min_x: x.min,
        min_y: y.min,
        min_z: z.min,
        max_x: x.max,
        max_y: y.max,
        max_z: z.max,
    }
}

fn union(first: Bounds3d, second: Bounds3d) -> Bounds3d {
    Bounds3d {
        min_x: first.min_x.min(second.min_x),
        min_y: first.min_y.min(second.min_y),
        min_z: first.min_z.min(second.min_z),
        max_x: first.max_x.max(second.max_x),
        max_y: first.max_y.max(second.max_y),
        max_z: first.max_z.max(second.max_z),
    }
}

#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    fn of(self, point: Coord3d) -> f64 {
        match self {
            Axis::X => point.x,
            Axis::Y => point.y,
            Axis::Z => point.z,
        }
    }
}

#[derive(Clone, Copy)]
enum Pole {
    North,
    South,
}

#[derive(Clone, Copy)]
enum Output {
    NotDegrees,
    Degrees {
        latitude_first: bool,
        pole: Option<Pole>,
    },
}

struct PathPoint {
    source: Coord3d,
    step_to_next: Coord3d,
}

struct SamplePath {
    points: Vec<PathPoint>,
    is_ring: bool,
}

fn along(start: Coord3d, step: Coord3d, steps: f64) -> Coord3d {
    Coord3d::new(
        start.x + steps * step.x,
        start.y + steps * step.y,
        start.z + steps * step.z,
    )
}

fn illegal_argument(reason: &str) -> Error {
    Error::Proj {
        code: ProjErrorCode::InvalidOpIllegalArgValue,
        reason: reason.to_string(),
    }
}

fn no_converted_point() -> Error {
    Error::Proj {
        code: ProjErrorCode::CoordTransfmOutsideProjectionDomain,
        reason: "no point sampled on the edges of the box converts".to_string(),
    }
}

fn check_densify_points(densify_points: usize) -> Result<(), Error> {
    if densify_points > MAXIMUM_DENSIFY_POINTS {
        return Err(illegal_argument("densify_points must be at most 10000"));
    }
    Ok(())
}

fn horizontal_crs(crs: &Crs) -> &Crs {
    match crs {
        Crs::Bound(bound) => horizontal_crs(&bound.source_crs),
        Crs::Compound(compound) => horizontal_crs(&compound.components[0]),
        other => other,
    }
}

fn degree_axes(crs: &Crs) -> Option<&[CoordinateSystemAxis]> {
    // proj_degree_input and proj_degree_output test for the unitconvert to degrees that proj writes for a geographic CRS in degrees
    let axes = match horizontal_crs(crs) {
        Crs::Geographic(geographic) => &geographic.coordinate_system.axes,
        Crs::DerivedGeographic(derived) => &derived.coordinate_system.axes,
        _ => return None,
    };
    let in_degrees =
        (axes[0].unit.conversion_to_si - UnitOfMeasure::degree().conversion_to_si).abs() < 1e-14;
    in_degrees.then_some(axes.as_slice())
}

fn latitude_first(axes: &[CoordinateSystemAxis], swap_axes: bool) -> bool {
    let first = if swap_axes { &axes[1] } else { &axes[0] };
    !matches!(first.direction, AxisDirection::East | AxisDirection::West)
}

fn is_geocentric(crs: &Crs) -> bool {
    match crs {
        Crs::Bound(bound) => is_geocentric(&bound.source_crs),
        Crs::Geodetic(geodetic) => matches!(geodetic.coordinate_system, GeodeticCs::Cartesian(_)),
        Crs::DerivedGeodetic(derived) => {
            matches!(derived.coordinate_system, GeodeticCs::Cartesian(_))
        }
        _ => false,
    }
}

struct LongitudeRange {
    extent: AxisExtent,
    crossings: usize,
}

fn antimeridian_range(longitudes: &[Option<f64>]) -> LongitudeRange {
    // trans_bounds.cpp antimeridian_min and antimeridian_max, which count a change of 200 degrees or more between neighbouring longitudes as a crossing
    let count = longitudes.len();
    let mut positive_min = f64::INFINITY;
    let mut negative_max = f64::NEG_INFINITY;
    let mut overall = EMPTY_AXIS;
    let mut crossings = 0;
    let mut on_positive_side = false;
    let mut on_negative_side = false;
    for (index, longitude) in longitudes.iter().enumerate() {
        let Some(longitude) = *longitude else {
            continue;
        };
        let previous = (1..count)
            .filter_map(|back| longitudes[(index + count - back) % count])
            .next()
            .unwrap_or(longitude);
        let delta = previous - longitude;
        if delta >= 200.0 {
            if crossings == 0 {
                positive_min = overall.min;
                negative_max = longitude;
            }
            crossings += 1;
            on_positive_side = false;
            on_negative_side = true;
        } else if delta <= -200.0 {
            if crossings == 0 {
                positive_min = longitude;
                negative_max = overall.max;
            }
            crossings += 1;
            on_positive_side = true;
            on_negative_side = false;
        }
        if on_positive_side {
            positive_min = positive_min.min(longitude);
        }
        if on_negative_side {
            negative_max = negative_max.max(longitude);
        }
        overall = AxisExtent {
            min: overall.min.min(longitude),
            max: overall.max.max(longitude),
        };
    }
    let extent = match crossings {
        2 => AxisExtent {
            min: positive_min,
            max: negative_max,
        },
        4 => AxisExtent {
            min: -180.0,
            max: 180.0,
        },
        _ => overall,
    };
    LongitudeRange { extent, crossings }
}

fn golden_section_minimum(function: impl Fn(f64) -> f64) -> f64 {
    let inverse_golden_ratio = (5.0_f64.sqrt() - 1.0) / 2.0;
    let mut low = 0.0;
    let mut high = 1.0;
    let mut left = high - inverse_golden_ratio;
    let mut right = low + inverse_golden_ratio;
    let mut left_value = function(left);
    let mut right_value = function(right);
    while high - low > f64::EPSILON.sqrt() {
        if left_value < right_value {
            high = right;
            right = left;
            right_value = left_value;
            left = high - inverse_golden_ratio * (high - low);
            left_value = function(left);
        } else {
            low = left;
            left = right;
            left_value = right_value;
            right = low + inverse_golden_ratio * (high - low);
            right_value = function(right);
        }
    }
    left_value.min(right_value)
}

struct EdgeSampling<'a> {
    transform: &'a Transform,
    source: Bounds,
    side_points: usize,
    step_x: f64,
    step_y: f64,
    output: Output,
}

impl EdgeSampling<'_> {
    fn swaps_output_axes(&self) -> bool {
        matches!(
            self.output,
            Output::Degrees {
                latitude_first: true,
                ..
            }
        )
    }

    fn converted(&self, point: Coord3d) -> Option<Coord3d> {
        // proj_trans_generic writes HUGE_VAL for a point that fails and goes on with the next one
        let converted = self.transform.convert(point).ok()?;
        let finite = converted.x.is_finite() && converted.y.is_finite() && converted.z.is_finite();
        if !finite {
            return None;
        }
        if self.swaps_output_axes() {
            return Some(Coord3d::new(converted.y, converted.x, converted.z));
        }
        Some(converted)
    }

    fn in_output_order(&self, extent: Bounds3d) -> Bounds3d {
        if !self.swaps_output_axes() {
            return extent;
        }
        Bounds3d {
            min_x: extent.min_y,
            min_y: extent.min_x,
            max_x: extent.max_y,
            max_y: extent.max_x,
            ..extent
        }
    }

    fn ring(&self, z: f64) -> SamplePath {
        let Bounds {
            min_x,
            min_y,
            max_x,
            max_y,
        } = self.source;
        let edges = [
            (
                Coord3d::new(min_x, max_y, z),
                Coord3d::new(0.0, -self.step_y, 0.0),
            ),
            (
                Coord3d::new(min_x, min_y, z),
                Coord3d::new(self.step_x, 0.0, 0.0),
            ),
            (
                Coord3d::new(max_x, min_y, z),
                Coord3d::new(0.0, self.step_y, 0.0),
            ),
            (
                Coord3d::new(max_x, max_y, z),
                Coord3d::new(-self.step_x, 0.0, 0.0),
            ),
        ];
        let points = edges
            .into_iter()
            .flat_map(|(corner, step)| {
                (0..self.side_points).map(move |index| PathPoint {
                    source: along(corner, step, index as f64),
                    step_to_next: step,
                })
            })
            .collect();
        SamplePath {
            points,
            is_ring: true,
        }
    }

    fn samples(&self, path: &SamplePath) -> Vec<Option<Coord3d>> {
        path.points
            .iter()
            .map(|point| self.converted(point.source))
            .collect()
    }

    fn axis_extent(
        &self,
        path: &SamplePath,
        samples: &[Option<Coord3d>],
        axis: Axis,
    ) -> AxisExtent {
        let values: Vec<Option<f64>> = samples
            .iter()
            .map(|sample| sample.map(|point| axis.of(point)))
            .collect();
        let mut extent = values
            .iter()
            .flatten()
            .fold(EMPTY_AXIS, |extent, &value| AxisExtent {
                min: extent.min.min(value),
                max: extent.max.max(value),
            });
        let count = values.len();
        let value_along = |segment: &PathPoint, steps: f64| {
            self.converted(along(segment.source, segment.step_to_next, steps))
                .map(|point| axis.of(point))
        };
        for index in 0..count {
            let previous = match index {
                0 if path.is_ring => count - 1,
                0 => continue,
                _ => index - 1,
            };
            let next = match index + 1 {
                next if next < count => next,
                _ if path.is_ring => 0,
                _ => continue,
            };
            let (Some(before), Some(value), Some(after)) =
                (values[previous], values[index], values[next])
            else {
                continue;
            };
            let segments = [&path.points[previous], &path.points[index]];
            let brackets_maximum =
                value >= before && value >= after && (value > before || value > after);
            let brackets_minimum =
                value <= before && value <= after && (value < before || value < after);
            for segment in segments {
                if brackets_maximum {
                    let negated = golden_section_minimum(|steps| {
                        value_along(segment, steps).map_or(f64::INFINITY, |value| -value)
                    });
                    extent.max = extent.max.max(-negated);
                }
                if brackets_minimum {
                    let minimum = golden_section_minimum(|steps| {
                        value_along(segment, steps).unwrap_or(f64::INFINITY)
                    });
                    extent.min = extent.min.min(minimum);
                }
            }
        }
        extent
    }

    fn level_extent(&self, z: f64) -> Result<Bounds3d, Error> {
        let ring = self.ring(z);
        let samples = self.samples(&ring);
        if samples.iter().all(Option::is_none) {
            return Err(no_converted_point());
        }
        let extent = |axis| self.axis_extent(&ring, &samples, axis);
        let height = extent(Axis::Z);
        let Output::Degrees { pole, .. } = self.output else {
            return Ok(bounds_of_axes(extent(Axis::X), extent(Axis::Y), height));
        };
        let all_longitudes = AxisExtent {
            min: -180.0,
            max: 180.0,
        };
        let (longitude, latitude) = match pole {
            Some(Pole::North) => (
                all_longitudes,
                AxisExtent {
                    max: 90.0,
                    ..extent(Axis::Y)
                },
            ),
            Some(Pole::South) => (
                all_longitudes,
                AxisExtent {
                    min: -90.0,
                    ..extent(Axis::Y)
                },
            ),
            None => {
                let longitudes: Vec<Option<f64>> = samples
                    .iter()
                    .map(|sample| sample.map(|point| point.x))
                    .collect();
                let range = antimeridian_range(&longitudes);
                let longitude = if range.crossings == 0 {
                    extent(Axis::X)
                } else {
                    range.extent
                };
                (longitude, extent(Axis::Y))
            }
        };
        Ok(bounds_of_axes(longitude, latitude, height))
    }

    fn with_interior(&self, extent: Bounds3d, z: f64) -> Bounds3d {
        // proj_trans_bounds samples inside the box only when the longitudes do not cross the antimeridian
        if extent.min_x > extent.max_x {
            return extent;
        }
        let mut widened = extent;
        for row in 1..self.side_points.saturating_sub(1) {
            for column in 0..self.side_points {
                let point = Coord3d::new(
                    self.source.min_x + column as f64 * self.step_x,
                    self.source.min_y + row as f64 * self.step_y,
                    z,
                );
                if let Some(converted) = self.converted(point) {
                    widened = union(
                        widened,
                        Bounds3d {
                            min_x: converted.x,
                            min_y: converted.y,
                            min_z: converted.z,
                            max_x: converted.x,
                            max_y: converted.y,
                            max_z: converted.z,
                        },
                    );
                }
            }
        }
        widened
    }

    fn geocentric_extent(&self, min_z: f64, max_z: f64) -> Result<Bounds3d, Error> {
        let step_z = (max_z - min_z) / self.side_points as f64;
        let Bounds {
            min_x,
            min_y,
            max_x,
            max_y,
        } = self.source;
        let vertical_edges = [
            (min_x, min_y),
            (min_x, max_y),
            (max_x, min_y),
            (max_x, max_y),
        ]
        .map(|(x, y)| SamplePath {
            points: (0..self.side_points)
                .map(|index| PathPoint {
                    source: Coord3d::new(x, y, min_z + index as f64 * step_z),
                    step_to_next: Coord3d::new(0.0, 0.0, step_z),
                })
                .collect(),
            is_ring: false,
        });
        let paths: Vec<SamplePath> = [self.ring(min_z), self.ring(max_z)]
            .into_iter()
            .chain(vertical_edges)
            .collect();
        let samples: Vec<Vec<Option<Coord3d>>> =
            paths.iter().map(|path| self.samples(path)).collect();
        if samples.iter().flatten().all(Option::is_none) {
            return Err(no_converted_point());
        }
        Ok(paths
            .iter()
            .zip(&samples)
            .map(|(path, samples)| {
                bounds_of_axes(
                    self.axis_extent(path, samples, Axis::X),
                    self.axis_extent(path, samples, Axis::Y),
                    self.axis_extent(path, samples, Axis::Z),
                )
            })
            .fold(EMPTY_BOUNDS, union))
    }
}

impl Transform {
    pub fn transform_bounds(&self, bounds: Bounds, densify_points: usize) -> Result<Bounds, Error> {
        check_densify_points(densify_points)?;
        if self.is_noop() {
            return Ok(bounds);
        }
        let sampling = self.edge_sampling(bounds, densify_points)?;
        let extent = sampling.with_interior(sampling.level_extent(0.0)?, 0.0);
        let extent = sampling.in_output_order(extent);
        Ok(Bounds {
            min_x: extent.min_x,
            min_y: extent.min_y,
            max_x: extent.max_x,
            max_y: extent.max_y,
        })
    }

    pub fn transform_bounds_3d(
        &self,
        bounds: Bounds3d,
        densify_points: usize,
    ) -> Result<Bounds3d, Error> {
        check_densify_points(densify_points)?;
        if self.is_noop() {
            return Ok(bounds);
        }
        let horizontal = Bounds {
            min_x: bounds.min_x,
            min_y: bounds.min_y,
            max_x: bounds.max_x,
            max_y: bounds.max_y,
        };
        let sampling = self.edge_sampling(horizontal, densify_points)?;
        if is_geocentric(self.source_crs()) {
            let extent = sampling.geocentric_extent(bounds.min_z, bounds.max_z)?;
            return Ok(sampling.in_output_order(extent));
        }
        let mut extent = EMPTY_BOUNDS;
        for z in [bounds.min_z, bounds.max_z] {
            extent = sampling.with_interior(union(extent, sampling.level_extent(z)?), z);
        }
        Ok(sampling.in_output_order(extent))
    }

    fn is_noop(&self) -> bool {
        // proj_trans_bounds returns the box unchanged when proj_pj_info names the operation noop
        let mut operations = self.operations.operations();
        match (operations.next(), operations.next()) {
            (Some(only), None) => {
                proj_string_text(only.operation()).is_ok_and(|text| text == "+proj=noop")
            }
            _ => false,
        }
    }

    fn edge_sampling(
        &self,
        source: Bounds,
        densify_points: usize,
    ) -> Result<EdgeSampling<'_>, Error> {
        let output_axes = degree_axes(self.target_crs());
        if output_axes.is_some() && densify_points < 2 {
            return Err(illegal_argument(
                "densify_points must be at least 2 when the target CRS is geographic",
            ));
        }
        let side_points = densify_points + 1;
        let input_latitude_first =
            degree_axes(self.source_crs()).map(|axes| latitude_first(axes, self.swap_source_axes));
        let reversed_latitudes =
            || illegal_argument("the latitude maximum is less than the latitude minimum");
        let step_x = match input_latitude_first {
            Some(true) if source.max_x < source.min_x => return Err(reversed_latitudes()),
            Some(false) if source.max_x < source.min_x => {
                (source.max_x - source.min_x + 360.0) / side_points as f64
            }
            _ => (source.max_x - source.min_x) / side_points as f64,
        };
        let step_y = match input_latitude_first {
            Some(false) if source.max_y < source.min_y => return Err(reversed_latitudes()),
            Some(true) if source.max_y < source.min_y => {
                (source.max_y - source.min_y + 360.0) / side_points as f64
            }
            _ => (source.max_y - source.min_y) / side_points as f64,
        };
        let output = match output_axes {
            None => Output::NotDegrees,
            Some(axes) => {
                let latitude_first = latitude_first(axes, self.swap_target_axes);
                let reversed = Transform::from_operations(self.operations.reversed()?, None);
                let pole = [(Pole::North, 90.0), (Pole::South, -90.0)]
                    .into_iter()
                    .find(|&(_, latitude)| {
                        let pole = if latitude_first {
                            Coord3d::new(latitude, 0.0, 0.0)
                        } else {
                            Coord3d::new(0.0, latitude, 0.0)
                        };
                        // proj_trans_generic writes HUGE_VAL for a pole that fails, which no box holds
                        let Ok(pole) = reversed.convert(pole) else {
                            return false;
                        };
                        source.min_x < pole.x
                            && pole.x < source.max_x
                            && source.min_y < pole.y
                            && pole.y < source.max_y
                    })
                    .map(|(pole, _)| pole);
                Output::Degrees {
                    latitude_first,
                    pole,
                }
            }
        };
        Ok(EdgeSampling {
            transform: self,
            source,
            side_points,
            step_x,
            step_y,
            output,
        })
    }
}
