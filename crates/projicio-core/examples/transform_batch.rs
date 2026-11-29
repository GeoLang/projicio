use std::collections::HashMap;
use std::io::{BufRead, BufWriter, Write};
use std::path::{Path, PathBuf};

use projicio_core::Transform;

#[path = "support/candidate_grids.rs"]
mod candidate_grids;

use candidate_grids::{candidate_operations, register_candidate_grids};

fn transform_between(
    from: &str,
    to: &str,
    epoch: Option<f64>,
    grid_directory: Option<&Path>,
) -> Result<Transform, String> {
    if let Some(directory) = grid_directory {
        let operations = candidate_operations(from, to, epoch)?;
        register_candidate_grids(directory, &operations).map_err(|e| e.to_string())?;
    }
    let transform = match epoch {
        Some(epoch) => Transform::at_epoch(from, to, epoch),
        None => Transform::new(from, to),
    };
    transform.map_err(|e| e.to_string())
}

fn main() -> std::io::Result<()> {
    let grid_directory = std::env::args_os().nth(1).map(PathBuf::from);
    let mut transforms: HashMap<(String, String, Option<u64>), Result<Transform, String>> =
        HashMap::new();
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [from, to, values @ ..] = &fields[..] else {
            panic!("want `from to c1 c2 [c3 [epoch]]`, got {line:?}");
        };
        let values: Vec<f64> = values.iter().map(|v| v.parse().unwrap()).collect();
        let (x, y, epoch) = match values[..] {
            [x, y] => (x, y, None),
            [_, _, _] => {
                writeln!(
                    out,
                    "error heights are not supported, Transform converts two coordinates"
                )?;
                continue;
            }
            // cs2cs takes the epoch in the fourth column, after the height
            [x, y, _, epoch] => (x, y, Some(epoch)),
            _ => panic!("want `from to c1 c2 [c3 [epoch]]`, got {line:?}"),
        };
        let transform = transforms
            .entry((from.to_string(), to.to_string(), epoch.map(f64::to_bits)))
            .or_insert_with(|| transform_between(from, to, epoch, grid_directory.as_deref()));
        let converted = match transform {
            Ok(t) => t.convert(x, y).map_err(|e| e.to_string()),
            Err(message) => Err(message.clone()),
        };
        match (converted, epoch) {
            // compare.py compares only the horizontal coordinates of a 2D target
            (Ok((rx, ry)), Some(_)) => writeln!(out, "{rx:.12} {ry:.12} NaN")?,
            (Ok((rx, ry)), None) => writeln!(out, "{rx:.12} {ry:.12}")?,
            (Err(message), _) => writeln!(out, "error {}", message.replace('\n', " "))?,
        }
    }
    out.flush()
}
