use projicio_core::{Transform, horizontal_shift_grid};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn transform_coordinates(
    from: &str,
    to: &str,
    coordinates: &[f64],
) -> Result<Vec<f64>, JsError> {
    if !coordinates.len().is_multiple_of(2) {
        return Err(JsError::new("coordinates must be a flat list of x,y pairs"));
    }
    let transform = Transform::new(from, to).map_err(|e| JsError::new(&e.to_string()))?;
    let mut result = Vec::with_capacity(coordinates.len());
    for pair in coordinates.chunks_exact(2) {
        let (x, y) = transform
            .convert(pair[0], pair[1])
            .map_err(|e| JsError::new(&e.to_string()))?;
        result.push(x);
        result.push(y);
    }
    Ok(result)
}

#[wasm_bindgen]
pub fn register_grid(name: &str, bytes: &[u8]) -> Result<(), JsError> {
    horizontal_shift_grid::register_bytes(name, bytes).map_err(|e| JsError::new(&e.to_string()))
}

#[wasm_bindgen]
pub fn registered_grids() -> Vec<String> {
    horizontal_shift_grid::registered()
}

#[wasm_bindgen]
pub fn missing_grids(spec: &str) -> Result<Vec<String>, JsError> {
    projicio_core::missing_grids(spec).map_err(|e| JsError::new(&e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_batch_utm_to_lonlat() {
        let result =
            transform_coordinates("EPSG:32618", "EPSG:4326", &[585_000.0, 4_510_000.0]).unwrap();
        assert!((result[0] - (-73.994)).abs() < 0.01, "{}", result[0]);
        assert!((result[1] - 40.729).abs() < 0.01, "{}", result[1]);
    }
}
