use crate::{Curve, CurveElements, Direction, Error, Traverse, Turn, WrittenCourse, WrittenValue};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EsriCogoFields {
    pub direction_degrees: f64,
    pub distance: Option<f64>,
    pub radius: Option<f64>,
    pub arc_length: Option<f64>,
    pub radius2: Option<f64>,
}

impl EsriCogoFields {
    pub fn scaled(self, factor: f64) -> Self {
        let scaled = |length: Option<f64>| length.map(|length| length * factor);
        Self {
            direction_degrees: self.direction_degrees,
            distance: scaled(self.distance),
            radius: scaled(self.radius),
            arc_length: scaled(self.arc_length),
            radius2: scaled(self.radius2),
        }
    }
}

impl Traverse {
    pub fn esri_cogo_fields(&self) -> Vec<EsriCogoFields> {
        self.legs()
            .iter()
            .map(|leg| EsriCogoFields {
                direction_degrees: leg.chord_direction.azimuth_radians().to_degrees(),
                distance: leg.curve.is_none().then_some(leg.chord_length),
                // ArcGIS Pro: a positive radius curves to the right
                radius: leg.curve.map(|(curve, turn)| match turn {
                    Turn::Left => -curve.radius(),
                    Turn::Right => curve.radius(),
                }),
                arc_length: leg.curve.map(|(curve, _)| curve.arc_length()),
                radius2: None,
            })
            .collect()
    }
}

// a millionth of a second, the last digit angle_text writes
const SAME_DIRECTION_RADIANS: f64 = 5e-12;

pub fn courses_from_esri_cogo_fields(
    lines: &[EsriCogoFields],
) -> Result<Vec<WrittenCourse>, Error> {
    let mut end_tangent: Option<Direction> = None;
    let mut courses = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let in_course = |reason: String| Error::Course {
            course: index + 1,
            reason,
        };
        if line.radius2.is_some() {
            return Err(in_course(
                "a line with a Radius2 is a spiral, and spirals are not read".to_string(),
            ));
        }
        let direction = Direction::from_azimuth_radians(line.direction_degrees.to_radians());
        match (line.distance, line.radius, line.arc_length) {
            (Some(distance), None, None) => {
                courses.push(WrittenCourse::Line {
                    direction,
                    distance: WrittenValue::shortest(distance),
                });
                end_tangent = Some(direction);
            }
            (None, Some(radius), Some(arc_length)) => {
                let curve = Curve::new(radius.abs(), arc_length / radius.abs())
                    .map_err(|error| in_course(error.to_string()))?;
                let (turn, right_turn) = if radius < 0.0 {
                    (Turn::Left, -curve.central_angle_radians())
                } else {
                    (Turn::Right, curve.central_angle_radians())
                };
                let elements = CurveElements {
                    radius: Some(WrittenValue::shortest(curve.radius())),
                    central_angle_radians: Some(WrittenValue {
                        value: curve.central_angle_radians(),
                        last_digit: SAME_DIRECTION_RADIANS,
                    }),
                    ..CurveElements::default()
                };
                let is_tangent = end_tangent.is_some_and(|tangent| {
                    let from_tangent = tangent.turned_right(right_turn / 2.0).azimuth_radians()
                        - direction.azimuth_radians();
                    from_tangent.sin().abs() < SAME_DIRECTION_RADIANS && from_tangent.cos() > 0.0
                });
                courses.push(if is_tangent {
                    WrittenCourse::TangentCurve { elements, turn }
                } else {
                    WrittenCourse::Curve {
                        elements,
                        turn,
                        chord_direction: direction,
                    }
                });
                end_tangent = Some(direction.turned_right(right_turn / 2.0));
            }
            _ => {
                return Err(in_course(
                    "a line has a Distance, and a curve has a Radius and an ArcLength in its place"
                        .to_string(),
                ));
            }
        }
    }
    Ok(courses)
}
