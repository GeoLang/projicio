use std::sync::Arc;

use projicio_epsg_format::records::GridAlternativeRecord;
use serde_json::{Map, Value};

use super::{
    CandidateOperations, CrsToCrsOptions, PreparedAreas, PreparedCandidate, no_operation,
    prepare_areas,
};
use crate::Error;
use crate::horizontal_shift_grid::{
    grid_alternative_for_file, grid_list_entries, load_saved_grid_alternatives,
    saved_grid_alternative,
};
use crate::iso19111::Crs;
use crate::iso19111::saved::{Saved, saved_field, saved_object, saved_struct};
use crate::operation_factory::execution::GeographicToCrs;

saved_struct!(CrsToCrsOptions {
    allow_ballpark,
    only_best,
    proj4_init_rules,
    simd_batches
});

fn field<T: Saved>(object: &Map<String, Value>, key: &str) -> Result<T, Error> {
    saved_field(object, key).map_err(Error::InvalidSavedTransform)
}

fn array<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a Vec<Value>, Error> {
    object
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| Error::InvalidSavedTransform(format!("{key} is not an array")))
}

impl CandidateOperations {
    fn saved_grid_alternatives(&self) -> Vec<Value> {
        let mut alternatives = Vec::new();
        for candidate in &self.candidates {
            for grid in candidate.operation.operation().grids_needed() {
                let names = std::iter::once(grid.file_name)
                    .chain(grid_list_entries(grid.file_name).map(|entry| entry.name));
                for alternative in names.filter_map(grid_alternative_for_file) {
                    if !alternatives.iter().any(|known: &&GridAlternativeRecord| {
                        known.original_name == alternative.original_name
                    }) {
                        alternatives.push(alternative);
                    }
                }
            }
        }
        alternatives
            .into_iter()
            .map(saved_grid_alternative)
            .collect()
    }

    pub(crate) fn to_saved(&self) -> Value {
        let candidates = self
            .candidates
            .iter()
            .map(|candidate| {
                Value::Object(Map::from_iter([
                    ("operation".to_string(), candidate.operation.to_saved()),
                    (
                        "is_executable".to_string(),
                        Value::Bool(candidate.plan.is_ok()),
                    ),
                ]))
            })
            .collect();
        Value::Object(Map::from_iter([
            ("source_crs".to_string(), self.source.to_saved()),
            ("target_crs".to_string(), self.target.to_saved()),
            ("epoch".to_string(), self.epoch.to_saved()),
            (
                "coordinate_epochs".to_string(),
                self.coordinate_epochs.to_saved(),
            ),
            ("options".to_string(), self.options.to_saved()),
            ("candidates".to_string(), Value::Array(candidates)),
            (
                "chooses_by_area".to_string(),
                Value::Bool(self.prepared_areas.is_some()),
            ),
            (
                "grid_alternatives".to_string(),
                Value::Array(self.saved_grid_alternatives()),
            ),
        ]))
    }

    pub(crate) fn from_saved(value: &Value) -> Result<Self, Error> {
        let object = saved_object(value).map_err(Error::InvalidSavedTransform)?;
        // grids are looked up by name while the candidates compile, so the names come first
        load_saved_grid_alternatives(array(object, "grid_alternatives")?)
            .map_err(Error::InvalidSavedTransform)?;
        let source: Arc<Crs> = field(object, "source_crs")?;
        let target: Arc<Crs> = field(object, "target_crs")?;
        let candidates = array(object, "candidates")?
            .iter()
            .map(|saved| {
                let saved = saved_object(saved).map_err(Error::InvalidSavedTransform)?;
                let candidate = PreparedCandidate::new(field(saved, "operation")?);
                let was_executable: bool = field(saved, "is_executable")?;
                // a grid that is not registered, or a step that needs the registry, makes the plan fail
                if let (true, Err(not_executable)) = (was_executable, &candidate.plan) {
                    return Err(not_executable
                        .clone()
                        .into_error(candidate.operation.name()));
                }
                Ok(candidate)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        if candidates.is_empty() {
            return Err(no_operation(&source, &target));
        }
        let chooses_by_area: bool = field(object, "chooses_by_area")?;
        let prepared_areas = if chooses_by_area {
            let source_to_bounds =
                GeographicToCrs::new(&source).map_err(|error| error.into_error(source.name()))?;
            let target_to_bounds =
                GeographicToCrs::new(&target).map_err(|error| error.into_error(target.name()))?;
            let areas = prepare_areas(&candidates, &source_to_bounds, &target_to_bounds);
            Some(PreparedAreas::new(areas, source_to_bounds))
        } else {
            None
        };
        Ok(Self {
            epoch: field(object, "epoch")?,
            coordinate_epochs: field(object, "coordinate_epochs")?,
            options: field(object, "options")?,
            source,
            target,
            candidates,
            prepared_areas,
        })
    }
}

#[cfg(all(test, feature = "registry"))]
mod tests {
    use super::*;
    use crate::operation_factory::CandidateOperation;

    fn read_back<T: Saved>(object: &T) -> T {
        let text = object.to_saved().to_string();
        T::from_saved(&serde_json::from_str(&text).unwrap()).unwrap()
    }

    #[test]
    fn saved_crss_and_operations_read_back_equal() {
        for (from, to) in [
            ("EPSG:4326", "EPSG:32618"),
            ("EPSG:4289", "EPSG:4326"),
            ("EPSG:4230", "EPSG:4326"),
            ("EPSG:4267", "EPSG:4269"),
        ] {
            let source = Crs::from_user_input(from).unwrap();
            let target = Crs::from_user_input(to).unwrap();
            assert_eq!(read_back(&source), source, "{from}");
            assert_eq!(read_back(&target), target, "{to}");
            let operations = CandidateOperations::new(&source, &target).unwrap();
            for operation in operations.operations() {
                let read: CandidateOperation = read_back(operation);
                assert_eq!(&read, operation, "{from} to {to}: {}", operation.name());
            }
        }
    }
}
