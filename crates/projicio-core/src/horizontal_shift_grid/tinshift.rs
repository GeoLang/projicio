// adapted from PROJ src/transformations/tinshift.cpp, tinshift_iface.hpp, tinshift_json.hpp, tinshift_json_impl.hpp and tinshift_json_exceptions.hpp (MIT), see LICENSES/PROJ-MIT.txt

use serde_json::{Map, Value};

use super::quadtree::{QuadTree, Rectangle};
use super::tinshift_gpkg::GeoPackageTinShift;
use crate::Error;

// tinshift_json_impl.hpp FindTriangle's and tinshift_gpkg.cpp findTriangle's tolerance on barycentric coordinates and on degenerate triangles
pub(super) const EPSILON: f64 = 1e-10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fallback {
    NearestSide,
    NearestCentroid,
}

pub(crate) enum TinShift {
    Json(JsonTinShift),
    GeoPackage(GeoPackageTinShift),
}

impl TinShift {
    pub(crate) fn forward(&self, point: [f64; 3]) -> Result<[f64; 3], Error> {
        match self {
            TinShift::Json(tin) => tin.forward(point),
            TinShift::GeoPackage(tin) => tin.forward(point),
        }
    }

    pub(crate) fn inverse(&self, point: [f64; 3]) -> Result<[f64; 3], Error> {
        match self {
            TinShift::Json(tin) => tin.inverse(point),
            TinShift::GeoPackage(tin) => tin.inverse(point),
        }
    }
}

pub(crate) struct JsonTinShift {
    name: String,
    fallback: Option<Fallback>,
    transforms_horizontal: bool,
    transforms_vertical: bool,
    // source x and y, then target x and y when transforms_horizontal, then the z offset when transforms_vertical
    column_count: usize,
    vertices: Vec<f64>,
    triangles: Vec<[usize; 3]>,
    forward_quadtree: QuadTree,
    // None without target positions, where tinshift_json_impl.hpp TINShiftJSONEvaluator::inverse searches the forward quadtree
    inverse_quadtree: Option<QuadTree>,
}

pub(super) struct Located {
    pub(super) triangle: usize,
    pub(super) lambdas: [f64; 3],
}

pub(super) struct Barycentric {
    pub(super) determinant: f64,
    pub(super) first: f64,
    pub(super) second: f64,
}

pub(super) fn barycentric(
    [[x1, y1], [x2, y2], [x3, y3]]: [[f64; 2]; 3],
    x: f64,
    y: f64,
) -> Barycentric {
    let determinant = (y2 - y3) * (x1 - x3) + (x3 - x2) * (y1 - y3);
    Barycentric {
        determinant,
        first: ((y2 - y3) * (x - x3) + (x3 - x2) * (y - y3)) / determinant,
        second: ((y3 - y1) * (x - x3) + (x1 - x3) * (y - y3)) / determinant,
    }
}

pub(super) fn squared_distance(x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    (x1 - x2) * (x1 - x2) + (y1 - y2) * (y1 - y2)
}

pub(super) fn squared_distance_to_segment(
    [x, y]: [f64; 2],
    [x1, y1]: [f64; 2],
    [x2, y2]: [f64; 2],
    squared_length: f64,
) -> f64 {
    let t = ((x - x1) * (x2 - x1) + (y - y1) * (y2 - y1)) / squared_length;
    if t <= 0.0 {
        return squared_distance(x, y, x1, y1);
    }
    if t >= 1.0 {
        return squared_distance(x, y, x2, y2);
    }
    squared_distance(x, y, x1 + t * (x2 - x1), y1 + t * (y2 - y1))
}

fn position_columns(transforms_horizontal: bool, forward: bool) -> [usize; 2] {
    // tinshift_json_impl.hpp searches the target positions going back, when the file has them
    if transforms_horizontal && !forward {
        [2, 3]
    } else {
        [0, 1]
    }
}

fn optional_string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, String> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(format!("The value of \"{key}\" should be a string")),
    }
}

