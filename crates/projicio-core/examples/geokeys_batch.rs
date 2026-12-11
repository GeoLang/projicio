use std::fs::File;
use std::io::{BufRead, Write};

use geotiff_reader::GeoTiffDirectories;
use projicio_core::iso19111::{Criterion, Crs, GeoKeyDirectory, GeoKeyValue};
use serde_json::{Value, json};

fn file_geokeys(path: &str) -> Result<GeoKeyDirectory, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let directories = GeoTiffDirectories::open(file).map_err(|error| error.to_string())?;
    Ok(directories.directories()[0].geo_keys.clone())
}

fn equivalence(crs: &Crs, gdal_projjson: &str) -> String {
    match Crs::from_projjson(gdal_projjson) {
        Ok(gdal) if crs.is_equivalent_to(&gdal, Criterion::Equivalent) => "equivalent".to_string(),
        Ok(_) => format!("differ\t{}", crs.to_projjson().replace(['\n', '\t'], " ")),
        Err(error) => format!("error\tGDAL's PROJJSON does not parse: {error}"),
    }
}

fn read(path: &str, gdal_projjson: &str) -> String {
    let keys = match file_geokeys(path) {
        Ok(keys) => keys,
        Err(error) => return format!("error\tgeotiff-reader: {error}"),
    };
    match Crs::from_geokeys(&keys) {
        Ok(crs) => equivalence(&crs, gdal_projjson),
        Err(error) => format!("refused\t{error}"),
    }
}

fn keys_json(keys: &GeoKeyDirectory) -> Value {
    keys.keys
        .iter()
        .map(|key| match &key.value {
            GeoKeyValue::Short(value) => json!([key.id, "short", value]),
            GeoKeyValue::Doubles(values) => json!([key.id, "doubles", values]),
            GeoKeyValue::Ascii(text) => json!([key.id, "ascii", text]),
        })
        .collect()
}

fn file_keys(path: &str) -> String {
    match file_geokeys(path) {
        Ok(keys) => format!("keys\t{}", keys_json(&keys)),
        Err(error) => format!("error\tgeotiff-reader: {error}"),
    }
}

fn write(definition: &str) -> String {
    let crs = match Crs::from_projjson(definition) {
        Ok(crs) => crs,
        Err(error) => return format!("error\tthe PROJJSON does not parse: {error}"),
    };
    match crs.to_geokeys() {
        Ok(Some(keys)) => format!("keys\t{}", keys_json(&keys)),
        Ok(None) => "no geokeys".to_string(),
        Err(error) => format!("refused\t{error}"),
    }
}

fn compare(first: &str, second: &str) -> String {
    match Crs::from_projjson(first) {
        Ok(crs) => equivalence(&crs, second),
        Err(error) => format!("error\tthe first PROJJSON does not parse: {error}"),
    }
}

fn answer(line: &str) -> String {
    // one request per line: read, keys, write or compare, then tab separated arguments
    let fields: Vec<&str> = line.split('\t').collect();
    match fields.as_slice() {
        ["read", path, gdal_projjson] => read(path, gdal_projjson),
        ["keys", path] => file_keys(path),
        ["write", definition] => write(definition),
        ["compare", first, second] => compare(first, second),
        _ => format!("error\tunknown request {line}"),
    }
}

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        writeln!(out, "{}", answer(&line?))?;
    }
    out.flush()
}
