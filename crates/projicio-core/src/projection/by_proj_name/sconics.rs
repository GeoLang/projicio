// adapted from PROJ src/projections/sconics.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::FRAC_PI_2;

use super::{ProjNamedProjection, ProjectionParameters, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-10;

pub(super) struct StandardParallels {
    pub(super) phi1: f64,
    pub(super) phi2: f64,
}

pub(super) fn standard_parallels(
    parameters: &ProjectionParameters,
) -> Result<StandardParallels, SetupError> {
    // sconics.cpp and imw_p.cpp phi12
    for key in ["lat_1", "lat_2"] {
        if !parameters.has(key) {
            return Err(SetupError::Refused(format!(
                "Missing parameter: {key} should be specified"
            )));
        }
    }
    let phi1 = parameters.radians("lat_1")?;
    let phi2 = parameters.radians("lat_2")?;
    if (0.5 * (phi2 - phi1)).abs() < EPS || (0.5 * (phi2 + phi1)).abs() < EPS {
        return Err(SetupError::Refused(
            "Illegal value for lat_1 and lat_2: |lat_1 - lat_2| and |lat_1 + lat_2| should be > 0"
                .to_string(),
        ));
    }
    Ok(StandardParallels { phi1, phi2 })
}

enum ParallelRadius {
    Linear { rho_c: f64 },
    Murdoch2 { rho_c: f64 },
    Perspective { c1: f64, c2: f64 },
}

struct SimpleConic {
    n: f64,
    rho_0: f64,
    sigma: f64,
    parallel_radius: ParallelRadius,
}

impl ClassicProjection for SimpleConic {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let rho = match self.parallel_radius {
            ParallelRadius::Murdoch2 { rho_c } => rho_c + (self.sigma - lp.phi).tan(),
            ParallelRadius::Perspective { c1, c2 } => c2 * (c1 - (lp.phi - self.sigma).tan()),
            ParallelRadius::Linear { rho_c } => rho_c - lp.phi,
        };
        let lambda = lp.lambda * self.n;
        Ok(Coord::new(
            rho * lambda.sin(),
            self.rho_0 - rho * lambda.cos(),
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let mut x = xy.x;
        let mut y = self.rho_0 - xy.y;
        let mut rho = hypot(x, y);
        if self.n < 0.0 {
            rho = -rho;
            x = -x;
            y = -y;
        }
        let phi = match self.parallel_radius {
            ParallelRadius::Perspective { c1, c2 } => (c1 - rho / c2).atan() + self.sigma,
            ParallelRadius::Murdoch2 { rho_c } => self.sigma - (rho - rho_c).atan(),
            ParallelRadius::Linear { rho_c } => rho_c - rho,
        };
        Ok(LambdaPhi {
            lambda: x.atan2(y) / self.n,
            phi,
        })
    }
}

struct HalfAngles {
    delta: f64,
    sigma: f64,
}

fn half_angles(setup: &ProjectionSetup) -> Result<HalfAngles, SetupError> {
    let parallels = standard_parallels(setup.parameters)?;
    Ok(HalfAngles {
        delta: 0.5 * (parallels.phi2 - parallels.phi1),
        sigma: 0.5 * (parallels.phi2 + parallels.phi1),
    })
}

pub(super) fn euler(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let HalfAngles { delta, sigma } = half_angles(setup)?;
    let n = sigma.sin() * delta.sin() / delta;
    let half_delta = delta * 0.5;
    let rho_c = half_delta / (half_delta.tan() * sigma.tan()) + sigma;
    Ok(setup.projection(SimpleConic {
        n,
        rho_0: rho_c - setup.phi0,
        sigma,
        parallel_radius: ParallelRadius::Linear { rho_c },
    }))
}

pub(super) fn tissot(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let HalfAngles { delta, sigma } = half_angles(setup)?;
    let n = sigma.sin();
    let cos_delta = delta.cos();
    let rho_c = n / cos_delta + cos_delta / n;
    Ok(setup.projection(SimpleConic {
        n,
        rho_0: ((rho_c - 2.0 * setup.phi0.sin()) / n).sqrt(),
        sigma,
        parallel_radius: ParallelRadius::Linear { rho_c },
    }))
}

pub(super) fn murd1(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let HalfAngles { delta, sigma } = half_angles(setup)?;
    let rho_c = delta.sin() / (delta * sigma.tan()) + sigma;
    Ok(setup.projection(SimpleConic {
        n: sigma.sin(),
        rho_0: rho_c - setup.phi0,
        sigma,
        parallel_radius: ParallelRadius::Linear { rho_c },
    }))
}

pub(super) fn murd2(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let HalfAngles { delta, sigma } = half_angles(setup)?;
    let sqrt_cos_delta = delta.cos().sqrt();
    let rho_c = sqrt_cos_delta / sigma.tan();
    Ok(setup.projection(SimpleConic {
        n: sigma.sin() * sqrt_cos_delta,
        rho_0: rho_c + (sigma - setup.phi0).tan(),
        sigma,
        parallel_radius: ParallelRadius::Murdoch2 { rho_c },
    }))
}

pub(super) fn murd3(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let HalfAngles { delta, sigma } = half_angles(setup)?;
    let rho_c = delta / (sigma.tan() * delta.tan()) + sigma;
    Ok(setup.projection(SimpleConic {
        n: sigma.sin() * delta.sin() * delta.tan() / (delta * delta),
        rho_0: rho_c - setup.phi0,
        sigma,
        parallel_radius: ParallelRadius::Linear { rho_c },
    }))
}

pub(super) fn pconic(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    const EPS10: f64 = 1e-10;
    let HalfAngles { delta, sigma } = half_angles(setup)?;
    let c2 = delta.cos();
    let c1 = 1.0 / sigma.tan();
    let offset = setup.phi0 - sigma;
    if offset.abs() - EPS10 >= FRAC_PI_2 {
        return Err(SetupError::Refused(
            "Invalid value for lat_0/lat_1/lat_2: |lat_0 - 0.5 * (lat_1 + lat_2)| should be < 90°"
                .to_string(),
        ));
    }
    Ok(setup.projection(SimpleConic {
        n: sigma.sin(),
        rho_0: c2 * (c1 - offset.tan()),
        sigma,
        parallel_radius: ParallelRadius::Perspective { c1, c2 },
    }))
}

pub(super) fn vitk1(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let HalfAngles { delta, sigma } = half_angles(setup)?;
    let tan_delta = delta.tan();
    let rho_c = delta / (tan_delta * sigma.tan()) + sigma;
    Ok(setup.projection(SimpleConic {
        n: tan_delta * sigma.sin() / delta,
        rho_0: rho_c - setup.phi0,
        sigma,
        parallel_radius: ParallelRadius::Linear { rho_c },
    }))
}
