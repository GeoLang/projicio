// adapted from PROJ src/transformations/tinshift_gpkg.cpp and tinshift_gpkg.hpp (MIT), see LICENSES/PROJ-MIT.txt

use serde_json::{Map, Value};

use super::quadtree::{QuadTree, Rectangle};
use super::tinshift::{
    EPSILON, Fallback, Located, TransformedComponents, barycentric, required_string,
    squared_distance, squared_distance_to_segment, transformed_components,
};
use crate::Error;
use crate::sqlite_file::{self, Database, Row, Table};

// tinshift_gpkg.cpp reads a GeoPackage point as an 8-byte GeoPackage header and a 5-byte WKB header before x and y
const POINT_PREFIX_SIZE: usize = 13;
const POINT_SIZE: usize = POINT_PREFIX_SIZE + 16;

struct FallbackSearch {
    strategy: Fallback,
    vertex_count: f64,
}

struct HorizontalShift {
    shift_range: Rectangle,
    target_corners: Vec<[[f64; 2]; 3]>,
}

pub(crate) struct GeoPackageTinShift {
    name: String,
    fallback: Option<FallbackSearch>,
    vertices_extent: Rectangle,
    source_corners: Vec<[[f64; 2]; 3]>,
    horizontal: Option<HorizontalShift>,
    height_offsets: Option<Vec<[f64; 3]>>,
    source_index: QuadTree,
}

struct Metadata {
    shift_range: Option<Rectangle>,
    transforms_vertical: bool,
    fallback: Option<FallbackSearch>,
}

fn required_number(object: &Map<String, Value>, key: &str) -> Result<f64, String> {
    object
        .get(key)
        .ok_or_else(|| format!("Missing \"{key}\" key"))?
        .as_f64()
        .ok_or_else(|| format!("The value of \"{key}\" should be a number"))
}

fn required_integer(object: &Map<String, Value>, key: &str) -> Result<i64, String> {
    let value = object
        .get(key)
        .ok_or_else(|| format!("Missing \"{key}\" key"))?;
    // nlohmann's get<int> truncates a number with a fraction
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|number| number as i64))
        .ok_or_else(|| format!("The value of \"{key}\" should be an integer"))
}

fn read_metadata(text: &str) -> Result<Metadata, String> {
    // tinshift_gpkg.cpp TINShiftGeopackageFile::getMetadata
    let value: Value = serde_json::from_str(text)
        .map_err(|error| format!("Cannot parse JSON metadata: {error}"))?;
    let Value::Object(object) = &value else {
        return Err("JSON metadata is not an object".into());
    };
    if required_string(object, "file_type")? != "triangulation_file" {
        return Err("File is not of the expected type".into());
    }
    let version = required_string(object, "format_version")?;
    if !version.starts_with("1.") {
        return Err(format!("format_version = {version} is not supported"));
    }
    let TransformedComponents {
        horizontal,
        vertical,
    } = transformed_components(object)?;
    let shift_range = if horizontal {
        Some(Rectangle {
            min_x: required_number(object, "min_shift_x")?,
            min_y: required_number(object, "min_shift_y")?,
            max_x: required_number(object, "max_shift_x")?,
            max_y: required_number(object, "max_shift_y")?,
        })
    } else {
        None
    };
    let strategy = match object.get("fallback_strategy") {
        None => None,
        Some(_) => match required_string(object, "fallback_strategy")? {
            "nearest_side" => Some(Fallback::NearestSide),
            "nearest_centroid" => Some(Fallback::NearestCentroid),
            "none" => None,
            _ => return Err("invalid fallback_strategy".into()),
        },
    };
    let fallback = match strategy {
        None => None,
        Some(strategy) => {
            let vertex_count = required_integer(object, "num_vertices")?;
            if vertex_count <= 0 {
                return Err("invalid value for num_vertices".into());
            }
            Some(FallbackSearch {
                strategy,
                vertex_count: vertex_count as f64,
            })
        }
    };
    Ok(Metadata {
        shift_range,
        transforms_vertical: vertical,
        fallback,
    })
}

fn is_text(value: &sqlite_file::Value, text: &str) -> bool {
    matches!(value, sqlite_file::Value::Text(value) if value == text)
}

fn number(value: &sqlite_file::Value) -> Option<f64> {
    match value {
        sqlite_file::Value::Integer(integer) => Some(*integer as f64),
        sqlite_file::Value::Real(real) => Some(*real),
        _ => None,
    }
}

