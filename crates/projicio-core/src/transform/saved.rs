use fearless_simd::Level;
use serde_json::{Map, Value};

use super::Transform;
use crate::Error;
use crate::operation_factory::CandidateOperations;

const SAVED_TRANSFORM_FORMAT: &str = "projicio saved transform";
const SAVED_TRANSFORM_VERSION: u64 = 1;

impl Transform {
    pub fn to_saved(&self) -> String {
        let mut object = Map::new();
        object.insert(
            "format".to_string(),
            Value::String(SAVED_TRANSFORM_FORMAT.to_string()),
        );
        object.insert("version".to_string(), Value::from(SAVED_TRANSFORM_VERSION));
        object.insert(
            "simd_batches".to_string(),
            Value::Bool(self.simd_level.is_some()),
        );
        object.insert("operations".to_string(), self.operations.to_saved());
        Value::Object(object).to_string()
    }

    pub fn from_saved(text: &str) -> Result<Self, Error> {
        let invalid = Error::InvalidSavedTransform;
        let value: Value =
            serde_json::from_str(text).map_err(|error| invalid(error.to_string()))?;
        let format = value.get("format").and_then(Value::as_str);
        if format != Some(SAVED_TRANSFORM_FORMAT) {
            return Err(invalid(format!(
                "format is {format:?}, not {SAVED_TRANSFORM_FORMAT:?}"
            )));
        }
        let version = value.get("version").and_then(Value::as_u64);
        if version != Some(SAVED_TRANSFORM_VERSION) {
            return Err(invalid(format!(
                "version is {version:?}, and this projicio reads version {SAVED_TRANSFORM_VERSION}"
            )));
        }
        let simd_batches = value
            .get("simd_batches")
            .and_then(Value::as_bool)
            .ok_or_else(|| invalid("simd_batches is not true or false".to_string()))?;
        let operations = value
            .get("operations")
            .ok_or_else(|| invalid("operations is missing".to_string()))?;
        Ok(Self::from_operations(
            CandidateOperations::from_saved(operations)?,
            simd_batches.then(Level::new),
        ))
    }
}
