// adapted from PROJ src/projections/polyhedral/polyhedra/ (MIT), see LICENSES/PROJ-MIT.txt

use super::super::vec3::Vector3;
use super::conway::Mesh;

const SQRT_8_OVER_9: f64 = 0.9428090415820635;
const SQRT_2_OVER_3: f64 = 0.816496580927726;

// tetrahedron.h, faces counterclockwise seen from outside
pub(super) const TETRAHEDRON: Mesh<'static, 3> = Mesh {
    vertices: &[
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.5 * SQRT_8_OVER_9, SQRT_2_OVER_3, -1.0 / 3.0),
        Vector3::new(0.5 * SQRT_8_OVER_9, -SQRT_2_OVER_3, -1.0 / 3.0),
        Vector3::new(-SQRT_8_OVER_9, 0.0, -1.0 / 3.0),
    ],
    faces: &[[0, 3, 2], [0, 2, 1], [1, 2, 3], [0, 1, 3]],
};

const TWO_OVER_SQRT_5: f64 = 0.8944271909999159;
const ONE_OVER_SQRT_5: f64 = 0.4472135954999579;
const COS_72_DEGREES: f64 = 0.30901699437494745;
const SIN_72_DEGREES: f64 = 0.9510565162951535;
pub(super) const COS_36_DEGREES: f64 = 0.8090169943749475;
const SIN_36_DEGREES: f64 = 0.5877852522924731;

// icosahedron.h, faces counterclockwise seen from outside, in rows of five from north to south
pub(super) const ICOSAHEDRON: Mesh<'static, 3> = Mesh {
    vertices: &[
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(-TWO_OVER_SQRT_5, 0.0, ONE_OVER_SQRT_5),
        Vector3::new(
            -TWO_OVER_SQRT_5 * COS_72_DEGREES,
            -TWO_OVER_SQRT_5 * SIN_72_DEGREES,
            ONE_OVER_SQRT_5,
        ),
        Vector3::new(
            TWO_OVER_SQRT_5 * COS_36_DEGREES,
            -TWO_OVER_SQRT_5 * SIN_36_DEGREES,
            ONE_OVER_SQRT_5,
        ),
        Vector3::new(
            TWO_OVER_SQRT_5 * COS_36_DEGREES,
            TWO_OVER_SQRT_5 * SIN_36_DEGREES,
            ONE_OVER_SQRT_5,
        ),
        Vector3::new(
            -TWO_OVER_SQRT_5 * COS_72_DEGREES,
            TWO_OVER_SQRT_5 * SIN_72_DEGREES,
            ONE_OVER_SQRT_5,
        ),
        Vector3::new(
            -TWO_OVER_SQRT_5 * COS_36_DEGREES,
            -TWO_OVER_SQRT_5 * SIN_36_DEGREES,
            -ONE_OVER_SQRT_5,
        ),
        Vector3::new(
            TWO_OVER_SQRT_5 * COS_72_DEGREES,
            -TWO_OVER_SQRT_5 * SIN_72_DEGREES,
            -ONE_OVER_SQRT_5,
        ),
        Vector3::new(TWO_OVER_SQRT_5, 0.0, -ONE_OVER_SQRT_5),
        Vector3::new(
            TWO_OVER_SQRT_5 * COS_72_DEGREES,
            TWO_OVER_SQRT_5 * SIN_72_DEGREES,
            -ONE_OVER_SQRT_5,
        ),
        Vector3::new(
            -TWO_OVER_SQRT_5 * COS_36_DEGREES,
            TWO_OVER_SQRT_5 * SIN_36_DEGREES,
            -ONE_OVER_SQRT_5,
        ),
        Vector3::new(0.0, 0.0, -1.0),
    ],
    faces: &[
        [0, 1, 2],
        [0, 2, 3],
        [0, 3, 4],
        [0, 4, 5],
        [0, 5, 1],
        [1, 6, 2],
        [2, 7, 3],
        [3, 8, 4],
        [4, 9, 5],
        [5, 10, 1],
        [6, 7, 2],
        [7, 8, 3],
        [8, 9, 4],
        [9, 10, 5],
        [10, 6, 1],
        [11, 7, 6],
        [11, 8, 7],
        [11, 9, 8],
        [11, 10, 9],
        [11, 6, 10],
    ],
};

const ONE_OVER_SQRT_3: f64 = 0.5773502691896257;

