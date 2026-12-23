use projicio_survey::{
    CentringErrors, Datum, DistanceError, InstrumentErrors, StarNetDimensions, StarNetFile,
    StarNetProject,
};
use serde::Deserialize;
use serde_json::Value;
use wasm_bindgen::prelude::*;

use super::{json_for_js, length_unit, parsed};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NetworkInput {
    star_net_file: String,
    unit: String,
    dimensions: u8,
    free: bool,
    default_errors: DefaultErrorsInput,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DefaultErrorsInput {
    angle_seconds: Option<f64>,
    direction_seconds: Option<f64>,
    azimuth_seconds: Option<f64>,
    zenith_seconds: Option<f64>,
    distance: Option<DistanceErrorInput>,
    levelling: Option<f64>,
    centring: Option<CentringInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DistanceErrorInput {
    constant: f64,
    parts_per_million: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CentringInput {
    instrument: f64,
    target: f64,
}

const SECOND_RADIANS: f64 = std::f64::consts::PI / 648_000.0;

fn adjusted_network(input: &str) -> Result<Value, String> {
    let input: NetworkInput = parsed(input)?;
    let errors = input.default_errors;
    let radians = |seconds: Option<f64>| seconds.map(|seconds| seconds * SECOND_RADIANS);
    let project = StarNetProject {
        unit: length_unit(&input.unit)?,
        dimensions: match input.dimensions {
            2 => StarNetDimensions::Two,
            3 => StarNetDimensions::Three,
            other => return Err(format!("dimensions is {other}, and it must be 2 or 3")),
        },
        instrument: InstrumentErrors {
            angle_radians: radians(errors.angle_seconds),
            direction_radians: radians(errors.direction_seconds),
            azimuth_radians: radians(errors.azimuth_seconds),
            zenith_radians: radians(errors.zenith_seconds),
            distance: errors.distance.map(|distance| DistanceError {
                constant: distance.constant,
                parts_per_million: distance.parts_per_million,
            }),
            levelling_per_root_section: errors.levelling,
            centring: errors
                .centring
                .map_or(CentringErrors::default(), |centring| CentringErrors {
                    instrument: centring.instrument,
                    target: centring.target,
                }),
        },
    };
    let datum = if input.free {
        Datum::InnerConstraints
    } else {
        Datum::FromStations
    };
    StarNetFile::parse(&input.star_net_file, project)
        .and_then(|file| file.adjusted(datum))
        .map(|adjustment| adjustment.to_json())
        .map_err(|error| error.to_string())
}

#[wasm_bindgen(js_name = adjustNetwork)]
pub fn adjust_network(input: &str) -> Result<String, JsError> {
    json_for_js(adjusted_network(input))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // Ghilani 2010 example 16.1, as in GNU Gama 2.31's Ghilani16_1_Traverse
    const TRAVERSE: &str = "C Q 800 1000 ! !
C R 1000 1000 ! !
C S 1186.5 1223 ! !
C T 1186.5 1400 ! !
C U 1100 1173.2
D R-U 200 0.05
D U-S 100 0.08
A R-Q-U 240-00-00
A U-R-S 150-00-00
A S-U-T 240-01-00
";

    fn input() -> Value {
        json!({
            "starNetFile": TRAVERSE,
            "unit": "metre",
            "dimensions": 2,
            "free": false,
            "defaultErrors": {"angleSeconds": 30.0},
        })
    }

    #[test]
    fn a_star_net_file_is_adjusted_with_its_ellipses_and_residuals() {
        let output = adjusted_network(&input().to_string()).unwrap();
        let near = |value: &Value, expected: f64, tolerance: f64| {
            let value = value.as_f64().unwrap();
            assert!((value - expected).abs() < tolerance, "{value}, {expected}");
        };
        assert_eq!(output["degreesOfFreedom"], 3);
        assert_eq!(output["globalTest"]["result"], "aboveUpperBound");
        near(&output["errorScale"], 1.8187, 5e-5);
        let station = &output["stations"][4];
        assert_eq!(station["name"], "U");
        near(&station["easting"], 1173.0886, 6e-5);
        near(&station["northingStandardError"], 0.0526, 5e-5);
        near(&station["ellipse"]["semiMajor"], 0.0657, 5e-5);
        near(&station["ellipse"]["majorAzimuth"], 37.9, 0.05);
        assert_eq!(output["stations"][0]["eastingStandardError"], 0.0);
        assert!(output["stations"][0]["ellipse"].is_null());
        let angle = &output["observations"][2];
        assert_eq!(angle["observation"], "angle R-Q-U");
        assert_eq!(angle["line"], 8);
        near(&angle["observed"], 240.0, 1e-9);
        near(&angle["standardError"], 30.0, 1e-9);
        // gama has 266.6516450289 gons
        near(&angle["adjusted"], 266.6516450289 * 0.9, 1e-7);
        near(
            &angle["residual"],
            (266.6516450289 * 0.9 - 240.0) * 3600.0,
            1e-3,
        );
        assert_eq!(angle["status"], "accepted");
    }

    #[test]
    fn a_faulty_network_raises() {
        let mut unknown_code = input();
        unknown_code["starNetFile"] = json!(format!("{TRAVERSE}G1 Q-R 1 2 3\n"));
        let error = adjusted_network(&unknown_code.to_string()).unwrap_err();
        assert!(error.contains("line 11"), "{error}");
        let mut four_dimensions = input();
        four_dimensions["dimensions"] = json!(4);
        let error = adjusted_network(&four_dimensions.to_string()).unwrap_err();
        assert!(error.contains("must be 2 or 3"), "{error}");
    }
}
