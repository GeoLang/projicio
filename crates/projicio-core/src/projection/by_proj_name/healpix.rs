// adapted from PROJ src/projections/healpix.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use super::{ProjNamedProjection, ProjectionSetup, SetupError};
use crate::projection::epsg_method::math::{AuthalicLatitude, authalic_q, outside_domain};
use crate::projection::epsg_method::{ClassicProjection, EllipsoidConstants, LambdaPhi};
use crate::{Coord, Error};

const EPS: f64 = 1e-15;

type Matrix = [[f64; 2]; 2];

// healpix.cpp's ROT indexed by the number of counterclockwise quarter turns
const QUARTER_TURNS: [Matrix; 4] = [
    [[1.0, 0.0], [0.0, 1.0]],
    [[0.0, -1.0], [1.0, 0.0]],
    [[-1.0, 0.0], [0.0, -1.0]],
    [[0.0, 1.0], [-1.0, 0.0]],
];

const HEALPIX_IMAGE: [[f64; 2]; 19] = [
    [-PI - EPS, FRAC_PI_4],
    [-3.0 * FRAC_PI_4, FRAC_PI_2 + EPS],
    [-FRAC_PI_2, FRAC_PI_4 + EPS],
    [-FRAC_PI_4, FRAC_PI_2 + EPS],
    [0.0, FRAC_PI_4 + EPS],
    [FRAC_PI_4, FRAC_PI_2 + EPS],
    [FRAC_PI_2, FRAC_PI_4 + EPS],
    [3.0 * FRAC_PI_4, FRAC_PI_2 + EPS],
    [PI + EPS, FRAC_PI_4],
    [PI + EPS, -FRAC_PI_4],
    [3.0 * FRAC_PI_4, -FRAC_PI_2 - EPS],
    [FRAC_PI_2, -FRAC_PI_4 - EPS],
    [FRAC_PI_4, -FRAC_PI_2 - EPS],
    [0.0, -FRAC_PI_4 - EPS],
    [-FRAC_PI_4, -FRAC_PI_2 - EPS],
    [-FRAC_PI_2, -FRAC_PI_4 - EPS],
    [-3.0 * FRAC_PI_4, -FRAC_PI_2 - EPS],
    [-PI - EPS, -FRAC_PI_4],
    [-PI - EPS, FRAC_PI_4],
];

fn sign(v: f64) -> f64 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

fn rotate(p: Coord, angle: f64) -> Coord {
    Coord::new(
        p.x * angle.cos() - p.y * angle.sin(),
        p.y * angle.cos() + p.x * angle.sin(),
    )
}

// healpix.cpp pnpoly
fn point_in_polygon(vertices: &[[f64; 2]], test_x: f64, test_y: f64) -> bool {
    if vertices
        .iter()
        .any(|vertex| test_x == vertex[0] && test_y == vertex[1])
    {
        return true;
    }
    let mut counter = 0;
    let mut p1 = vertices[0];
    for &p2 in &vertices[1..] {
        if test_y > p1[1].min(p2[1])
            && test_y <= p1[1].max(p2[1])
            && test_x <= p1[0].max(p2[0])
            && p1[1] != p2[1]
        {
            let x_intersection = (test_y - p1[1]) * (p2[0] - p1[0]) / (p2[1] - p1[1]) + p1[0];
            if p1[0] == p2[0] || test_x <= x_intersection {
                counter += 1;
            }
        }
        p1 = p2;
    }
    counter % 2 == 1
}

fn healpix_sphere(lp: LambdaPhi) -> Coord {
    let phi0 = (2.0f64 / 3.0).asin();
    if lp.phi.abs() <= phi0 {
        return Coord::new(lp.lambda, 3.0 * PI / 8.0 * lp.phi.sin());
    }
    let sigma = (3.0 * (1.0 - lp.phi.sin().abs())).sqrt();
    let mut cn = (2.0 * lp.lambda / PI + 2.0).floor();
    if cn >= 4.0 {
        cn = 3.0;
    }
    let lamc = -3.0 * FRAC_PI_4 + FRAC_PI_2 * cn;
    Coord::new(
        lamc + (lp.lambda - lamc) * sigma,
        sign(lp.phi) * FRAC_PI_4 * (2.0 - sigma),
    )
}

