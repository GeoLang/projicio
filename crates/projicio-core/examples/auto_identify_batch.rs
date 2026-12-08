use std::io::{BufRead, Write};

use projicio_core::iso19111::Crs;
use projicio_core::iso19111::metadata::Identifier;

fn first_code(identifiers: &[Identifier]) -> &str {
    identifiers
        .first()
        .map_or("-", |identifier| identifier.code.as_str())
}

fn auto_identified(line: &str) -> String {
    let crs = match Crs::from_projjson(line).and_then(|crs| crs.auto_identify_epsg()) {
        Ok(crs) => crs,
        Err(error) => return format!("error {error}"),
    };
    let geographic_code = crs
        .extract_geographic_crs()
        .map_or("-", |geographic| first_code(geographic.identifiers()));
    let projected_code = match &crs {
        Crs::Projected(projected) => first_code(&projected.identifiers),
        _ => "-",
    };
    format!("{geographic_code} {projected_code}")
}

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        writeln!(out, "{}", auto_identified(&line?))?;
    }
    out.flush()
}