pub(super) fn required_string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a str, String> {
    optional_string(object, key)?.ok_or_else(|| format!("Missing \"{key}\" key"))
}

pub(super) fn array_member<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a [Value], String> {
    match object.get(key) {
        None => Err(format!("Missing \"{key}\" key")),
        Some(Value::Array(items)) => Ok(items.as_slice()),
        Some(_) => Err(format!("The value of \"{key}\" should be a array")),
    }
}

pub(super) fn check_optional_strings(
    object: &Map<String, Value>,
    keys: &[&str],
) -> Result<(), String> {
    // tinshift_json_impl.hpp and defmodel_impl.hpp read these descriptive members, which must be strings when present
    for key in keys {
        optional_string(object, key)?;
    }
    Ok(())
}

fn column_positions<'a>(
    columns: &'a [Value],
    array_name: &str,
) -> Result<impl Fn(&str) -> Option<usize> + 'a, String> {
    // tinshift_json_impl.hpp keeps the last position of a repeated column name
    if columns.iter().any(|column| !column.is_string()) {
        return Err(format!("{array_name}[] item is not a string"));
    }
    Ok(move |name: &str| {
        columns
            .iter()
            .rposition(|column| column.as_str() == Some(name))
    })
}

fn number(value: &Value) -> Result<f64, String> {
    value
        .as_f64()
        .ok_or_else(|| "vertices[][] item is not a number".to_string())
}

fn build_quadtree(
    vertices: &[f64],
    triangles: &[[usize; 3]],
    column_count: usize,
    [x_column, y_column]: [usize; 2],
) -> QuadTree {
    // tinshift_json_impl.hpp GetBounds and BuildQuadTree
    let mut bounds = Rectangle {
        min_x: f64::MAX,
        min_y: f64::MAX,
        max_x: -f64::MAX,
        max_y: -f64::MAX,
    };
    for vertex in vertices.chunks_exact(column_count) {
        bounds.min_x = bounds.min_x.min(vertex[x_column]);
        bounds.min_y = bounds.min_y.min(vertex[y_column]);
        bounds.max_x = bounds.max_x.max(vertex[x_column]);
        bounds.max_y = bounds.max_y.max(vertex[y_column]);
    }
    let mut quadtree = QuadTree::new(bounds);
    for (index, triangle) in triangles.iter().enumerate() {
        let [x1, x2, x3] = triangle.map(|vertex| vertices[vertex * column_count + x_column]);
        let [y1, y2, y3] = triangle.map(|vertex| vertices[vertex * column_count + y_column]);
        quadtree.insert(
            index,
            Rectangle {
                min_x: x1.min(x2).min(x3),
                min_y: y1.min(y2).min(y3),
                max_x: x1.max(x2).max(x3),
                max_y: y1.max(y2).max(y3),
            },
        );
    }
    quadtree
}

#[derive(Clone, Copy)]
enum HeightColumns {
    Offset(usize),
    SourceAndTarget(usize, usize),
}

pub(super) struct TransformedComponents {
    pub(super) horizontal: bool,
    pub(super) vertical: bool,
}

pub(super) fn transformed_components(
    object: &Map<String, Value>,
) -> Result<TransformedComponents, String> {
    let mut components = TransformedComponents {
        horizontal: false,
        vertical: false,
    };
    for component in array_member(object, "transformed_components")? {
        match component.as_str() {
            Some("horizontal") => components.horizontal = true,
            Some("vertical") => components.vertical = true,
            Some(other) => {
                return Err(format!("transformed_components[] = {other} is not handled"));
            }
            None => return Err("transformed_components[] item is not a string".into()),
        }
    }
    Ok(components)
}

