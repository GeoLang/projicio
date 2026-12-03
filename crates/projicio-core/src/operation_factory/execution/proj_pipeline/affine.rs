// adapted from PROJ src/transformations/affine.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{NotExecutable, number};
use crate::iso19111::proj_pipeline::PipelineStep;
use crate::{Error, ProjErrorCode};

#[derive(Debug, Clone, Copy)]
struct Coefficients {
    matrix: [[f64; 3]; 3],
    time_scale: f64,
}

pub(super) struct Affine {
    offsets: [f64; 4],
    forward: Coefficients,
    // affine.cpp computeReverseParameters leaves no inverse for a singular matrix or a zero tscale
    reverse: Option<Coefficients>,
}

pub(in crate::operation_factory::execution) fn inverse_matrix(
    matrix: &[[f64; 3]; 3],
) -> Option<[[f64; 3]; 3]> {
    // affine.cpp computeReverseParameters, whose A to I are these cofactors
    let [[a, b, c], [d, e, f], [g, h, i]] = *matrix;
    let cofactors = [
        [e * i - f * h, -(d * i - f * g), d * h - e * g],
        [-(b * i - c * h), a * i - c * g, -(a * h - b * g)],
        [b * f - c * e, -(a * f - c * d), a * e - b * d],
    ];
    let determinant = a * cofactors[0][0] + b * cofactors[0][1] + c * cofactors[0][2];
    if determinant == 0.0 {
        return None;
    }
    Some(std::array::from_fn(|row| {
        std::array::from_fn(|column| cofactors[column][row] / determinant)
    }))
}

fn reverse_coefficients(forward: &Coefficients) -> Option<Coefficients> {
    if forward.time_scale == 0.0 {
        return None;
    }
    Some(Coefficients {
        matrix: inverse_matrix(&forward.matrix)?,
        time_scale: 1.0 / forward.time_scale,
    })
}

impl Affine {
    pub(super) fn forward(&self, [x, y, z, t]: [f64; 4]) -> [f64; 4] {
        // affine.cpp forward_4d
        let [first, second, third] = self.forward.matrix;
        let [x_offset, y_offset, z_offset, t_offset] = self.offsets;
        [
            x_offset + first[0] * x + first[1] * y + first[2] * z,
            y_offset + second[0] * x + second[1] * y + second[2] * z,
            z_offset + third[0] * x + third[1] * y + third[2] * z,
            t_offset + self.forward.time_scale * t,
        ]
    }

    pub(super) fn inverse(&self, [x, y, z, t]: [f64; 4]) -> Result<[f64; 4], Error> {
        // affine.cpp reverse_4d
        // inv.cpp sets this error code for an affine step computeReverseParameters gives no inverse
        let reverse = self.reverse.ok_or_else(|| Error::Proj {
            code: ProjErrorCode::OtherNoInverseOp,
            reason: "affine: the matrix is not invertible, so the step has no inverse".to_string(),
        })?;
        let [first, second, third] = reverse.matrix;
        let [x_offset, y_offset, z_offset, t_offset] = self.offsets;
        let (x, y, z) = (x - x_offset, y - y_offset, z - z_offset);
        Ok([
            first[0] * x + first[1] * y + first[2] * z,
            second[0] * x + second[1] * y + second[2] * z,
            third[0] * x + third[1] * y + third[2] * z,
            reverse.time_scale * (t - t_offset),
        ])
    }
}

pub(super) fn affine(step: &PipelineStep) -> Result<Affine, NotExecutable> {
    // affine.cpp reads the identity matrix for any coefficient the step leaves out
    let value = |key: &str, default: f64| -> Result<f64, NotExecutable> {
        Ok(number(step, key)?.unwrap_or(default))
    };
    let forward = Coefficients {
        matrix: [
            [value("s11", 1.0)?, value("s12", 0.0)?, value("s13", 0.0)?],
            [value("s21", 0.0)?, value("s22", 1.0)?, value("s23", 0.0)?],
            [value("s31", 0.0)?, value("s32", 0.0)?, value("s33", 1.0)?],
        ],
        time_scale: value("tscale", 1.0)?,
    };
    Ok(Affine {
        offsets: [
            value("xoff", 0.0)?,
            value("yoff", 0.0)?,
            value("zoff", 0.0)?,
            value("toff", 0.0)?,
        ],
        reverse: reverse_coefficients(&forward),
        forward,
    })
}
