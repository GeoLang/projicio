use projicio_survey::{
    AdjustmentRule, Course, CourseErrors, DistanceError, EsriCogoFields, Point, Traverse,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use super::network::{DistanceErrorInput, SECOND_RADIANS};
use super::{CourseText, Settings, SettingsInput, course_from, json_for_js, parsed, point_from};

const LARGEST_DRAWN_STEP_DEGREES: f64 = 0.5;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct TraverseInput {
    settings: SettingsInput,
    start: [f64; 2],
    courses: Vec<CourseText>,
    adjustment: Option<Adjustment>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Adjustment {
    Compass,
    Transit,
    LeastSquares {
        distance: DistanceErrorInput,
        direction_seconds: f64,
    },
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct TraverseOutput {
    points: Vec<[f64; 2]>,
    drawn_line: Vec<[f64; 2]>,
    courses: Vec<CourseOutput>,
    rotation_degrees: f64,
    start_factors: Option<StartFactors>,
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

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct CourseOutput {
    direction: f64,
    distance: Option<f64>,
    radius: Option<f64>,
    arc_length: Option<f64>,
    scale: f64,
    drawn_end: usize,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct StartFactors {
    grid_scale: f64,
    elevation: f64,
    convergence_degrees: f64,
}

pub(super) struct DeedTraverse {
    pub settings: Settings,
    pub start: Point,
    pub entered: Traverse,
    pub shown: Traverse,
    adjustment: Option<AdjustmentRule>,
}

fn adjusted(traverse: Traverse, rule: Option<AdjustmentRule>) -> Result<Traverse, String> {
    match rule {
        Some(rule) => traverse.adjusted(rule).map_err(|error| error.to_string()),
        None => Ok(traverse),
    }
}

impl DeedTraverse {
    pub fn new(input: TraverseInput) -> Result<Self, String> {
        let settings = Settings::new(input.settings)?;
        let courses = input
            .courses
            .into_iter()
            .enumerate()
            .map(|(index, course)| {
                course_from(course, settings.unit, settings.notation)
                    .map_err(|reason| format!("course {}: {reason}", index + 1))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let origin = point_from([0.0, 0.0]);
        let entered = Traverse::new(origin, courses, origin).map_err(|error| error.to_string())?;
        let adjustment = input.adjustment.map(|adjustment| match adjustment {
            Adjustment::Compass => AdjustmentRule::Compass,
            Adjustment::Transit => AdjustmentRule::Transit,
            Adjustment::LeastSquares {
                distance,
                direction_seconds,
            } => AdjustmentRule::LeastSquares(CourseErrors {
                distance: DistanceError::from(distance),
                direction_radians: direction_seconds * SECOND_RADIANS,
            }),
        });
        Ok(Self {
            shown: adjusted(entered.clone(), adjustment)?,
            settings,
            start: point_from(input.start),
            entered,
            adjustment,
        })
    }
}

fn traverse_output(input: &str) -> Result<TraverseOutput, String> {
    let deed = DeedTraverse::new(parsed(input)?)?;
    let DeedTraverse {
        settings,
        start,
        entered,
        shown,
        ..
    } = &deed;
    let traverse_of = |courses: Vec<Course>| {
        Traverse::new(*start, courses, *start).map_err(|error| error.to_string())
    };
    let crs_units_per_deed_unit = settings.crs_units_per_deed_unit;
    let turned_courses: Vec<Course> = entered
        .courses()
        .iter()
        .map(|course| {
            course
                .scaled(crs_units_per_deed_unit)
                .turned_right(settings.rotation_radians)
        })
        .collect();
    // the ground traverse is within a few metres of the grid one, where the factors are the same
    let factors = traverse_of(turned_courses.clone())?
        .points()
        .windows(2)
        .map(|side| settings.factor(side[0], side[1]))
        .collect::<Result<Vec<_>, _>>()?;
    let grid_courses = turned_courses
        .iter()
        .zip(&factors)
        .map(|(course, factor)| course.scaled(factor.value))
        .collect();
    let adjustment_on_grid = deed
        .adjustment
        .map(|rule| rule.scaled(crs_units_per_deed_unit));
    let on_grid = adjusted(traverse_of(grid_courses)?, adjustment_on_grid)?;

    let coordinates = |points: &[Point]| {
        points
            .iter()
            .map(|point| [point.easting, point.northing])
            .collect()
    };
    let drawn_line = on_grid.drawn_line(LARGEST_DRAWN_STEP_DEGREES.to_radians());
    let courses = entered
        .esri_cogo_fields()
        .into_iter()
        .zip(&factors)
        .zip(&drawn_line.course_ends)
        .map(|((fields, factor), drawn_end)| {
            let EsriCogoFields {
                direction_degrees,
                distance,
                radius,
                arc_length,
                ..
            } = fields.scaled(crs_units_per_deed_unit);
            CourseOutput {
                direction: direction_degrees,
                distance,
                radius,
                arc_length,
                scale: factor.value,
                drawn_end: *drawn_end,
            }
        })
        .collect();
    let misclosure = entered.misclosure();
    let unit = settings.unit;
    Ok(TraverseOutput {
        points: coordinates(on_grid.points()),
        drawn_line: coordinates(&drawn_line.points),
        courses,
        rotation_degrees: settings.rotation_radians.to_degrees(),
        start_factors: factors[0].line_factors.map(|factors| StartFactors {
            grid_scale: factors.grid_scale,
            elevation: factors.elevation,
            convergence_degrees: factors.convergence_radians.to_degrees(),
        }),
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
    json_for_js(traverse_output(input))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::test_deed::deed_with_a_curve;
    use super::*;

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
    fn a_least_squares_deed_is_the_same_in_metres_and_in_feet() {
        let first_point = |crs: &str, metres_per_unit: f64| {
            let mut input = deed_with_a_curve(crs, [0.0, 0.0]);
            input["courses"][0]["distance"] = json!("451.78");
            input["adjustment"] = json!({"leastSquares": {
                "distance": {"constant": 0.5, "partsPerMillion": 5.0},
                "directionSeconds": 60.0,
            }});
            let point = output(&input).points[1];
            point.map(|coordinate| coordinate * metres_per_unit)
        };
        let in_metres = first_point("EPSG:26992", 1.0);
        let in_feet = first_point("EPSG:26850", 1200.0 / 3937.0);
        for (metres, feet) in in_metres.iter().zip(in_feet) {
            assert!((metres - feet).abs() < 1e-6, "{metres} {feet}");
        }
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
        let geographic = raised(&|input| input["settings"]["crs"] = json!("EPSG:4326"));
        assert!(geographic.contains("not a projected CRS"), "{geographic}");
        let krovak = raised(&|input| input["settings"]["crs"] = json!("EPSG:5513"));
        assert!(krovak.contains("do not point east and north"), "{krovak}");
        let degree_in_chains = raised(&|input| {
            input["settings"]["unit"] = json!("chain");
            input["courses"][4]["elements"] =
                json!({"degreeOfCurve": {"definition": "arc", "angle": "3°"}, "arc": "3"});
        });
        assert!(degree_in_chains.contains("feet"), "{degree_in_chains}");
    }

    fn output(input: &Value) -> TraverseOutput {
        traverse_output(&input.to_string()).unwrap()
    }

    #[test]
    fn ground_distances_and_a_rotation_move_the_points_and_keep_the_deeds_numbers() {
        let start = [800_000.0, 200_000.0];
        let grid = deed_with_a_curve("EPSG:26992", start);
        let mut ground = grid.clone();
        ground["settings"]["groundDistances"] = json!({"type": "projectFactor", "factor": 0.9998});
        ground["settings"]["rotation"] = json!("0°30'00\"");
        let (grid, ground) = (output(&grid), output(&ground));
        assert_eq!(grid.perimeter, ground.perimeter);
        assert_eq!(grid.misclosure.direction, ground.misclosure.direction);
        assert_eq!(ground.rotation_degrees, 0.5);
        assert_eq!(ground.courses[0].distance, grid.courses[0].distance);
        assert_eq!(ground.courses[0].scale, 0.9998);
        assert_eq!(ground.points[0], start);
        let (sin, cos) = 0.5_f64.to_radians().sin_cos();
        for (ground, grid) in ground.drawn_line.iter().zip(&grid.drawn_line) {
            let (east, north) = (grid[0] - start[0], grid[1] - start[1]);
            let easting = start[0] + 0.9998 * (east * cos + north * sin);
            let northing = start[1] + 0.9998 * (north * cos - east * sin);
            assert!((ground[0] - easting).abs() < 1e-6, "{ground:?} {easting}");
            assert!((ground[1] - northing).abs() < 1e-6, "{ground:?} {northing}");
        }
    }

    #[test]
    fn heights_give_the_combined_factor_of_the_ngs_example() {
        // NOAA Manual NOS NGS 5, section 4, on GRS80's own mean radius: a line from point 1 toward point 6
        let input = json!({
            "settings": {
                "crs": "EPSG:32154",
                "unit": "metre",
                "azimuthsFrom": "north",
                "packedAngles": false,
                "groundDistances": {
                    "type": "heights",
                    "aboveGeoid": 865.0,
                    "geoid": -100.0,
                    "unit": "us-survey-foot",
                },
            },
            "start": [660_318.626, 61_367.006],
            "courses": [{"type": "line", "direction": "91°04'48.4\"", "distance": "4805.468"}],
        });
        let output = output(&input);
        let factors = output.start_factors.as_ref().unwrap();
        assert!(
            (factors.elevation - 0.9999634).abs() < 1.5e-7,
            "{factors:?}"
        );
        assert!((factors.grid_scale - 1.000042).abs() < 1e-6, "{factors:?}");
        assert!(
            (factors.convergence_degrees - 0.505).abs() < 0.03,
            "{factors:?}"
        );
        let [from, to] = output.points[..] else {
            panic!("{output:?}");
        };
        let grid_distance = (to[0] - from[0]).hypot(to[1] - from[1]);
        assert!((grid_distance - 4805.468 * output.courses[0].scale).abs() < 1e-6);
        assert!((grid_distance - 4805.508).abs() < 0.03, "{grid_distance}");
    }

    #[test]
    fn a_faulty_ground_setting_raises() {
        let raised = |name: &str, value: Value| {
            let mut input = deed_with_a_curve("EPSG:26992", [800_000.0, 200_000.0]);
            input["settings"][name] = value;
            traverse_output(&input.to_string()).unwrap_err()
        };
        let factor = |factor: f64| json!({"type": "projectFactor", "factor": factor});
        assert!(raised("groundDistances", factor(42.0)).contains("between 0.99 and 1.01"));
        assert!(raised("rotation", json!("1°75'")).contains("minutes must be below 60"));
        let mut albers = deed_with_a_curve("EPSG:5070", [0.0, 2_000_000.0]);
        albers["settings"]["groundDistances"] =
            json!({"type": "heights", "aboveGeoid": 0.0, "geoid": 0.0, "unit": "metre"});
        let reason = traverse_output(&albers.to_string()).unwrap_err();
        assert!(reason.contains("is not conformal"), "{reason}");
    }

    #[test]
    fn a_saved_deed_plots_again_bit_for_bit() {
        let mut input = deed_with_a_curve("EPSG:26992", [800_000.123, 200_000.456]);
        input["settings"]["groundDistances"] =
            json!({"type": "heights", "aboveGeoid": 300.0, "geoid": -28.0, "unit": "metre"});
        input["settings"]["rotation"] = json!("0°12'34.5\"");
        let saved = output(&input);
        let lines: Vec<Value> = saved
            .courses
            .iter()
            .map(|course| {
                json!({
                    "direction": course.direction,
                    "distance": course.distance,
                    "radius": course.radius,
                    "arcLength": course.arc_length,
                    "radius2": null,
                })
            })
            .collect();
        let request = json!({"crs": "EPSG:26992", "unit": "us-survey-foot", "lines": lines});
        let courses = super::super::saved_courses::saved_courses(&request.to_string()).unwrap();
        input["courses"] = serde_json::to_value(courses).unwrap();
        assert_eq!(input["courses"][0]["direction"], "S 0°16'00\" W");
        assert_eq!(input["courses"][0]["distance"], "450.78");
        assert_eq!(
            input["courses"][4]["elements"]["centralAngle"],
            "42°57'00\""
        );
        assert_eq!(output(&input).drawn_line, saved.drawn_line);
    }
}
