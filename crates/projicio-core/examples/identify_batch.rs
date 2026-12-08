use std::io::{BufRead, Write};

use projicio_core::iso19111::Crs;
use projicio_core::operation_factory::OperationAuthority;

fn identified(line: &str) -> String {
    let matches =
        match Crs::from_projjson(line).and_then(|crs| crs.identify_in(OperationAuthority::Epsg)) {
            Ok(matches) => matches,
            Err(error) => return format!("error {error}"),
        };
    if matches.is_empty() {
        return "none".to_string();
    }
    matches
        .iter()
        .map(|identified| {
            format!(
                "{} {}",
                projinfo_name(&identified.crs),
                identified.confidence
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn projinfo_name(crs: &Crs) -> String {
    // projinfo --identify names a CRS without identifier as projinfo_lib.cpp does
    if let Some(identifier) = crs.identifiers().first() {
        return format!("{}:{}", identifier.code_space, identifier.code);
    }
    if let Crs::Bound(bound) = crs {
        if let Some(base) = bound.source_crs.identifiers().first() {
            return format!("BoundCRS of {}:{}", base.code_space, base.code);
        }
    }
    if let Crs::Compound(compound) = crs {
        let first_identifiers: Vec<_> = compound
            .components
            .iter()
            .map(|component| component.identifiers().first())
            .collect();
        if let [Some(horizontal), Some(vertical)] = first_identifiers[..] {
            if horizontal.code_space == vertical.code_space {
                return format!(
                    "{}:{}+{}",
                    horizontal.code_space, horizontal.code, vertical.code
                );
            }
        }
    }
    "un-identified CRS".to_string()
}

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        writeln!(out, "{}", identified(&line?))?;
    }
    out.flush()
}
