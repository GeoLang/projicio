// adapted from PROJ src/transformations/horner.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{NotExecutable, PipelineStep, number, refused, refused_with, setup_failure};
use crate::projection::by_proj_name::ProjectionParameters;
use crate::{Error, ProjErrorCode};

enum Polynomial {
    // horner.cpp orders +fwd_u by the power of v and then of u, and +fwd_v by the power of u and then of v
    Real {
        u_rows: Vec<Vec<f64>>,
        v_rows: Vec<Vec<f64>>,
    },
    // horner.cpp takes v as the real part and u as the imaginary part, the real part first in +fwd_c
    Complex(Vec<[f64; 2]>),
}

fn polynomial_value(coefficients: &[f64], x: f64) -> f64 {
    coefficients
        .iter()
        .rev()
        .fold(0.0, |sum, coefficient| x * sum + coefficient)
}

fn real_value(rows: &[Vec<f64>], x: f64, y: f64) -> f64 {
    rows.iter()
        .rev()
        .fold(0.0, |sum, row| y * sum + polynomial_value(row, x))
}

fn complex_value(coefficients: &[[f64; 2]], [u, v]: [f64; 2]) -> [f64; 2] {
    coefficients
        .iter()
        .rev()
        .fold([0.0; 2], |[sum_u, sum_v], [real, imaginary]| {
            [
                v * sum_u + u * sum_v + imaginary,
                v * sum_v - u * sum_u + real,
            ]
        })
}

impl Polynomial {
    fn value_at(&self, [u, v]: [f64; 2]) -> [f64; 2] {
        match self {
            Self::Real { u_rows, v_rows } => [real_value(u_rows, u, v), real_value(v_rows, v, u)],
            Self::Complex(coefficients) => complex_value(coefficients, [u, v]),
        }
    }

    fn next_inverse_estimate(&self, target: [f64; 2], [u, v]: [f64; 2]) -> [f64; 2] {
        // horner.cpp divides the target by the polynomial without its constant term, with one power of the unknown taken out
        match self {
            Self::Real { u_rows, v_rows } => {
                let u_by_u = polynomial_value(&u_rows[0][1..], u);
                let u_by_v = real_value(&u_rows[1..], u, v);
                let v_by_u = real_value(&v_rows[1..], v, u);
                let v_by_v = polynomial_value(&v_rows[0][1..], v);
                let inverse_determinant = 1.0 / (u_by_u * v_by_v - u_by_v * v_by_u);
                let target_u = target[0] - u_rows[0][0];
                let target_v = target[1] - v_rows[0][0];
                [
                    inverse_determinant * (v_by_v * target_u - u_by_v * target_v),
                    inverse_determinant * (u_by_u * target_v - v_by_u * target_u),
                ]
            }
            Self::Complex(coefficients) => {
                let [divisor_u, divisor_v] = complex_value(&coefficients[1..], [u, v]);
                let [constant_v, constant_u] = coefficients[0];
                let target_u = target[0] - constant_u;
                let target_v = target[1] - constant_v;
                let squared_modulus = divisor_u * divisor_u + divisor_v * divisor_v;
                [
                    (target_u * divisor_v - target_v * divisor_u) / squared_modulus,
                    (target_v * divisor_v + target_u * divisor_u) / squared_modulus,
                ]
            }
        }
    }
}

struct PolynomialAtOrigin {
    origin: [f64; 2],
    polynomial: Polynomial,
}

// horner.cpp stops an inverse that has not converged after this many iterations
const MAXIMUM_INVERSE_ITERATIONS: usize = 32;

pub(super) struct Horner {
    forward: PolynomialAtOrigin,
    inverse: Option<PolynomialAtOrigin>,
    signs: [f64; 2],
    range: f64,
    inverse_tolerance: f64,
}

impl Horner {
    fn refuse_outside_range(&self, offset: [f64; 2]) -> Result<(), Error> {
        if offset.iter().any(|distance| distance.abs() > self.range) {
            return Err(Error::Proj {
                code: ProjErrorCode::CoordTransfmOutsideProjectionDomain,
                reason: format!(
                    "horner: the point is more than +range={} from the origin",
                    self.range
                ),
            });
        }
        Ok(())
    }

    fn evaluated(
        &self,
        PolynomialAtOrigin { origin, polynomial }: &PolynomialAtOrigin,
        point: [f64; 2],
    ) -> Result<[f64; 2], Error> {
        let offset = std::array::from_fn(|axis| self.signs[axis] * (point[axis] - origin[axis]));
        self.refuse_outside_range(offset)?;
        Ok(polynomial.value_at(offset))
    }

    pub(super) fn forward(&self, point: [f64; 2]) -> Result<[f64; 2], Error> {
        self.evaluated(&self.forward, point)
    }

