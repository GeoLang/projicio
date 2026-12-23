use projicio_survey::{
    ClauseReading, DescriptionClause, read_legal_description, write_legal_description,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use super::traverse::DeedTraverse;
use super::{CourseText, json_for_js, length_unit, parsed};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DescriptionInput {
    text: String,
    unit: String,
}

#[derive(Serialize, Debug)]
struct ClauseOutput {
    text: String,
    #[serde(flatten)]
    reading: ReadingOutput,
}

#[derive(Serialize, Debug)]
#[serde(tag = "reading", rename_all = "camelCase")]
enum ReadingOutput {
    Introduction,
    TieCourse,
    ListHeading,
    Course { course: CourseText },
    Unread { reason: String },
    Remark,
}

fn clauses(input: &str) -> Result<Vec<ClauseOutput>, String> {
    let input: DescriptionInput = parsed(input)?;
    let clauses = read_legal_description(&input.text, length_unit(&input.unit)?)
        .map_err(|error| error.to_string())?;
    Ok(clauses
        .into_iter()
        .map(|DescriptionClause { text, reading }| ClauseOutput {
            text,
            reading: match reading {
                ClauseReading::Introduction => ReadingOutput::Introduction,
                ClauseReading::TieCourse => ReadingOutput::TieCourse,
                ClauseReading::ListHeading => ReadingOutput::ListHeading,
                ClauseReading::Course(course) => ReadingOutput::Course {
                    course: CourseText::from_written(&course),
                },
                ClauseReading::Unread { reason } => ReadingOutput::Unread { reason },
                ClauseReading::Remark => ReadingOutput::Remark,
            },
        })
        .collect())
}

fn description(input: &str) -> Result<String, String> {
    let deed = DeedTraverse::new(parsed(input)?)?;
    write_legal_description(deed.shown.courses(), deed.settings.unit)
        .map_err(|error| error.to_string())
}

#[wasm_bindgen]
pub fn read_description(input: &str) -> Result<String, JsError> {
    json_for_js(clauses(input))
}

#[wasm_bindgen]
pub fn write_description(input: &str) -> Result<String, JsError> {
    description(input).map_err(|reason| JsError::new(&reason))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::test_deed::deed_with_a_curve;
    use super::*;

    #[test]
    fn a_written_deed_reads_back_as_the_courses_of_the_table() {
        let deed = deed_with_a_curve("EPSG:26850", [0.0, 0.0]);
        let text = description(&deed.to_string()).unwrap();
        let input = json!({"text": text, "unit": "us-survey-foot"});
        let clauses: Value = serde_json::to_value(clauses(&input.to_string()).unwrap()).unwrap();
        let clauses = clauses.as_array().unwrap();
        assert_eq!(clauses.len(), 9);
        assert_eq!(clauses[0]["reading"], "introduction");
        assert_eq!(
            clauses[1]["course"],
            json!({"type": "line", "direction": "S 0°16'00\" W", "distance": "450.78"})
        );
        assert_eq!(
            clauses[5]["course"],
            json!({
                "type": "tangentCurve",
                "turn": "right",
                "elements": {"radius": "419.43", "centralAngle": "42°57'00\"", "arc": "314.41"},
            })
        );
        assert_eq!(clauses[8]["reading"], "remark");
    }

    #[test]
    fn an_unread_clause_has_its_text_and_reason() {
        let input = json!({"text": "Thence along the river;", "unit": "foot"});
        assert_eq!(
            serde_json::to_value(clauses(&input.to_string()).unwrap()).unwrap(),
            json!([{
                "text": "Thence along the river;",
                "reading": "unread",
                "reason": "it has no direction",
            }])
        );
    }
}