pub(super) fn read_tin_shift(name: &str, value: &Value) -> Result<JsonTinShift, String> {
    // tinshift_json_impl.hpp TINShiftJSONFile::parse
    let Value::Object(object) = value else {
        return Err("Not an object".into());
    };
    required_string(object, "file_type")?;
    let format_version = required_string(object, "format_version")?;
    check_optional_strings(
        object,
        &[
            "name",
            "version",
            "license",
            "description",
            "publication_date",
        ],
    )?;
    let fallback = match object.get("fallback_strategy") {
        None => None,
        Some(_) if format_version != "1.1" => {
            return Err("fallback_strategy needs format_version 1.1".into());
        }
        Some(_) => match optional_string(object, "fallback_strategy")? {
            Some("nearest_side") => Some(Fallback::NearestSide),
            Some("nearest_centroid") => Some(Fallback::NearestCentroid),
            Some("none") => None,
            _ => return Err("invalid fallback_strategy".into()),
        },
    };
    if let Some(authority) = object.get("authority") {
        let Value::Object(authority) = authority else {
            return Err("authority is not a object".into());
        };
        check_optional_strings(authority, &["name", "url", "address", "email"])?;
    }
    if let Some(links) = object.get("links") {
        let Value::Array(links) = links else {
            return Err("links is not an array".into());
        };
        for link in links {
            let Value::Object(link) = link else {
                return Err("links[] item is not an object".into());
            };
            check_optional_strings(link, &["href", "rel", "type", "title"])?;
        }
    }
    check_optional_strings(object, &["input_crs", "output_crs"])?;

    let TransformedComponents {
        horizontal: transforms_horizontal,
        vertical: transforms_vertical,
    } = transformed_components(object)?;

    let vertices_columns = array_member(object, "vertices_columns")?;
    let vertex_column = column_positions(vertices_columns, "vertices_columns")?;
    let required_column = |name: &str| {
        vertex_column(name).ok_or_else(|| format!("{name} must be specified in vertices_columns[]"))
    };
    let source_x = required_column("source_x")?;
    let source_y = required_column("source_y")?;
    let targets = if transforms_horizontal {
        Some([required_column("target_x")?, required_column("target_y")?])
    } else {
        None
    };
    let heights = match (transforms_vertical, vertex_column("offset_z")) {
        (false, _) => None,
        (true, Some(offset)) => Some(HeightColumns::Offset(offset)),
        (true, None) => {
            let source_z = vertex_column("source_z")
                .ok_or("source_z or delta_z must be specified in vertices_columns[]")?;
            Some(HeightColumns::SourceAndTarget(
                source_z,
                required_column("target_z")?,
            ))
        }
    };

    let triangles_columns = array_member(object, "triangles_columns")?;
    let triangle_column = column_positions(triangles_columns, "triangles_columns")?;
    let index_columns = ["idx_vertex1", "idx_vertex2", "idx_vertex3"].map(|name| {
        triangle_column(name)
            .ok_or_else(|| format!("{name} must be specified in triangles_columns[]"))
    });
    let [first_index, second_index, third_index] = index_columns;
    let index_columns = [first_index?, second_index?, third_index?];

    let vertex_rows = array_member(object, "vertices")?;
    let column_count =
        2 + 2 * usize::from(transforms_horizontal) + usize::from(transforms_vertical);
    let mut vertices = Vec::with_capacity(column_count * vertex_rows.len());
    for row in vertex_rows {
        let Value::Array(row) = row else {
            return Err("vertices[] item is not an array".into());
        };
        if row.len() != vertices_columns.len() {
            return Err("vertices[] item has not expected number of elements".into());
        }
        vertices.push(number(&row[source_x])?);
        vertices.push(number(&row[source_y])?);
        if let Some([target_x, target_y]) = targets {
            vertices.push(number(&row[target_x])?);
            vertices.push(number(&row[target_y])?);
        }
        match heights {
            None => {}
            Some(HeightColumns::Offset(offset)) => vertices.push(number(&row[offset])?),
            Some(HeightColumns::SourceAndTarget(source_z, target_z)) => {
                let source = number(&row[source_z])?;
                vertices.push(number(&row[target_z])? - source);
            }
        }
    }

    let triangle_rows = array_member(object, "triangles")?;
    let mut triangles = Vec::with_capacity(triangle_rows.len());
    for row in triangle_rows {
        let Value::Array(row) = row else {
            return Err("triangles[] item is not an array".into());
        };
        if row.len() != triangles_columns.len() {
            return Err("triangles[] item has not expected number of elements".into());
        }
        let mut triangle = [0; 3];
        for (vertex, column) in triangle.iter_mut().zip(index_columns) {
            let index = row[column]
                .as_u64()
                .ok_or("triangles[][] item is not an integer")?;
            *vertex = usize::try_from(index)
                .ok()
                .filter(|&index| index < vertex_rows.len())
                .ok_or("Invalid value for a vertex index")?;
        }
        triangles.push(triangle);
    }

    let forward_quadtree = build_quadtree(
        &vertices,
        &triangles,
        column_count,
        position_columns(transforms_horizontal, true),
    );
    let inverse_quadtree = transforms_horizontal.then(|| {
        build_quadtree(
            &vertices,
            &triangles,
            column_count,
            position_columns(transforms_horizontal, false),
        )
    });
    Ok(JsonTinShift {
        name: name.to_string(),
        fallback,
        transforms_horizontal,
        transforms_vertical,
        column_count,
        vertices,
        triangles,
        forward_quadtree,
        inverse_quadtree,
    })
}

