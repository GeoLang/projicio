use std::io::{BufRead, BufWriter, Write};
use std::path::Path;

use projicio_core::Error;
use projicio_core::horizontal_shift_grid::register_from_directory;
use projicio_core::operation_factory::CandidateOperation;
use projicio_core::registry::OperationCode;

struct Case<'a> {
    inverse: bool,
    code: OperationCode<'a>,
    grid_directory: &'a Path,
    point: [f64; 3],
    epoch: Option<f64>,
}

fn parse(line: &str) -> Case<'_> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    let usage = "want `forward|inverse <EPSG operation code or PROJ:<code>> <grid directory> <x> <y> <z> [epoch]`";
    let [direction, code, grid_directory, x, y, z, rest @ ..] = &fields[..] else {
        panic!("{usage}, got {line:?}");
    };
    let epoch = match rest {
        [] => None,
        [epoch] => Some(epoch.parse().unwrap()),
        _ => panic!("{usage}, got {line:?}"),
    };
    let inverse = match *direction {
        "forward" => false,
        "inverse" => true,
        other => panic!("unknown direction {other:?} in {line:?}"),
    };
    Case {
        inverse,
        code: OperationCode::parse(code)
            .unwrap_or_else(|_| panic!("{code:?} is not an EPSG code or PROJ:<code> in {line:?}")),
        grid_directory: Path::new(*grid_directory),
        point: [x.parse().unwrap(), y.parse().unwrap(), z.parse().unwrap()],
        epoch,
    }
}

fn run(case: &Case) -> Result<String, Error> {
    let forward = CandidateOperation::from_registry(case.code)?;
    for grid in forward.operation().grids_needed() {
        register_from_directory(case.grid_directory, grid.file_name)?;
    }
    let operation = if case.inverse {
        forward.inverse()?
    } else {
        forward
    };
    let operation = match case.epoch {
        Some(epoch) => operation.at_epoch(epoch),
        None => operation,
    };
    let [x, y, z] = operation.convert(case.point)?;
    Ok(format!("{x:.12} {y:.12} {z:.12}"))
}

fn main() -> std::io::Result<()> {
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        match run(&parse(&line)) {
            Ok(text) => writeln!(out, "{text}")?,
            Err(error) => writeln!(out, "error {}", error.to_string().replace('\n', " "))?,
        }
    }
    out.flush()
}
