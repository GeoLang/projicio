use projicio_survey::{
    EsriCogoFields, Point, WrittenCourse, courses_between, courses_from_esri_cogo_fields,
};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use super::{CourseText, json_for_js, length_unit, metres_per_unit, parsed, projected_crs};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CogoLinesInput {
    crs: String,
    unit: String,
    lines: Vec<CogoLine>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CogoLine {
    direction: f64,
    distance: Option<f64>,
    radius: Option<f64>,
    arc_length: Option<f64>,
    radius2: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CornersInput {
    crs: String,
    unit: String,
    points: Vec<[f64; 2]>,
}

fn deed_units_per_crs_unit(crs: &str, unit: &str) -> Result<f64, String> {
    let crs = projected_crs(crs).map_err(|error| error.to_string())?;
    Ok(metres_per_unit(&crs) / length_unit(unit)?.metres())
}

fn texts(
    courses: Result<Vec<WrittenCourse>, projicio_survey::Error>,
) -> Result<Vec<CourseText>, String> {
    let courses = courses.map_err(|error| error.to_string())?;
    Ok(courses.iter().map(CourseText::from_written).collect())
}

pub(super) fn saved_courses(input: &str) -> Result<Vec<CourseText>, String> {
    let input: CogoLinesInput = parsed(input)?;
    let factor = deed_units_per_crs_unit(&input.crs, &input.unit)?;
    let lines: Vec<EsriCogoFields> = input
        .lines
        .iter()
        .map(|line| {
            EsriCogoFields {
                direction_degrees: line.direction,
                distance: line.distance,
                radius: line.radius,
                arc_length: line.arc_length,
                radius2: line.radius2,
            }
            .scaled(factor)
        })
        .collect();
    texts(courses_from_esri_cogo_fields(&lines))
}

fn drawn_courses(input: &str) -> Result<Vec<CourseText>, String> {
    let input: CornersInput = parsed(input)?;
    let factor = deed_units_per_crs_unit(&input.crs, &input.unit)?;
    let corners: Vec<Point> = input
        .points
        .iter()
        .map(|[easting, northing]| Point {
            easting: easting * factor,
            northing: northing * factor,
        })
        .collect();
    texts(courses_between(&corners))
}

#[wasm_bindgen]
pub fn courses_from_cogo_fields(input: &str) -> Result<String, JsError> {
    json_for_js(saved_courses(input))
}

#[wasm_bindgen]
pub fn courses_between_points(input: &str) -> Result<String, JsError> {
    json_for_js(drawn_courses(input))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn courses_between_points_are_in_the_unit_of_the_deed() {
        let input = json!({
            "crs": "EPSG:32615",
            "unit": "foot",
            "points": [[500_000.0, 5_000_000.0], [500_000.0, 5_000_030.48], [499_969.52, 5_000_030.48]],
        });
        assert_eq!(
            serde_json::to_value(drawn_courses(&input.to_string()).unwrap()).unwrap(),
            json!([
                {"type": "line", "direction": "N 0°00'00\" E", "distance": "100.00"},
                {"type": "line", "direction": "S 90°00'00\" W", "distance": "100.00"},
            ])
        );
    }
}
