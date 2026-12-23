pub(super) struct WeightedEquation {
    pub coefficients: Vec<(usize, f64)>,
    pub right_side: f64,
    pub weight: f64,
}

pub(super) enum Unsolvable {
    FreeDirection(Vec<f64>),
    DependentConstraint(usize),
}

fn dot(first: &[f64], second: &[f64]) -> f64 {
    const LANES: usize = 8;
    let mut sums = [0.0; LANES];
    let (first_chunks, second_chunks) = (first.chunks_exact(LANES), second.chunks_exact(LANES));
    let remainder: f64 = first_chunks
        .remainder()
        .iter()
        .zip(second_chunks.remainder())
        .map(|(first, second)| first * second)
        .sum();
    for (first, second) in first_chunks.zip(second_chunks) {
        for lane in 0..LANES {
            sums[lane] += first[lane] * second[lane];
        }
    }
    sums.iter().sum::<f64>() + remainder
}

fn subtract_scaled(from: &mut [f64], vector: &[f64], factor: f64) {
    for (from, value) in from.iter_mut().zip(vector) {
        *from -= factor * value;
    }
}

struct LowerTriangle {
    size: usize,
    values: Vec<f64>,
}

impl LowerTriangle {
    fn zero(size: usize) -> Self {
        Self {
            size,
            values: vec![0.0; size * (size + 1) / 2],
        }
    }

    fn row(&self, row: usize) -> &[f64] {
        let start = row * (row + 1) / 2;
        &self.values[start..=start + row]
    }

    fn entry_mut(&mut self, row: usize, column: usize) -> &mut f64 {
        &mut self.values[row * (row + 1) / 2 + column]
    }

    fn forward_substituted(&self, right_side: &[f64], first_nonzero: usize) -> Vec<f64> {
        let mut solution = right_side.to_vec();
        for row in first_nonzero..self.size {
            let entries = self.row(row);
            let known = dot(&entries[first_nonzero..row], &solution[first_nonzero..row]);
            solution[row] = (solution[row] - known) / entries[row];
        }
        solution
    }

    fn back_substituted(&self, right_side: &[f64]) -> Vec<f64> {
        let mut solution = right_side.to_vec();
        for row in (0..solution.len()).rev() {
            let entries = self.row(row);
            let value = solution[row] / entries[row];
            solution[row] = value;
            subtract_scaled(&mut solution[..row], &entries[..row], value);
        }
        solution
    }
}

pub(super) struct SolvedEquations {
    pub corrections: Vec<f64>,
    factor: LowerTriangle,
    scales: Vec<f64>,
    constraint_basis: Vec<Vec<f64>>,
}

// rounding leaves pivots of singular matrices at a few times the machine epsilon per unknown
const SMALLEST_PIVOT_PER_UNKNOWN: f64 = 16.0 * f64::EPSILON;
const SMALLEST_INDEPENDENT_PART: f64 = 1e-7;

fn cholesky_factor(mut matrix: LowerTriangle) -> Result<LowerTriangle, Vec<f64>> {
    let smallest_pivot = SMALLEST_PIVOT_PER_UNKNOWN * matrix.size as f64;
    for row in 0..matrix.size {
        let start = row * (row + 1) / 2;
        let (above, rest) = matrix.values.split_at_mut(start);
        let entries = &mut rest[..=row];
        for column in 0..row {
            let column_start = column * (column + 1) / 2;
            let known = &above[column_start..=column_start + column];
            let sum = dot(&entries[..column], &known[..column]);
            entries[column] = (entries[column] - sum) / known[column];
        }
        let pivot = entries[row] - dot(&entries[..row], &entries[..row]);
        if pivot.is_nan() || pivot <= smallest_pivot {
            let to_eliminate: Vec<f64> = entries[..row].iter().map(|entry| -entry).collect();
            let mut free_direction = matrix.back_substituted(&to_eliminate);
            free_direction.push(1.0);
            return Err(free_direction);
        }
        entries[row] = pivot.sqrt();
    }
    Ok(matrix)
}

