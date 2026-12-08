// adapted from PROJ src/projections/mod_ster.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::math::{
    Complex, ValueAndDerivative, aasin, outside_domain, zpoly1, zpolyd1,
};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPSLN: f64 = 1e-12;
const ITERATIONS: usize = 20;

const fn complex(r: f64, i: f64) -> Complex {
    Complex { r, i }
}

const MILLER_OBLATED: [Complex; 3] = [
    complex(0.9245, 0.0),
    complex(0.0, 0.0),
    complex(0.01943, 0.0),
];

const LEE_OBLATED: [Complex; 3] = [
    complex(0.721316, 0.0),
    complex(0.0, 0.0),
    complex(-0.0088162, -0.00617325),
];

const UNITED_STATES_48: [Complex; 5] = [
    complex(0.98879, 0.0),
    complex(0.0, 0.0),
    complex(-0.050909, 0.0),
    complex(0.0, 0.0),
    complex(0.075528, 0.0),
];

const ALASKA_ELLIPSOID: [Complex; 6] = [
    complex(0.9945303, 0.0),
    complex(0.0052083, -0.0027404),
    complex(0.0072721, 0.0048181),
    complex(-0.0151089, -0.1932526),
    complex(0.0642675, -0.1381226),
    complex(0.3582802, -0.2884586),
];

const ALASKA_SPHERE: [Complex; 6] = [
    complex(0.9972523, 0.0),
    complex(0.0052513, -0.0041175),
    complex(0.0074606, 0.0048125),
    complex(-0.0153783, -0.1968253),
    complex(0.0636871, -0.1408027),
    complex(0.3660976, -0.2937382),
];

const UNITED_STATES_50_ELLIPSOID: [Complex; 10] = [
    complex(0.9827497, 0.0),
    complex(0.0210669, 0.0053804),
    complex(-0.1031415, -0.0571664),
    complex(-0.0323337, -0.0322847),
    complex(0.0502303, 0.1211983),
    complex(0.0251805, 0.0895678),
    complex(-0.0012315, -0.1416121),
    complex(0.0072202, -0.1317091),
    complex(-0.0194029, 0.0759677),
    complex(-0.0210072, 0.0834037),
];

const UNITED_STATES_50_SPHERE: [Complex; 10] = [
    complex(0.984299, 0.0),
    complex(0.0211642, 0.0037608),
    complex(-0.1036018, -0.0575102),
    complex(-0.0329095, -0.0320119),
    complex(0.0499471, 0.1223335),
    complex(0.026046, 0.0899805),
    complex(0.0007388, -0.1435792),
    complex(0.0075848, -0.1334108),
    complex(-0.0216473, 0.0776645),
    complex(-0.0225161, 0.0853673),
];

// mod_ster.cpp fixes alsk and gs50 to Clarke 1866 with this squared eccentricity, or to this sphere
const CLARKE_1866_SEMI_MAJOR_AXIS: f64 = 6378206.4;
const CLARKE_1866_SQUARED_ECCENTRICITY: f64 = 0.00676866;
const NORMAL_SPHERE_RADIUS: f64 = 6370997.0;

fn conformal_latitude(phi: f64, e: f64) -> f64 {
    let e_sin_phi = e * phi.sin();
    2.0 * (((FRAC_PI_2 + phi) * 0.5).tan() * ((1.0 - e_sin_phi) / (1.0 + e_sin_phi)).powf(e * 0.5))
        .atan()
        - FRAC_PI_2
}

struct ModifiedStereographic {
    coefficients: &'static [Complex],
    e: f64,
    phi0: f64,
    sin_chi0: f64,
    cos_chi0: f64,
}

impl ClassicProjection for ModifiedStereographic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let (sin_lambda, cos_lambda) = lp.lambda.sin_cos();
        let chi = conformal_latitude(lp.phi, self.e);
        let (sin_chi, cos_chi) = chi.sin_cos();
        let denominator = 1.0 + self.sin_chi0 * sin_chi + self.cos_chi0 * cos_chi * cos_lambda;
        if denominator == 0.0 {
            return Err(outside_domain());
        }
        let s = 2.0 / denominator;
        let p = zpoly1(
            Complex {
                r: s * cos_chi * sin_lambda,
                i: s * (self.cos_chi0 * sin_chi - self.sin_chi0 * cos_chi * cos_lambda),
            },
            self.coefficients,
        );
        Ok(Coord::new(p.r, p.i))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let mut p = Complex { r: xy.x, i: xy.y };
        let mut converged = false;
        for _ in 0..ITERATIONS {
            let ValueAndDerivative {
                value: mut f,
                derivative: fp,
            } = zpolyd1(p, self.coefficients);
            f.r -= xy.x;
            f.i -= xy.y;
            let den = fp.r * fp.r + fp.i * fp.i;
            let dp = Complex {
                r: -(f.r * fp.r + f.i * fp.i) / den,
                i: -(f.i * fp.r - f.r * fp.i) / den,
            };
            p.r += dp.r;
            p.i += dp.i;
            if dp.r.abs() + dp.i.abs() <= EPSLN {
                converged = true;
                break;
            }
        }
        if !converged {
            return Err(outside_domain());
        }
        let rh = hypot(p.r, p.i);
        let z = 2.0 * (0.5 * rh).atan();
        let (sin_z, cos_z) = z.sin_cos();
        // mod_ster.cpp answers the origin for (0, 0), to which pj_inv adds lam0
        if rh.abs() <= EPSLN {
            return Ok(LambdaPhi {
                lambda: 0.0,
                phi: self.phi0,
            });
        }
        let chi = aasin(cos_z * self.sin_chi0 + p.i * sin_z * self.cos_chi0 / rh)?;
        let mut phi = chi;
        for _ in 0..ITERATIONS {
            let e_sin_phi = self.e * phi.sin();
            let dphi = 2.0
                * (((FRAC_PI_2 + chi) * 0.5).tan()
                    * ((1.0 + e_sin_phi) / (1.0 - e_sin_phi)).powf(self.e * 0.5))
                .atan()
                - FRAC_PI_2
                - phi;
            phi += dphi;
            if dphi.abs() <= EPSLN {
                return Ok(LambdaPhi {
                    lambda: (p.r * sin_z)
                        .atan2(rh * self.cos_chi0 * cos_z - p.i * self.sin_chi0 * sin_z),
                    phi,
                });
            }
        }
        Err(outside_domain())
    }
}

