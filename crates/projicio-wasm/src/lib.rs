use projicio_core::iso19111::Crs;
use projicio_core::{Coord3d, CrsToCrsOptions, Transform, horizontal_shift_grid};
use wasm_bindgen::prelude::*;

fn is_geocentric_or_vertical(crs: &Crs) -> bool {
    match crs {
        Crs::Geodetic(_) | Crs::Vertical(_) | Crs::DerivedGeodetic(_) | Crs::DerivedVertical(_) => {
            true
        }
        Crs::Bound(bound) => is_geocentric_or_vertical(&bound.source_crs),
        Crs::Geographic(_)
        | Crs::Projected(_)
        | Crs::Compound(_)
        | Crs::Engineering(_)
        | Crs::DerivedProjected(_)
        | Crs::DerivedGeographic(_)
        | Crs::Temporal(_)
        | Crs::Parametric(_)
        | Crs::DerivedEngineering(_)
        | Crs::DerivedTemporal(_)
        | Crs::DerivedParametric(_) => false,
    }
}

fn coordinate_pairs(coordinates: &[f64]) -> Result<Vec<Coord3d>, JsError> {
    if !coordinates.len().is_multiple_of(2) {
        return Err(JsError::new("coordinates must be a flat list of x,y pairs"));
    }
    Ok(coordinates
        .chunks_exact(2)
        .map(|pair| Coord3d::new(pair[0], pair[1], 0.0))
        .collect())
}

fn converted_pairs(
    from: &str,
    to: &str,
    coordinates: &[f64],
    options: CrsToCrsOptions,
) -> Result<Vec<f64>, JsError> {
    let points = coordinate_pairs(coordinates)?;
    let transform =
        Transform::with_options(from, to, options).map_err(|e| JsError::new(&e.to_string()))?;
    let target = transform.target_crs();
    if is_geocentric_or_vertical(target) {
        return Err(JsError::new(&format!(
            "transform_coordinates returns x,y pairs, and {} is a geocentric or vertical CRS",
            target.name()
        )));
    }
    let mut result = Vec::with_capacity(coordinates.len());
    for point in points {
        let converted = transform
            .convert(point)
            .map_err(|e| JsError::new(&e.to_string()))?;
        result.push(converted.x);
        result.push(converted.y);
    }
    Ok(result)
}

#[wasm_bindgen]
pub fn transform_coordinates(
    from: &str,
    to: &str,
    coordinates: &[f64],
) -> Result<Vec<f64>, JsError> {
    converted_pairs(from, to, coordinates, CrsToCrsOptions::default())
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
    converted_pairs(from, to, coordinates, options)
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
pub fn missing_grids_at(spec: &str, coordinates: &[f64]) -> Result<Vec<String>, JsError> {
    let points = coordinate_pairs(coordinates)?;
    projicio_core::missing_grids_at(spec, &points).map_err(|e| JsError::new(&e.to_string()))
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
