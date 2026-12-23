use crate::{Direction, Error, Point};

#[derive(Clone, Copy)]
pub(crate) struct Offset {
    pub east: f64,
    pub north: f64,
}

impl Offset {
    pub fn between(from: Point, to: Point) -> Self {
        Self {
            east: to.easting - from.easting,
            north: to.northing - from.northing,
        }
    }

    pub fn from(self, point: Point, scale: f64) -> Point {
        Point {
            easting: point.easting + self.east * scale,
            northing: point.northing + self.north * scale,
        }
    }

    pub fn turned_left(self) -> Self {
        Self {
            east: -self.north,
            north: self.east,
        }
    }

    pub fn length(self) -> f64 {
        self.east.hypot(self.north)
    }

    pub fn dot(self, other: Self) -> f64 {
        self.east * other.east + self.north * other.north
    }

    pub fn cross(self, other: Self) -> f64 {
        self.east * other.north - self.north * other.east
    }
}

pub(crate) struct Line {
    pub through: Point,
    pub along: Offset,
}

pub(crate) struct Circle {
    pub center: Point,
    pub radius: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Locus {
    Line {
        through: Point,
        direction: Direction,
    },
    Circle {
        center: Point,
        radius: f64,
    },
}

enum Shape {
    Line(Line),
    Circle(Circle),
}

impl Locus {
    fn shape(self) -> Result<Shape, Error> {
        let (point, size) = match self {
            Self::Line { through, .. } => (through, 1.0),
            Self::Circle { center, radius } => (center, radius),
        };
        for number in [point.easting, point.northing, size] {
            if !number.is_finite() {
                return Err(Error::NotFinite(number));
            }
        }
        if size <= 0.0 {
            return Err(Error::NoRadius(size));
        }
        Ok(match self {
            Self::Line { through, direction } => {
                let (east, north) = direction.azimuth_radians().sin_cos();
                Shape::Line(Line {
                    through,
                    along: Offset { east, north },
                })
            }
            Self::Circle { center, radius } => Shape::Circle(Circle { center, radius }),
        })
    }
}

// the sine of the angle between two directions, a hundredth of a second
const SMALLEST_ANGLE_BETWEEN_LINES: f64 = 5e-8;
const TANGENCY_TOLERANCE: f64 = 1e-9;

pub fn intersect(first: Locus, second: Locus) -> Result<Vec<Point>, Error> {
    Ok(match (first.shape()?, second.shape()?) {
        (Shape::Line(first), Shape::Line(second)) => {
            if first.along.cross(second.along).abs() < SMALLEST_ANGLE_BETWEEN_LINES {
                return Err(Error::ParallelDirections);
            }
            line_crossing(&first, &second).into_iter().collect()
        }
        (Shape::Line(line), Shape::Circle(circle)) | (Shape::Circle(circle), Shape::Line(line)) => {
            line_and_circle_crossings(&line, &circle)
        }
        (Shape::Circle(first), Shape::Circle(second)) => {
            if first.center == second.center && first.radius == second.radius {
                return Err(Error::SameCircle);
            }
            circle_crossings(&first, &second)
        }
    })
}

pub(crate) fn line_crossing(first: &Line, second: &Line) -> Option<Point> {
    let cross = first.along.cross(second.along);
    if cross == 0.0 {
        return None;
    }
    let between_starts = Offset::between(first.through, second.through);
    Some(
        first
            .along
            .from(first.through, between_starts.cross(second.along) / cross),
    )
}

fn points_beside(foot: Point, toward: Offset, foot_distance: f64, radius: f64) -> Vec<Point> {
    // rounding puts a circle that touches a line on either side of it
    if (foot_distance.abs() - radius).abs() <= TANGENCY_TOLERANCE * radius {
        return vec![foot];
    }
    if foot_distance.abs() > radius {
        return Vec::new();
    }
    let half = (radius.powi(2) - foot_distance.powi(2)).sqrt();
    [-half, half]
        .map(|half| toward.from(foot, half / toward.length()))
        .to_vec()
}

pub(crate) fn line_and_circle_crossings(line: &Line, circle: &Circle) -> Vec<Point> {
    let length = line.along.length();
    let to_center = Offset::between(line.through, circle.center);
    let across = line.along.cross(to_center) / length;
    let foot = line
        .along
        .from(line.through, line.along.dot(to_center) / length.powi(2));
    points_beside(foot, line.along, across, circle.radius)
}

pub(crate) fn circle_crossings(first: &Circle, second: &Circle) -> Vec<Point> {
    let centers = Offset::between(first.center, second.center);
    let distance = centers.length();
    if distance == 0.0 {
        return Vec::new();
    }
    let along =
        (first.radius.powi(2) - second.radius.powi(2) + distance.powi(2)) / (2.0 * distance);
    let foot = centers.from(first.center, along / distance);
    points_beside(foot, centers.turned_left(), along, first.radius)
}