pub(super) fn solved(
    unknown_count: usize,
    equations: &[WeightedEquation],
    constraints: &[WeightedEquation],
) -> Result<SolvedEquations, Unsolvable> {
    let mut diagonal = vec![0.0; unknown_count];
    for equation in equations.iter().chain(constraints) {
        for (unknown, coefficient) in &equation.coefficients {
            diagonal[*unknown] += equation.weight * coefficient * coefficient;
        }
    }
    let scales: Vec<f64> = diagonal
        .iter()
        .map(|value: &f64| 1.0 / value.sqrt())
        .collect();
    let mut normal = LowerTriangle::zero(unknown_count);
    let mut right_side = vec![0.0; unknown_count];
    // adding the weighted constraints makes the matrix regular, and the exact constraints below cancel their effect on the solution
    for equation in equations.iter().chain(constraints) {
        for (row, row_coefficient) in &equation.coefficients {
            let weighted = equation.weight * row_coefficient * scales[*row];
            right_side[*row] += weighted * equation.right_side;
            for (column, coefficient) in &equation.coefficients {
                if column <= row {
                    *normal.entry_mut(*row, *column) += weighted * coefficient * scales[*column];
                }
            }
        }
    }
    let factor = cholesky_factor(normal).map_err(|scaled_direction| {
        Unsolvable::FreeDirection(
            scaled_direction
                .iter()
                .zip(&scales)
                .map(|(value, scale)| value * scale)
                .collect(),
        )
    })?;

    let mut constraint_basis: Vec<Vec<f64>> = Vec::with_capacity(constraints.len());
    let mut basis_values: Vec<f64> = Vec::with_capacity(constraints.len());
    for (index, constraint) in constraints.iter().enumerate() {
        let mut dense = vec![0.0; unknown_count];
        for (unknown, coefficient) in &constraint.coefficients {
            dense[*unknown] = coefficient * scales[*unknown];
        }
        let mut column = factor.forward_substituted(&dense, 0);
        let mut value = constraint.right_side;
        let whole_length = dot(&column, &column).sqrt();
        // one pass of Gram-Schmidt leaves rounding errors that the second removes
        for _ in 0..2 {
            for (basis, basis_value) in constraint_basis.iter().zip(&basis_values) {
                let along = dot(basis, &column);
                subtract_scaled(&mut column, basis, along);
                value -= along * basis_value;
            }
        }
        let length = dot(&column, &column).sqrt();
        if length.is_nan() || length <= SMALLEST_INDEPENDENT_PART * whole_length {
            return Err(Unsolvable::DependentConstraint(index));
        }
        column.iter_mut().for_each(|entry| *entry /= length);
        constraint_basis.push(column);
        basis_values.push(value / length);
    }

    let mut rotated = factor.forward_substituted(&right_side, 0);
    for (basis, basis_value) in constraint_basis.iter().zip(&basis_values) {
        let along = dot(basis, &rotated);
        subtract_scaled(&mut rotated, basis, along - basis_value);
    }
    let corrections = factor
        .back_substituted(&rotated)
        .iter()
        .zip(&scales)
        .map(|(value, scale)| value * scale)
        .collect();
    Ok(SolvedEquations {
        corrections,
        factor,
        scales,
        constraint_basis,
    })
}

pub(super) struct CofactorRoot {
    columns: Vec<Vec<f64>>,
}

impl SolvedEquations {
    pub fn cofactor_root(&self) -> CofactorRoot {
        let size = self.factor.size;
        let columns = (0..size)
            .map(|unknown| {
                let mut unit = vec![0.0; size];
                unit[unknown] = self.scales[unknown];
                let mut column = self.factor.forward_substituted(&unit, unknown);
                for basis in &self.constraint_basis {
                    let along = dot(basis, &column);
                    subtract_scaled(&mut column, basis, along);
                }
                column
            })
            .collect();
        CofactorRoot { columns }
    }
}

impl CofactorRoot {
    pub fn cofactor(&self, first: usize, second: usize) -> f64 {
        dot(&self.columns[first], &self.columns[second])
    }

    pub fn cofactor_of(&self, coefficients: &[(usize, f64)]) -> f64 {
        let mut combined = vec![0.0; self.columns.len()];
        for (unknown, coefficient) in coefficients {
            subtract_scaled(&mut combined, &self.columns[*unknown], -coefficient);
        }
        dot(&combined, &combined)
    }
}