// healpix.cpp healpix_spherhealpix_e_inverse
fn healpix_sphere_inverse(xy: Coord) -> LambdaPhi {
    if xy.y.abs() <= FRAC_PI_4 {
        return LambdaPhi {
            lambda: xy.x,
            phi: (8.0 * xy.y / (3.0 * PI)).asin(),
        };
    }
    if xy.y.abs() < FRAC_PI_2 {
        let mut cn = (2.0 * xy.x / PI + 2.0).floor();
        if cn >= 4.0 {
            cn = 3.0;
        }
        let xc = -3.0 * FRAC_PI_4 + FRAC_PI_2 * cn;
        let tau = 2.0 - 4.0 * xy.y.abs() / PI;
        return LambdaPhi {
            lambda: xc + (xy.x - xc) / tau,
            phi: sign(xy.y) * (1.0 - tau.powi(2) / 3.0).asin(),
        };
    }
    LambdaPhi {
        lambda: -PI,
        phi: sign(xy.y) * FRAC_PI_2,
    }
}

#[derive(Clone, Copy)]
enum Pole {
    North,
    South,
}

impl Pole {
    fn sign(self) -> f64 {
        match self {
            Pole::North => 1.0,
            Pole::South => -1.0,
        }
    }
}

struct PolarCap {
    position: i32,
    tip_x: f64,
    tip_y: f64,
    pole: Pole,
}

// healpix.cpp get_cap with inverse=0, None for the equatorial region
fn healpix_cap(x: f64, y: f64) -> Option<PolarCap> {
    let (pole, tip_y) = if y > FRAC_PI_4 {
        (Pole::North, FRAC_PI_2)
    } else if y < -FRAC_PI_4 {
        (Pole::South, -FRAC_PI_2)
    } else {
        return None;
    };
    let (position, tip_x) = if x < -FRAC_PI_2 {
        (0, -3.0 * FRAC_PI_4)
    } else if x < 0.0 {
        (1, -FRAC_PI_4)
    } else if x < FRAC_PI_2 {
        (2, FRAC_PI_4)
    } else {
        (3, 3.0 * FRAC_PI_4)
    };
    Some(PolarCap {
        position,
        tip_x,
        tip_y,
        pole,
    })
}

#[derive(Clone, Copy)]
struct PolarSquares {
    north: i32,
    south: i32,
}

// healpix.cpp get_cap with inverse=1, None for the equatorial region
fn rhealpix_cap(x: f64, y: f64, squares: PolarSquares) -> Option<PolarCap> {
    if y > FRAC_PI_4 {
        let x = x - f64::from(squares.north) * FRAC_PI_2;
        let position = if (-x - FRAC_PI_4 - EPS..x + 5.0 * FRAC_PI_4 - EPS).contains(&y) {
            (squares.north + 1) % 4
        } else if y > -x - FRAC_PI_4 + EPS && y >= x + 5.0 * FRAC_PI_4 - EPS {
            (squares.north + 2) % 4
        } else if y <= -x - FRAC_PI_4 + EPS && y > x + 5.0 * FRAC_PI_4 + EPS {
            (squares.north + 3) % 4
        } else {
            squares.north
        };
        return Some(PolarCap {
            position,
            tip_x: -3.0 * FRAC_PI_4 + f64::from(squares.north) * FRAC_PI_2,
            tip_y: FRAC_PI_2,
            pole: Pole::North,
        });
    }
    if y < -FRAC_PI_4 {
        let x = x - f64::from(squares.south) * FRAC_PI_2;
        let position = if y <= x + FRAC_PI_4 + EPS && y > -x - 5.0 * FRAC_PI_4 + EPS {
            (squares.south + 1) % 4
        } else if y < x + FRAC_PI_4 - EPS && y <= -x - 5.0 * FRAC_PI_4 + EPS {
            (squares.south + 2) % 4
        } else if (x + FRAC_PI_4 - EPS..-x - 5.0 * FRAC_PI_4 - EPS).contains(&y) {
            (squares.south + 3) % 4
        } else {
            squares.south
        };
        return Some(PolarCap {
            position,
            tip_x: -3.0 * FRAC_PI_4 + f64::from(squares.south) * FRAC_PI_2,
            tip_y: -FRAC_PI_2,
            pole: Pole::South,
        });
    }
    None
}