fn proj_metadata(database: &Database) -> Result<String, String> {
    // tinshift_gpkg.cpp: SELECT metadata FROM gpkg_metadata WHERE md_standard_uri = 'https://proj.org'
    let cannot = |reason: String| format!("Cannot get metadata: {reason}");
    let table = database.table("gpkg_metadata").map_err(cannot)?;
    let metadata = table.column_index("metadata").map_err(cannot)?;
    let standard = table.column_index("md_standard_uri").map_err(cannot)?;
    let rows = table.rows().map_err(cannot)?;
    let matching: Vec<&sqlite_file::Value> = rows
        .iter()
        .filter(|row| is_text(row.value(standard), "https://proj.org"))
        .map(|row| row.value(metadata))
        .collect();
    match matching.as_slice() {
        [sqlite_file::Value::Text(text)] => Ok(text.clone()),
        _ => Err("Cannot get metadata in gpkg_metadata table".into()),
    }
}

fn vertices_extent(database: &Database) -> Result<Rectangle, String> {
    // tinshift_gpkg.cpp: SELECT min_x, min_y, max_x, max_y FROM gpkg_contents WHERE table_name = 'vertices'
    let cannot = |reason: String| format!("Cannot get bounding box of vertices table: {reason}");
    let contents = database.table("gpkg_contents").map_err(cannot)?;
    let column = |name: &str| contents.column_index(name).map_err(cannot);
    let table_name = column("table_name")?;
    let bound_columns = [
        column("min_x")?,
        column("min_y")?,
        column("max_x")?,
        column("max_y")?,
    ];
    let rows = contents.rows().map_err(cannot)?;
    let matching: Vec<&Row> = rows
        .iter()
        .filter(|row| is_text(row.value(table_name), "vertices"))
        .collect();
    let missing = || "Cannot get bounding box of vertices table".to_string();
    let [row] = matching.as_slice() else {
        return Err(missing());
    };
    let [Some(min_x), Some(min_y), Some(max_x), Some(max_y)] =
        bound_columns.map(|column| number(row.value(column)))
    else {
        return Err(missing());
    };
    let is_valid = min_x < max_x && min_y < max_y;
    if !is_valid {
        return Err("Invalid bounding box of vertices table".into());
    }
    Ok(Rectangle {
        min_x,
        min_y,
        max_x,
        max_y,
    })
}

#[derive(Clone, Copy)]
enum HeightColumns {
    Offset(usize),
    SourceAndTarget { source: usize, target: usize },
}

struct VertexColumns {
    geometry: usize,
    target: Option<[usize; 2]>,
    heights: Option<HeightColumns>,
}

fn vertex_columns(
    vertices: &Table,
    transforms_horizontal: bool,
    transforms_vertical: bool,
) -> Result<VertexColumns, String> {
    // tinshift_gpkg.cpp TINShiftGeopackageFile::prepareDatabaseQuery
    let names: Vec<&str> = vertices
        .column_names()
        .filter(|name| *name != "fid" && *name != "geom")
        .collect();
    let has = |name: &str| names.contains(&name);
    if transforms_horizontal && !has("target_x") {
        return Err("target_x field missing in table vertices".into());
    }
    if transforms_horizontal && !has("target_y") {
        return Err("target_y field missing in table vertices".into());
    }
    if transforms_vertical && !((has("source_z") && has("target_z")) || has("offset_z")) {
        return Err("(source_z and target_z) or offset_z fields missing in table vertices".into());
    }
    let column = |name: &str| {
        vertices
            .column_index(name)
            .map_err(|_| format!("no such column: v1.{name}"))
    };
    let target = if transforms_horizontal {
        Some([column("target_x")?, column("target_y")?])
    } else {
        None
    };
    let heights = if !transforms_vertical {
        None
    } else if has("source_z") {
        let source = column("source_z")?;
        let target = column("target_z")?;
        // tinshift_gpkg.cpp selects source_z and target_z when source_z exists, then takes source_z as the offset when offset_z exists too
        Some(if has("offset_z") {
            HeightColumns::Offset(source)
        } else {
            HeightColumns::SourceAndTarget { source, target }
        })
    } else {
        Some(HeightColumns::Offset(column("offset_z")?))
    };
    Ok(VertexColumns {
        geometry: column("geom")?,
        target,
        heights,
    })
}

fn point_coordinates(point: &[u8; POINT_SIZE]) -> [f64; 2] {
    // tinshift_gpkg.cpp reads x and y as little-endian whatever byte order the WKB header gives
    [POINT_PREFIX_SIZE, POINT_PREFIX_SIZE + 8].map(|offset| {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(&point[offset..offset + 8]);
        f64::from_le_bytes(bytes)
    })
}

