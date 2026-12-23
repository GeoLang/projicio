use std::f64::consts::TAU;
use std::fmt;

use crate::intersection::{
    Circle, Line, Offset, circle_crossings, line_and_circle_crossings, line_crossing,
};
use crate::{Point, Traverse};

// the FGCC's third order class II traverses close within one part in 5000
const LARGEST_IGNORED_GAP_RATIO: f64 = 1.0 / 5000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Course(usize),
    ClosingGap,
}

impl fmt::Display for Side {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Course(number) => write!(formatter, "course {number}"),
            Self::ClosingGap => write!(formatter, "the closing gap"),
        }
    }
}

struct Path {
    side: Side,
    from: Point,
    to: Point,
    right_turn_radians: f64,
}

impl Path {
    fn chord(&self) -> Offset {
        Offset::between(self.from, self.to)
    }

    fn line(&self) -> Line {
        Line {
            through: self.from,
            along: self.chord(),
        }
    }

    fn middle(&self) -> Point {
        let chord = self.chord();
        let bulge = (self.right_turn_radians / 4.0).tan() / 2.0;
        chord.turned_left().from(chord.from(self.from, 0.5), bulge)
    }

    fn circle(&self) -> Option<Circle> {
        if self.right_turn_radians == 0.0 {
            return None;
        }
        let chord = self.chord();
        let half_turn = self.right_turn_radians / 2.0;
        Some(Circle {
            center: chord
                .turned_left()
                .from(chord.from(self.from, 0.5), -0.5 / half_turn.tan()),
            radius: chord.length() / (2.0 * half_turn.sin().abs()),
        })
    }

    fn includes(&self, point: Point, tolerance: f64) -> bool {
        let Some(circle) = self.circle() else {
            let chord = self.chord();
            let length = chord.length();
            let to_point = Offset::between(self.from, point);
            let along = chord.dot(to_point) / length;
            let across = chord.cross(to_point) / length;
            return across.abs() <= tolerance && along >= -tolerance && along <= length + tolerance;
        };
        let to_start = Offset::between(circle.center, self.from);
        let to_point = Offset::between(circle.center, point);
        let left_turn = to_start.cross(to_point).atan2(to_start.dot(to_point));
        let along = (-left_turn * self.right_turn_radians.signum()).rem_euclid(TAU);
        let angle_tolerance = tolerance / circle.radius;
        (to_point.length() - circle.radius).abs() <= tolerance
            && (along <= self.right_turn_radians.abs() + angle_tolerance
                || along >= TAU - angle_tolerance)
    }

    fn shared_points(&self, other: &Self, tolerance: f64) -> Vec<Point> {
        let crossings = match (self.circle(), other.circle()) {
            (None, None) => line_crossing(&self.line(), &other.line())
                .into_iter()
                .collect(),
            (None, Some(circle)) => line_and_circle_crossings(&self.line(), &circle),
            (Some(circle), None) => line_and_circle_crossings(&other.line(), &circle),
            (Some(circle), Some(other_circle)) => circle_crossings(&circle, &other_circle),
        };
        // sides that run along each other have no single crossing, and one contains a point of the other
        let points_of_sides = [self, other]
            .into_iter()
            .flat_map(|path| [path.from, path.middle(), path.to]);
        points_of_sides
            .chain(crossings)
            .filter(|point| self.includes(*point, tolerance) && other.includes(*point, tolerance))
            .collect()
    }
}

impl Traverse {
    pub fn closes(&self) -> bool {
        self.misclosure().length() <= self.perimeter() * LARGEST_IGNORED_GAP_RATIO
    }

    fn boundary(&self) -> Vec<Path> {
        let start = Point {
            easting: 0.0,
            northing: 0.0,
        };
        let mut paths: Vec<Path> = Vec::with_capacity(self.legs().len() + 1);
        let mut from = start;
        for (index, leg) in self.legs().iter().enumerate() {
            let to = leg.end_from(from);
            paths.push(Path {
                side: Side::Course(index + 1),
                from,
                to,
                right_turn_radians: 2.0 * leg.half_turn_right(),
            });
            from = to;
        }
        if !self.closes() {
            paths.push(Path {
                side: Side::ClosingGap,
                from,
                to: start,
                right_turn_radians: 0.0,
            });
        } else if let Some(last) = paths.last_mut() {
            last.to = start;
        }
        paths
    }

    pub(crate) fn crossing_sides(&self) -> Option<(Side, Side)> {
        let paths = self.boundary();
        // rounding in the coordinates of points, and in where a tangent line meets its curve
        let tolerance = self.perimeter() * 1e-9;
        let corner_tolerance = self.perimeter() * 1e-6;
        let is_corner_of_both = |point: Point, first: usize, second: usize| {
            let next = |index: usize| (index + 1) % paths.len();
            let is_at = |corner: Point| Offset::between(corner, point).length() <= corner_tolerance;
            (next(first) == second && is_at(paths[second].from))
                || (next(second) == first && is_at(paths[first].from))
        };
        (0..paths.len())
            .flat_map(|first| (first + 1..paths.len()).map(move |second| (first, second)))
            .find(|&(first, second)| {
                paths[first]
                    .shared_points(&paths[second], tolerance)
                    .into_iter()
                    .any(|point| !is_corner_of_both(point, first, second))
            })
            .map(|(first, second)| (paths[first].side, paths[second].side))
    }
}
