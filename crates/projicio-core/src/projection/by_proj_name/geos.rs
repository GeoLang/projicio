// adapted from PROJ src/projections/geos.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::hypot::hypot;
use crate::projection::epsg_method::math::outside_domain;
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

struct Geostationary {
    radius_p: f64,
    radius_p2: f64,
    radius_p_inv2: f64,
    radius_g: f64,
    radius_g_1: f64,
    c: f64,
    flip_axis: bool,
    spherical: bool,
}

struct ViewVector {
    vx: f64,
    vy: f64,
    vz: f64,
}

impl Geostationary {
    fn view_angles(&self, view: &ViewVector) -> Coord {
        let tmp = self.radius_g - view.vx;
        if self.flip_axis {
            return Coord::new(
                self.radius_g_1 * (view.vy / hypot(view.vz, tmp)).atan(),
                self.radius_g_1 * (view.vz / tmp).atan(),
            );
        }
        Coord::new(
            self.radius_g_1 * (view.vy / tmp).atan(),
            self.radius_g_1 * (view.vz / hypot(view.vy, tmp)).atan(),
        )
    }

    fn spherical_forward(&self, lp: LambdaPhi) -> Coord {
        let cos_phi = lp.phi.cos();
        let view = ViewVector {
            vx: lp.lambda.cos() * cos_phi,
            vy: lp.lambda.sin() * cos_phi,
            vz: lp.phi.sin(),
        };
        self.view_angles(&view)
    }

    fn ellipsoidal_forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let phi = (self.radius_p2 * lp.phi.tan()).atan();
        let r = self.radius_p / hypot(self.radius_p * phi.cos(), phi.sin());
        let view = ViewVector {
            vx: r * lp.lambda.cos() * phi.cos(),
            vy: r * lp.lambda.sin() * phi.cos(),
            vz: r * phi.sin(),
        };
        let visible = (self.radius_g - view.vx) * view.vx
            - view.vy * view.vy
            - view.vz * view.vz * self.radius_p_inv2;
        if visible < 0.0 {
            return Err(outside_domain());
        }
        Ok(self.view_angles(&view))
    }

    fn spherical_inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let vx = -1.0;
        let (vy, vz) = if self.flip_axis {
            let vz = (xy.y / self.radius_g_1).tan();
            ((xy.x / self.radius_g_1).tan() * (1.0 + vz * vz).sqrt(), vz)
        } else {
            let vy = (xy.x / self.radius_g_1).tan();
            (vy, (xy.y / self.radius_g_1).tan() * (1.0 + vy * vy).sqrt())
        };
        let a = vy * vy + vz * vz + vx * vx;
        let b = 2.0 * self.radius_g * vx;
        let det = (b * b) - 4.0 * a * self.c;
        if det < 0.0 {
            return Err(outside_domain());
        }
        let k = (-b - det.sqrt()) / (2.0 * a);
        let vx = self.radius_g + k * vx;
        let vy = vy * k;
        let vz = vz * k;
        Ok(LambdaPhi {
            lambda: vy.atan2(vx),
            phi: (vz / hypot(vx, vy)).atan(),
        })
    }

    fn ellipsoidal_inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let vx = -1.0;
        let (vy, vz) = if self.flip_axis {
            let vz = (xy.y / self.radius_g_1).tan();
            ((xy.x / self.radius_g_1).tan() * hypot(1.0, vz), vz)
        } else {
            let vy = (xy.x / self.radius_g_1).tan();
            (vy, (xy.y / self.radius_g_1).tan() * hypot(1.0, vy))
        };
        let a = vz / self.radius_p;
        let a = vy * vy + a * a + vx * vx;
        let b = 2.0 * self.radius_g * vx;
        let det = (b * b) - 4.0 * a * self.c;
        if det < 0.0 {
            return Err(outside_domain());
        }
        let k = (-b - det.sqrt()) / (2.0 * a);
        let vx = self.radius_g + k * vx;
        let vy = vy * k;
        let vz = vz * k;
        Ok(LambdaPhi {
            lambda: vy.atan2(vx),
            phi: (self.radius_p_inv2 * vz / hypot(vx, vy)).atan(),
        })
    }
}

impl ClassicProjection for Geostationary {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        if self.spherical {
            return Ok(self.spherical_forward(lp));
        }
        self.ellipsoidal_forward(lp)
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        if self.spherical {
            return self.spherical_inverse(xy);
        }
        self.ellipsoidal_inverse(xy)
    }
}

pub(super) fn geos(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let h = parameters.number("h")?;
    let flip_axis = match parameters.value("sweep") {
        None | Some("y") => false,
        Some("x") => true,
        Some(_) => {
            return Err(SetupError::Refused(
                "Invalid value for sweep: it should be equal to x or y.".to_string(),
            ));
        }
    };
    let radius_g_1 = h / setup.ellipsoid.a;
    if radius_g_1 <= 0.0 || radius_g_1 > 1e10 {
        return Err(SetupError::Refused("Invalid value for h.".to_string()));
    }
    let radius_g = 1.0 + radius_g_1;
    let shape = &setup.ellipsoid;
    let spherical = shape.es == 0.0;
    let (radius_p, radius_p2, radius_p_inv2) = if spherical {
        (1.0, 1.0, 1.0)
    } else {
        (shape.one_es.sqrt(), shape.one_es, shape.rone_es)
    };
    Ok(setup.projection(Geostationary {
        radius_p,
        radius_p2,
        radius_p_inv2,
        radius_g,
        radius_g_1,
        c: radius_g * radius_g - 1.0,
        flip_axis,
        spherical,
    }))
}