fn source_position(vertex: &Row, columns: &VertexColumns) -> Result<[f64; 2], String> {
    // tinshift_gpkg.cpp fails a coordinate whose triangle has a geom of another size
    let point = match vertex.value(columns.geometry) {
        sqlite_file::Value::Blob(bytes) => <&[u8; POINT_SIZE]>::try_from(bytes.as_slice()).ok(),
        _ => None,
    };
    point.map(point_coordinates).ok_or_else(|| {
        format!(
            "vertex fid {} has a geom that is not a {POINT_SIZE}-byte GeoPackage point",
            vertex.rowid()
        )
    })
}

fn vertex_number(vertex: &Row, column: usize) -> Result<f64, String> {
    let value = vertex.value(column);
    number(value).ok_or_else(|| {
        format!(
            "vertex fid {} holds {value:?} where a number belongs",
            vertex.rowid()
        )
    })
}

fn height_offset(vertex: &Row, heights: HeightColumns) -> Result<f64, String> {
    match heights {
        HeightColumns::Offset(offset) => vertex_number(vertex, offset),
        HeightColumns::SourceAndTarget { source, target } => {
            Ok(vertex_number(vertex, target)? - vertex_number(vertex, source)?)
        }
    }
}

fn vertex_of(vertices: &Table, triangle: &Row, column: usize) -> Result<Row, String> {
    // tinshift_gpkg.cpp joins vertices on fid, the rowid
    let fid = match triangle.value(column) {
        sqlite_file::Value::Integer(fid) => *fid,
        other => {
            return Err(format!(
                "triangle fid {} names vertex {other:?}, which is not a fid",
                triangle.rowid()
            ));
        }
    };
    vertices.row(fid)?.ok_or_else(|| {
        format!(
            "triangle fid {} names vertex fid {fid}, which is not in vertices",
            triangle.rowid()
        )
    })
}

fn each_corner<T>(
    corners: &[Row; 3],
    read: impl Fn(&Row) -> Result<T, String>,
) -> Result<[T; 3], String> {
    Ok([read(&corners[0])?, read(&corners[1])?, read(&corners[2])?])
}

fn require_fid_as_rowid(table: &Table, alias: &str) -> Result<(), String> {
    let fid = table
        .column_index("fid")
        .map_err(|_| format!("no such column: {alias}.fid"))?;
    if !table.is_rowid_alias(fid) {
        return Err(format!(
            "{alias}.fid is not an INTEGER PRIMARY KEY, the rowid by which rows are looked up"
        ));
    }
    Ok(())
}

fn triangle_bounds([[x1, y1], [x2, y2], [x3, y3]]: [[f64; 2]; 3]) -> Rectangle {
    Rectangle {
        min_x: x1.min(x2).min(x3),
        min_y: y1.min(y2).min(y3),
        max_x: x1.max(x2).max(x3),
        max_y: y1.max(y2).max(y3),
    }
}

fn source_index(source_corners: &[[[f64; 2]; 3]]) -> QuadTree {
    // tinshift_gpkg.cpp narrows triangles through rtree_triangles_geom, the bounding boxes of their source positions
    let bounds: Vec<Rectangle> = source_corners
        .iter()
        .map(|corners| triangle_bounds(*corners))
        .collect();
    let extent = bounds.iter().fold(
        Rectangle {
            min_x: f64::MAX,
            min_y: f64::MAX,
            max_x: -f64::MAX,
            max_y: -f64::MAX,
        },
        |extent, triangle| Rectangle {
            min_x: extent.min_x.min(triangle.min_x),
            min_y: extent.min_y.min(triangle.min_y),
            max_x: extent.max_x.max(triangle.max_x),
            max_y: extent.max_y.max(triangle.max_y),
        },
    );
    let mut quadtree = QuadTree::new(extent);
    for (triangle, triangle_bounds) in bounds.into_iter().enumerate() {
        quadtree.insert(triangle, triangle_bounds);
    }
    quadtree
}

