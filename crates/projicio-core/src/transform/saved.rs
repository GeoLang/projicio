use std::collections::HashMap;

use fearless_simd::Level;
use serde_json::{Map, Value, json};

use super::Transform;
use crate::Error;
use crate::operation_factory::CandidateOperations;

const SAVED_TRANSFORM_FORMAT: &str = "projicio saved transform";
const SAVED_TRANSFORM_VERSION: u64 = 2;

fn count_uses(value: &Value, uses: &mut HashMap<String, usize>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| count_uses(item, uses)),
        Value::Object(object) => {
            let count = uses.entry(value.to_string()).or_default();
            *count += 1;
            if *count == 1 {
                object.values().for_each(|field| count_uses(field, uses));
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct SharedObjects {
    objects: Vec<Value>,
    index_by_text: HashMap<String, usize>,
}

impl SharedObjects {
    fn replace_repeated(&mut self, value: &Value, uses: &HashMap<String, usize>) -> Value {
        match value {
            Value::Array(items) => items
                .iter()
                .map(|item| self.replace_repeated(item, uses))
                .collect(),
            Value::Object(object) => {
                let text = value.to_string();
                if let Some(index) = self.index_by_text.get(&text) {
                    return json!({ "shared": index });
                }
                let replaced = object
                    .iter()
                    .map(|(key, field)| (key.clone(), self.replace_repeated(field, uses)))
                    .collect();
                if uses[&text] == 1 {
                    return replaced;
                }
                let index = self.objects.len();
                self.objects.push(replaced);
                self.index_by_text.insert(text, index);
                json!({ "shared": index })
            }
            other => other.clone(),
        }
    }
}

fn with_shared_objects(value: Value, objects: &[Value]) -> Result<Value, Error> {
    match value {
        Value::Array(items) => items
            .into_iter()
            .map(|item| with_shared_objects(item, objects))
            .collect(),
        Value::Object(object) => match object.get("shared") {
            Some(index) => index
                .as_u64()
                .and_then(|index| objects.get(usize::try_from(index).ok()?))
                .cloned()
                .ok_or_else(|| {
                    Error::InvalidSavedTransform(format!(
                        "shared object {index} is not among the {} listed before it",
                        objects.len()
                    ))
                }),
            None => object
                .into_iter()
                .map(|(key, field)| Ok((key, with_shared_objects(field, objects)?)))
                .collect(),
        },
        other => Ok(other),
    }
}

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
        let operations = self.operations.to_saved();
        let mut uses = HashMap::new();
        count_uses(&operations, &mut uses);
        let mut shared = SharedObjects::default();
        object.insert(
            "operations".to_string(),
            shared.replace_repeated(&operations, &uses),
        );
        object.insert("shared".to_string(), Value::Array(shared.objects));
        Value::Object(object).to_string()
    }

    pub fn from_saved(text: &str) -> Result<Self, Error> {
        let invalid = Error::InvalidSavedTransform;
        let mut value: Value =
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
        let Some(Value::Array(shared)) = value.get_mut("shared").map(Value::take) else {
            return Err(invalid("shared is not an array".to_string()));
        };
        let mut objects = Vec::new();
        for object in shared {
            objects.push(with_shared_objects(object, &objects)?);
        }
        let operations = value
            .get_mut("operations")
            .map(Value::take)
            .ok_or_else(|| invalid("operations is missing".to_string()))?;
        Ok(Self::from_operations(
            CandidateOperations::from_saved(&with_shared_objects(operations, &objects)?)?,
            simd_batches.then(Level::new),
        ))
    }
}