impl JsonTinShift {
    fn corners(&self, triangle: usize, [x_column, y_column]: [usize; 2]) -> [[f64; 2]; 3] {
        self.triangles[triangle].map(|vertex| {
            let row = vertex * self.column_count;
            [self.vertices[row + x_column], self.vertices[row + y_column]]
        })
    }

    fn find_triangle(&self, x: f64, y: f64, forward: bool) -> Option<Located> {
        // tinshift_json_impl.hpp FindTriangle
        let columns = position_columns(self.transforms_horizontal, forward);
        let quadtree = match (&self.inverse_quadtree, forward) {
            (Some(inverse_quadtree), false) => inverse_quadtree,
            _ => &self.forward_quadtree,
        };
        let in_range = |lambda: f64| (-EPSILON..=1.0 + EPSILON).contains(&lambda);
        let inside = quadtree.find_map(x, y, |triangle| {
            let lambdas = barycentric(self.corners(triangle, columns), x, y);
            if !(in_range(lambdas.first) && in_range(lambdas.second)) {
                return None;
            }
            let third = 1.0 - lambdas.first - lambdas.second;
            (third >= 0.0).then_some(Located {
                triangle,
                lambdas: [lambdas.first, lambdas.second, third],
            })
        });
        if inside.is_some() {
            return inside;
        }
        let fallback = self.fallback?;
        self.nearest_triangle(x, y, columns, fallback)
    }