struct Shape {
    a: f64,
    es: f64,
    e: f64,
}

struct Centre {
    longitude_degrees: f64,
    latitude_degrees: f64,
}

fn modified_stereographic(
    setup: &ProjectionSetup,
    coefficients: &'static [Complex],
    centre: Centre,
    shape: Shape,
) -> ProjNamedProjection {
    // mod_ster.cpp mod_ster_setup
    let phi0 = centre.latitude_degrees.to_radians();
    let chi0 = if shape.es != 0.0 {
        conformal_latitude(phi0, shape.e)
    } else {
        phi0
    };
    let projection = ModifiedStereographic {
        coefficients,
        e: shape.e,
        phi0,
        sin_chi0: chi0.sin(),
        cos_chi0: chi0.cos(),
    };
    ProjNamedProjection {
        a: shape.a,
        lam0: centre.longitude_degrees.to_radians(),
        ..setup.projection(projection)
    }
}

fn sphere_keeping_eccentricity(setup: &ProjectionSetup, a: f64) -> Shape {
    // mod_ster.cpp sets es to zero and leaves the eccentricity e of the step's ellipsoid, which the forward reads
    Shape {
        a,
        es: 0.0,
        e: setup.ellipsoid.e,
    }
}

pub(super) fn mil_os(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let centre = Centre {
        longitude_degrees: 20.0,
        latitude_degrees: 18.0,
    };
    let shape = sphere_keeping_eccentricity(setup, setup.ellipsoid.a);
    Ok(modified_stereographic(
        setup,
        &MILLER_OBLATED,
        centre,
        shape,
    ))
}

pub(super) fn lee_os(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let centre = Centre {
        longitude_degrees: -165.0,
        latitude_degrees: -10.0,
    };
    let shape = sphere_keeping_eccentricity(setup, setup.ellipsoid.a);
    Ok(modified_stereographic(setup, &LEE_OBLATED, centre, shape))
}

pub(super) fn gs48(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let centre = Centre {
        longitude_degrees: -96.0,
        latitude_degrees: 39.0,
    };
    let shape = sphere_keeping_eccentricity(setup, NORMAL_SPHERE_RADIUS);
    Ok(modified_stereographic(
        setup,
        &UNITED_STATES_48,
        centre,
        shape,
    ))
}

fn clarke_1866_or_sphere(
    setup: &ProjectionSetup,
    ellipsoid_coefficients: &'static [Complex],
    sphere_coefficients: &'static [Complex],
    centre: Centre,
) -> ProjNamedProjection {
    if setup.ellipsoid.es == 0.0 {
        let shape = sphere_keeping_eccentricity(setup, NORMAL_SPHERE_RADIUS);
        return modified_stereographic(setup, sphere_coefficients, centre, shape);
    }
    let shape = Shape {
        a: CLARKE_1866_SEMI_MAJOR_AXIS,
        es: CLARKE_1866_SQUARED_ECCENTRICITY,
        e: CLARKE_1866_SQUARED_ECCENTRICITY.sqrt(),
    };
    modified_stereographic(setup, ellipsoid_coefficients, centre, shape)
}

pub(super) fn alsk(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let centre = Centre {
        longitude_degrees: -152.0,
        latitude_degrees: 64.0,
    };
    Ok(clarke_1866_or_sphere(
        setup,
        &ALASKA_ELLIPSOID,
        &ALASKA_SPHERE,
        centre,
    ))
}

pub(super) fn gs50(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let centre = Centre {
        longitude_degrees: -120.0,
        latitude_degrees: 45.0,
    };
    Ok(clarke_1866_or_sphere(
        setup,
        &UNITED_STATES_50_ELLIPSOID,
        &UNITED_STATES_50_SPHERE,
        centre,
    ))
}
