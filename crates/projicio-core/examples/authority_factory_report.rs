use std::io::{BufRead, Write};

use projicio_core::iso19111::authority_factory::{
    create_coordinate_operation, create_coordinate_reference_system,
};
use projicio_core::iso19111::{WktDialect, WktLayout};
use projicio_core::registry::OperationCode;

fn report(line: &str) -> Result<String, String> {
    let (kind, code) = line
        .split_once(' ')
        .ok_or_else(|| format!("{line:?} is not `<kind> <code>`"))?;
    match kind {
        "crs" => {
            let code = code
                .parse()
                .map_err(|_| format!("{code:?} is not an EPSG code"))?;
            create_coordinate_reference_system(code)
                .map(|crs| crs.to_projjson())
                .map_err(|error| error.to_string())
        }
        "wkt1" => {
            let code = code
                .parse()
                .map_err(|_| format!("{code:?} is not an EPSG code"))?;
            create_coordinate_reference_system(code)
                .and_then(|crs| crs.to_wkt(WktDialect::Wkt1Gdal, WktLayout::MultiLine))
                .map_err(|error| error.to_string())
        }
        "operation" => {
            let code =
                OperationCode::parse(code).map_err(|_| format!("{code:?} is not an EPSG code"))?;
            create_coordinate_operation(code)
                .and_then(|operation| operation.to_projjson())
                .map_err(|error| error.to_string())
        }
        other => Err(format!(
            "unknown kind {other:?}, expected crs, wkt1 or operation"
        )),
    }
}

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        // records end in a nul byte since projjson and wkt span many lines
        match report(line.trim()) {
            Ok(text) => write!(out, "{text}\0")?,
            Err(message) => write!(out, "error {message}\0")?,
        }
    }
    out.flush()
}
