use std::io::{BufRead, Write};

use projicio_core::iso19111::Crs;

fn identified(line: &str) -> String {
    let matches = match Crs::from_projjson(line).and_then(|crs| crs.identify()) {
        Ok(matches) => matches,
        Err(error) => return format!("error {error}"),
    };
    if matches.is_empty() {
        return "none".to_string();
    }
    matches
        .iter()
        .map(|identified| {
            let identifier = identified
                .crs
                .identifiers()
                .first()
                .expect("identify answers registry CRSs, which have an EPSG identifier");
            format!(
                "{}:{} {}",
                identifier.code_space, identifier.code, identified.confidence
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        writeln!(out, "{}", identified(&line?))?;
    }
    out.flush()
}
