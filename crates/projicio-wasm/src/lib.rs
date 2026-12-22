#[cfg(feature = "registry")]
mod from_registry;
#[cfg(feature = "registry")]
mod traverse;

use projicio_core::iso19111::Crs;
use projicio_core::{Coord3d, Transform, horizontal_shift_grid};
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

fn horizontal(transform: Transform) -> Result<Transform, JsError> {
    let target = transform.target_crs();
    if is_geocentric_or_vertical(target) {
        return Err(JsError::new(&format!(
            "projicio-wasm returns x and y only, and {} is a geocentric or vertical CRS",
            target.name()
        )));
    }
    Ok(transform)
}

fn converted_pairs(transform: &Transform, coordinates: &[f64]) -> Result<Vec<f64>, JsError> {
    let points = coordinate_pairs(coordinates)?;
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
pub struct SavedTransform {
    transform: Transform,
}

#[wasm_bindgen]
impl SavedTransform {
    #[wasm_bindgen(constructor)]
    pub fn new(saved: &str) -> Result<SavedTransform, JsError> {
        let transform = Transform::from_saved(saved).map_err(|e| JsError::new(&e.to_string()))?;
        Ok(SavedTransform {
            transform: horizontal(transform)?,
        })
    }

    pub fn convert_coordinates(&self, coordinates: &[f64]) -> Result<Vec<f64>, JsError> {
        converted_pairs(&self.transform, coordinates)
    }

    pub fn convert_columns(&self, x: &mut [f64], y: &mut [f64]) -> Result<(), JsError> {
        self.transform
            .convert_columns(x, y, None)
            .map_err(|e| JsError::new(&e.to_string()))
    }
}

#[wasm_bindgen]
pub fn register_grid(name: &str, bytes: &[u8]) -> Result<(), JsError> {
    horizontal_shift_grid::register_bytes(name, bytes).map_err(|e| JsError::new(&e.to_string()))
}

#[wasm_bindgen]
pub fn registered_grids() -> Vec<String> {
    horizontal_shift_grid::registered()
}
