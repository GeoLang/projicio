// adapted from PROJ src/projections/adams.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::cell::Cell;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_2_PI, FRAC_PI_2, FRAC_PI_4, PI};

use super::{ProjNamedProjection, ProjectionParameters, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{
    aacos, aasin, generic_inverse_2d, no_inverse_operation, outside_domain,
};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const TOL: f64 = 1e-9;
// complete elliptic integral of the first kind with m = 0.5, twice over
const PEIRCE_SHIFT: f64 = 1.8540746773013719 * 2.0;

enum PeirceShape {
    Square,
    Diamond,
    NorthernHemisphere,
    SouthernHemisphere,
    Horizontal { scroll_x: f64 },
    Vertical { scroll_y: f64 },
}

enum Mode {
    Guyou,
    PeirceQuincuncial(PeirceShape),
    AdamsHemisphere,
    AdamsWorldInASquare1,
    AdamsWorldInASquare2,
}

pub(super) struct Adams {
    mode: Mode,
}

impl Adams {
    pub(super) const WORLD_IN_A_SQUARE_2: Self = Self {
        mode: Mode::AdamsWorldInASquare2,
    };
}

fn elliptic_integral(phi: f64) -> f64 {
    // adams.cpp ell_int_5, the even Chebyshev series of the elliptic integral of the first kind with k^2 = 0.5
    const C0: f64 = 2.19174570831038;
    const C: [f64; 7] = [
        -8.58691003636495e-07,
        2.02692115653689e-07,
        3.12960480765314e-05,
        5.30394739921063e-05,
        -0.0012804644680613,
        -0.00575574836830288,
        0.0914203033408211,
    ];
    let y = phi * FRAC_2_PI;
    let y = 2.0 * y * y - 1.0;
    let y2 = 2.0 * y;
    let mut d1 = 0.0;
    let mut d2 = 0.0;
    for c in C {
        let temp = d1;
        d1 = y2 * d1 - d2 + c;
        d2 = temp;
    }
    phi * (y * d1 - d2 + 0.5 * C0)
}

fn rotated_45_degrees(xy: Coord) -> Coord {
    Coord::new(FRAC_1_SQRT_2 * (xy.x - xy.y), FRAC_1_SQRT_2 * (xy.x + xy.y))
}

fn scrolled(coordinate: f64, scroll: f64) -> f64 {
    // adams.cpp shifts by the scroll times the width of both hemispheres and wraps what leaves the map
    if scroll == 0.0 {
        return coordinate;
    }
    let scale = 2.0;
    let threshold = PEIRCE_SHIFT / 2.0;
    let shifted = coordinate + scroll * (threshold * 2.0 * scale);
    if shifted >= threshold * scale {
        shifted - PEIRCE_SHIFT * scale
    } else if shifted < -(threshold * scale) {
        shifted + PEIRCE_SHIFT * scale
    } else {
        shifted
    }
}

fn peirce_arrangement(xy: Coord, lp: LambdaPhi, shape: &PeirceShape) -> Coord {
    let Coord { mut x, mut y } = xy;
    let folds_out = matches!(shape, PeirceShape::Square | PeirceShape::Diamond);
    if folds_out && lp.phi < 0.0 {
        let lambda = lp.lambda;
        if lambda < -0.75 * PI {
            y = PEIRCE_SHIFT - y;
        } else if lambda < -0.25 * PI {
            x = -PEIRCE_SHIFT - x;
        } else if lambda < 0.25 * PI {
            y = -PEIRCE_SHIFT - y;
        } else if lambda < 0.75 * PI {
            x = PEIRCE_SHIFT - x;
        } else if lambda >= 0.75 * PI {
            y = PEIRCE_SHIFT - y;
        }
    }
    match shape {
        PeirceShape::Square => rotated_45_degrees(Coord::new(x, y)),
        PeirceShape::Horizontal { scroll_x } => {
            if lp.phi < 0.0 {
                x = PEIRCE_SHIFT - x;
            }
            Coord::new(scrolled(x - PEIRCE_SHIFT / 2.0, *scroll_x), y)
        }
        PeirceShape::Vertical { scroll_y } => {
            if lp.phi < 0.0 {
                y = PEIRCE_SHIFT - y;
            }
            Coord::new(x, scrolled(y - PEIRCE_SHIFT / 2.0, *scroll_y))
        }
        PeirceShape::Diamond
        | PeirceShape::NorthernHemisphere
        | PeirceShape::SouthernHemisphere => Coord::new(x, y),
    }
}

struct Angles {
    a: f64,
    b: f64,
    negative_m: bool,
    negative_n: bool,
}

impl Adams {
    fn angles(&self, lp: LambdaPhi) -> Result<Angles, Error> {
        let LambdaPhi { lambda, phi } = lp;
        match &self.mode {
            Mode::Guyou => {
                let (sin_lambda, sin_phi, cos_phi) = (lambda.sin(), phi.sin(), phi.cos());
                Ok(Angles {
                    a: aacos((cos_phi * sin_lambda - sin_phi) * FRAC_1_SQRT_2)?,
                    b: aacos((cos_phi * sin_lambda + sin_phi) * FRAC_1_SQRT_2)?,
                    negative_m: lambda < 0.0,
                    negative_n: phi < 0.0,
                })
            }
            Mode::PeirceQuincuncial(_) => {
                let (sin_lambda, cos_lambda) = lambda.sin_cos();
                let cos_phi = phi.cos();
                Ok(Angles {
                    a: aacos(cos_phi * (sin_lambda + cos_lambda) * FRAC_1_SQRT_2)?,
                    b: aacos(cos_phi * (sin_lambda - cos_lambda) * FRAC_1_SQRT_2)?,
                    negative_m: sin_lambda < 0.0,
                    negative_n: cos_lambda > 0.0,
                })
            }
            Mode::AdamsHemisphere => {
                let sin_phi = phi.sin();
                let a = phi.cos() * lambda.sin();
                Ok(Angles {
                    a: aacos(a)?,
                    b: FRAC_PI_2 - phi,
                    negative_m: sin_phi + a < 0.0,
                    negative_n: sin_phi - a < 0.0,
                })
            }
            Mode::AdamsWorldInASquare1 => {
                let sp = (0.5 * phi).tan();
                let b = aasin(sp)?.cos() * (0.5 * lambda).sin();
                Ok(Angles {
                    a: aacos((b - sp) * FRAC_1_SQRT_2)?,
                    b: aacos((b + sp) * FRAC_1_SQRT_2)?,
                    negative_m: lambda < 0.0,
                    negative_n: phi < 0.0,
                })
            }
            Mode::AdamsWorldInASquare2 => {
                let spp = (0.5 * phi).tan();
                let a = aasin(spp)?.cos() * (0.5 * lambda).sin();
                Ok(Angles {
                    a: aacos(a)?,
                    b: aacos(spp)?,
                    negative_m: spp + a < 0.0,
                    negative_n: spp - a < 0.0,
                })
            }
        }
    }

    fn domain_check(&self, lp: LambdaPhi) -> Result<(), Error> {
        let outside = match &self.mode {
            Mode::Guyou | Mode::AdamsHemisphere => lp.lambda.abs() - TOL > FRAC_PI_2,
            Mode::PeirceQuincuncial(PeirceShape::NorthernHemisphere) => lp.phi < -TOL,
            Mode::PeirceQuincuncial(PeirceShape::SouthernHemisphere) => lp.phi > -TOL,
            _ => false,
        };
        if outside {
            return Err(outside_domain());
        }
        Ok(())
    }

    fn generic_inverse(&self, xy: Coord, initial: LambdaPhi) -> Result<LambdaPhi, Error> {
        const DELTA_XY_TOLERANCE: f64 = 1e-10;
        let forward_error = Cell::new(None);
        let lp = generic_inverse_2d(xy, initial, DELTA_XY_TOLERANCE, |lp| {
            self.forward(lp).unwrap_or_else(|error| {
                forward_error.set(Some(error));
                Coord::new(f64::NAN, f64::NAN)
            })
        });
        // generic_inverse.cpp iterates on after adams_forward sets an error, and pj_inv then fails the point
        match forward_error.into_inner() {
            Some(error) => Err(error),
            None => lp,
        }
    }

    fn peirce_square_inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // adams.cpp peirce_q_square_inverse's starting quadrant
        let Coord { x, y } = xy;
        let mut phi = 0.0;
        let lambda = if x == 0.0 && y < 0.0 {
            if y.abs() < 2.622057580396 {
                phi = FRAC_PI_4;
            }
            -FRAC_PI_4
        } else if x > 0.0 && y.abs() < 1e-7 {
            FRAC_PI_4
        } else if x < 0.0 && y.abs() < 1e-7 {
            phi = FRAC_PI_2 / 2.622057574224 * x + FRAC_PI_2;
            -3.0 * FRAC_PI_4
        } else if x.abs() < 1e-7 && y > 0.0 {
            3.0 * FRAC_PI_4
        } else if x >= 0.0 && y <= 0.0 {
            if x == 0.0 && y == 0.0 {
                return Ok(LambdaPhi {
                    lambda: 0.0,
                    phi: FRAC_PI_2,
                });
            }
            0.0
        } else if x >= 0.0 && y >= 0.0 {
            FRAC_PI_2
        } else if x <= 0.0 && y >= 0.0 {
            if x.abs() < y.abs() {
                PI * 0.9
            } else {
                -PI * 0.9
            }
        } else {
            -FRAC_PI_2
        };
        self.generic_inverse(xy, LambdaPhi { lambda, phi })
    }

    fn peirce_diamond_inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        // adams.cpp peirce_q_diamond_inverse's starting quadrant
        let Coord { x, y } = xy;
        let mut phi = 0.0;
        let lambda = if x >= 0.0 && y <= 0.0 {
            if x > 0.0 && y == 0.0 {
                FRAC_PI_2
            } else if x == 0.0 && y == 0.0 {
                return Ok(LambdaPhi {
                    lambda: 0.0,
                    phi: FRAC_PI_2,
                });
            } else if x == 0.0 && y < 0.0 {
                phi = FRAC_PI_4;
                0.0
            } else {
                FRAC_PI_4
            }
        } else if x >= 0.0 && y >= 0.0 {
            3.0 * FRAC_PI_4
        } else if x <= 0.0 && y >= 0.0 {
            -3.0 * FRAC_PI_4
        } else {
            -FRAC_PI_4
        };
        let half_side = PEIRCE_SHIFT / 2.0;
        if x.abs() > half_side + 1e-3 || y.abs() > half_side + 1e-3 {
            phi = -FRAC_PI_4;
        }
        self.generic_inverse(xy, LambdaPhi { lambda, phi })
    }
}