    fn nearest_triangle(
        &self,
        x: f64,
        y: f64,
        columns: [usize; 2],
        fallback: Fallback,
    ) -> Option<Located> {
        // tinshift_json_impl.hpp FindTriangle's fallback, a scan of every triangle
        let mut closest_distance = f64::INFINITY;
        let mut closest_squared_distance = f64::INFINITY;
        let mut closest_triangle = 0;
        for triangle in 0..self.triangles.len() {
            let corners = self.corners(triangle, columns);
            let [[x1, y1], [x2, y2], [x3, y3]] = corners;
            if x + closest_distance < x1.min(x2.min(x3))
                || x - closest_distance > x1.max(x2.max(x3))
                || y + closest_distance < y1.min(y2.min(y3))
                || y - closest_distance > y1.max(y2.max(y3))
            {
                continue;
            }
            let length_12 = squared_distance(x1, y1, x2, y2);
            let length_23 = squared_distance(x2, y2, x3, y3);
            let length_13 = squared_distance(x1, y1, x3, y3);
            if length_12 < EPSILON || length_23 < EPSILON || length_13 < EPSILON {
                continue;
            }
            let mut consider = |candidate: f64| {
                if candidate < closest_squared_distance {
                    closest_squared_distance = candidate;
                    closest_distance = candidate.sqrt();
                    closest_triangle = triangle;
                }
            };
            match fallback {
                // tinshift_json_impl.hpp measures to all three sides, since a triangle can wind either way
                Fallback::NearestSide => {
                    consider(squared_distance_to_segment(
                        [x, y],
                        corners[0],
                        corners[1],
                        length_12,
                    ));
                    consider(squared_distance_to_segment(
                        [x, y],
                        corners[1],
                        corners[2],
                        length_23,
                    ));
                    consider(squared_distance_to_segment(
                        [x, y],
                        corners[0],
                        corners[2],
                        length_13,
                    ));
                }
                Fallback::NearestCentroid => consider(squared_distance(
                    x,
                    y,
                    (x1 + x2 + x3) / 3.0,
                    (y1 + y2 + y3) / 3.0,
                )),
            }
        }
        // tinshift_json_impl.hpp finds nothing when every triangle is degenerate or there is none
        if closest_distance.is_infinite() {
            return None;
        }
        let lambdas = barycentric(self.corners(closest_triangle, columns), x, y);
        if lambdas.determinant.abs() < EPSILON {
            return None;
        }
        Some(Located {
            triangle: closest_triangle,
            lambdas: [
                lambdas.first,
                lambdas.second,
                1.0 - lambdas.first - lambdas.second,
            ],
        })
    }

    fn interpolated(&self, located: &Located, column: usize) -> f64 {
        let [first, second, third] = self.triangles[located.triangle]
            .map(|vertex| self.vertices[vertex * self.column_count + column]);
        let [lambda_1, lambda_2, lambda_3] = located.lambdas;
        first * lambda_1 + second * lambda_2 + third * lambda_3
    }

    fn height_column(&self) -> usize {
        if self.transforms_horizontal { 4 } else { 2 }
    }

    fn outside(&self, [x, y, _]: [f64; 3]) -> Error {
        Error::GridError(format!(
            "x {x} y {y} is outside every triangle of {}",
            self.name
        ))
    }

    pub(crate) fn forward(&self, point: [f64; 3]) -> Result<[f64; 3], Error> {
        // tinshift_json_impl.hpp TINShiftJSONEvaluator::forward
        let [x, y, z] = point;
        let located = self
            .find_triangle(x, y, true)
            .ok_or_else(|| self.outside(point))?;
        let [x_out, y_out] = if self.transforms_horizontal {
            [2, 3].map(|column| self.interpolated(&located, column))
        } else {
            [x, y]
        };
        let z_out = if self.transforms_vertical {
            z + self.interpolated(&located, self.height_column())
        } else {
            z
        };
        Ok([x_out, y_out, z_out])
    }

    pub(crate) fn inverse(&self, point: [f64; 3]) -> Result<[f64; 3], Error> {
        // tinshift_json_impl.hpp TINShiftJSONEvaluator::inverse
        let [x, y, z] = point;
        let located = self
            .find_triangle(x, y, false)
            .ok_or_else(|| self.outside(point))?;
        let [x_out, y_out] = if self.transforms_horizontal {
            [0, 1].map(|column| self.interpolated(&located, column))
        } else {
            [x, y]
        };
        let z_out = if self.transforms_vertical {
            z - self.interpolated(&located, self.height_column())
        } else {
            z
        };
        Ok([x_out, y_out, z_out])
    }
}

#[cfg(test)]
mod tests {
    // ported from PROJ test/unit/test_tinshift.cpp
    use super::*;
    use serde_json::json;

    fn minimal_valid_content() -> Value {
        json!({
            "file_type": "triangulation_file",
            "format_version": "1.0",
            "input_crs": "EPSG:2393",
            "output_crs": "EPSG:3067",
            "transformed_components": ["horizontal"],
            "vertices_columns": ["source_x", "source_y", "target_x", "target_y"],
            "triangles_columns": ["idx_vertex1", "idx_vertex2", "idx_vertex3"],
            "vertices": [[0, 0, 101, 101], [0, 1, 100, 101], [1, 1, 100, 100]],
            "triangles": [[0, 1, 2]],
        })
    }

