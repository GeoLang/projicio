use std::io::{BufRead, Write};

use projicio_core::iso19111::authority_factory::{
    create_coordinate_operation, create_coordinate_reference_system_of, create_engineering_datum,
    create_geodetic_datum, create_vertical_datum,
};
use projicio_core::iso19111::{WktDialect, WktLayout};
use projicio_core::registry::{Authority, AuthorityCode, CrsCode, OperationCode};

fn epsg_code(code: &str) -> Result<u32, String> {
    code.parse()
        .map_err(|_| format!("{code:?} is not an EPSG code"))
}

fn crs_code(code: &str) -> Result<CrsCode<'_>, String> {
    if let Some(code) = code.strip_prefix("NKG:") {
        return Ok(CrsCode::Nkg(code));
    }
    let authority_code = code.split_once(':').and_then(|(authority, code)| {
        Some(AuthorityCode {
            authority: Authority::from_name(authority)?,
            code,
        })
    });
    match authority_code {
        Some(code) => Ok(CrsCode::Authority(code)),
        None => epsg_code(code).map(CrsCode::Epsg),
    }
}

fn report(line: &str) -> Result<String, String> {
    let (kind, code) = line
        .split_once(' ')
        .ok_or_else(|| format!("{line:?} is not `<kind> <code>`"))?;
    match kind {
        "crs" => create_coordinate_reference_system_of(crs_code(code)?)
            .map(|crs| crs.to_projjson())
            .map_err(|error| error.to_string()),
        "geodetic_datum" => create_geodetic_datum(epsg_code(code)?)
            .map(|datum| datum.to_projjson())
            .map_err(|error| error.to_string()),
        "vertical_datum" => create_vertical_datum(epsg_code(code)?)
            .map(|datum| datum.to_projjson())
            .map_err(|error| error.to_string()),
        "engineering_datum" => create_engineering_datum(epsg_code(code)?)
            .map(|datum| datum.to_projjson())
            .map_err(|error| error.to_string()),
        "wkt1" => create_coordinate_reference_system_of(crs_code(code)?)
            .and_then(|crs| crs.to_wkt(WktDialect::Wkt1Gdal, WktLayout::MultiLine))
            .map_err(|error| error.to_string()),
        "wkt1_with_axes" => create_coordinate_reference_system_of(crs_code(code)?)
            .and_then(|crs| crs.to_wkt_with_axes(WktDialect::Wkt1Gdal, WktLayout::SingleLine))
            .map_err(|error| error.to_string()),
        "operation" => {
            let code =
                OperationCode::parse(code).map_err(|_| format!("{code:?} is not an EPSG code"))?;
            create_coordinate_operation(code)
                .and_then(|operation| operation.to_projjson())
                .map_err(|error| error.to_string())
        }
        other => Err(format!(
            "unknown kind {other:?}, expected crs, geodetic_datum, vertical_datum, engineering_datum, wkt1, wkt1_with_axes or operation"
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
