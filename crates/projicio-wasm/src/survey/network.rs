use projicio_survey::{
    AzimuthNorth, CentringErrors, Datum, DistanceError, GroundHeights, GroundMeasurements,
    InstrumentErrors, MeasurementSurface, ProjectedGrid, StarNetDimensions, StarNetFile,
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
    measurements: MeasurementsInput,
    default_errors: DefaultErrorsInput,
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum MeasurementsInput {
    Grid {},
    Ground {
        crs: String,
        height: Option<f64>,
        geoid_height: f64,
        azimuths_from: Option<AzimuthsFromInput>,
    },
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum AzimuthsFromInput {
    Grid,
    Geodetic,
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

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DistanceErrorInput {
    constant: f64,
    parts_per_million: f64,
}

impl From<DistanceErrorInput> for DistanceError {
    fn from(input: DistanceErrorInput) -> Self {
        Self {
            constant: input.constant,
            parts_per_million: input.parts_per_million,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CentringInput {
    instrument: f64,
    target: f64,
}

pub(super) const SECOND_RADIANS: f64 = std::f64::consts::PI / 648_000.0;

fn measurement_surface(
    input: MeasurementsInput,
    metres_per_unit: f64,
) -> Result<MeasurementSurface, String> {
    let MeasurementsInput::Ground {
        crs,
        height,
        geoid_height,
        azimuths_from,
    } = input
    else {
        return Ok(MeasurementSurface::Grid);
    };
    Ok(MeasurementSurface::Ground(Box::new(GroundMeasurements {
        grid: ProjectedGrid::of_crs(&crs).map_err(|error| error.to_string())?,
        heights: height.map_or(GroundHeights::Stations, |height| GroundHeights::Project {
            above_geoid_metres: height * metres_per_unit,
        }),
        geoid_metres: geoid_height * metres_per_unit,
        azimuths_from: azimuths_from.map(|north| match north {
            AzimuthsFromInput::Grid => AzimuthNorth::Grid,
            AzimuthsFromInput::Geodetic => AzimuthNorth::Geodetic,
        }),
    })))
}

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
            distance: errors.distance.map(DistanceError::from),
            levelling_per_root_section: errors.levelling,
            centring: errors
                .centring
                .map_or(CentringErrors::default(), |centring| CentringErrors {
                    instrument: centring.instrument,
                    target: centring.target,
                }),
        },
    };
    let surface = measurement_surface(input.measurements, project.unit.metres())?;
    let datum = if input.free {
        Datum::InnerConstraints
    } else {
        Datum::FromStations
    };
    StarNetFile::parse(&input.star_net_file, project)
        .and_then(|file| file.adjusted(datum, &surface))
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
            "measurements": {"type": "grid"},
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

    #[test]
    fn ground_measurements_are_reduced_to_the_grid_of_the_crs() {
        // GeographicLib 2.7 has 50 km at azimuth 0 from 45 N 90 W to the point at 734586.6288, 5037309.0324
        let mut input = input();
        input["starNetFile"] = json!(
            "C A 4987329.504579 736446.026103 ! !\nC B 5037349 734546\nB A-B 0-00-00 1\nD A-B 50007.60394 0.01\n"
        );
        let ground = json!({
            "type": "ground",
            "crs": "EPSG:26915",
            "height": 1000.0,
            "geoidHeight": -30.0,
            "azimuthsFrom": "geodetic",
        });
        input["measurements"] = ground.clone();
        let output = adjusted_network(&input.to_string()).unwrap();
        let easting = output["stations"][1]["easting"].as_f64().unwrap();
        assert!((easting - 734586.6288).abs() < 0.002, "{easting}");
        let correction = output["observations"][0]["gridCorrection"]
            .as_f64()
            .unwrap();
        // the convergence is 2.12229972 degrees and t - T is -29.8901 seconds
        assert!(
            (correction + 7640.279 + 29.890).abs() < 0.01,
            "{correction}"
        );

        let raised = |measurements: Value| {
            let mut input = input.clone();
            input["measurements"] = measurements;
            adjusted_network(&input.to_string()).unwrap_err()
        };
        for (field, reason) in [
            ("crs", "missing field `crs`"),
            ("geoidHeight", "missing field `geoidHeight`"),
            ("height", "station A has no height"),
            ("azimuthsFrom", "grid or geodetic"),
        ] {
            let mut measurements = ground.clone();
            measurements.as_object_mut().unwrap().remove(field);
            let error = raised(measurements);
            assert!(error.contains(reason), "{error}");
        }
        let error = raised(json!({"type": "grid", "crs": "EPSG:26915"}));
        assert!(error.contains("unknown field `crs`"), "{error}");
        input.as_object_mut().unwrap().remove("measurements");
        let error = adjusted_network(&input.to_string()).unwrap_err();
        assert!(error.contains("missing field `measurements`"), "{error}");
    }
}