pub(super) fn read_geopackage_tin_shift(
    name: &str,
    bytes: &[u8],
) -> Result<GeoPackageTinShift, String> {
    // tinshift_gpkg.cpp TINShiftGeopackageFile::open
    // sqlite reports a file it cannot read at the first query, here tinshift_gpkg.cpp's metadata query
    let database =
        Database::open(bytes).map_err(|reason| format!("Cannot get metadata: {reason}"))?;
    let metadata = read_metadata(&proj_metadata(&database)?)?;
    let vertices_extent = vertices_extent(&database)?;
    let vertices = database.table("vertices").map_err(|reason| {
        if reason.starts_with("no such table") {
            "Cannot get definition of table vertices".to_string()
        } else {
            format!("Cannot get definition of table vertices: {reason}")
        }
    })?;
    let columns = vertex_columns(
        &vertices,
        metadata.shift_range.is_some(),
        metadata.transforms_vertical,
    )?;
    let triangles = database.table("triangles_def")?;
    if !database.has_table("rtree_triangles_geom")? {
        return Err("no such table: rtree_triangles_geom".into());
    }
    require_fid_as_rowid(&triangles, "triangles_def")?;
    require_fid_as_rowid(&vertices, "v1")?;
    let triangle_column = |name: &str| triangles.column_index(name);
    let index_columns = [
        triangle_column("idx_vertex1")?,
        triangle_column("idx_vertex2")?,
        triangle_column("idx_vertex3")?,
    ];

    let mut source_corners = Vec::new();
    let mut target_corners = Vec::new();
    let mut height_offsets = Vec::new();
    for triangle in triangles.rows()? {
        let corners = [
            vertex_of(&vertices, &triangle, index_columns[0])?,
            vertex_of(&vertices, &triangle, index_columns[1])?,
            vertex_of(&vertices, &triangle, index_columns[2])?,
        ];
        source_corners.push(each_corner(&corners, |vertex| {
            source_position(vertex, &columns)
        })?);
        if let Some([target_x, target_y]) = columns.target {
            target_corners.push(each_corner(&corners, |vertex| {
                Ok([
                    vertex_number(vertex, target_x)?,
                    vertex_number(vertex, target_y)?,
                ])
            })?);
        }
        if let Some(heights) = columns.heights {
            height_offsets.push(each_corner(&corners, |vertex| {
                height_offset(vertex, heights)
            })?);
        }
    }
    Ok(GeoPackageTinShift {
        name: name.to_string(),
        fallback: metadata.fallback,
        vertices_extent,
        source_index: source_index(&source_corners),
        source_corners,
        horizontal: metadata.shift_range.map(|shift_range| HorizontalShift {
            shift_range,
            target_corners,
        }),
        height_offsets: columns.heights.map(|_| height_offsets),
    })
}

fn lambdas(corners: [[f64; 2]; 3], x: f64, y: f64) -> Option<[f64; 3]> {
    // tinshift_gpkg.cpp computeLambdas skips a degenerate triangle
    let barycentric = barycentric(corners, x, y);
    if barycentric.determinant.abs() < EPSILON {
        return None;
    }
    Some([
        barycentric.first,
        barycentric.second,
        1.0 - barycentric.first - barycentric.second,
    ])
}

fn is_within(lambdas: &[f64; 3]) -> bool {
    lambdas
        .iter()
        .all(|lambda| (-EPSILON..=1.0 + EPSILON).contains(lambda))
}

fn weighted([lambda_1, lambda_2, lambda_3]: [f64; 3], [first, second, third]: [f64; 3]) -> f64 {
    lambda_1 * first + lambda_2 * second + lambda_3 * third
}

fn interpolated_position(located: &Located, corners: &[[[f64; 2]; 3]]) -> [f64; 2] {
    let [first, second, third] = corners[located.triangle];
    [0, 1].map(|axis| weighted(located.lambdas, [first[axis], second[axis], third[axis]]))
}

// tinshift_gpkg.cpp's MAX_ITERS of 20 runs the fallback search 21 times at most
const FALLBACK_SEARCH_ROUNDS: usize = 21;

impl GeoPackageTinShift {
    fn triangles_in(&self, window: &Rectangle) -> Vec<usize> {
        let mut triangles = self.source_index.features_intersecting(window);
        // sqlite returns the rows of tinshift_gpkg.cpp's R-tree query by ascending triangles_def fid, the order the triangles are read in
        triangles.sort_unstable();
        triangles
    }

    fn find_triangle(&self, x: f64, y: f64, forward: bool) -> Option<Located> {
        // tinshift_gpkg.cpp findTriangle, which searches target positions going back when the file shifts them
        let (positions, window, search_center) = match (&self.horizontal, forward) {
            (Some(horizontal), false) => {
                let shifts = &horizontal.shift_range;
                // rtree_triangles_geom holds source positions, so the window moves back by the file's range of shifts
                let window = Rectangle {
                    min_x: x - shifts.max_x - EPSILON,
                    min_y: y - shifts.max_y - EPSILON,
                    max_x: x - shifts.min_x + EPSILON,
                    max_y: y - shifts.min_y + EPSILON,
                };
                let search_center = [
                    x - (shifts.min_x + shifts.max_x) * 0.5,
                    y - (shifts.min_y + shifts.max_y) * 0.5,
                ];
                (horizontal.target_corners.as_slice(), window, search_center)
            }
            _ => {
                let window = Rectangle {
                    min_x: x - EPSILON,
                    min_y: y - EPSILON,
                    max_x: x + EPSILON,
                    max_y: y + EPSILON,
                };
                (self.source_corners.as_slice(), window, [x, y])
            }
        };
        let inside = self.triangles_in(&window).into_iter().find_map(|triangle| {
            let lambdas = lambdas(positions[triangle], x, y).filter(is_within)?;
            Some(Located { triangle, lambdas })
        });
        if inside.is_some() {
            return inside;
        }
        let fallback = self.fallback.as_ref()?;
        self.nearest_triangle([x, y], positions, search_center, fallback)
    }

