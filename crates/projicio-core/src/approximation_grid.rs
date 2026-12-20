use std::collections::HashMap;

use crate::{Bounds, Coord, Coord3d, Error, Jacobian, Transform};

const ROOT_HALVINGS: u32 = 3;
const REFINEMENT_HALVINGS: u32 = 16;
const LATTICE_SIZE: u32 = 1 << (ROOT_HALVINGS + REFINEMENT_HALVINGS + 1);
const ROOT_CELL_LATTICE_WIDTH: u32 = LATTICE_SIZE >> ROOT_HALVINGS;
const SMALLEST_CELL_LATTICE_WIDTH: u32 = 2;

#[derive(Debug, Clone)]
struct GridCell {
    min: Coord,
    max: Coord,
    corners: [Coord; 4],
}

#[derive(Debug, Clone)]
enum GridNode {
    SplitAtX { x: f64, left: usize, right: usize },
    SplitAtY { y: f64, below: usize, above: usize },
    Cell(GridCell),
}

#[derive(Debug, Clone)]
pub struct ApproximationGrid {
    bounds: Bounds,
    nodes: Vec<GridNode>,
}

fn bilinear(corners: &[Coord; 4], fraction_x: f64, fraction_y: f64) -> Coord {
    let [lower_left, lower_right, upper_left, upper_right] = corners;
    let blend = |coordinate: fn(&Coord) -> f64| {
        let lower =
            coordinate(lower_left) * (1.0 - fraction_x) + coordinate(lower_right) * fraction_x;
        let upper =
            coordinate(upper_left) * (1.0 - fraction_x) + coordinate(upper_right) * fraction_x;
        lower * (1.0 - fraction_y) + upper * fraction_y
    };
    Coord {
        x: blend(|coord| coord.x),
        y: blend(|coord| coord.y),
    }
}

impl ApproximationGrid {
    pub fn convert(&self, point: Coord3d) -> Result<Coord3d, Error> {
        let Bounds {
            min_x,
            min_y,
            max_x,
            max_y,
        } = self.bounds;
        let inside = (min_x..=max_x).contains(&point.x) && (min_y..=max_y).contains(&point.y);
        if !inside {
            return Err(Error::PointOutsideApproximationGrid {
                point,
                bounds: self.bounds,
            });
        }
        let mut index = self.nodes.len() - 1;
        loop {
            match &self.nodes[index] {
                GridNode::SplitAtX { x, left, right } => {
                    index = if point.x < *x { *left } else { *right };
                }
                GridNode::SplitAtY { y, below, above } => {
                    index = if point.y < *y { *below } else { *above };
                }
                GridNode::Cell(cell) => {
                    let Coord { x, y } = bilinear(
                        &cell.corners,
                        (point.x - cell.min.x) / (cell.max.x - cell.min.x),
                        (point.y - cell.min.y) / (cell.max.y - cell.min.y),
                    );
                    return Ok(Coord3d { x, y, z: point.z });
                }
            }
        }
    }

    pub fn convert_columns(&self, x: &mut [f64], y: &mut [f64]) -> Result<(), Error> {
        if y.len() != x.len() {
            return Err(Error::ColumnLengthMismatch {
                column: "y",
                length: y.len(),
                x_length: x.len(),
            });
        }
        for (x, y) in x.iter_mut().zip(y.iter_mut()) {
            let converted = self.convert(Coord3d::new(*x, *y, 0.0))?;
            *x = converted.x;
            *y = converted.y;
        }
        Ok(())
    }

    pub fn cell_count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|node| matches!(node, GridNode::Cell(_)))
            .count()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct LatticePoint {
    column: u32,
    row: u32,
}

#[derive(Debug, Clone, Copy)]
struct LatticeCell {
    min_column: u32,
    max_column: u32,
    min_row: u32,
    max_row: u32,
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    target: Coord3d,
    candidate: usize,
}

struct SplitRequest {
    along_x: bool,
    along_y: bool,
    reason: String,
}

enum CellCheck {
    Fits { corners: [Coord; 4] },
    Splits(SplitRequest),
}

fn split_along_both(reason: String) -> CellCheck {
    CellCheck::Splits(SplitRequest {
        along_x: true,
        along_y: true,
        reason,
    })
}

fn lattice_coordinate(min: f64, max: f64, index: u32) -> f64 {
    let fraction = f64::from(index) / f64::from(LATTICE_SIZE);
    min * (1.0 - fraction) + max * fraction
}

struct GridBuilder<'transform> {
    transform: &'transform Transform,
    bounds: Bounds,
    maximum_error: f64,
    samples: HashMap<LatticePoint, Sample>,
    jacobians: HashMap<LatticePoint, Jacobian>,
    nodes: Vec<GridNode>,
}

