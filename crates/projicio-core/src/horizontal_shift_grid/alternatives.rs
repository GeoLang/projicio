use projicio_epsg_format::records::GridAlternativeRecord;
use serde_json::{Map, Value};

#[cfg(feature = "registry")]
pub(crate) use crate::registry::{grid_alternative, grid_alternative_for_file};

// the proj.db grid_alternatives rows of loaded saved transforms, sorted by original name as in the registry
#[cfg(not(feature = "registry"))]
static LOADED_GRID_ALTERNATIVES: std::sync::RwLock<Vec<&'static GridAlternativeRecord<'static>>> =
    std::sync::RwLock::new(Vec::new());

#[cfg(not(feature = "registry"))]
pub(crate) fn grid_alternative(
    original_name: &str,
) -> Option<&'static GridAlternativeRecord<'static>> {
    LOADED_GRID_ALTERNATIVES
        .read()
        .unwrap()
        .iter()
        .copied()
        .find(|alternative| alternative.original_name == original_name)
}

#[cfg(not(feature = "registry"))]
pub(crate) fn grid_alternative_for_file(
    file_name: &str,
) -> Option<&'static GridAlternativeRecord<'static>> {
    // proj's factory writes proj's file name in place of epsg's
    grid_alternative(file_name).or_else(|| {
        LOADED_GRID_ALTERNATIVES
            .read()
            .unwrap()
            .iter()
            .copied()
            .find(|alternative| {
                alternative.proj_grid_name == Some(file_name)
                    || alternative.old_proj_grid_name == Some(file_name)
            })
    })
}

pub(crate) fn saved_grid_alternative(alternative: &GridAlternativeRecord) -> Value {
    let text = |text: &str| Value::String(text.to_string());
    let optional_text = |optional: Option<&str>| optional.map_or(Value::Null, text);
    Value::Object(Map::from_iter(
        [
            ("original_name", text(alternative.original_name)),
            ("proj_grid_name", optional_text(alternative.proj_grid_name)),
            (
                "old_proj_grid_name",
                optional_text(alternative.old_proj_grid_name),
            ),
            ("format", text(alternative.format)),
            ("proj_method", text(alternative.proj_method)),
            (
                "inverse_direction",
                Value::Bool(alternative.inverse_direction),
            ),
            ("url", optional_text(alternative.url)),
            ("open_license", Value::Bool(alternative.open_license)),
            ("direct_download", Value::Bool(alternative.direct_download)),
        ]
        .map(|(key, value)| (key.to_string(), value)),
    ))
}

fn saved_member<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a Value, String> {
    object
        .get(key)
        .ok_or_else(|| format!("grid alternative has no {key}"))
}

fn saved_optional_text<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, String> {
    match saved_member(object, key)? {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text)),
        other => Err(format!("grid alternative {key} {other} is not a string")),
    }
}

fn saved_text<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    saved_optional_text(object, key)?.ok_or_else(|| format!("grid alternative {key} is null"))
}

fn saved_flag(object: &Map<String, Value>, key: &str) -> Result<bool, String> {
    let value = saved_member(object, key)?;
    value
        .as_bool()
        .ok_or_else(|| format!("grid alternative {key} {value} is not true or false"))
}

fn grid_alternative_from_saved(value: &Value) -> Result<GridAlternativeRecord<'_>, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("grid alternative {value} is not an object"))?;
    Ok(GridAlternativeRecord {
        original_name: saved_text(object, "original_name")?,
        proj_grid_name: saved_optional_text(object, "proj_grid_name")?,
        old_proj_grid_name: saved_optional_text(object, "old_proj_grid_name")?,
        format: saved_text(object, "format")?,
        proj_method: saved_text(object, "proj_method")?,
        inverse_direction: saved_flag(object, "inverse_direction")?,
        url: saved_optional_text(object, "url")?,
        open_license: saved_flag(object, "open_license")?,
        direct_download: saved_flag(object, "direct_download")?,
    })
}

fn require_same_grid_alternative<'a>(
    known: &GridAlternativeRecord<'a>,
    saved: &GridAlternativeRecord<'a>,
) -> Result<(), String> {
    if known == saved {
        return Ok(());
    }
    Err(format!(
        "grid alternative {} is {saved:?} in the saved transform and {known:?} in this process",
        saved.original_name
    ))
}

#[cfg(feature = "registry")]
pub(crate) fn load_saved_grid_alternatives(values: &[Value]) -> Result<(), String> {
    for value in values {
        let saved = grid_alternative_from_saved(value)?;
        if let Some(known) = grid_alternative(saved.original_name) {
            require_same_grid_alternative(known, &saved)?;
        }
    }
    Ok(())
}

#[cfg(not(feature = "registry"))]
fn leaked(record: &GridAlternativeRecord) -> &'static GridAlternativeRecord<'static> {
    let leak = |text: &str| -> &'static str { Box::leak(text.into()) };
    Box::leak(Box::new(GridAlternativeRecord {
        original_name: leak(record.original_name),
        proj_grid_name: record.proj_grid_name.map(leak),
        old_proj_grid_name: record.old_proj_grid_name.map(leak),
        format: leak(record.format),
        proj_method: leak(record.proj_method),
        inverse_direction: record.inverse_direction,
        url: record.url.map(leak),
        open_license: record.open_license,
        direct_download: record.direct_download,
    }))
}

#[cfg(not(feature = "registry"))]
pub(crate) fn load_saved_grid_alternatives(values: &[Value]) -> Result<(), String> {
    let mut loaded = LOADED_GRID_ALTERNATIVES.write().unwrap();
    let mut added: Vec<GridAlternativeRecord> = Vec::new();
    for value in values {
        let saved = grid_alternative_from_saved(value)?;
        let name = saved.original_name;
        if let Some(known) = loaded.iter().find(|known| known.original_name == name) {
            require_same_grid_alternative(known, &saved)?;
        } else if let Some(known) = added.iter().find(|known| known.original_name == name) {
            require_same_grid_alternative(known, &saved)?;
        } else {
            added.push(saved);
        }
    }
    loaded.extend(added.iter().map(leaked));
    loaded.sort_by_key(|alternative| alternative.original_name);
    Ok(())
}