    fn nearest_triangle(
        &self,
        [x, y]: [f64; 2],
        positions: &[[[f64; 2]; 3]],
        [center_x, center_y]: [f64; 2],
        fallback: &FallbackSearch,
    ) -> Option<Located> {
        // tinshift_gpkg.cpp findTriangle's fallback searches a square around the point moved into the vertices' bounding box, doubling it until it holds a usable triangle
        let extent = &self.vertices_extent;
        let search_x = center_x.clamp(extent.min_x, extent.max_x);
        let search_y = center_y.clamp(extent.min_y, extent.max_y);
        let width = extent.max_x - extent.min_x;
        let height = extent.max_y - extent.min_y;
        let mut radius = (width * height / fallback.vertex_count).sqrt();
        let mut closest_squared_distance = f64::INFINITY;
        let mut closest_distance = f64::INFINITY;
        let mut closest_triangle = 0;
        for _ in 0..FALLBACK_SEARCH_ROUNDS {
            if radius > width.max(height) {
                break;
            }
            let window = Rectangle {
                min_x: search_x - radius,
                min_y: search_y - radius,
                max_x: search_x + radius,
                max_y: search_y + radius,
            };
            for triangle in self.triangles_in(&window) {
                let corners = positions[triangle];
                let [[x1, y1], [x2, y2], [x3, y3]] = corners;
                // tinshift_gpkg.cpp compares y minus the distance with max(y1, min(y2, y3)), where the other three tests take the corners' extremes
                if x + closest_distance < x1.min(x2.min(x3))
                    || x - closest_distance > x1.max(x2.max(x3))
                    || y + closest_distance < y1.min(y2.min(y3))
                    || y - closest_distance > y1.max(y2.min(y3))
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
                match fallback.strategy {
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
            if closest_squared_distance.is_finite() {
                break;
            }
            radius *= 2.0;
        }
        if closest_squared_distance.is_infinite() {
            return None;
        }
        let lambdas = lambdas(positions[closest_triangle], x, y)?;
        Some(Located {
            triangle: closest_triangle,
            lambdas,
        })
    }

    fn outside(&self, [x, y, _]: [f64; 3]) -> Error {
        Error::GridError(format!(
            "x {x} y {y} is outside every triangle of {}",
            self.name
        ))
    }

    pub(crate) fn forward(&self, point: [f64; 3]) -> Result<[f64; 3], Error> {
        // tinshift_gpkg.cpp TINShiftGeopackageEvaluator::transform
        let [x, y, z] = point;
        let located = self
            .find_triangle(x, y, true)
            .ok_or_else(|| self.outside(point))?;
        let [x_out, y_out] = match &self.horizontal {
            Some(horizontal) => interpolated_position(&located, &horizontal.target_corners),
            None => [x, y],
        };
        let z_out = match &self.height_offsets {
            Some(offsets) => z + weighted(located.lambdas, offsets[located.triangle]),
            None => z,
        };
        Ok([x_out, y_out, z_out])
    }

    pub(crate) fn inverse(&self, point: [f64; 3]) -> Result<[f64; 3], Error> {
        let [x, y, z] = point;
        let located = self
            .find_triangle(x, y, false)
            .ok_or_else(|| self.outside(point))?;
        let [x_out, y_out] = match &self.horizontal {
            Some(_) => interpolated_position(&located, &self.source_corners),
            None => [x, y],
        };
        let z_out = match &self.height_offsets {
            Some(offsets) => z - weighted(located.lambdas, offsets[located.triangle]),
            None => z,
        };
        Ok([x_out, y_out, z_out])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_raises_as_proj_does() {
        // cct +proj=tinshift +file=tinshift_empty_file.gpkg with PROJ 9.9.0 logs this reason after "invalid file: "
        assert_eq!(
            read_geopackage_tin_shift("tinshift_empty_file.gpkg", &[]).err(),
            Some("Cannot get metadata: no such table: gpkg_metadata".to_string())
        );
    }
}
