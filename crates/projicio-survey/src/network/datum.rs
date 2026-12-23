use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::observation::{NetworkState, Parameter, Term};
use crate::Point;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatumPart {
    Position,
    Orientation,
    Scale,
    Height,
}

impl fmt::Display for DatumPart {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(match self {
            Self::Position => "position",
            Self::Orientation => "orientation",
            Self::Scale => "scale",
            Self::Height => "height",
        })
    }
}

#[derive(Debug, Clone, Copy)]
enum Movement {
    East,
    North,
    Clockwise,
    Outward,
    Up,
}

impl Movement {
    fn datum_part(self) -> DatumPart {
        match self {
            Self::East | Self::North => DatumPart::Position,
            Self::Clockwise => DatumPart::Orientation,
            Self::Outward => DatumPart::Scale,
            Self::Up => DatumPart::Height,
        }
    }
}

struct Extent {
    centre: Point,
    radius: f64,
}

impl Extent {
    fn of(stations: &BTreeSet<usize>, state: &NetworkState) -> Self {
        let points: Vec<Point> = stations
            .iter()
            .filter_map(|station| state.points[*station])
            .collect();
        let count = points.len() as f64;
        let centre = Point {
            easting: points.iter().map(|point| point.easting).sum::<f64>() / count,
            northing: points.iter().map(|point| point.northing).sum::<f64>() / count,
        };
        let radius = points
            .iter()
            .map(|point| (point.easting - centre.easting).hypot(point.northing - centre.northing))
            .fold(0.0, f64::max);
        Self { centre, radius }
    }

    fn change(&self, movement: Movement, parameter: Parameter, state: &NetworkState) -> f64 {
        let offset = |station: usize| {
            let point = state.points[station].expect("a measured station has a point");
            (
                (point.easting - self.centre.easting) / self.radius,
                (point.northing - self.centre.northing) / self.radius,
            )
        };
        match (movement, parameter) {
            (Movement::East, Parameter::Easting(_))
            | (Movement::North, Parameter::Northing(_))
            | (Movement::Clockwise, Parameter::Orientation(_))
            | (Movement::Up, Parameter::Height(_)) => 1.0,
            (Movement::Clockwise, Parameter::Easting(station)) => offset(station).1,
            (Movement::Clockwise, Parameter::Northing(station)) => -offset(station).0,
            (Movement::Outward, Parameter::Easting(station)) => offset(station).0,
            (Movement::Outward, Parameter::Northing(station)) => offset(station).1,
            _ => 0.0,
        }
    }

    fn scaled_derivative(&self, term: &Term) -> f64 {
        match term.parameter {
            Parameter::Easting(_) | Parameter::Northing(_) if self.radius > 0.0 => {
                term.derivative * self.radius
            }
            _ => term.derivative,
        }
    }
}

pub(super) struct DatumDefect {
    pub missing: Vec<DatumPart>,
    pub stations: Vec<usize>,
    pub free_movements: Vec<Vec<(Parameter, f64)>>,
    pub is_whole_network: bool,
}

fn connected_groups<'a>(
    rows: &'a [Vec<Term>],
    unknowns: &BTreeMap<Parameter, usize>,
) -> Vec<Vec<&'a [Term]>> {
    fn root_of(parents: &mut [usize], unknown: usize) -> usize {
        let mut root = unknown;
        while parents[root] != root {
            parents[root] = parents[parents[root]];
            root = parents[root];
        }
        root
    }
    let mut parents: Vec<usize> = (0..unknowns.len()).collect();
    let mut first_unknowns = Vec::with_capacity(rows.len());
    for row in rows {
        let mut in_row = row
            .iter()
            .filter_map(|term| unknowns.get(&term.parameter).copied());
        let first = in_row.next();
        if let Some(first) = first {
            for other in in_row {
                let (first_root, other_root) =
                    (root_of(&mut parents, first), root_of(&mut parents, other));
                parents[other_root] = first_root;
            }
        }
        first_unknowns.push(first);
    }
    let mut groups: BTreeMap<usize, Vec<&[Term]>> = BTreeMap::new();
    for (row, first) in rows.iter().zip(first_unknowns) {
        if let Some(first) = first {
            let root = root_of(&mut parents, first);
            groups.entry(root).or_default().push(row.as_slice());
        }
    }
    groups.into_values().collect()
}

fn has_heights(rows: &[&[Term]]) -> bool {
    rows.iter()
        .flat_map(|row| row.iter())
        .any(|term| matches!(term.parameter, Parameter::Height(_)))
}

// distances of a ten thousandth of the network change this much, and rounding changes about 1e-12
const SMALLEST_CHANGE: f64 = 1e-8;

