// adapted from PROJ src/projections/polyhedral/unfold.h (MIT), see LICENSES/PROJ-MIT.txt

use std::collections::VecDeque;
use std::f64::consts::PI;

use super::super::vec3::Vector3;
use super::conway::Mesh;

pub(super) struct Net<const FACE_VERTICES: usize> {
    pub(super) vertices: Vec<Vector3>,
    pub(super) faces: Vec<[usize; FACE_VERTICES]>,
    pub(super) root_face_index: usize,
}

impl<const FACE_VERTICES: usize> Net<FACE_VERTICES> {
    pub(super) fn mesh(&self) -> Mesh<'_, FACE_VERTICES> {
        Mesh {
            vertices: &self.vertices,
            faces: &self.faces,
        }
    }
}

fn face_centroid(vertices: &[Vector3], face: &[usize]) -> Vector3 {
    let sum = face
        .iter()
        .fold(Vector3::default(), |sum, &vertex| sum + vertices[vertex]);
    sum.scale(1.0 / face.len() as f64)
}

// vec3.h Mat4 without its z row, which mat4_rigid_transform leaves zero
struct RigidTransform {
    x_row: Vector3,
    x_translation: f64,
    y_row: Vector3,
    y_translation: f64,
}

impl RigidTransform {
    // unfold.h mat4_rigid_transform
    fn new(
        normal: Vector3,
        polyhedron_a: Vector3,
        net_a: Vector3,
        polyhedron_b: Vector3,
        net_b: Vector3,
    ) -> Self {
        let u = (polyhedron_b - polyhedron_a).normalize();
        let v = normal.cross(u);
        let edge_direction = (net_b - net_a).normalize();
        let x_row = u.scale(edge_direction.x) - v.scale(edge_direction.y);
        let y_row = u.scale(edge_direction.y) + v.scale(edge_direction.x);
        Self {
            x_row,
            x_translation: net_a.x - x_row.dot(polyhedron_a),
            y_row,
            y_translation: net_a.y - y_row.dot(polyhedron_a),
        }
    }

    fn apply(&self, point: Vector3) -> Vector3 {
        Vector3::new(
            self.x_row.dot(point) + self.x_translation,
            self.y_row.dot(point) + self.y_translation,
            0.0,
        )
    }
}

fn polygon_area(vertices: &[Vector3], face: &[usize]) -> f64 {
    let doubled_area: f64 = face
        .iter()
        .zip(face.iter().cycle().skip(1))
        .map(|(&vertex, &next)| vertices[vertex].cross(vertices[next]).z)
        .sum();
    doubled_area.abs() * 0.5
}

fn children(parents: &[usize], face: usize) -> impl Iterator<Item = usize> {
    // nets.rs parent lists hold 1-based face numbers
    parents
        .iter()
        .enumerate()
        .filter(move |&(_, &parent)| parent == face + 1)
        .map(|(child, _)| child)
}

// unfold.h unfold_net, with up_direction along +y on the root face
pub(super) fn unfold_net<const FACE_VERTICES: usize>(
    polyhedron: &Mesh<FACE_VERTICES>,
    parents: &[usize],
    up_direction: Vector3,
) -> Net<FACE_VERTICES> {
    let root = parents
        .iter()
        .position(|&parent| parent == 0)
        .expect("an unfolding tree has a root face");
    let root_face = &polyhedron.faces[root];
    let origin_polyhedron = face_centroid(polyhedron.vertices, root_face);
    let normal = origin_polyhedron.normalize();
    let step_polyhedron = up_direction - normal.scale(up_direction.dot(normal));
    // unfold.h falls back to the first vertex of a root face centred on the rotation axis
    let offset_polyhedron = if step_polyhedron.length() < 1e-12 {
        polyhedron.vertices[root_face[0]]
    } else {
        origin_polyhedron + step_polyhedron
    };
    let root_to_plane = RigidTransform::new(
        normal,
        origin_polyhedron,
        Vector3::new(0.0, 0.0, 0.0),
        offset_polyhedron,
        Vector3::new(0.0, 1.0, 0.0),
    );
    let mut net = Net {
        vertices: Vec::new(),
        faces: vec![[0; FACE_VERTICES]; polyhedron.faces.len()],
        root_face_index: root,
    };
    for (k, &vertex) in root_face.iter().enumerate() {
        net.faces[root][k] = net.vertices.len();
        net.vertices
            .push(root_to_plane.apply(polyhedron.vertices[vertex]));
    }

    let mut queue: VecDeque<usize> = children(parents, root).collect();
    while let Some(child) = queue.pop_front() {
        let parent = parents[child] - 1;
        let child_face = &polyhedron.faces[child];
        let parent_face = &polyhedron.faces[parent];
        let mut shared = child_face
            .iter()
            .enumerate()
            .filter_map(|(k_child, vertex)| {
                parent_face
                    .iter()
                    .position(|other| other == vertex)
                    .map(|k_parent| (k_child, k_parent))
            });
        let (child_a, parent_a) = shared
            .next()
            .expect("faces joined in an unfolding tree share an edge");
        let (child_b, parent_b) = shared
            .next()
            .expect("faces joined in an unfolding tree share an edge");

        let net_a = net.faces[parent][parent_a];
        let net_b = net.faces[parent][parent_b];
        let child_to_plane = RigidTransform::new(
            face_centroid(polyhedron.vertices, child_face).normalize(),
            polyhedron.vertices[child_face[child_a]],
            net.vertices[net_a],
            polyhedron.vertices[child_face[child_b]],
            net.vertices[net_b],
        );
        for (k, &vertex) in child_face.iter().enumerate() {
            net.faces[child][k] = if k == child_a {
                net_a
            } else if k == child_b {
                net_b
            } else {
                net.vertices
                    .push(child_to_plane.apply(polyhedron.vertices[vertex]));
                net.vertices.len() - 1
            };
        }
        queue.extend(children(parents, child));
    }

    // unfold.h scales the net to the 4π area of the unit sphere and centres the root face
    let total_area: f64 = net
        .faces
        .iter()
        .map(|face| polygon_area(&net.vertices, face))
        .sum();
    let scale = (4.0 * PI / total_area).sqrt();
    let centroid = face_centroid(&net.vertices, &net.faces[root]);
    for vertex in &mut net.vertices {
        *vertex = (*vertex - centroid).scale(scale);
    }
    net
}
