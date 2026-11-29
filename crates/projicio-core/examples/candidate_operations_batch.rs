use std::collections::HashMap;
use std::io::{BufRead, BufWriter, Write};
use std::path::{Path, PathBuf};

use projicio_core::iso19111::Crs;
use projicio_core::iso19111::coordinate_system::{AxisDirection, CoordinateSystemAxis};
use projicio_core::operation_factory::CandidateOperations;

#[path = "support/candidate_grids.rs"]
mod candidate_grids;

use candidate_grids::{operation_request, register_candidate_grids};

fn axes(crs: &Crs) -> &[CoordinateSystemAxis] {
    match crs {
        Crs::Geographic(geographic) => &geographic.coordinate_system.axes,
        Crs::Geodetic(geodetic) => &geodetic.coordinate_system.axes,
        Crs::Projected(projected) => &projected.coordinate_system.axes,
        Crs::Bound(bound) => axes(&bound.source_crs),
        Crs::Vertical(vertical) => &vertical.coordinate_system.axes,
        // the first component of an EPSG compound CRS is its horizontal CRS
        Crs::Compound(compound) => axes(&compound.components[0]),
        Crs::Engineering(engineering) => engineering.coordinate_system.axes(),
    }
}

fn northing_first(crs: &Crs) -> bool {
    // compare.py reads proj.db's orientation, where a polar axis such as "North along 90°E" is neither north nor south
    let first = &axes(crs)[0];
    matches!(first.direction, AxisDirection::North | AxisDirection::South)
        && first.meridian.is_none()
}

fn units_per_degree(crs: &Crs) -> f64 {
    match crs {
        Crs::Geographic(geographic) => {
            1.0_f64.to_radians() / geographic.coordinate_system.axes[0].unit.conversion_to_si
        }
        Crs::Compound(compound) => units_per_degree(&compound.components[0]),
        Crs::Geodetic(_)
        | Crs::Projected(_)
        | Crs::Bound(_)
        | Crs::Vertical(_)
        | Crs::Engineering(_) => 1.0,
    }
}

fn convert(operations: &CandidateOperations, [x, y, z]: [f64; 3]) -> Result<[f64; 3], String> {
    // transform_batch.rs takes and prints longitude before latitude in degrees, and easting before northing
    let source = operations.source_crs();
    let target = operations.target_crs();
    let (x, y) = (x * units_per_degree(source), y * units_per_degree(source));
    let native = if northing_first(source) {
        [y, x, z]
    } else {
        [x, y, z]
    };
    let [first, second, third] = operations.convert(native).map_err(|e| e.to_string())?;
    let (x, y) = if northing_first(target) {
        (second, first)
    } else {
        (first, second)
    };
    Ok([
        x / units_per_degree(target),
        y / units_per_degree(target),
        third,
    ])
}

fn operations_between(
    from: &str,
    to: &str,
    epoch: Option<f64>,
    grid_directory: Option<&Path>,
) -> Result<CandidateOperations, String> {
    let request = operation_request(from, to, epoch)?;
    if let Some(directory) = grid_directory {
        register_candidate_grids(directory, &request)?;
    }
    let (source, target) = (&request.source, &request.target);
    let operations = match (request.coordinate_epochs, request.epoch) {
        (Some(epochs), _) => {
            CandidateOperations::between_epochs(source, epochs.source, target, epochs.target)
        }
        (None, Some(epoch)) => CandidateOperations::at_epoch(source, target, epoch),
        (None, None) => CandidateOperations::new(source, target),
    };
    operations.map_err(|e| e.to_string())
}

fn main() -> std::io::Result<()> {
    let grid_directory = std::env::args_os().nth(1).map(PathBuf::from);
    let mut built: HashMap<(String, String, Option<u64>), Result<CandidateOperations, String>> =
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
            [x, y] => ([x, y, 0.0], 2, None),
            [x, y, z] => ([x, y, z], 3, None),
            [x, y, z, epoch] => ([x, y, z], 3, Some(epoch)),
            _ => panic!("want `from to c1 c2 [c3 [epoch]]`, got {line:?}"),
        };
        let operations = built
            .entry((from.to_string(), to.to_string(), epoch.map(f64::to_bits)))
            .or_insert_with(|| operations_between(from, to, epoch, grid_directory.as_deref()));
        let converted = match operations {
            Ok(operations) => convert(operations, point),
            Err(message) => Err(message.clone()),
        };
        match converted {
            Ok(answer) => {
                let printed: Vec<String> = answer[..dimension]
                    .iter()
                    .map(|value| format!("{value:.12}"))
                    .collect();
                writeln!(out, "{}", printed.join(" "))?
            }
            Err(message) => writeln!(out, "error {}", message.replace('\n', " "))?,
        }
    }
    out.flush()
}
