use std::collections::HashMap;
use std::io::{BufRead, BufWriter, Write};
use std::path::{Path, PathBuf};

use projicio_core::iso19111::Crs;
use projicio_core::{Coord3d, Transform, visualization_order_swaps_axes};

#[path = "support/batch_contract.rs"]
mod batch_contract;
#[path = "support/candidate_grids.rs"]
mod candidate_grids;

use batch_contract::{northing_first, units_per_degree};
use candidate_grids::{operation_request, register_candidate_grids};

fn batch_and_transform_orders_differ(crs: &Crs) -> bool {
    northing_first(crs) != visualization_order_swaps_axes(crs)
}

fn convert(transform: &Transform, point: Coord3d) -> Result<Coord3d, String> {
    // Transform takes the CRS's own angular unit in PROJ's visualization order
    let source = transform.source_crs();
    let target = transform.target_crs();
    let (x, y) = (
        point.x * units_per_degree(source),
        point.y * units_per_degree(source),
    );
    let (x, y) = if batch_and_transform_orders_differ(source) {
        (y, x)
    } else {
        (x, y)
    };
    let answer = transform
        .convert(Coord3d::new(x, y, point.z))
        .map_err(|e| e.to_string())?;
    let (x, y) = if batch_and_transform_orders_differ(target) {
        (answer.y, answer.x)
    } else {
        (answer.x, answer.y)
    };
    Ok(Coord3d::new(
        x / units_per_degree(target),
        y / units_per_degree(target),
        answer.z,
    ))
}

fn transform_between(
    from: &str,
    to: &str,
    epoch: Option<f64>,
    grid_directory: Option<&Path>,
) -> Result<Transform, String> {
    if let Some(directory) = grid_directory {
        register_candidate_grids(directory, &operation_request(from, to, epoch)?)?;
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
        let (point, dimension, epoch) = match values[..] {
            [x, y] => (Coord3d::new(x, y, 0.0), 2, None),
            [x, y, z] => (Coord3d::new(x, y, z), 3, None),
            // cs2cs takes the epoch in the fourth column, after the height
            [x, y, z, epoch] => (Coord3d::new(x, y, z), 3, Some(epoch)),
            _ => panic!("want `from to c1 c2 [c3 [epoch]]`, got {line:?}"),
        };
        let transform = transforms
            .entry((from.to_string(), to.to_string(), epoch.map(f64::to_bits)))
            .or_insert_with(|| transform_between(from, to, epoch, grid_directory.as_deref()));
        let converted = match transform {
            Ok(transform) => convert(transform, point),
            Err(message) => Err(message.clone()),
        };
        match converted {
            Ok(Coord3d { x, y, .. }) if dimension == 2 => writeln!(out, "{x:.12} {y:.12}")?,
            Ok(Coord3d { x, y, z }) => writeln!(out, "{x:.12} {y:.12} {z:.12}")?,
            Err(message) => writeln!(out, "error {}", message.replace('\n', " "))?,
        }
    }
    out.flush()
}