// healpix.cpp combine_caps
fn move_cap(x: f64, y: f64, cap: &PolarCap, quarter_turns: i32, target_square: i32) -> Coord {
    let rotation = &QUARTER_TURNS[quarter_turns.rem_euclid(4) as usize];
    let v = [x - cap.tip_x, y - cap.tip_y];
    Coord::new(
        rotation[0][0] * v[0]
            + rotation[0][1] * v[1]
            + (-3.0 * FRAC_PI_4 + f64::from(target_square) * FRAC_PI_2),
        rotation[1][0] * v[0] + rotation[1][1] * v[1] + cap.pole.sign() * FRAC_PI_2,
    )
}

// healpix.cpp combine_caps with inverse=0
fn combine_caps(xy: Coord, squares: PolarSquares) -> Coord {
    let Some(cap) = healpix_cap(xy.x, xy.y) else {
        return xy;
    };
    let (target_square, quarter_turns) = match cap.pole {
        Pole::North => (squares.north, cap.position - squares.north),
        Pole::South => (squares.south, -(cap.position - squares.south)),
    };
    move_cap(xy.x, xy.y, &cap, quarter_turns, target_square)
}

// healpix.cpp combine_caps with inverse=1
fn split_caps(xy: Coord, squares: PolarSquares) -> Coord {
    let Some(cap) = rhealpix_cap(xy.x, xy.y, squares) else {
        return xy;
    };
    let quarter_turns = match cap.pole {
        Pole::North => -(cap.position - squares.north),
        Pole::South => cap.position - squares.south,
    };
    move_cap(xy.x, xy.y, &cap, quarter_turns, cap.position)
}

fn rhealpix_image(squares: PolarSquares) -> [[f64; 2]; 12] {
    let north = f64::from(squares.north);
    let south = f64::from(squares.south);
    [
        [-PI - EPS, FRAC_PI_4 + EPS],
        [-PI + north * FRAC_PI_2 - EPS, FRAC_PI_4 + EPS],
        [-PI + north * FRAC_PI_2 - EPS, 3.0 * FRAC_PI_4 + EPS],
        [-PI + (north + 1.0) * FRAC_PI_2 + EPS, 3.0 * FRAC_PI_4 + EPS],
        [-PI + (north + 1.0) * FRAC_PI_2 + EPS, FRAC_PI_4 + EPS],
        [PI + EPS, FRAC_PI_4 + EPS],
        [PI + EPS, -FRAC_PI_4 - EPS],
        [-PI + (south + 1.0) * FRAC_PI_2 + EPS, -FRAC_PI_4 - EPS],
        [
            -PI + (south + 1.0) * FRAC_PI_2 + EPS,
            -3.0 * FRAC_PI_4 - EPS,
        ],
        [-PI + south * FRAC_PI_2 - EPS, -3.0 * FRAC_PI_4 - EPS],
        [-PI + south * FRAC_PI_2 - EPS, -FRAC_PI_4 - EPS],
        [-PI - EPS, -FRAC_PI_4 - EPS],
    ]
}

// healpix.cpp auth_lat
enum SphereLatitude {
    Geographic,
    Authalic {
        shape: EllipsoidConstants,
        authalic: AuthalicLatitude,
    },
}