impl ClassicProjection for Adams {
    fn has_inverse(&self) -> bool {
        matches!(
            self.mode,
            Mode::AdamsWorldInASquare2
                | Mode::PeirceQuincuncial(PeirceShape::Square | PeirceShape::Diamond)
        )
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        self.domain_check(lp)?;
        let at_pole = (lp.phi.abs() - FRAC_PI_2).abs() < TOL;
        if matches!(self.mode, Mode::Guyou) && at_pole {
            let y = if lp.phi < 0.0 { -1.85407 } else { 1.85407 };
            return Ok(Coord::new(0.0, y));
        }
        let angles = self.angles(lp)?;
        let m = aasin((1.0 + (angles.a + angles.b).cos().min(0.0)).sqrt())?;
        let m = if angles.negative_m { -m } else { m };
        let n = aasin((1.0 - (angles.a - angles.b).cos().max(0.0)).abs().sqrt())?;
        let n = if angles.negative_n { -n } else { n };
        let xy = Coord::new(elliptic_integral(m), elliptic_integral(n));
        Ok(match &self.mode {
            Mode::PeirceQuincuncial(shape) => peirce_arrangement(xy, lp, shape),
            Mode::AdamsHemisphere | Mode::AdamsWorldInASquare2 => rotated_45_degrees(xy),
            Mode::Guyou | Mode::AdamsWorldInASquare1 => xy,
        })
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        match &self.mode {
            Mode::AdamsWorldInASquare2 => {
                // adams.cpp adams_inverse's rough start, from the forward of the pole and of 180 degrees on the equator
                let phi = (xy.y / 2.62181347).clamp(-1.0, 1.0) * FRAC_PI_2;
                let lambda = if phi.abs() >= FRAC_PI_2 {
                    0.0
                } else {
                    (xy.x / 2.62205760 / phi.cos()).clamp(-1.0, 1.0) * PI
                };
                self.generic_inverse(xy, LambdaPhi { lambda, phi })
            }
            Mode::PeirceQuincuncial(PeirceShape::Square) => self.peirce_square_inverse(xy),
            Mode::PeirceQuincuncial(PeirceShape::Diamond) => self.peirce_diamond_inverse(xy),
            // adams.cpp sets inv only for adams_ws2 and the square and diamond shapes of peirce_q
            Mode::PeirceQuincuncial(_) => Err(no_inverse_operation("peirce_q")),
            Mode::Guyou => Err(no_inverse_operation("guyou")),
            Mode::AdamsHemisphere => Err(no_inverse_operation("adams_hemi")),
            Mode::AdamsWorldInASquare1 => Err(no_inverse_operation("adams_ws1")),
        }
    }
}

