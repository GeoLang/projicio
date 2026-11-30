use std::io::{Read, Write};

use projicio_core::iso19111::Crs;

fn main() -> std::io::Result<()> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let mut out = std::io::stdout().lock();
    // records are separated by nul bytes since projjson spans many lines
    for record in input.split('\0').filter(|record| !record.trim().is_empty()) {
        match Crs::from_projjson(record).and_then(|crs| crs.normalized_for_visualization()) {
            Ok(normalized) => write!(out, "{}\0", normalized.to_projjson())?,
            Err(error) => write!(out, "error {error}\0")?,
        }
    }
    out.flush()
}