impl SphereLatitude {
    fn sphere_latitude(&self, phi: f64) -> f64 {
        match self {
            SphereLatitude::Geographic => phi,
            SphereLatitude::Authalic { shape, authalic } => {
                authalic.authalic(phi, phi.sin(), phi.cos(), shape)
            }
        }
    }

    fn geographic_latitude(&self, beta: f64) -> f64 {
        match self {
            SphereLatitude::Geographic => beta,
            SphereLatitude::Authalic { shape, authalic } => authalic.geographic(beta, shape),
        }
    }
}

struct Healpix {
    rot_xy: f64,
    latitude: SphereLatitude,
}

impl ClassicProjection for Healpix {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let lp = LambdaPhi {
            lambda: lp.lambda,
            phi: self.latitude.sphere_latitude(lp.phi),
        };
        Ok(rotate(healpix_sphere(lp), -self.rot_xy))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let xy = rotate(xy, self.rot_xy);
        if !point_in_polygon(&HEALPIX_IMAGE, xy.x, xy.y) {
            return Err(outside_domain());
        }
        let lp = healpix_sphere_inverse(xy);
        Ok(LambdaPhi {
            lambda: lp.lambda,
            phi: self.latitude.geographic_latitude(lp.phi),
        })
    }
}

struct Rhealpix {
    squares: PolarSquares,
    image: [[f64; 2]; 12],
    latitude: SphereLatitude,
}

impl ClassicProjection for Rhealpix {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let lp = LambdaPhi {
            lambda: lp.lambda,
            phi: self.latitude.sphere_latitude(lp.phi),
        };
        Ok(combine_caps(healpix_sphere(lp), self.squares))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        if !point_in_polygon(&self.image, xy.x, xy.y) {
            return Err(outside_domain());
        }
        let lp = healpix_sphere_inverse(split_caps(xy, self.squares));
        Ok(LambdaPhi {
            lambda: lp.lambda,
            phi: self.latitude.geographic_latitude(lp.phi),
        })
    }
}

struct AuthalicSetup {
    latitude: SphereLatitude,
    a: f64,
}

fn authalic_setup(setup: &ProjectionSetup) -> AuthalicSetup {
    let shape = setup.ellipsoid;
    if shape.es == 0.0 {
        return AuthalicSetup {
            latitude: SphereLatitude::Geographic,
            a: shape.a,
        };
    }
    let qp = authalic_q(1.0, &shape);
    // healpix.cpp sets P->a to the authalic radius
    AuthalicSetup {
        latitude: SphereLatitude::Authalic {
            shape,
            authalic: AuthalicLatitude::new(&shape, qp),
        },
        a: shape.a * (0.5 * qp).sqrt(),
    }
}

pub(super) fn healpix(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let rot_xy = setup.parameters.number("rot_xy")?.to_radians();
    let AuthalicSetup { latitude, a } = authalic_setup(setup);
    Ok(ProjNamedProjection {
        a,
        ..setup.projection(Healpix { rot_xy, latitude })
    })
}

pub(super) fn rhealpix(setup: &ProjectionSetup) -> Result<ProjNamedProjection, SetupError> {
    let parameters = &setup.parameters;
    let squares = PolarSquares {
        north: parameters.integer("north_square")?,
        south: parameters.integer("south_square")?,
    };
    if !(0..=3).contains(&squares.north) {
        return Err(SetupError::Refused(
            "Invalid value for north_square: it should be in [0,3] range.".to_string(),
        ));
    }
    if !(0..=3).contains(&squares.south) {
        return Err(SetupError::Refused(
            "Invalid value for south_square: it should be in [0,3] range.".to_string(),
        ));
    }
    let AuthalicSetup { latitude, a } = authalic_setup(setup);
    Ok(ProjNamedProjection {
        a,
        ..setup.projection(Rhealpix {
            squares,
            image: rhealpix_image(squares),
            latitude,
        })
    })
}
