use std::io::{BufRead, BufWriter, Write};
use std::sync::Arc;

use projicio_core::Error;
use projicio_core::iso19111::authority_factory::{
    create_coordinate_operation, create_coordinate_reference_system,
};
use projicio_core::iso19111::{CoordinateOperation, Crs};
use projicio_core::operation_factory::{
    GridAvailabilityUse, OperationContext, create_operations, proj_string_text,
};
use projicio_core::registry::OperationCode;

fn written(text: Result<String, Error>) -> String {
    text.unwrap_or_else(|error| format!("error {error}"))
}

fn operation_text(code: u32) -> String {
    written(
        create_coordinate_operation(OperationCode::Epsg(code))
            .and_then(|operation| proj_string_text(&operation)),
    )
}

fn conversion_text(code: u32) -> String {
    let projected = match create_coordinate_reference_system(code) {
        Ok(Crs::Projected(projected)) => projected,
        Ok(_) => return format!("error EPSG:{code} is not a projected CRS"),
        Err(error) => return format!("error {error}"),
    };
    let operation = CoordinateOperation::Conversion {
        conversion: projected.conversion.clone(),
        source_crs: Arc::new(Crs::Geographic((*projected.base_crs).clone())),
        target_crs: Arc::new(Crs::Projected(projected)),
    };
    written(proj_string_text(&operation))
}

fn candidate_texts(source: u32, target: u32) -> Result<Vec<String>, Error> {
    let operations = create_operations(
        &create_coordinate_reference_system(source)?,
        &create_coordinate_reference_system(target)?,
        &OperationContext::crs_to_crs(GridAvailabilityUse::KnownAvailable),
    )?;
    let mut fields = vec![operations.len().to_string()];
    for operation in &operations {
        fields.push(operation.name().to_string());
        fields.push(written(proj_string_text(operation.operation())));
    }
    Ok(fields)
}

fn fields(line: &str) -> Vec<String> {
    let usage = "want `operation <EPSG code>`, `conversion <EPSG projected CRS code>` or `candidates <EPSG source CRS code> <EPSG target CRS code>`";
    let words: Vec<&str> = line.split_whitespace().collect();
    let code = |word: &str| -> u32 {
        word.parse()
            .unwrap_or_else(|_| panic!("{usage}, got {line:?}"))
    };
    match words[..] {
        ["operation", operation] => vec![operation_text(code(operation))],
        ["conversion", projected] => vec![conversion_text(code(projected))],
        ["candidates", source, target] => candidate_texts(code(source), code(target))
            .unwrap_or_else(|error| vec![format!("error {error}")]),
        _ => panic!("{usage}, got {line:?}"),
    }
}

fn main() -> std::io::Result<()> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    for line in std::io::stdin().lock().lines() {
        for field in fields(&line?) {
            write!(out, "{field}\0")?;
        }
    }
    out.flush()
}