    pub(super) fn inverse(&self, point: [f64; 2]) -> Result<[f64; 2], Error> {
        if let Some(inverse) = &self.inverse {
            return self.evaluated(inverse, point);
        }
        let PolynomialAtOrigin { origin, polynomial } = &self.forward;
        let mut offset = [0.0; 2];
        for _ in 0..MAXIMUM_INVERSE_ITERATIONS {
            let next = polynomial.next_inverse_estimate(point, offset);
            let converged =
                (0..2).all(|axis| (next[axis] - offset[axis]).abs() < self.inverse_tolerance);
            offset = next;
            if converged {
                // horner.cpp compares +range with the point itself here, which refuses every UTM northing at the default range
                self.refuse_outside_range(offset)?;
                return Ok(std::array::from_fn(|axis| {
                    self.signs[axis] * offset[axis] + origin[axis]
                }));
            }
        }
        Err(Error::ProjectionError(
            "horner: the iterative inverse does not converge".to_string(),
        ))
    }
}

fn coefficients(step: &PipelineStep, key: &str, count: usize) -> Result<Vec<f64>, NotExecutable> {
    // horner.cpp ignores the values after the count the degree gives
    let values: Vec<f64> = step
        .value(key)
        .ok_or_else(|| {
            refused_with(
                step,
                ProjErrorCode::InvalidOpMissingArg,
                &format!("missing {key}"),
            )
        })?
        .split(',')
        .take(count)
        .map_while(|text| text.trim().parse().ok())
        .collect();
    if values.len() != count {
        return Err(refused_with(
            step,
            ProjErrorCode::InvalidOpMissingArg,
            &format!("Malformed polynomium set {key}. need {count} coefs"),
        ));
    }
    Ok(values)
}

fn origin(step: &PipelineStep, key: &str) -> Result<[f64; 2], NotExecutable> {
    let values = coefficients(step, key, 2)?;
    Ok([values[0], values[1]])
}

fn real_rows(
    step: &PipelineStep,
    key: &str,
    degree: usize,
) -> Result<Vec<Vec<f64>>, NotExecutable> {
    let mut values = coefficients(step, key, (degree + 1) * (degree + 2) / 2)?.into_iter();
    Ok((0..=degree)
        .map(|row| values.by_ref().take(degree + 1 - row).collect())
        .collect())
}

fn real_polynomial(
    step: &PipelineStep,
    [u_key, v_key]: [&str; 2],
    degree: usize,
) -> Result<Polynomial, NotExecutable> {
    Ok(Polynomial::Real {
        u_rows: real_rows(step, u_key, degree)?,
        v_rows: real_rows(step, v_key, degree)?,
    })
}

fn complex_polynomial(
    step: &PipelineStep,
    key: &str,
    degree: usize,
) -> Result<Polynomial, NotExecutable> {
    let values = coefficients(step, key, 2 * degree + 2)?;
    Ok(Polynomial::Complex(
        values
            .chunks_exact(2)
            .map(|pair| [pair[0], pair[1]])
            .collect(),
    ))
}

const MAXIMUM_DEGREE: usize = 10_000;
const DEFAULT_RANGE: f64 = 500_000.0;
const DEFAULT_INVERSE_TOLERANCE: f64 = 0.001;

pub(super) fn horner(step: &PipelineStep) -> Result<Horner, NotExecutable> {
    if !step.has("deg") {
        return Err(refused_with(
            step,
            ProjErrorCode::InvalidOpMissingArg,
            "Must specify polynomial degree, (+deg=n)",
        ));
    }
    let degree = ProjectionParameters::new(&step.parameters)
        .integer("deg")
        .map_err(|error| setup_failure(step, error))?;
    let degree = usize::try_from(degree)
        .ok()
        .filter(|degree| *degree <= MAXIMUM_DEGREE)
        .ok_or_else(|| refused(step, &format!("Degree is unreasonable: {degree}")))?;
    let has_any = |keys: &[&str]| keys.iter().any(|key| step.has(key));
    let is_complex = has_any(&["fwd_c", "inv_c"]);
    let (forward, inverse) = if is_complex {
        (
            complex_polynomial(step, "fwd_c", degree)?,
            has_any(&["inv_c", "inv_origin"])
                .then(|| complex_polynomial(step, "inv_c", degree))
                .transpose()?,
        )
    } else {
        (
            real_polynomial(step, ["fwd_u", "fwd_v"], degree)?,
            has_any(&["inv_u", "inv_v", "inv_origin"])
                .then(|| real_polynomial(step, ["inv_u", "inv_v"], degree))
                .transpose()?,
        )
    };
    let inverse = inverse
        .map(|polynomial| {
            Ok::<_, NotExecutable>(PolynomialAtOrigin {
                origin: origin(step, "inv_origin")?,
                polynomial,
            })
        })
        .transpose()?;
    // horner.cpp reads +uneg and +vneg for complex polynomials only
    let sign = |key: &str| {
        if is_complex && step.has(key) {
            -1.0
        } else {
            1.0
        }
    };
    Ok(Horner {
        forward: PolynomialAtOrigin {
            origin: origin(step, "fwd_origin")?,
            polynomial: forward,
        },
        inverse,
        signs: [sign("uneg"), sign("vneg")],
        range: number(step, "range")?.unwrap_or(DEFAULT_RANGE),
        inverse_tolerance: number(step, "inv_tolerance")?.unwrap_or(DEFAULT_INVERSE_TOLERANCE),
    })
}