    fn parsed(content: &Value) -> Result<JsonTinShift, String> {
        read_tin_shift("test.json", content)
    }

    fn with(changes: Value) -> Value {
        let mut content = minimal_valid_content();
        for (key, value) in changes.as_object().unwrap() {
            content[key] = value.clone();
        }
        content
    }

    #[test]
    fn malformed_files_are_refused() {
        for content in [json!(null), json!({})] {
            assert!(parsed(&content).is_err(), "{content}");
        }
        let fallback_on_1_0 = with(json!({"fallback_strategy": "none"}));
        assert!(parsed(&fallback_on_1_0).is_err());
        let invalid_fallback =
            with(json!({"format_version": "1.1", "fallback_strategy": "invalid"}));
        assert!(parsed(&invalid_fallback).is_err());
        let out_of_range_vertex = with(json!({"triangles": [[0, 1, 3]]}));
        assert_eq!(
            parsed(&out_of_range_vertex).err().as_deref(),
            Some("Invalid value for a vertex index")
        );
    }

    #[test]
    fn horizontal_triangulation_interpolates_and_inverts() {
        let tin = parsed(&minimal_valid_content()).unwrap();
        assert!(tin.forward([-0.1, 0.0, 1000.0]).is_err());
        let cases = [
            ([0.0, 0.0], [101.0, 101.0]),
            ([0.0, 1.0], [100.0, 101.0]),
            ([1.0, 1.0], [100.0, 100.0]),
            ([0.0, 0.5], [100.5, 101.0]),
            ([0.5, 0.5], [100.5, 100.5]),
            ([0.5, 0.75], [100.25, 100.5]),
        ];
        for ([x, y], [x_out, y_out]) in cases {
            assert_eq!(tin.forward([x, y, 1000.0]).unwrap(), [x_out, y_out, 1000.0]);
        }
        assert_eq!(
            tin.inverse([100.25, 100.5, 1000.0]).unwrap(),
            [0.5, 0.75, 1000.0]
        );
    }

    #[test]
    fn vertical_triangulation_offsets_the_height() {
        let through_source_and_target = with(json!({
            "transformed_components": ["vertical"],
            "vertices_columns": ["source_x", "source_y", "source_z", "target_z"],
            "vertices": [[0, 0, 10.5, 10.6], [0, 1, 15.0, 15.2], [1, 1, 17.5, 18.0]],
        }));
        let through_offset = with(json!({
            "transformed_components": ["vertical"],
            "vertices_columns": ["source_x", "source_y", "offset_z"],
            "vertices": [[0, 0, 0.1], [0, 1, 0.2], [1, 1, 0.5]],
        }));
        for content in [through_source_and_target, through_offset] {
            let tin = parsed(&content).unwrap();
            assert_eq!(tin.forward([0.0, 0.0, 1000.0]).unwrap(), [0.0, 0.0, 1000.1]);
            assert_eq!(
                tin.forward([0.5, 0.75, 1000.0]).unwrap(),
                [0.5, 0.75, 1000.325]
            );
            assert_eq!(
                tin.inverse([0.5, 0.75, 1000.325]).unwrap(),
                [0.5, 0.75, 1000.0]
            );
        }
    }

    #[test]
    fn horizontal_and_vertical_triangulation_shifts_both() {
        let tin = parsed(&with(json!({
            "transformed_components": ["horizontal", "vertical"],
            "vertices_columns": ["source_x", "source_y", "target_x", "target_y", "offset_z"],
            "vertices": [[0, 0, 101, 101, 0.1], [0, 1, 100, 101, 0.2], [1, 1, 100, 100, 0.5]],
        })))
        .unwrap();
        assert_eq!(
            tin.forward([0.0, 0.0, 1000.0]).unwrap(),
            [101.0, 101.0, 1000.1]
        );
        assert_eq!(
            tin.forward([0.5, 0.75, 1000.0]).unwrap(),
            [100.25, 100.5, 1000.325]
        );
        assert_eq!(
            tin.inverse([100.25, 100.5, 1000.325]).unwrap(),
            [0.5, 0.75, 1000.0]
        );
    }

