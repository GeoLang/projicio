use projicio_core::{Bounds, Coord3d, CrsToCrsOptions, RECOMMENDED_DENSIFY_POINTS, Transform};
use wasm_bindgen::prelude::*;

use super::{converted_pairs, coordinate_pairs, horizontal};

fn horizontal_transform(
    from: &str,
    to: &str,
    options: CrsToCrsOptions,
) -> Result<Transform, JsError> {
    horizontal(
        Transform::with_options(from, to, options).map_err(|e| JsError::new(&e.to_string()))?,
    )
}

#[wasm_bindgen]
pub fn transform_coordinates(
    from: &str,
    to: &str,
    coordinates: &[f64],
) -> Result<Vec<f64>, JsError> {
    converted_pairs(
        &horizontal_transform(from, to, CrsToCrsOptions::default())?,
        coordinates,
    )
}

#[wasm_bindgen]
pub fn transform_coordinates_without_ballpark(
    from: &str,
    to: &str,
    coordinates: &[f64],
) -> Result<Vec<f64>, JsError> {
    // cs2cs --no-ballpark
    let options = CrsToCrsOptions {
        allow_ballpark: false,
        ..CrsToCrsOptions::default()
    };
    converted_pairs(&horizontal_transform(from, to, options)?, coordinates)
}

#[wasm_bindgen]
pub fn transform_columns(
    from: &str,
    to: &str,
    x: &mut [f64],
    y: &mut [f64],
) -> Result<(), JsError> {
    horizontal_transform(from, to, CrsToCrsOptions::default())?
        .convert_columns(x, y, None)
        .map_err(|e| JsError::new(&e.to_string()))
}

#[wasm_bindgen]
pub fn transform_jacobians(from: &str, to: &str, coordinates: &[f64]) -> Result<Vec<f64>, JsError> {
    let points = coordinate_pairs(coordinates)?;
    let transform = Transform::new(from, to).map_err(|e| JsError::new(&e.to_string()))?;
    let mut result = Vec::with_capacity(points.len() * 9);
    for point in points {
        let jacobian = transform
            .jacobian(point)
            .map_err(|e| JsError::new(&e.to_string()))?;
        result.extend([
            jacobian.x_per_x,
            jacobian.x_per_y,
            jacobian.x_per_z,
            jacobian.y_per_x,
            jacobian.y_per_y,
            jacobian.y_per_z,
            jacobian.z_per_x,
            jacobian.z_per_y,
            jacobian.z_per_z,
        ]);
    }
    Ok(result)
}

#[wasm_bindgen]
pub struct ApproximationGrid {
    grid: projicio_core::ApproximationGrid,
}

#[wasm_bindgen]
impl ApproximationGrid {
    #[wasm_bindgen(constructor)]
    pub fn new(
        from: &str,
        to: &str,
        min_x: f64,
        min_y: f64,
        max_x: f64,
        max_y: f64,
        maximum_error: f64,
    ) -> Result<ApproximationGrid, JsError> {
        let bounds = Bounds {
            min_x,
            min_y,
            max_x,
            max_y,
        };
        let grid = horizontal_transform(from, to, CrsToCrsOptions::default())?
            .approximation_grid(bounds, maximum_error)
            .map_err(|e| JsError::new(&e.to_string()))?;
        Ok(ApproximationGrid { grid })
    }

    pub fn convert_coordinates(&self, coordinates: &[f64]) -> Result<Vec<f64>, JsError> {
        let points = coordinate_pairs(coordinates)?;
        let mut result = Vec::with_capacity(coordinates.len());
        for point in points {
            let converted = self
                .grid
                .convert(point)
                .map_err(|e| JsError::new(&e.to_string()))?;
            result.push(converted.x);
            result.push(converted.y);
        }
        Ok(result)
    }

    pub fn cell_count(&self) -> usize {
        self.grid.cell_count()
    }
}

#[wasm_bindgen]
pub fn transform_bounds(from: &str, to: &str, bounds: &[f64]) -> Result<Vec<f64>, JsError> {
    let &[min_x, min_y, max_x, max_y] = bounds else {
        return Err(JsError::new("bounds must be min x, min y, max x, max y"));
    };
    let source = Bounds {
        min_x,
        min_y,
        max_x,
        max_y,
    };
    let target = Transform::new(from, to)
        .and_then(|transform| transform.transform_bounds(source, RECOMMENDED_DENSIFY_POINTS))
        .map_err(|error| JsError::new(&error.to_string()))?;
    Ok(vec![target.min_x, target.min_y, target.max_x, target.max_y])
}

#[wasm_bindgen]
pub fn missing_grids_at(spec: &str, coordinates: &[f64]) -> Result<Vec<String>, JsError> {
    let points = coordinate_pairs(coordinates)?;
    projicio_core::missing_grids_at(spec, &points).map_err(|e| JsError::new(&e.to_string()))
}

#[wasm_bindgen(getter_with_clone)]
#[derive(Clone)]
pub struct ChosenOperation {
    pub name: String,
    pub code: Option<String>,
    pub step_codes: Vec<String>,
    pub accuracy: Option<f64>,
    pub is_ballpark: bool,
}

#[wasm_bindgen(getter_with_clone)]
#[derive(Clone)]
pub struct MissingGrid {
    pub name: String,
    pub url: Option<String>,
}