// dodecahedron.h, faces counterclockwise seen from outside, from the north cap to the south cap
pub(super) const DODECAHEDRON: Mesh<'static, 5> = Mesh {
    vertices: &[
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(2.0 / 3.0, 0.0, (4.0 * COS_36_DEGREES - 1.0) / 3.0),
        Vector3::new(
            (4.0 * COS_36_DEGREES - 1.0) / 3.0,
            ONE_OVER_SQRT_3,
            1.0 / 3.0,
        ),
        Vector3::new(
            (2.0 - 2.0 * COS_36_DEGREES) / 3.0,
            2.0 * COS_36_DEGREES * ONE_OVER_SQRT_3,
            1.0 / 3.0,
        ),
        Vector3::new(
            -1.0 / 3.0,
            ONE_OVER_SQRT_3,
            (4.0 * COS_36_DEGREES - 1.0) / 3.0,
        ),
        Vector3::new(
            -1.0 / 3.0,
            -ONE_OVER_SQRT_3,
            (4.0 * COS_36_DEGREES - 1.0) / 3.0,
        ),
        Vector3::new(
            (4.0 * COS_36_DEGREES - 1.0) / 3.0,
            -ONE_OVER_SQRT_3,
            1.0 / 3.0,
        ),
        Vector3::new(
            (1.0 + 2.0 * COS_36_DEGREES) / 3.0,
            (2.0 * COS_36_DEGREES - 1.0) * ONE_OVER_SQRT_3,
            -1.0 / 3.0,
        ),
        Vector3::new(
            (2.0 * COS_36_DEGREES - 2.0) / 3.0,
            2.0 * COS_36_DEGREES * ONE_OVER_SQRT_3,
            -1.0 / 3.0,
        ),
        Vector3::new(
            -(1.0 + 2.0 * COS_36_DEGREES) / 3.0,
            (2.0 * COS_36_DEGREES - 1.0) * ONE_OVER_SQRT_3,
            1.0 / 3.0,
        ),
        Vector3::new(
            (2.0 - 2.0 * COS_36_DEGREES) / 3.0,
            -2.0 * COS_36_DEGREES * ONE_OVER_SQRT_3,
            1.0 / 3.0,
        ),
        Vector3::new(
            (1.0 + 2.0 * COS_36_DEGREES) / 3.0,
            -(2.0 * COS_36_DEGREES - 1.0) * ONE_OVER_SQRT_3,
            -1.0 / 3.0,
        ),
        Vector3::new(
            1.0 / 3.0,
            ONE_OVER_SQRT_3,
            -(4.0 * COS_36_DEGREES - 1.0) / 3.0,
        ),
        Vector3::new(
            -(4.0 * COS_36_DEGREES - 1.0) / 3.0,
            ONE_OVER_SQRT_3,
            -1.0 / 3.0,
        ),
        Vector3::new(
            -(1.0 + 2.0 * COS_36_DEGREES) / 3.0,
            -(2.0 * COS_36_DEGREES - 1.0) * ONE_OVER_SQRT_3,
            1.0 / 3.0,
        ),
        Vector3::new(
            (2.0 * COS_36_DEGREES - 2.0) / 3.0,
            -2.0 * COS_36_DEGREES * ONE_OVER_SQRT_3,
            -1.0 / 3.0,
        ),
        Vector3::new(
            1.0 / 3.0,
            -ONE_OVER_SQRT_3,
            -(4.0 * COS_36_DEGREES - 1.0) / 3.0,
        ),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(-2.0 / 3.0, 0.0, -(4.0 * COS_36_DEGREES - 1.0) / 3.0),
        Vector3::new(
            -(4.0 * COS_36_DEGREES - 1.0) / 3.0,
            -ONE_OVER_SQRT_3,
            -1.0 / 3.0,
        ),
    ],
    faces: &[
        [0, 1, 2, 3, 4],
        [3, 8, 13, 9, 4],
        [0, 4, 9, 14, 5],
        [0, 5, 10, 6, 1],
        [1, 6, 11, 7, 2],
        [2, 7, 12, 8, 3],
        [9, 13, 18, 19, 14],
        [5, 14, 19, 15, 10],
        [6, 10, 15, 16, 11],
        [7, 11, 16, 17, 12],
        [8, 12, 17, 18, 13],
        [15, 19, 18, 17, 16],
    ],
};