fn scroll(parameters: &ProjectionParameters, key: &str) -> Result<f64, SetupError> {
    // pj_param gives 0 for an absent key, which adams.cpp leaves unscrolled
    let scroll = parameters.number(key)?;
    if scroll.abs() > 1.0 {
        return Err(SetupError::Refused(format!(
            "Invalid value for {key}: |{key}| should between -1 and 1"
        )));
    }
    Ok(scroll)
}

pub(super) fn guyou(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Adams { mode: Mode::Guyou }))
}

pub(super) fn peirce_q(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    // adams.cpp pj_adams_setup reads +shape, diamond when absent
    let shape = match setup.parameters.value("shape").unwrap_or("diamond") {
        "square" => PeirceShape::Square,
        "diamond" => PeirceShape::Diamond,
        "nhemisphere" => PeirceShape::NorthernHemisphere,
        "shemisphere" => PeirceShape::SouthernHemisphere,
        "horizontal" => PeirceShape::Horizontal {
            scroll_x: scroll(&setup.parameters, "scrollx")?,
        },
        "vertical" => PeirceShape::Vertical {
            scroll_y: scroll(&setup.parameters, "scrolly")?,
        },
        _ => {
            return Err(SetupError::Refused(
                "peirce_q: invalid value for 'shape' parameter".to_string(),
            ));
        }
    };
    Ok(setup.projection(Adams {
        mode: Mode::PeirceQuincuncial(shape),
    }))
}

pub(super) fn adams_hemi(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Adams {
        mode: Mode::AdamsHemisphere,
    }))
}

pub(super) fn adams_ws1(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Adams {
        mode: Mode::AdamsWorldInASquare1,
    }))
}

pub(super) fn adams_ws2(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    Ok(setup.projection(Adams::WORLD_IN_A_SQUARE_2))
}