#[wasm_bindgen(getter_with_clone)]
#[derive(Clone)]
pub struct SkippedOperation {
    pub name: String,
    pub code: Option<String>,
    pub step_codes: Vec<String>,
    pub accuracy: f64,
    pub missing_grids: Vec<MissingGrid>,
}

#[wasm_bindgen(getter_with_clone)]
pub struct OperationChoice {
    pub chosen: ChosenOperation,
    pub skipped: Vec<SkippedOperation>,
}

#[wasm_bindgen]
pub fn explain_operation(from: &str, to: &str, x: f64, y: f64) -> Result<OperationChoice, JsError> {
    let transform = Transform::new(from, to).map_err(|e| JsError::new(&e.to_string()))?;
    let choice = transform
        .explain(Coord3d::new(x, y, 0.0))
        .map_err(|e| JsError::new(&e.to_string()))?;
    let chosen = choice.chosen;
    Ok(OperationChoice {
        chosen: ChosenOperation {
            name: chosen.name,
            code: chosen.code,
            step_codes: chosen.step_codes,
            accuracy: chosen.accuracy,
            is_ballpark: chosen.is_ballpark,
        },
        skipped: choice
            .skipped
            .into_iter()
            .map(|skipped| SkippedOperation {
                name: skipped.name,
                code: skipped.code,
                step_codes: skipped.step_codes,
                accuracy: skipped.accuracy,
                missing_grids: skipped
                    .missing_grids
                    .into_iter()
                    .map(|grid| MissingGrid {
                        name: grid.name,
                        url: grid.url,
                    })
                    .collect(),
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::is_geocentric_or_vertical;

    #[test]
    fn test_batch_utm_to_lonlat() {
        let result =
            transform_coordinates("EPSG:32618", "EPSG:4326", &[585_000.0, 4_510_000.0]).unwrap();
        assert!((result[0] - (-73.994)).abs() < 0.01, "{}", result[0]);
        assert!((result[1] - 40.729).abs() < 0.01, "{}", result[1]);
    }

    #[test]
    fn columns_convert_in_place() {
        let mut x = [585_000.0];
        let mut y = [4_510_000.0];
        transform_columns("EPSG:32618", "EPSG:4326", &mut x, &mut y).unwrap();
        assert!((x[0] - (-73.994)).abs() < 0.01, "{}", x[0]);
        assert!((y[0] - 40.729).abs() < 0.01, "{}", y[0]);
    }

    #[test]
    fn jacobians_hold_nine_values_per_point_row_by_row() {
        // EPSG:3857 has x by longitude R pi / 180 and y by latitude R pi / 180 / cos(lat), in metres per degree
        let result =
            transform_jacobians("EPSG:4326", "EPSG:3857", &[-74.006, 40.7128, 10.0, -60.0])
                .unwrap();
        assert_eq!(result.len(), 18);
        let metres_per_degree = 6_378_137.0 * std::f64::consts::PI / 180.0;
        for (jacobian, latitude) in result.chunks_exact(9).zip([40.7128_f64, -60.0]) {
            let y_per_latitude = metres_per_degree / latitude.to_radians().cos();
            assert!(
                (jacobian[0] / metres_per_degree - 1.0).abs() < 1e-8,
                "{jacobian:?}"
            );
            assert!(
                (jacobian[4] / y_per_latitude - 1.0).abs() < 1e-8,
                "{jacobian:?}"
            );
            assert_eq!(jacobian[8], 1.0, "{jacobian:?}");
        }
    }

    #[test]
    fn approximation_grid_converts_pairs_within_its_maximum_error() {
        let grid = ApproximationGrid::new(
            "EPSG:32618",
            "EPSG:4326",
            580_000.0,
            4_500_000.0,
            590_000.0,
            4_520_000.0,
            1e-7,
        )
        .unwrap();
        let coordinates = [585_000.0, 4_510_000.0, 581_234.5, 4_517_890.1];
        let interpolated = grid.convert_coordinates(&coordinates).unwrap();
        let exact = transform_coordinates("EPSG:32618", "EPSG:4326", &coordinates).unwrap();
        for (interpolated, exact) in interpolated.chunks_exact(2).zip(exact.chunks_exact(2)) {
            let distance = (interpolated[0] - exact[0]).hypot(interpolated[1] - exact[1]);
            assert!(distance <= 1e-7, "{interpolated:?} {exact:?}");
        }
    }

    #[test]
    fn bounds_come_back_as_min_x_min_y_max_x_max_y() {
        let result =
            transform_bounds("EPSG:4326", "EPSG:3857", &[-10.0, 40.0, 10.0, 50.0]).unwrap();
        let expected = [-1_113_194.9, 4_865_942.3, 1_113_194.9, 6_446_275.8];
        assert_eq!(result.len(), expected.len());
        for (value, expected) in result.iter().zip(expected) {
            assert!((value - expected).abs() < 1.0, "{result:?}");
        }
    }

    #[test]
    fn geocentric_and_vertical_targets_are_refused_and_3d_and_compound_targets_pass() {
        // wasm-bindgen's JsError::new panics outside wasm targets
        for (to, refused) in [
            ("EPSG:4978", true),
            ("EPSG:5773", true),
            ("EPSG:4979", false),
            ("EPSG:7415", false),
        ] {
            let transform = Transform::new("EPSG:4979", to).unwrap();
            assert_eq!(
                is_geocentric_or_vertical(transform.target_crs()),
                refused,
                "{to}"
            );
        }
    }
}
