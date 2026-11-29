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
    if let Some(identifier) = crs.identifiers().first() {
        return format!("{}:{}", identifier.code_space, identifier.code);
    }
    // projinfo --identify names a compound CRS without identifier by the codes of its two components
    let Crs::Compound(compound) = crs else {
        panic!("identify answers registry CRSs, or a compound CRS of two of them");
    };
    let [horizontal, vertical] = compound
        .components
        .iter()
        .map(|component| &component.identifiers()[0])
        .collect::<Vec<_>>()[..]
    else {
        panic!("identify builds a compound CRS of two components");
    };
    assert_eq!(horizontal.code_space, vertical.code_space);
    format!(
        "{}:{}+{}",
        horizontal.code_space, horizontal.code, vertical.code
    )
}

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        writeln!(out, "{}", identified(&line?))?;
    }
    out.flush()
}
