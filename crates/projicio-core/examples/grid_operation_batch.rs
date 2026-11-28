use std::io::{BufRead, BufWriter, Write};
use std::path::Path;

use projicio_core::horizontal_shift_grid::{self, epsg_grid_operation};
use projicio_core::{Error, GeodeticCoord};

struct Case<'a> {
    inverse: bool,
    code: u32,
    grid_directory: &'a Path,
    longitude: f64,
    latitude: f64,
}

fn parse(line: &str) -> Case<'_> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    let [direction, code, grid_directory, longitude, latitude] = &fields[..] else {
        panic!(
            "want `forward|inverse <EPSG operation code> <grid directory> <longitude> <latitude>`, got {line:?}"
        );
    };
    let inverse = match *direction {
        "forward" => false,
        "inverse" => true,
        other => panic!("unknown direction {other:?} in {line:?}"),
    };
    Case {
        inverse,
        code: code.parse().unwrap(),
        grid_directory: Path::new(*grid_directory),
        longitude: longitude.parse().unwrap(),
        latitude: latitude.parse().unwrap(),
    }
}

fn register_from(directory: &Path, file_name: &str) -> Result<(), Error> {
    if horizontal_shift_grid::is_available(file_name) {
        return Ok(());
    }
    let names = horizontal_shift_grid::accepted_names(file_name);
    let name = names
        .iter()
        .find(|name| directory.join(name).is_file())
        .ok_or_else(|| {
            Error::GridError(format!(
                "none of {} is in {}",
                names.join(", "),
                directory.display()
            ))
        })?;
    horizontal_shift_grid::register_file(name, directory.join(name))
}

fn run(case: &Case) -> Result<String, Error> {
    let operation = epsg_grid_operation(case.code)?;
    register_from(case.grid_directory, operation.grid_file()?)?;
    let transformation = operation.transformation()?;
    let point = GeodeticCoord {
        longitude: case.longitude.to_radians(),
        latitude: case.latitude.to_radians(),
        height: 0.0,
    };
    let result = if case.inverse {
        transformation.inverse(point, None)?
    } else {
        transformation.forward(point, None)?
    };
    Ok(format!(
        "{:.12} {:.12}",
        result.longitude.to_degrees(),
        result.latitude.to_degrees()
    ))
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
