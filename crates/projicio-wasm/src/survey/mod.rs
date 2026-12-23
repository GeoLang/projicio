use projicio_core::Transform;
use projicio_core::iso19111::Crs;
use projicio_core::iso19111::coordinate_system::AxisDirection;
use projicio_core::iso19111::crs::ProjectedCrs;
use projicio_survey::{
    AngleNotation, AzimuthReference, Course, Curve, CurveElements, DegreeOfCurve, Direction,
    DirectionNotation, Heights, LengthUnit, LineFactors, Point, ProjectedGrid, Turn, WrittenCourse,
    WrittenValue, angle_text, parse_angle,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

mod description;
mod intersection;
mod network;
mod saved_courses;
mod traverse;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsInput {
    crs: String,
    unit: String,
    azimuths_from: AzimuthsFrom,
    packed_angles: bool,
    rotation: Option<String>,
    ground_distances: Option<GroundDistancesInput>,
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum GroundDistancesInput {
    ProjectFactor {
        factor: f64,
    },
    Heights {
        above_geoid: f64,
        geoid: f64,
        unit: String,
    },
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum AzimuthsFrom {
    North,
    South,
}

enum GroundToGrid {
    GridDistances,
    ProjectFactor(f64),
    Heights {
        grid: Box<ProjectedGrid>,
        heights: Heights,
    },
}

struct CombinedFactor {
    value: f64,
    line_factors: Option<LineFactors>,
}

struct Settings {
    unit: LengthUnit,
    crs_units_per_deed_unit: f64,
    notation: DirectionNotation,
    rotation_radians: f64,
    ground_to_grid: GroundToGrid,
}

// 3 km above the sea at the edge of a UTM zone is 0.9995 times 1.001
const LARGEST_PROJECT_FACTOR_DIFFERENCE: f64 = 0.01;

impl Settings {
    fn new(input: SettingsInput) -> Result<Self, String> {
        let unit = length_unit(&input.unit)?;
        let crs = projected_crs(&input.crs)?;
        let angle = if input.packed_angles {
            AngleNotation::PackedDegreesMinutesSeconds
        } else {
            AngleNotation::AsWritten
        };
        let ground_to_grid = match input.ground_distances {
            None => GroundToGrid::GridDistances,
            Some(GroundDistancesInput::ProjectFactor { factor }) => {
                let difference = (factor - 1.0).abs();
                if difference.is_nan() || difference > LARGEST_PROJECT_FACTOR_DIFFERENCE {
                    return Err(format!(
                        "the project factor is {factor}, and it must be between 0.99 and 1.01"
                    ));
                }
                GroundToGrid::ProjectFactor(factor)
            }
            Some(GroundDistancesInput::Heights {
                above_geoid,
                geoid,
                unit,
            }) => {
                let metres = length_unit(&unit)?.metres();
                let geographic = Crs::from((*crs.base_crs).clone()).to_projjson();
                let to_geographic =
                    Transform::new(&input.crs, &geographic).map_err(|error| error.to_string())?;
                let grid = ProjectedGrid::new(to_geographic).map_err(|error| error.to_string())?;
                GroundToGrid::Heights {
                    grid: Box::new(grid),
                    heights: Heights {
                        above_geoid_metres: above_geoid * metres,
                        geoid_metres: geoid * metres,
                    },
                }
            }
        };
        Ok(Self {
            unit,
            crs_units_per_deed_unit: unit.metres() / metres_per_unit(&crs),
            notation: DirectionNotation {
                azimuth_reference: match input.azimuths_from {
                    AzimuthsFrom::North => AzimuthReference::North,
                    AzimuthsFrom::South => AzimuthReference::South,
                },
                angle,
            },
            rotation_radians: input
                .rotation
                .map_or(Ok(0.0), |text| rotation_radians(&text, angle))?,
            ground_to_grid,
        })
    }

    fn factor(&self, from: Point, to: Point) -> Result<CombinedFactor, String> {
        Ok(match &self.ground_to_grid {
            GroundToGrid::GridDistances => CombinedFactor {
                value: 1.0,
                line_factors: None,
            },
            GroundToGrid::ProjectFactor(factor) => CombinedFactor {
                value: *factor,
                line_factors: None,
            },
            GroundToGrid::Heights { grid, heights } => {
                let line_factors = grid
                    .line_factors(from, to, *heights)
                    .map_err(|error| error.to_string())?;
                CombinedFactor {
                    value: line_factors.combined(),
                    line_factors: Some(line_factors),
                }
            }
        })
    }
}

fn length_unit(text: &str) -> Result<LengthUnit, String> {
    text.parse()
        .map_err(|error: projicio_survey::Error| error.to_string())
}

fn rotation_radians(text: &str, notation: AngleNotation) -> Result<f64, String> {
    let text = text.trim();
    let (sign, size) = match text.strip_prefix(['-', '−']) {
        Some(size) => (-1.0, size),
        None => (1.0, text.strip_prefix('+').unwrap_or(text)),
    };
    let angle = parse_angle(size, notation).map_err(|error| format!("the rotation {error}"))?;
    Ok(sign * angle.value)
}

fn point_from([easting, northing]: [f64; 2]) -> Point {
    Point { easting, northing }
}

fn metres_per_unit(crs: &ProjectedCrs) -> f64 {
    crs.coordinate_system.axes[0].unit.conversion_to_si
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum CourseText {
    Line {
        direction: String,
        distance: String,
    },
    TangentCurve {
        turn: TurnText,
        elements: CurveElementsText,
    },
    Curve {
        turn: TurnText,
        elements: CurveElementsText,
        chord_direction: String,
    },
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
enum TurnText {
    Left,
    Right,
}

impl From<TurnText> for Turn {
    fn from(turn: TurnText) -> Self {
        match turn {
            TurnText::Left => Self::Left,
            TurnText::Right => Self::Right,
        }
    }
}

impl From<Turn> for TurnText {
    fn from(turn: Turn) -> Self {
        match turn {
            Turn::Left => Self::Left,
            Turn::Right => Self::Right,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CurveElementsText {
    #[serde(skip_serializing_if = "Option::is_none")]
    radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    degree_of_curve: Option<DegreeOfCurveText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    central_angle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chord: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tangent: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DegreeOfCurveText {
    definition: DegreeOfCurveDefinition,
    angle: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
enum DegreeOfCurveDefinition {
    Arc,
    Chord,
}

impl CourseText {
    fn from_written(course: &WrittenCourse) -> Self {
        match course {
            WrittenCourse::Line {
                direction,
                distance,
            } => Self::Line {
                direction: direction.quadrant_bearing_with_decimal_seconds(),
                distance: distance.to_text(),
            },
            WrittenCourse::TangentCurve { elements, turn } => Self::TangentCurve {
                turn: (*turn).into(),
                elements: CurveElementsText::from_elements(elements),
            },
            WrittenCourse::Curve {
                elements,
                turn,
                chord_direction,
            } => Self::Curve {
                turn: (*turn).into(),
                elements: CurveElementsText::from_elements(elements),
                chord_direction: chord_direction.quadrant_bearing_with_decimal_seconds(),
            },
        }
    }
}

impl CurveElementsText {
    fn from_elements(elements: &CurveElements) -> Self {
        let length = |value: Option<WrittenValue>| value.map(WrittenValue::to_text);
        Self {
            radius: length(elements.radius),
            degree_of_curve: elements.degree_of_curve.map(|degree| {
                let (definition, angle) = match degree {
                    DegreeOfCurve::HundredUnitArc(angle) => (DegreeOfCurveDefinition::Arc, angle),
                    DegreeOfCurve::HundredUnitChord(angle) => {
                        (DegreeOfCurveDefinition::Chord, angle)
                    }
                };
                DegreeOfCurveText {
                    definition,
                    angle: angle_text(angle.value),
                }
            }),
            central_angle: elements
                .central_angle_radians
                .map(|angle| angle_text(angle.value)),
            arc: length(elements.arc_length),
            chord: length(elements.chord_length),
            tangent: length(elements.tangent_length),
        }
    }
}

fn projected_crs(crs_text: &str) -> Result<ProjectedCrs, String> {
    let crs = Crs::from_user_input(crs_text).map_err(|error| error.to_string())?;
    let Crs::Projected(projected) = crs else {
        return Err(format!("{} is not a projected CRS", crs.name()));
    };
    let axes = &projected.coordinate_system.axes;
    let directions: Vec<AxisDirection> = axes.iter().map(|axis| axis.direction).collect();
    let points_east_and_north = directions.len() == 2
        && directions.contains(&AxisDirection::East)
        && directions.contains(&AxisDirection::North);
    if !points_east_and_north {
        return Err(format!(
            "the axes of {} do not point east and north",
            projected.name
        ));
    }
    Ok(projected)
}

fn curve_from(
    input: CurveElementsText,
    unit: LengthUnit,
    angle_notation: AngleNotation,
) -> Result<Curve, String> {
    let length = |text: Option<String>| {
        text.map(|text| WrittenValue::parse_length(&text))
            .transpose()
            .map_err(|error| error.to_string())
    };
    let angle = |text: Option<String>| {
        text.map(|text| parse_angle(&text, angle_notation))
            .transpose()
            .map_err(|error| error.to_string())
    };
    if input.degree_of_curve.is_some() && !unit.is_foot() {
        return Err("a degree of curve is measured over 100 feet, so it needs feet".to_string());
    }
    let definition = input.degree_of_curve.as_ref().map(|input| input.definition);
    let degree_angle = angle(input.degree_of_curve.map(|input| input.angle))?;
    let elements = CurveElements {
        radius: length(input.radius)?,
        degree_of_curve: definition
            .zip(degree_angle)
            .map(|(definition, angle)| match definition {
                DegreeOfCurveDefinition::Arc => DegreeOfCurve::HundredUnitArc(angle),
                DegreeOfCurveDefinition::Chord => DegreeOfCurve::HundredUnitChord(angle),
            }),
        central_angle_radians: angle(input.central_angle)?,
        arc_length: length(input.arc)?,
        chord_length: length(input.chord)?,
        tangent_length: length(input.tangent)?,
    };
    Curve::from_elements(elements).map_err(|error| error.to_string())
}

fn course_from(
    input: CourseText,
    unit: LengthUnit,
    notation: DirectionNotation,
) -> Result<Course, String> {
    let direction =
        |text: &str| Direction::parse(text, notation).map_err(|error| error.to_string());
    Ok(match input {
        CourseText::Line {
            direction: text,
            distance,
        } => Course::Line {
            direction: direction(&text)?,
            distance: WrittenValue::parse_length(&distance)
                .map_err(|error| error.to_string())?
                .value,
        },
        CourseText::TangentCurve { turn, elements } => Course::TangentCurve {
            curve: curve_from(elements, unit, notation.angle)?,
            turn: turn.into(),
        },
        CourseText::Curve {
            turn,
            elements,
            chord_direction,
        } => Course::Curve {
            curve: curve_from(elements, unit, notation.angle)?,
            turn: turn.into(),
            chord_direction: direction(&chord_direction)?,
        },
    })
}

fn parsed<'a, Input: Deserialize<'a>>(input: &'a str) -> Result<Input, String> {
    serde_json::from_str(input).map_err(|error| error.to_string())
}

fn json_for_js(output: Result<impl Serialize, String>) -> Result<String, JsError> {
    let output = output.map_err(|reason| JsError::new(&reason))?;
    serde_json::to_string(&output).map_err(|error| JsError::new(&error.to_string()))
}

#[cfg(test)]
mod test_deed {
    use serde_json::{Value, json};

    // BLM, Specifications for Descriptions of Land, chapter III
    pub fn deed_with_a_curve(crs: &str, start: [f64; 2]) -> Value {
        let line = |direction: &str, distance: &str| json!({"type": "line", "direction": direction, "distance": distance});
        json!({
            "settings": {
                "crs": crs,
                "unit": "us-survey-foot",
                "azimuthsFrom": "north",
                "packedAngles": false,
            },
            "start": start,
            "courses": [
                line("South 00° 16' 00\" West", "450.78"),
                line("South 89° 54' 41\" West", "1325.26"),
                line("North 00° 12' 00\" East", "823.02"),
                line("South 78° 48' 00\" East", "462.00"),
                {
                    "type": "tangentCurve",
                    "turn": "right",
                    "elements": {
                        "radius": "419.43",
                        "centralAngle": "42° 57' 00\"",
                        "arc": "314.42",
                    },
                },
                line("South 35° 51' 00\" East", "327.16"),
                line("North 70° 20' 02\" East", "447.26"),
            ],
        })
    }
}