    #[test]
    fn nearest_side_fallback_finds_nothing_without_a_usable_triangle() {
        let no_triangle = with(json!({
            "format_version": "1.1",
            "fallback_strategy": "nearest_side",
            "triangles": [],
        }));
        let zero_length_side = with(json!({
            "format_version": "1.1",
            "fallback_strategy": "nearest_side",
            "vertices": [[0, 0, 101, 101], [0, 1, 100, 101], [0, 1, 100, 100]],
        }));
        let flat = with(json!({
            "format_version": "1.1",
            "fallback_strategy": "nearest_side",
            "vertices": [[0, 0, 101, 101], [0, 0.5, 100, 101], [0, 1, 100, 100]],
        }));
        for content in [no_triangle, zero_length_side, flat] {
            assert!(parsed(&content).unwrap().forward([1.0, 1.0, 1.0]).is_err());
        }
    }

    #[test]
    fn nearest_side_fallback_extrapolates_proj_test_file_as_cct() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/proj-gie/tests/tinshift_fallback_nearest_side.json"
        );
        let content: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let tin = read_tin_shift(path, &content).unwrap();
        // printf '2 3 0\n' | cct -d 6 +proj=tinshift +file=$PWD/tinshift_fallback_nearest_side.json prints 4 6 0, and cct -I takes 4 6 back to 2 3
        assert_eq!(tin.forward([2.0, 3.0, 0.0]).unwrap(), [4.0, 6.0, 0.0]);
        assert_eq!(tin.inverse([4.0, 6.0, 0.0]).unwrap(), [2.0, 3.0, 0.0]);
    }

    #[test]
    fn nearest_centroid_fallback_extrapolates_outside_the_triangulation() {
        let tin = parsed(&with(json!({
            "format_version": "1.1",
            "fallback_strategy": "nearest_centroid",
        })))
        .unwrap();
        // the plane through the three vertices maps x to 101 - y and y to 101 - x
        assert_eq!(tin.forward([-1.0, 0.0, 0.0]).unwrap(), [101.0, 102.0, 0.0]);
    }

    #[test]
    fn quadtree_holds_every_triangle_of_a_large_triangulation() {
        // a 40 by 40 grid of unit squares cut in two, so the quadtree splits its nodes
        let side = 40;
        let mut vertices = Vec::new();
        for row in 0..=side {
            for column in 0..=side {
                let (x, y) = (f64::from(column), f64::from(row));
                vertices.push(json!([x, y, x + 1000.0, y + 2000.0]));
            }
        }
        let vertex = |column: u32, row: u32| row * (side + 1) + column;
        let mut triangles = Vec::new();
        for row in 0..side {
            for column in 0..side {
                triangles.push(json!([
                    vertex(column, row),
                    vertex(column + 1, row),
                    vertex(column + 1, row + 1)
                ]));
                triangles.push(json!([
                    vertex(column, row),
                    vertex(column + 1, row + 1),
                    vertex(column, row + 1)
                ]));
            }
        }
        let tin = parsed(&with(json!({"vertices": vertices, "triangles": triangles}))).unwrap();
        for (x, y) in [(0.25, 0.75), (17.5, 3.25), (39.75, 39.5), (20.0, 20.0)] {
            let shifted = tin.forward([x, y, 0.0]).unwrap();
            assert!(
                (shifted[0] - (x + 1000.0)).abs() < 1e-9
                    && (shifted[1] - (y + 2000.0)).abs() < 1e-9,
                "{x} {y} gave {shifted:?}"
            );
        }
    }
}
