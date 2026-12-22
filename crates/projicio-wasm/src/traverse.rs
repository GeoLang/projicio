use projicio_core::iso19111::Crs;
use projicio_core::iso19111::coordinate_system::AxisDirection;
use projicio_survey::{
    AdjustmentRule, AngleNotation, AzimuthReference, Course, Curve, CurveElements, DegreeOfCurve,
    Direction, DirectionNotation, LengthUnit, Point, Traverse, Turn, WrittenValue, parse_angle,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

const LARGEST_DRAWN_STEP_DEGREES: f64 = 0.5;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TraverseInput {
    crs: String,
    unit: String,
    start: [f64; 2],
    azimuths_from: AzimuthsFrom,
    packed_angles: bool,
    courses: Vec<CourseInput>,
    adjustment: Option<Adjustment>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum AzimuthsFrom {
    North,
    South,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum Adjustment {
    Compass,
    Transit,
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum CourseInput {
    Line {
        direction: String,
        distance: String,
    },
    TangentCurve {
        turn: TurnInput,
        elements: CurveElementsInput,
    },
    Curve {
        turn: TurnInput,
        elements: CurveElementsInput,
        chord_direction: String,
    },
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum TurnInput {
    Left,
    Right,
}

impl From<TurnInput> for Turn {
    fn from(turn: TurnInput) -> Self {
        match turn {
            TurnInput::Left => Self::Left,
            TurnInput::Right => Self::Right,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CurveElementsInput {
    radius: Option<String>,
    degree_of_curve: Option<DegreeOfCurveInput>,
    central_angle: Option<String>,
    arc: Option<String>,
    chord: Option<String>,
    tangent: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DegreeOfCurveInput {
    definition: DegreeOfCurveDefinition,
    angle: String,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum DegreeOfCurveDefinition {
    Arc,
    Chord,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct TraverseOutput {
    points: Vec<[f64; 2]>,
    drawn_line: Vec<[f64; 2]>,
    misclosure: MisclosureOutput,
    closure_ratio: Option<f64>,
    perimeter: f64,
    closes: bool,
    area: AreaOutput,
}

#[derive(Serialize, Debug)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum AreaOutput {
    Measured {
        square_units: f64,
        acres: f64,
        square_metres: f64,
    },
    None {
        no_area_because: String,
    },
}

#[derive(Serialize, Debug)]
struct MisclosureOutput {
    easting: f64,
    northing: f64,
    length: f64,
    direction: Option<String>,
}

fn metres_per_crs_unit(crs_text: &str) -> Result<f64, String> {
    let crs = Crs::from_user_input(crs_text).map_err(|error| error.to_string())?;
    let Crs::Projected(projected) = &crs else {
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
            crs.name()
        ));
    }
    Ok(axes[0].unit.conversion_to_si)
}

fn curve_from(
    input: CurveElementsInput,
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
    input: CourseInput,
    unit: LengthUnit,
    notation: DirectionNotation,
) -> Result<Course, String> {
    let direction =
        |text: &str| Direction::parse(text, notation).map_err(|error| error.to_string());
    Ok(match input {
        CourseInput::Line {
            direction: text,
            distance,
        } => Course::Line {
            direction: direction(&text)?,
            distance: WrittenValue::parse_length(&distance)
                .map_err(|error| error.to_string())?
                .value,
        },
        CourseInput::TangentCurve { turn, elements } => Course::TangentCurve {
            curve: curve_from(elements, unit, notation.angle)?,
            turn: turn.into(),
        },
        CourseInput::Curve {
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

fn traverse_output(input: &str) -> Result<TraverseOutput, String> {
    let input: TraverseInput = serde_json::from_str(input).map_err(|error| error.to_string())?;
    let unit: LengthUnit = input
        .unit
        .parse()
        .map_err(|error: projicio_survey::Error| error.to_string())?;
    let crs_units_per_deed_unit = unit.metres() / metres_per_crs_unit(&input.crs)?;
    let notation = DirectionNotation {
        azimuth_reference: match input.azimuths_from {
            AzimuthsFrom::North => AzimuthReference::North,
            AzimuthsFrom::South => AzimuthReference::South,
        },
        angle: if input.packed_angles {
            AngleNotation::PackedDegreesMinutesSeconds
        } else {
            AngleNotation::AsWritten
        },
    };
    let courses = input
        .courses
        .into_iter()
        .enumerate()
        .map(|(index, course)| {
            course_from(course, unit, notation)
                .map_err(|reason| format!("course {}: {reason}", index + 1))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let start = Point {
        easting: input.start[0] / crs_units_per_deed_unit,
        northing: input.start[1] / crs_units_per_deed_unit,
    };
    let entered = Traverse::new(start, courses, start).map_err(|error| error.to_string())?;
    let adjusted = input
        .adjustment
        .map(|adjustment| {
            entered.adjusted(match adjustment {
                Adjustment::Compass => AdjustmentRule::Compass,
                Adjustment::Transit => AdjustmentRule::Transit,
            })
        })
        .transpose()
        .map_err(|error| error.to_string())?;
    let shown = adjusted.as_ref().unwrap_or(&entered);

    let in_crs_units = |points: &[Point]| {
        points
            .iter()
            .map(|point| {
                [
                    point.easting * crs_units_per_deed_unit,
                    point.northing * crs_units_per_deed_unit,
                ]
            })
            .collect()
    };
    let misclosure = entered.misclosure();
    Ok(TraverseOutput {
        points: in_crs_units(shown.points()),
        drawn_line: in_crs_units(&shown.drawn_line(LARGEST_DRAWN_STEP_DEGREES.to_radians())),
        misclosure: MisclosureOutput {
            easting: misclosure.easting,
            northing: misclosure.northing,
            length: misclosure.length(),
            direction: misclosure
                .direction()
                .map(|direction| direction.quadrant_bearing()),
        },
        closure_ratio: entered.closure_ratio(),
        perimeter: entered.perimeter(),
        closes: shown.closes(),
        area: match shown.area() {
            Ok(area) => AreaOutput::Measured {
                square_units: area,
                acres: unit.acres(area),
                square_metres: area * unit.metres().powi(2),
            },
            Err(reason) => AreaOutput::None {
                no_area_because: reason.to_string(),
            },
        },
    })
}

#[wasm_bindgen]
pub fn compute_traverse(input: &str) -> Result<String, JsError> {
    let output = traverse_output(input).map_err(|reason| JsError::new(&reason))?;
    serde_json::to_string(&output).map_err(|error| JsError::new(&error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    // BLM, Specifications for Descriptions of Land, chapter III
    fn deed_with_a_curve(crs: &str, start: [f64; 2]) -> Value {
        let line = |direction: &str, distance: &str| json!({"type": "line", "direction": direction, "distance": distance});
        json!({
            "crs": crs,
            "unit": "us-survey-foot",
            "start": start,
            "azimuthsFrom": "north",
            "packedAngles": false,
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

    #[test]
    fn a_deed_in_feet_plots_in_the_units_of_the_crs() {
        // Minnesota Central in metres and in US survey feet
        for (crs, crs_units_per_foot) in [("EPSG:26992", 1200.0 / 3937.0), ("EPSG:26850", 1.0)] {
            let start = [800_000.0, 200_000.0];
            let output = traverse_output(&deed_with_a_curve(crs, start).to_string()).unwrap();
            let area = serde_json::to_value(&output.area).unwrap();
            let number = |name: &str| area[name].as_f64().unwrap();
            assert!((number("acres") - 17.64).abs() < 0.005, "{area}");
            assert!((number("squareMetres") / 4046.8726 - number("acres")).abs() < 1e-3);
            assert!(output.misclosure.length < 0.004);
            let first_course = output.points[0][1] - output.points[1][1];
            let latitude = 450.78 * (16.0_f64 / 60.0).to_radians().cos();
            assert!(
                (first_course - latitude * crs_units_per_foot).abs() < 1e-6,
                "{crs} {first_course}"
            );
            assert_eq!(output.points.len(), 8);
            // 42.95 degrees of curve in half degree steps
            assert_eq!(output.drawn_line.len(), 8 + 85);
        }
    }

    #[test]
    fn an_adjusted_deed_ends_where_it_starts_and_reports_the_entered_misclosure() {
        let mut input = deed_with_a_curve("EPSG:26992", [800_000.0, 200_000.0]);
        input["adjustment"] = json!("compass");
        let output = traverse_output(&input.to_string()).unwrap();
        let last = output.drawn_line[output.drawn_line.len() - 1];
        assert!((last[0] - 800_000.0).abs() < 1e-6 && (last[1] - 200_000.0).abs() < 1e-6);
        assert!(output.misclosure.length > 0.003);
    }

    #[test]
    fn a_deed_that_crosses_itself_has_a_drawn_line_and_a_reason_for_no_area() {
        let mut input = deed_with_a_curve("EPSG:26992", [800_000.0, 200_000.0]);
        input["courses"][5]["direction"] = json!("South 35° 51' 00\" West");
        input["courses"][5]["distance"] = json!("827.16");
        let output = traverse_output(&input.to_string()).unwrap();
        assert_eq!(
            serde_json::to_value(&output.area).unwrap(),
            json!({"noAreaBecause": "course 2 and course 6 cross or overlap"})
        );
        assert!(!output.closes);
        assert_eq!(output.drawn_line.len(), 8 + 85);
        assert!(output.misclosure.length > 100.0);
    }

    #[test]
    fn a_faulty_input_raises_with_its_course_or_crs() {
        let raised = |change: &dyn Fn(&mut Value)| {
            let mut input = deed_with_a_curve("EPSG:26992", [0.0, 0.0]);
            change(&mut input);
            traverse_output(&input.to_string()).unwrap_err()
        };
        let bad_bearing = raised(&|input| input["courses"][1]["direction"] = json!("S 95 W"));
        assert!(bad_bearing.starts_with("course 2: "), "{bad_bearing}");
        let copied_wrong =
            raised(&|input| input["courses"][4]["elements"]["arc"] = json!("341.42"));
        assert!(copied_wrong.starts_with("course 5: "), "{copied_wrong}");
        let geographic = raised(&|input| input["crs"] = json!("EPSG:4326"));
        assert!(geographic.contains("not a projected CRS"), "{geographic}");
        let krovak = raised(&|input| input["crs"] = json!("EPSG:5513"));
        assert!(krovak.contains("do not point east and north"), "{krovak}");
        let degree_in_chains = raised(&|input| {
            input["unit"] = json!("chain");
            input["courses"][4]["elements"] =
                json!({"degreeOfCurve": {"definition": "arc", "angle": "3°"}, "arc": "3"});
        });
        assert!(degree_in_chains.contains("feet"), "{degree_in_chains}");
    }
}
