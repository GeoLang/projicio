use std::f64::consts::PI;

use crate::{
    CentringErrors, CoordinateConstraint, Curve, Datum, Direction, DistanceError, Error,
    Measurement, MeasurementSurface, Network, Observation, Station, StationCoordinate,
    StationPosition, Turn, Weight,
};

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CourseErrors {
    pub distance: DistanceError,
    pub direction_radians: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AdjustmentRule {
    Compass,
    Transit,
    LeastSquares(CourseErrors),
}

impl AdjustmentRule {
    pub fn scaled(self, factor: f64) -> Self {
        match self {
            Self::Compass | Self::Transit => self,
            Self::LeastSquares(errors) => Self::LeastSquares(CourseErrors {
                distance: DistanceError {
                    constant: errors.distance.constant * factor,
                    ..errors.distance
                },
                ..errors
            }),
        }
    }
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

struct CorrectionShares {
    departure: f64,
    latitude: f64,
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

    fn least_squares_chords(&self, errors: CourseErrors) -> Result<Vec<Point>, Error> {
        let course_count = self.legs.len();
        if course_count == 1 {
            return Err(Error::Course {
                course: 1,
                reason: "a single course has no point to adjust".to_string(),
            });
        }
        let station = |index: usize, point: Point, constraint: CoordinateConstraint| Station {
            name: (index + 1).to_string(),
            position: Some(StationPosition {
                easting: StationCoordinate {
                    value: point.easting,
                    constraint,
                },
                northing: StationCoordinate {
                    value: point.northing,
                    constraint,
                },
            }),
            height: None,
        };
        let mut stations = vec![station(0, self.points[0], CoordinateConstraint::Fixed)];
        stations.extend(
            (1..course_count)
                .map(|index| station(index, self.points[index], CoordinateConstraint::Free)),
        );
        let end = if self.is_loop() {
            0
        } else {
            stations.push(station(course_count, self.end, CoordinateConstraint::Fixed));
            course_count
        };
        let observations = self
            .legs
            .iter()
            .enumerate()
            .flat_map(|(from, leg)| {
                let to = if from + 1 == course_count {
                    end
                } else {
                    from + 1
                };
                let length = leg.chord_length;
                [
                    (
                        Measurement::Distance { from, to, length },
                        errors.distance.standard_error(length),
                    ),
                    (
                        Measurement::Azimuth {
                            from,
                            to,
                            azimuth: leg.chord_direction,
                        },
                        errors.direction_radians,
                    ),
                ]
            })
            .map(|(measurement, standard_error)| Observation {
                measurement,
                weight: Weight::StandardError(standard_error),
                centring: CentringErrors::default(),
            })
            .collect();
        let network = Network {
            metres_per_unit: 1.0,
            stations,
            direction_set_stations: Vec::new(),
            observations,
        };
        let adjusted = network.adjusted(Datum::FromStations, &MeasurementSurface::Grid)?;
        let mut points: Vec<Point> = adjusted
            .stations
            .iter()
            .filter_map(|station| station.position)
            .map(|position| Point {
                easting: position.easting.value,
                northing: position.northing.value,
            })
            .collect();
        if self.is_loop() {
            points.push(points[0]);
        }
        Ok(points
            .windows(2)
            .map(|ends| Point {
                easting: ends[1].easting - ends[0].easting,
                northing: ends[1].northing - ends[0].northing,
            })
            .collect())
    }

    fn chords_less_misclosure(&self, shares: impl Fn(&Leg) -> CorrectionShares) -> Vec<Point> {
        let misclosure = self.misclosure();
        self.legs
            .iter()
            .map(|leg| {
                let CorrectionShares {
                    departure,
                    latitude,
                } = shares(leg);
                Point {
                    easting: leg.departure() - misclosure.easting * departure,
                    northing: leg.latitude() - misclosure.northing * latitude,
                }
            })
            .collect()
    }

    fn compass_rule_chords(&self) -> Vec<Point> {
        let perimeter = self.perimeter();
        self.chords_less_misclosure(|leg| {
            let share = leg.length() / perimeter;
            CorrectionShares {
                departure: share,
                latitude: share,
            }
        })
    }

    fn transit_rule_chords(&self) -> Result<Vec<Point>, Error> {
        let misclosure = self.misclosure();
        let total = |size: fn(&Leg) -> f64| self.legs.iter().map(size).sum::<f64>();
        let departure_sizes = total(|leg| leg.departure().abs());
        let latitude_sizes = total(|leg| leg.latitude().abs());
        for (axis, sizes, misclosure) in [
            ("easting", departure_sizes, misclosure.easting),
            ("northing", latitude_sizes, misclosure.northing),
        ] {
            if sizes == 0.0 && misclosure != 0.0 {
                return Err(Error::NothingToCorrect { axis, misclosure });
            }
        }
        let share = |size: f64, sizes: f64| if size == 0.0 { 0.0 } else { size / sizes };
        Ok(self.chords_less_misclosure(|leg| CorrectionShares {
            departure: share(leg.departure().abs(), departure_sizes),
            latitude: share(leg.latitude().abs(), latitude_sizes),
        }))
    }

    pub fn adjusted(&self, rule: AdjustmentRule) -> Result<Self, Error> {
        let chords = match rule {
            AdjustmentRule::Compass => self.compass_rule_chords(),
            AdjustmentRule::Transit => self.transit_rule_chords()?,
            AdjustmentRule::LeastSquares(errors) => self.least_squares_chords(errors)?,
        };
        let courses = self
            .legs
            .iter()
            .zip(chords)
            .enumerate()
            .map(|(index, (leg, chord))| {
                let in_course = |error: Error| Error::Course {
                    course: index + 1,
                    reason: error.to_string(),
                };
                let origin = Point {
                    easting: 0.0,
                    northing: 0.0,
                };
                let (direction, distance) = inverse(origin, chord).map_err(in_course)?;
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
