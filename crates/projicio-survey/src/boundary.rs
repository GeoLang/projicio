use std::f64::consts::TAU;
use std::fmt;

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

#[derive(Clone, Copy)]
struct Offset {
    east: f64,
    north: f64,
}

impl Offset {
    fn between(from: Point, to: Point) -> Self {
        Self {
            east: to.easting - from.easting,
            north: to.northing - from.northing,
        }
    }

    fn from(self, point: Point, scale: f64) -> Point {
        Point {
            easting: point.easting + self.east * scale,
            northing: point.northing + self.north * scale,
        }
    }

    fn turned_left(self) -> Self {
        Self {
            east: -self.north,
            north: self.east,
        }
    }

    fn length(self) -> f64 {
        self.east.hypot(self.north)
    }

    fn dot(self, other: Self) -> f64 {
        self.east * other.east + self.north * other.north
    }

    fn cross(self, other: Self) -> f64 {
        self.east * other.north - self.north * other.east
    }
}

struct Path {
    side: Side,
    from: Point,
    to: Point,
    right_turn_radians: f64,
}

struct Circle {
    center: Point,
    radius: f64,
}

impl Path {
    fn chord(&self) -> Offset {
        Offset::between(self.from, self.to)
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
            (None, None) => line_crossing(self, other),
            (None, Some(circle)) => line_and_circle_crossings(self, &circle),
            (Some(circle), None) => line_and_circle_crossings(other, &circle),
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

fn line_crossing(first: &Path, second: &Path) -> Vec<Point> {
    let (first_chord, second_chord) = (first.chord(), second.chord());
    let cross = first_chord.cross(second_chord);
    if cross == 0.0 {
        return Vec::new();
    }
    let between_starts = Offset::between(first.from, second.from);
    vec![first_chord.from(first.from, between_starts.cross(second_chord) / cross)]
}

fn line_and_circle_crossings(line: &Path, circle: &Circle) -> Vec<Point> {
    let chord = line.chord();
    let length = chord.length();
    let to_center = Offset::between(line.from, circle.center);
    let across = chord.cross(to_center) / length;
    if across.abs() > circle.radius {
        return Vec::new();
    }
    let along = chord.dot(to_center) / length;
    let half = (circle.radius.powi(2) - across.powi(2)).sqrt();
    [along - half, along + half]
        .map(|along| chord.from(line.from, along / length))
        .to_vec()
}

fn circle_crossings(first: &Circle, second: &Circle) -> Vec<Point> {
    let centers = Offset::between(first.center, second.center);
    let distance = centers.length();
    let along =
        (first.radius.powi(2) - second.radius.powi(2) + distance.powi(2)) / (2.0 * distance);
    // no crossing gives an along past the first circle, and one shared centre gives NaN or infinity
    if along.is_nan() || along.abs() > first.radius {
        return Vec::new();
    }
    let half = (first.radius.powi(2) - along.powi(2)).sqrt();
    let foot = centers.from(first.center, along / distance);
    [-half, half]
        .map(|half| centers.turned_left().from(foot, half / distance))
        .to_vec()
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
