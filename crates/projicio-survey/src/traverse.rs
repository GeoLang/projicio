use std::f64::consts::PI;

use crate::{Curve, Direction, Error, Turn};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub easting: f64,
    pub northing: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Course {
    Line {
        direction: Direction,
        distance: f64,
    },
    TangentCurve {
        curve: Curve,
        turn: Turn,
    },
    Curve {
        curve: Curve,
        turn: Turn,
        chord_direction: Direction,
    },
}

impl Course {
    pub fn scaled(self, factor: f64) -> Self {
        match self {
            Self::Line {
                direction,
                distance,
            } => Self::Line {
                direction,
                distance: distance * factor,
            },
            Self::TangentCurve { curve, turn } => Self::TangentCurve {
                curve: curve.scaled(factor),
                turn,
            },
            Self::Curve {
                curve,
                turn,
                chord_direction,
            } => Self::Curve {
                curve: curve.scaled(factor),
                turn,
                chord_direction,
            },
        }
    }

    pub fn turned_right(self, radians: f64) -> Self {
        match self {
            Self::Line {
                direction,
                distance,
            } => Self::Line {
                direction: direction.turned_right(radians),
                distance,
            },
            Self::TangentCurve { .. } => self,
            Self::Curve {
                curve,
                turn,
                chord_direction,
            } => Self::Curve {
                curve,
                turn,
                chord_direction: chord_direction.turned_right(radians),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawnLine {
    pub points: Vec<Point>,
    pub course_ends: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdjustmentRule {
    Compass,
    Transit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Misclosure {
    pub easting: f64,
    pub northing: f64,
}

impl Misclosure {
    pub fn length(&self) -> f64 {
        self.easting.hypot(self.northing)
    }

    pub fn direction(&self) -> Option<Direction> {
        (self.length() > 0.0)
            .then(|| Direction::from_azimuth_radians(self.easting.atan2(self.northing)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Leg {
    pub chord_direction: Direction,
    pub chord_length: f64,
    pub curve: Option<(Curve, Turn)>,
}

impl Leg {
    pub fn end_tangent(&self) -> Direction {
        self.chord_direction.turned_right(self.half_turn_right())
    }

    fn length(&self) -> f64 {
        self.curve
            .map_or(self.chord_length, |(curve, _)| curve.arc_length())
    }

    pub fn half_turn_right(&self) -> f64 {
        self.curve.map_or(0.0, |(curve, turn)| match turn {
            Turn::Left => -curve.central_angle_radians() / 2.0,
            Turn::Right => curve.central_angle_radians() / 2.0,
        })
    }

    pub fn end_from(&self, start: Point) -> Point {
        Point {
            easting: start.easting + self.departure(),
            northing: start.northing + self.latitude(),
        }
    }

    fn departure(&self) -> f64 {
        self.chord_length * self.chord_direction.azimuth_radians().sin()
    }

    fn latitude(&self) -> f64 {
        self.chord_length * self.chord_direction.azimuth_radians().cos()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Traverse {
    courses: Vec<Course>,
    legs: Vec<Leg>,
    points: Vec<Point>,
    end: Point,
}

fn legs_of(courses: &[Course]) -> Result<Vec<Leg>, Error> {
    let mut legs: Vec<Leg> = Vec::with_capacity(courses.len());
    for (index, course) in courses.iter().enumerate() {
        legs.push(match *course {
            Course::Line { distance, .. } if !(distance.is_finite() && distance > 0.0) => {
                return Err(Error::Course {
                    course: index + 1,
                    reason: format!("the distance is {distance}"),
                });
            }
            Course::Line {
                direction,
                distance,
            } => Leg {
                chord_direction: direction,
                chord_length: distance,
                curve: None,
            },
            Course::Curve {
                curve,
                turn,
                chord_direction,
            } => Leg {
                chord_direction,
                chord_length: curve.chord_length(),
                curve: Some((curve, turn)),
            },
            Course::TangentCurve { curve, turn } => {
                let previous = legs.last().ok_or_else(|| Error::Course {
                    course: index + 1,
                    reason: "a tangent curve needs a course before it".to_string(),
                })?;
                let tangent = previous.end_tangent();
                let mut leg = Leg {
                    chord_direction: tangent,
                    chord_length: curve.chord_length(),
                    curve: Some((curve, turn)),
                };
                leg.chord_direction = tangent.turned_right(leg.half_turn_right());
                leg
            }
        });
    }
    Ok(legs)
}

impl Traverse {
    pub fn new(start: Point, courses: Vec<Course>, end: Point) -> Result<Self, Error> {
        for coordinate in [start.easting, start.northing, end.easting, end.northing] {
            if !coordinate.is_finite() {
                return Err(Error::NotFinite(coordinate));
            }
        }
        if courses.is_empty() {
            return Err(Error::NoCourses);
        }
        let legs = legs_of(&courses)?;
        let mut points = vec![start];
        let mut last = start;
        for leg in &legs {
            last = leg.end_from(last);
            points.push(last);
        }
        Ok(Self {
            courses,
            legs,
            points,
            end,
        })
    }

    pub fn courses(&self) -> &[Course] {
        &self.courses
    }

    pub(crate) fn legs(&self) -> &[Leg] {
        &self.legs
    }

    pub fn points(&self) -> &[Point] {
        &self.points
    }

    pub fn is_loop(&self) -> bool {
        self.points[0] == self.end
    }

    pub fn perimeter(&self) -> f64 {
        self.legs.iter().map(Leg::length).sum()
    }

    pub fn misclosure(&self) -> Misclosure {
        let last = self.points[self.points.len() - 1];
        Misclosure {
            easting: last.easting - self.end.easting,
            northing: last.northing - self.end.northing,
        }
    }

    pub fn closure_ratio(&self) -> Option<f64> {
        let misclosure = self.misclosure().length();
        (misclosure > 0.0).then(|| self.perimeter() / misclosure)
    }

    pub fn adjusted(&self, rule: AdjustmentRule) -> Result<Self, Error> {
        let misclosure = self.misclosure();
        let total = |size: fn(&Leg) -> f64| self.legs.iter().map(size).sum::<f64>();
        let departure_sizes = total(|leg| leg.departure().abs());
        let latitude_sizes = total(|leg| leg.latitude().abs());
        let perimeter = self.perimeter();
        if rule == AdjustmentRule::Transit {
            for (axis, sizes, misclosure) in [
                ("easting", departure_sizes, misclosure.easting),
                ("northing", latitude_sizes, misclosure.northing),
            ] {
                if sizes == 0.0 && misclosure != 0.0 {
                    return Err(Error::NothingToCorrect { axis, misclosure });
                }
            }
        }
        let share = |size: f64, sizes: f64| if size == 0.0 { 0.0 } else { size / sizes };
        let courses = self
            .legs
            .iter()
            .enumerate()
            .map(|(index, leg)| {
                let (departure_share, latitude_share) = match rule {
                    AdjustmentRule::Compass => (leg.length() / perimeter, leg.length() / perimeter),
                    AdjustmentRule::Transit => (
                        share(leg.departure().abs(), departure_sizes),
                        share(leg.latitude().abs(), latitude_sizes),
                    ),
                };
                let in_course = |error: Error| Error::Course {
                    course: index + 1,
                    reason: error.to_string(),
                };
                let origin = Point {
                    easting: 0.0,
                    northing: 0.0,
                };
                let corrected = Point {
                    easting: leg.departure() - misclosure.easting * departure_share,
                    northing: leg.latitude() - misclosure.northing * latitude_share,
                };
                let (direction, distance) = inverse(origin, corrected).map_err(in_course)?;
                Ok(match leg.curve {
                    None => Course::Line {
                        direction,
                        distance,
                    },
                    Some((curve, turn)) => Course::Curve {
                        curve: curve.with_chord_length(distance).map_err(in_course)?,
                        turn,
                        chord_direction: direction,
                    },
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Self::new(self.points[0], courses, self.end)
    }

    pub fn drawn_line(&self, largest_step_radians: f64) -> DrawnLine {
        let mut line = vec![self.points[0]];
        let mut course_ends = Vec::with_capacity(self.legs.len());
        for ((leg, start), end) in self.legs.iter().zip(&self.points).zip(&self.points[1..]) {
            if let Some((curve, _)) = leg.curve {
                let radius = curve.radius();
                let half_turn = leg.half_turn_right();
                let start_tangent = leg.chord_direction.turned_right(-half_turn);
                let steps = (2.0 * half_turn.abs() / largest_step_radians).ceil() as usize;
                for step in 1..steps {
                    let half_turned = half_turn * step as f64 / steps as f64;
                    let azimuth = start_tangent.turned_right(half_turned).azimuth_radians();
                    let chord_length = 2.0 * radius * half_turned.abs().sin();
                    line.push(Point {
                        easting: start.easting + chord_length * azimuth.sin(),
                        northing: start.northing + chord_length * azimuth.cos(),
                    });
                }
            }
            course_ends.push(line.len());
            line.push(*end);
        }
        DrawnLine {
            points: line,
            course_ends,
        }
    }
}

pub fn inverse(from: Point, to: Point) -> Result<(Direction, f64), Error> {
    let easting = to.easting - from.easting;
    let northing = to.northing - from.northing;
    let distance = easting.hypot(northing);
    if distance == 0.0 {
        return Err(Error::SamePoint);
    }
    Ok((
        Direction::from_azimuth_radians(easting.atan2(northing)),
        distance,
    ))
}

#[derive(Debug, Clone, PartialEq)]
pub struct AngleTraverse {
    pub directions: Vec<Direction>,
    pub angular_misclosure_radians: f64,
}

pub fn directions_from_angles(
    azimuth_to_backsight: Direction,
    clockwise_angles_radians: &[f64],
    closing_azimuth: Direction,
) -> Result<AngleTraverse, Error> {
    if clockwise_angles_radians.is_empty() {
        return Err(Error::NoCourses);
    }
    let directions_with_correction = |correction: f64| {
        let mut backsight = azimuth_to_backsight;
        clockwise_angles_radians
            .iter()
            .map(|angle| {
                let direction = backsight.turned_right(angle + correction);
                backsight = direction.turned_right(PI);
                direction
            })
            .collect::<Vec<_>>()
    };
    let measured = directions_with_correction(0.0);
    let closing = measured[measured.len() - 1];
    let difference = closing.turned_right(-closing_azimuth.azimuth_radians());
    let angular_misclosure_radians = if difference.azimuth_radians() > PI {
        difference.azimuth_radians() - 2.0 * PI
    } else {
        difference.azimuth_radians()
    };
    let mut directions = directions_with_correction(
        -angular_misclosure_radians / clockwise_angles_radians.len() as f64,
    );
    directions.pop();
    Ok(AngleTraverse {
        directions,
        angular_misclosure_radians,
    })
}