fn defect_of_group(
    rows: &[&[Term]],
    unknowns: &BTreeMap<Parameter, usize>,
    state: &NetworkState,
    is_whole_network: bool,
) -> Option<DatumDefect> {
    let parameters: BTreeSet<Parameter> = rows
        .iter()
        .flat_map(|row| row.iter().map(|term| term.parameter))
        .collect();
    let stations: BTreeSet<usize> = parameters
        .iter()
        .filter_map(|parameter| match parameter {
            Parameter::Easting(station)
            | Parameter::Northing(station)
            | Parameter::Height(station) => Some(*station),
            Parameter::Orientation(_) => None,
        })
        .collect();
    let extent = Extent::of(&stations, state);
    let movements: &[Movement] = if has_heights(rows) {
        &[Movement::Up]
    } else if extent.radius > 0.0 {
        &[
            Movement::East,
            Movement::North,
            Movement::Clockwise,
            Movement::Outward,
        ]
    } else {
        &[Movement::East, Movement::North]
    };

    let changes_from = |movement: Movement| -> Vec<f64> {
        let from_rows = rows.iter().map(|row| {
            let largest = row
                .iter()
                .map(|term| extent.scaled_derivative(term).abs())
                .fold(0.0, f64::max);
            row.iter()
                .map(|term| {
                    extent.scaled_derivative(term) * extent.change(movement, term.parameter, state)
                })
                .sum::<f64>()
                / largest
        });
        let from_fixed_coordinates = parameters
            .iter()
            .filter(|parameter| !unknowns.contains_key(parameter))
            .map(|parameter| extent.change(movement, *parameter, state));
        from_rows.chain(from_fixed_coordinates).collect()
    };
    let length = |vector: &[f64]| vector.iter().map(|value| value * value).sum::<f64>().sqrt();

    struct Combination {
        changes: Vec<f64>,
        shares: Vec<f64>,
    }
    let mut detected: Vec<Combination> = Vec::new();
    let mut missing: Vec<DatumPart> = Vec::new();
    let mut free_movements = Vec::new();
    for (index, movement) in movements.iter().enumerate() {
        let mut combination = Combination {
            changes: changes_from(*movement),
            shares: vec![0.0; movements.len()],
        };
        combination.shares[index] = 1.0;
        for known in &detected {
            let along: f64 = known
                .changes
                .iter()
                .zip(&combination.changes)
                .map(|(known, change)| known * change)
                .sum();
            for (change, known) in combination.changes.iter_mut().zip(&known.changes) {
                *change -= along * known;
            }
            for (share, known) in combination.shares.iter_mut().zip(&known.shares) {
                *share -= along * known;
            }
        }
        let size = length(&combination.changes);
        if size > SMALLEST_CHANGE {
            combination
                .changes
                .iter_mut()
                .for_each(|value| *value /= size);
            combination
                .shares
                .iter_mut()
                .for_each(|value| *value /= size);
            detected.push(combination);
            continue;
        }
        if !missing.contains(&movement.datum_part()) {
            missing.push(movement.datum_part());
        }
        free_movements.push(
            parameters
                .iter()
                .filter(|parameter| {
                    unknowns.contains_key(parameter)
                        && !matches!(parameter, Parameter::Orientation(_))
                })
                .map(|parameter| {
                    let change = movements
                        .iter()
                        .zip(&combination.shares)
                        .map(|(movement, share)| {
                            share * extent.change(*movement, *parameter, state)
                        })
                        .sum();
                    (*parameter, change)
                })
                .collect(),
        );
    }
    let is_adjusted = |station: &usize| {
        [Parameter::Easting, Parameter::Northing, Parameter::Height]
            .iter()
            .any(|coordinate| unknowns.contains_key(&coordinate(*station)))
    };
    (!missing.is_empty()).then(|| DatumDefect {
        missing,
        stations: stations.into_iter().filter(is_adjusted).collect(),
        free_movements,
        is_whole_network,
    })
}

pub(super) fn datum_defects(
    rows: &[Vec<Term>],
    unknowns: &BTreeMap<Parameter, usize>,
    state: &NetworkState,
) -> Vec<DatumDefect> {
    let groups = connected_groups(rows, unknowns);
    let height_groups = groups.iter().filter(|group| has_heights(group)).count();
    let position_groups = groups.len() - height_groups;
    groups
        .iter()
        .filter_map(|group| {
            let groups_of_its_kind = if has_heights(group) {
                height_groups
            } else {
                position_groups
            };
            defect_of_group(group, unknowns, state, groups_of_its_kind == 1)
        })
        .collect()
}