impl GridBuilder<'_> {
    fn source_x(&self, column: u32) -> f64 {
        lattice_coordinate(self.bounds.min_x, self.bounds.max_x, column)
    }

    fn source_y(&self, row: u32) -> f64 {
        lattice_coordinate(self.bounds.min_y, self.bounds.max_y, row)
    }

    fn source_point(&self, point: LatticePoint) -> Coord3d {
        Coord3d::new(self.source_x(point.column), self.source_y(point.row), 0.0)
    }

    fn sample(&mut self, point: LatticePoint) -> Result<Sample, Error> {
        if let Some(sample) = self.samples.get(&point) {
            return Ok(*sample);
        }
        let (target, candidate) = self
            .transform
            .convert_choosing_candidate(self.source_point(point))?;
        let sample = Sample { target, candidate };
        self.samples.insert(point, sample);
        Ok(sample)
    }

    fn jacobian(&mut self, point: LatticePoint) -> Result<Jacobian, Error> {
        if let Some(jacobian) = self.jacobians.get(&point) {
            return Ok(*jacobian);
        }
        let jacobian = self.transform.jacobian(self.source_point(point))?;
        self.jacobians.insert(point, jacobian);
        Ok(jacobian)
    }

    fn check(&mut self, cell: LatticeCell) -> Result<CellCheck, Error> {
        let middle_column = (cell.min_column + cell.max_column) / 2;
        let middle_row = (cell.min_row + cell.max_row) / 2;
        let at = |column, row| LatticePoint { column, row };
        let corner_points = [
            at(cell.min_column, cell.min_row),
            at(cell.max_column, cell.min_row),
            at(cell.min_column, cell.max_row),
            at(cell.max_column, cell.max_row),
        ];
        let bottom = at(middle_column, cell.min_row);
        let top = at(middle_column, cell.max_row);
        let left = at(cell.min_column, middle_row);
        let right = at(cell.max_column, middle_row);
        let centre = at(middle_column, middle_row);

        let checked_points = [
            corner_points[0],
            corner_points[1],
            corner_points[2],
            corner_points[3],
            bottom,
            top,
            left,
            right,
            centre,
        ];
        for point in checked_points {
            let source = self.source_point(point);
            let sample = match self.sample(point) {
                Ok(sample) => sample,
                Err(error) => {
                    return Ok(split_along_both(format!(
                        "{source:?} does not convert: {error}"
                    )));
                }
            };
            let Coord3d { x, y, z } = sample.target;
            if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                return Ok(split_along_both(format!(
                    "{source:?} converts to {:?}, which is not finite",
                    sample.target
                )));
            }
            if z.abs() > self.maximum_error {
                return Err(Error::ApproximationGridHeightChanged {
                    point: source,
                    height: z,
                });
            }
        }
        let first_candidate = self.samples[&corner_points[0]].candidate;
        if let Some(point) = checked_points
            .iter()
            .find(|point| self.samples[point].candidate != first_candidate)
        {
            return Ok(split_along_both(format!(
                "{:?} and {:?} convert through different operations",
                self.source_point(corner_points[0]),
                self.source_point(*point)
            )));
        }

        let corner_jacobians: Result<Vec<Jacobian>, Error> = corner_points
            .iter()
            .map(|&point| self.jacobian(point))
            .collect();
        let jacobians = match corner_jacobians {
            Ok(jacobians) => jacobians,
            Err(error @ Error::JacobianStencilPointFailed { .. }) => {
                return Ok(split_along_both(error.to_string()));
            }
            Err(error) => return Err(error),
        };
        let [lower_left, lower_right, upper_left, upper_right] =
            [0, 1, 2, 3].map(|corner| jacobians[corner]);
        let x_column = |jacobian: Jacobian| Coord::new(jacobian.x_per_x, jacobian.y_per_x);
        let y_column = |jacobian: Jacobian| Coord::new(jacobian.x_per_y, jacobian.y_per_y);
        let change = |from: Coord, to: Coord| (to.x - from.x).hypot(to.y - from.y);
        let width = self.source_x(cell.max_column) - self.source_x(cell.min_column);
        let height = self.source_y(cell.max_row) - self.source_y(cell.min_row);
        // linear interpolation over a width w errs by up to w squared over 8 times the second derivative
        let x_estimate = width / 8.0
            * change(x_column(lower_left), x_column(lower_right))
                .max(change(x_column(upper_left), x_column(upper_right)));
        let y_estimate = height / 8.0
            * change(y_column(lower_left), y_column(upper_left))
                .max(change(y_column(lower_right), y_column(upper_right)));
        if !(x_estimate.is_finite() && y_estimate.is_finite()) {
            return Ok(split_along_both(format!(
                "the Jacobians at the corners of the cell are not finite: {jacobians:?}"
            )));
        }

        let half_maximum_error = self.maximum_error / 2.0;
        let mut along_x = x_estimate > half_maximum_error;
        let mut along_y = y_estimate > half_maximum_error;
        let mut reasons: Vec<String> = [("x", x_estimate), ("y", y_estimate)]
            .into_iter()
            .filter(|(_, estimate)| *estimate > half_maximum_error)
            .map(|(axis, estimate)| {
                format!("the corner Jacobians estimate an interpolation error of {estimate} along {axis}")
            })
            .collect();
        let corners = corner_points.map(|point| {
            let Coord3d { x, y, .. } = self.samples[&point].target;
            Coord { x, y }
        });
        let interpolation_error = |point: LatticePoint, fraction_x: f64, fraction_y: f64| {
            let interpolated = bilinear(&corners, fraction_x, fraction_y);
            let exact = self.samples[&point].target;
            (interpolated.x - exact.x).hypot(interpolated.y - exact.y)
        };
        let mut interpolation_reason = |point: LatticePoint, distance: f64| {
            reasons.push(format!(
                "interpolation is {distance} from Transform::convert at {:?}",
                self.source_point(point)
            ));
        };
        for (point, fraction_x, fraction_y) in [
            (bottom, 0.5, 0.0),
            (top, 0.5, 1.0),
            (left, 0.0, 0.5),
            (right, 1.0, 0.5),
        ] {
            let distance = interpolation_error(point, fraction_x, fraction_y);
            if distance > self.maximum_error {
                along_x |= fraction_x == 0.5;
                along_y |= fraction_y == 0.5;
                interpolation_reason(point, distance);
            }
        }
        let centre_distance = interpolation_error(centre, 0.5, 0.5);
        if centre_distance > self.maximum_error {
            let no_axis_chosen = !along_x && !along_y;
            along_x |= no_axis_chosen;
            along_y |= no_axis_chosen;
            interpolation_reason(centre, centre_distance);
        }
        if reasons.is_empty() {
            return Ok(CellCheck::Fits { corners });
        }
        Ok(CellCheck::Splits(SplitRequest {
            along_x,
            along_y,
            reason: reasons.join(", "),
        }))
    }

    fn build_cell(&mut self, cell: LatticeCell) -> Result<usize, Error> {
        let width = cell.max_column - cell.min_column;
        let height = cell.max_row - cell.min_row;
        let splits_along_x = if width > ROOT_CELL_LATTICE_WIDTH {
            true
        } else if height > ROOT_CELL_LATTICE_WIDTH {
            false
        } else {
            match self.check(cell)? {
                CellCheck::Fits { corners } => {
                    self.nodes.push(GridNode::Cell(GridCell {
                        min: Coord::new(
                            self.source_x(cell.min_column),
                            self.source_y(cell.min_row),
                        ),
                        max: Coord::new(
                            self.source_x(cell.max_column),
                            self.source_y(cell.max_row),
                        ),
                        corners,
                    }));
                    return Ok(self.nodes.len() - 1);
                }
                CellCheck::Splits(request) => {
                    let x_can_split = request.along_x && width > SMALLEST_CELL_LATTICE_WIDTH;
                    let y_can_split = request.along_y && height > SMALLEST_CELL_LATTICE_WIDTH;
                    match (x_can_split, y_can_split) {
                        (false, false) => {
                            return Err(Error::ApproximationGridCellFailed {
                                cell: Bounds {
                                    min_x: self.source_x(cell.min_column),
                                    min_y: self.source_y(cell.min_row),
                                    max_x: self.source_x(cell.max_column),
                                    max_y: self.source_y(cell.max_row),
                                },
                                reason: request.reason,
                            });
                        }
                        (true, true) => width >= height,
                        (x_can_split, _) => x_can_split,
                    }
                }
            }
        };
        let node = if splits_along_x {
            let middle = (cell.min_column + cell.max_column) / 2;
            GridNode::SplitAtX {
                x: self.source_x(middle),
                left: self.build_cell(LatticeCell {
                    max_column: middle,
                    ..cell
                })?,
                right: self.build_cell(LatticeCell {
                    min_column: middle,
                    ..cell
                })?,
            }
        } else {
            let middle = (cell.min_row + cell.max_row) / 2;
            GridNode::SplitAtY {
                y: self.source_y(middle),
                below: self.build_cell(LatticeCell {
                    max_row: middle,
                    ..cell
                })?,
                above: self.build_cell(LatticeCell {
                    min_row: middle,
                    ..cell
                })?,
            }
        };
        self.nodes.push(node);
        Ok(self.nodes.len() - 1)
    }
}

impl Transform {
    pub fn approximation_grid(
        &self,
        bounds: Bounds,
        maximum_error: f64,
    ) -> Result<ApproximationGrid, Error> {
        let Bounds {
            min_x,
            min_y,
            max_x,
            max_y,
        } = bounds;
        let all_finite = [min_x, min_y, max_x, max_y, maximum_error]
            .iter()
            .all(|value| value.is_finite());
        if !(all_finite && min_x < max_x && min_y < max_y && maximum_error > 0.0) {
            return Err(Error::InvalidApproximationGridInput {
                bounds,
                maximum_error,
            });
        }
        let mut builder = GridBuilder {
            transform: self,
            bounds,
            maximum_error,
            samples: HashMap::new(),
            jacobians: HashMap::new(),
            nodes: Vec::new(),
        };
        builder.build_cell(LatticeCell {
            min_column: 0,
            max_column: LATTICE_SIZE,
            min_row: 0,
            max_row: LATTICE_SIZE,
        })?;
        Ok(ApproximationGrid {
            bounds,
            nodes: builder.nodes,
        })
    }
}
