use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};

use projicio_core::Error;
use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::{CfAttributeValue, Criterion, Crs};
use serde_json::Value;

fn cf_attributes(object: &serde_json::Map<String, Value>) -> BTreeMap<String, CfAttributeValue> {
    object
        .iter()
        .map(|(name, value)| {
            let value = match value {
                Value::String(text) => CfAttributeValue::Text(text.clone()),
                Value::Number(number) => CfAttributeValue::Numbers(vec![number.as_f64().unwrap()]),
                Value::Array(numbers) => CfAttributeValue::Numbers(
                    numbers
                        .iter()
                        .map(|number| number.as_f64().unwrap())
                        .collect(),
                ),
                other => panic!("{name} holds {other}, neither text nor numbers"),
            };
            (name.clone(), value)
        })
        .collect()
}

fn single_line_projjson(crs: &Crs) -> String {
    serde_json::from_str::<Value>(&crs.to_projjson())
        .unwrap()
        .to_string()
}

fn import_outcome(record: &Value) -> String {
    let Some(attributes) = record["attributes"].as_object() else {
        return "-".to_string();
    };
    let units = record["units"].as_str();
    let projicio = Crs::from_cf_grid_mapping(&cf_attributes(attributes), units);
    let gdal = match record["gdal_read"].as_str().map(Crs::from_wkt).transpose() {
        Ok(gdal) => gdal,
        Err(gdal_error) => {
            return match projicio {
                Err(error) => format!("refused {error}, and the WKT GDAL reads: {gdal_error}"),
                Ok(_) => format!("differ projicio cannot read GDAL's WKT: {gdal_error}"),
            };
        }
    };
    match (projicio, gdal) {
        (Ok(crs), Some(gdal)) if crs.is_equivalent_to(&gdal, Criterion::Equivalent) => {
            "equivalent".to_string()
        }
        (Ok(crs), Some(_)) => format!("differ projicio {}", single_line_projjson(&crs)),
        (Ok(crs), None) => format!(
            "differ GDAL reads no CRS, projicio {}",
            single_line_projjson(&crs)
        ),
        (Err(error), Some(_)) => format!("refused {error}"),
        (Err(_), None) => "both refuse".to_string(),
    }
}

fn numbers_match(numbers: &[f64], other: &[f64]) -> bool {
    numbers.len() == other.len()
        && numbers
            .iter()
            .zip(other)
            .all(|(a, b)| (a - b).abs() <= 1e-12 * a.abs().max(1.0))
}

fn attribute_differences(
    exported: &BTreeMap<String, CfAttributeValue>,
    written: &BTreeMap<String, CfAttributeValue>,
) -> Vec<String> {
    let names: BTreeSet<&String> = exported.keys().chain(written.keys()).collect();
    names
        .into_iter()
        .filter_map(|name| {
            let same = match (exported.get(name), written.get(name)) {
                (Some(CfAttributeValue::Text(wkt)), Some(CfAttributeValue::Text(other_wkt)))
                    if name == "crs_wkt" =>
                {
                    let read = |text: &str| Crs::from_wkt(text);
                    matches!((read(wkt), read(other_wkt)), (Ok(crs), Ok(other)) if crs.is_equivalent_to(&other, Criterion::Equivalent))
                }
                (Some(CfAttributeValue::Numbers(numbers)), Some(CfAttributeValue::Numbers(other))) => {
                    numbers_match(numbers, other)
                }
                (exported, written) => exported == written,
            };
            (!same).then(|| {
                format!(
                    "{name}: projicio {:?} GDAL {:?}",
                    exported.get(name),
                    written.get(name)
                )
            })
        })
        .collect()
}

fn export_outcome(record: &Value) -> String {
    let Some(code) = record["source_epsg"].as_u64() else {
        return "-".to_string();
    };
    let exported =
        create_coordinate_reference_system(code as u32).and_then(|crs| crs.to_cf_grid_mapping());
    let written = record["written"].as_object().map(cf_attributes);
    let (exported, written) = match (exported, written) {
        (Err(Error::UnsupportedCfGridMapping(_)), None) => return "both refuse".to_string(),
        (Err(error), _) => return format!("refused {error}"),
        (Ok(_), None) => return "differ GDAL writes no grid mapping".to_string(),
        (Ok(exported), Some(written)) => (exported, written),
    };
    let mut differences = attribute_differences(&exported.attributes, &written);
    let written_variable = record["written_variable"].as_str();
    if written_variable != Some(exported.variable_name.as_str()) {
        differences.push(format!(
            "variable name: projicio {} GDAL {written_variable:?}",
            exported.variable_name
        ));
    }
    let written_units = record["written_units"].as_str();
    if exported.projection_coordinate_units.is_some()
        && exported.projection_coordinate_units.as_deref() != written_units
    {
        differences.push(format!(
            "units: projicio {:?} GDAL {written_units:?}",
            exported.projection_coordinate_units
        ));
    }
    if differences.is_empty() {
        "equal".to_string()
    } else {
        format!("differ {}", differences.join("; "))
    }
}

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let record: Value = serde_json::from_str(&line?).expect("one JSON record per line");
        writeln!(
            out,
            "{}\t{}",
            import_outcome(&record),
            export_outcome(&record)
        )?;
    }
    out.flush()
}
