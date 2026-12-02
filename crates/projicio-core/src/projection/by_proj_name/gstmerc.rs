// adapted from PROJ src/projections/gstmerc.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{phi2, tsfn};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error};

const XS: f64 = 0.0;

struct GaussSchreiberTransverseMercator {
    a: f64,
    ra: f64,
    e: f64,
    c: f64,
    n1: f64,
    n2: f64,
    ys: f64,
}

impl ClassicProjection for GaussSchreiberTransverseMercator {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let l = self.n1 * lp.lambda;
        let ls = self.c + self.n1 * tsfn(-lp.phi, -lp.phi.sin(), self.e).ln();
        let sin_ls1 = l.sin() / ls.cosh();
        let ls1 = tsfn(-sin_ls1.asin(), -sin_ls1, 0.0).ln();
        Ok(Coord::new(
            (XS + self.n2 * ls1) * self.ra,
            (self.ys + self.n2 * (ls.sinh() / l.cos()).atan()) * self.ra,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let l = (((xy.x * self.a - XS) / self.n2).sinh()
            / ((xy.y * self.a - self.ys) / self.n2).cos())
        .atan();
        let sin_c =
            ((xy.y * self.a - self.ys) / self.n2).sin() / ((xy.x * self.a - XS) / self.n2).cosh();
        let lc = tsfn(-sin_c.asin(), -sin_c, 0.0).ln();
        Ok(LambdaPhi {
            lambda: l / self.n1,
            phi: -phi2(((lc - self.c) / self.n1).exp(), self.e)?,
        })
    }
}

pub(super) fn gstmerc(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let shape = &setup.ellipsoid;
    let phi0 = setup.phi0;
    let n1 = (1.0 + shape.es * phi0.cos().powf(4.0) / (1.0 - shape.es)).sqrt();
    let phic = (phi0.sin() / n1).asin();
    let c = tsfn(-phic, -phi0.sin() / n1, 0.0).ln() - n1 * tsfn(-phi0, -phi0.sin(), shape.e).ln();
    let n2 =
        setup.k0 * shape.a * (1.0 - shape.es).sqrt() / (1.0 - shape.es * phi0.sin() * phi0.sin());
    Ok(setup.projection(GaussSchreiberTransverseMercator {
        a: shape.a,
        ra: 1.0 / shape.a,
        e: shape.e,
        c,
        n1,
        n2,
        ys: -n2 * phic,
    }))
}
