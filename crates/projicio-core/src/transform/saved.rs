use std::collections::HashMap;

use fearless_simd::Level;
use serde_json::{Map, Value, json};

use super::Transform;
use crate::Error;
use crate::operation_factory::CandidateOperations;

const SAVED_TRANSFORM_FORMAT: &str = "projicio saved transform";
const SAVED_TRANSFORM_VERSION: u64 = 2;
// EPSG:6649 to EPSG:5498 with every grid registered expands to 371 MB, 204 times its text, the most of 64,761 EPSG pairs
const MAXIMUM_EXPANDED_LENGTH: usize = 1_000_000_000;
const MAXIMUM_EXPANSION: usize = 1000;
// EPSG:3822 to EPSG:9518 nests 19 deep, the most of the same pairs
const MAXIMUM_NESTING_DEPTH: usize = 64;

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

fn nesting_depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(nesting_depth).max().unwrap_or(0),
        Value::Object(object) => 1 + object.values().map(nesting_depth).max().unwrap_or(0),
        _ => 0,
    }
}

struct ExpandedObject {
    value: Value,
    text_length: usize,
}

struct SharedObjectExpansion {
    objects: Vec<ExpandedObject>,
    expanded_length: usize,
    maximum_length: usize,
}

impl SharedObjectExpansion {
    fn add_length(&mut self, length: usize) -> Result<(), Error> {
        self.expanded_length += length;
        if self.expanded_length > self.maximum_length {
            return Err(Error::InvalidSavedTransform(format!(
                "the text with its shared objects written out is longer than {} bytes",
                self.maximum_length
            )));
        }
        Ok(())
    }

    fn with_shared_objects(&mut self, value: Value) -> Result<Value, Error> {
        match value {
            Value::Array(items) => items
                .into_iter()
                .map(|item| self.with_shared_objects(item))
                .collect(),
            Value::Object(object) => match object.get("shared") {
                Some(index) => {
                    let position = index
                        .as_u64()
                        .and_then(|index| usize::try_from(index).ok())
                        .filter(|position| *position < self.objects.len())
                        .ok_or_else(|| {
                            Error::InvalidSavedTransform(format!(
                                "shared object {index} is not among the {} listed before it",
                                self.objects.len()
                            ))
                        })?;
                    self.add_length(self.objects[position].text_length)?;
                    Ok(self.objects[position].value.clone())
                }
                None => object
                    .into_iter()
                    .map(|(key, field)| Ok((key, self.with_shared_objects(field)?)))
                    .collect(),
            },
            other => Ok(other),
        }
    }

    fn expanded(&mut self, value: Value) -> Result<Value, Error> {
        let expanded = self.with_shared_objects(value)?;
        let depth = nesting_depth(&expanded);
        if depth > MAXIMUM_NESTING_DEPTH {
            return Err(Error::InvalidSavedTransform(format!(
                "objects are nested {depth} deep, and {MAXIMUM_NESTING_DEPTH} is the most"
            )));
        }
        Ok(expanded)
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
        let mut expansion = SharedObjectExpansion {
            objects: Vec::new(),
            expanded_length: 0,
            maximum_length: text
                .len()
                .saturating_mul(MAXIMUM_EXPANSION)
                .min(MAXIMUM_EXPANDED_LENGTH),
        };
        expansion.add_length(text.len())?;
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
        for object in shared {
            let value = expansion.expanded(object)?;
            expansion.objects.push(ExpandedObject {
                text_length: value.to_string().len(),
                value,
            });
        }
        let operations = value
            .get_mut("operations")
            .map(Value::take)
            .ok_or_else(|| invalid("operations is missing".to_string()))?;
        Ok(Self::from_operations(
            CandidateOperations::from_saved(&expansion.expanded(operations)?)?,
            simd_batches.then(Level::new),
        ))
    }
}
