// adapted from PROJ src/projections/polyhedral/conway.h (MIT), see LICENSES/PROJ-MIT.txt

use super::super::vec3::Vector3;

pub(super) struct Mesh<'a, const FACE_VERTICES: usize> {
    pub(super) vertices: &'a [Vector3],
    pub(super) faces: &'a [[usize; FACE_VERTICES]],
}

#[derive(Clone, Copy)]
pub(super) enum Surface {
    // conway.h ConwayMode::Sphere, for a polyhedron on the unit sphere
    UnitSphere,
    // conway.h ConwayMode::Plane, for an unfolded net
    Plane,
}

// conway.h conway_meta without the dual, triangles with corners face centre, edge midpoint, vertex
pub(super) fn conway_meta<const FACE_VERTICES: usize>(
    mesh: &Mesh<FACE_VERTICES>,
    surface: Surface,
) -> Vec<[Vector3; 3]> {
    let fan_size = 2 * FACE_VERTICES;
    let mut triangles = Vec::with_capacity(fan_size * mesh.faces.len());
    for face in mesh.faces {
        let mut fan = vec![Vector3::default(); fan_size];
        let mut centre = Vector3::default();
        for (k, &vertex_index) in face.iter().enumerate() {
            let vertex_a = mesh.vertices[vertex_index];
            let vertex_b = mesh.vertices[face[(k + 1) % FACE_VERTICES]];
            fan[2 * k] = vertex_a;
            fan[2 * k + 1] = vertex_a.lerp(vertex_b, 0.5);
            centre = centre + vertex_a;
        }
        match surface {
            Surface::UnitSphere => {
                for point in &mut fan {
                    *point = point.normalize();
                }
                centre = centre.normalize();
            }
            Surface::Plane => centre = centre.scale(1.0 / FACE_VERTICES as f64),
        }
        for (k, &point) in fan.iter().enumerate() {
            let next = fan[(k + 1) % fan_size];
            let (vertex, midpoint) = if k % 2 == 0 {
                (point, next)
            } else {
                (next, point)
            };
            triangles.push([centre, midpoint, vertex]);
        }
    }
    triangles
}
