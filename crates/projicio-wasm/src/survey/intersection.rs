use projicio_survey::{Direction, Locus, WrittenValue, intersect};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use super::{Settings, SettingsInput, json_for_js, parsed, point_from};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IntersectionInput {
    settings: SettingsInput,
    first: LocusInput,
    second: LocusInput,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum LocusInput {
    Line {
        through: [f64; 2],
        direction: String,
    },
    Circle {
        center: [f64; 2],
        radius: String,
    },
}

fn locus_from(input: &LocusInput, settings: &Settings) -> Result<Locus, String> {
    Ok(match input {
        LocusInput::Line { through, direction } => Locus::Line {
            through: point_from(*through),
            direction: Direction::parse(direction, settings.notation)
                .map_err(|error| error.to_string())?
                .turned_right(settings.rotation_radians),
        },
        LocusInput::Circle { center, radius } => {
            let center = point_from(*center);
            let radius = WrittenValue::parse_length(radius).map_err(|error| error.to_string())?;
            Locus::Circle {
                center,
                radius: radius.value
                    * settings.crs_units_per_deed_unit
                    * settings.factor(center, center)?.value,
            }
        }
    })
}

fn intersection_points(input: &str) -> Result<Vec<[f64; 2]>, String> {
    let input: IntersectionInput = parsed(input)?;
    let settings = Settings::new(input.settings)?;
    let points = intersect(
        locus_from(&input.first, &settings)?,
        locus_from(&input.second, &settings)?,
    )
    .map_err(|error| error.to_string())?;
    Ok(points
        .into_iter()
        .map(|point| [point.easting, point.northing])
        .collect())
}

#[wasm_bindgen]
pub fn intersect_loci(input: &str) -> Result<String, JsError> {
    json_for_js(intersection_points(input))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_direction_is_rotated_and_a_radius_is_converted_to_the_crs() {
        // a 3, 4, 5 triangle, with 4 varas of 1.25 metres as the radius
        let input = json!({
            "settings": {
                "crs": "EPSG:26992",
                "unit": "vara=1.25",
                "azimuthsFrom": "north",
                "packedAngles": false,
                "rotation": "-1°30'00\"",
                "groundDistances": {"type": "projectFactor", "factor": 1.001},
            },
            "first": {"type": "line", "through": [800_000.0, 200_000.0], "direction": "N 1°30' E"},
            "second": {"type": "circle", "center": [800_003.003, 200_000.0], "radius": "4"},
        });
        let mut points = intersection_points(&input.to_string()).unwrap();
        points.sort_by(|first, second| first[1].total_cmp(&second[1]));
        let expected = [[800_000.0, 199_995.996], [800_000.0, 200_004.004]];
        for (point, expected) in points.iter().zip(expected) {
            assert!((point[0] - expected[0]).abs() < 1e-6, "{points:?}");
            assert!((point[1] - expected[1]).abs() < 1e-6, "{points:?}");
        }
        assert_eq!(points.len(), 2);
    }
}
