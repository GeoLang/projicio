use crate::angle::degrees_minutes_seconds_text;
use crate::{
    AngleNotation, Course, Curve, CurveElements, Direction, Error, Point, Turn, WrittenValue,
    inverse, parse_angle,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WrittenCourse {
    Line {
        direction: Direction,
        distance: WrittenValue,
    },
    TangentCurve {
        elements: CurveElements,
        turn: Turn,
    },
    Curve {
        elements: CurveElements,
        turn: Turn,
        chord_direction: Direction,
    },
}

fn whole_seconds(direction: Direction) -> Result<Direction, Error> {
    Direction::parse_quadrant_bearing(&direction.quadrant_bearing(), AngleNotation::AsWritten)
}

fn rounded_curve(curve: &Curve) -> Result<CurveElements, Error> {
    let central_angle = degrees_minutes_seconds_text(curve.central_angle_radians(), 1, 0);
    Ok(CurveElements {
        radius: Some(WrittenValue::rounded_to_hundredths(curve.radius())),
        central_angle_radians: Some(parse_angle(&central_angle, AngleNotation::AsWritten)?),
        ..CurveElements::default()
    })
}

impl WrittenCourse {
    pub fn rounded_to_seconds_and_hundredths(course: &Course) -> Result<Self, Error> {
        Ok(match course {
            Course::Line {
                direction,
                distance,
            } => Self::Line {
                direction: whole_seconds(*direction)?,
                distance: WrittenValue::rounded_to_hundredths(*distance),
            },
            Course::TangentCurve { curve, turn } => Self::TangentCurve {
                elements: rounded_curve(curve)?,
                turn: *turn,
            },
            Course::Curve {
                curve,
                turn,
                chord_direction,
            } => Self::Curve {
                elements: rounded_curve(curve)?,
                turn: *turn,
                chord_direction: whole_seconds(*chord_direction)?,
            },
        })
    }

    pub fn course(&self) -> Result<Course, Error> {
        Ok(match *self {
            Self::Line {
                direction,
                distance,
            } => Course::Line {
                direction,
                distance: distance.value,
            },
            Self::TangentCurve { elements, turn } => Course::TangentCurve {
                curve: Curve::from_elements(elements)?,
                turn,
            },
            Self::Curve {
                elements,
                turn,
                chord_direction,
            } => Course::Curve {
                curve: Curve::from_elements(elements)?,
                turn,
                chord_direction,
            },
        })
    }
}

pub fn courses_between(points: &[Point]) -> Result<Vec<WrittenCourse>, Error> {
    points
        .windows(2)
        .map(|side| {
            let (direction, distance) = inverse(side[0], side[1])?;
            WrittenCourse::rounded_to_seconds_and_hundredths(&Course::Line {
                direction,
                distance,
            })
        })
        .collect()
}
