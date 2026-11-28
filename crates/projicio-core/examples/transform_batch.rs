use std::collections::HashMap;
use std::io::{BufRead, BufWriter, Write};
use std::path::{Path, PathBuf};

use projicio_core::Transform;
use projicio_core::operation_factory::CandidateOperations;

#[path = "support/candidate_grids.rs"]
mod candidate_grids;

use candidate_grids::{epsg_code, register_candidate_grids};

fn transform_between(
    from: &str,
    to: &str,
    grid_directory: Option<&Path>,
) -> Result<Transform, String> {
    if let Some(directory) = grid_directory {
        let operations = CandidateOperations::from_epsg(epsg_code(from)?, epsg_code(to)?)
            .map_err(|e| e.to_string())?;
        register_candidate_grids(directory, &operations).map_err(|e| e.to_string())?;
    }
    Transform::new(from, to).map_err(|e| e.to_string())
}

fn main() -> std::io::Result<()> {
    let grid_directory = std::env::args_os().nth(1).map(PathBuf::from);
    let mut transforms: HashMap<(String, String), Result<Transform, String>> = HashMap::new();
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [from, to, values @ ..] = &fields[..] else {
            panic!("want `from to c1 c2 [c3 [epoch]]`, got {line:?}");
        };
        let values: Vec<f64> = values.iter().map(|v| v.parse().unwrap()).collect();
        let (x, y) = match values[..] {
            [x, y] => (x, y),
            [_, _, _] => {
                writeln!(
                    out,
                    "error heights are not supported, Transform converts two coordinates"
                )?;
                continue;
            }
            [_, _, _, _] => {
                writeln!(
                    out,
                    "error coordinate epochs are not supported, Transform has no epoch"
                )?;
                continue;
            }
            _ => panic!("want `from to c1 c2 [c3 [epoch]]`, got {line:?}"),
        };
        let transform = transforms
            .entry((from.to_string(), to.to_string()))
            .or_insert_with(|| transform_between(from, to, grid_directory.as_deref()));
        let converted = match transform {
            Ok(t) => t.convert(x, y).map_err(|e| e.to_string()),
            Err(message) => Err(message.clone()),
        };
        match converted {
            Ok((rx, ry)) => writeln!(out, "{rx:.12} {ry:.12}")?,
            Err(message) => writeln!(out, "error {}", message.replace('\n', " "))?,
        }
    }
    out.flush()
}
