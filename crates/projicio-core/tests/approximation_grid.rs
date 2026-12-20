#![cfg(feature = "registry")]

use projicio_core::{Bounds, Coord3d, Error, Transform};

fn dense_sample(bounds: Bounds) -> Vec<Coord3d> {
    let (columns, rows) = (211, 197);
    let mut points = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            let fraction_x = (column as f64 + 0.37) / columns as f64;
            let fraction_y = (row as f64 + 0.61) / rows as f64;
            points.push(Coord3d::new(
                bounds.min_x + (bounds.max_x - bounds.min_x) * fraction_x,
                bounds.min_y + (bounds.max_y - bounds.min_y) * fraction_y,
                0.0,
            ));
        }
    }
    points
}

fn assert_within(transform: &Transform, bounds: Bounds, maximum_error: f64) {
    let grid = transform.approximation_grid(bounds, maximum_error).unwrap();
    let points = dense_sample(bounds);
    let mut x: Vec<f64> = points.iter().map(|point| point.x).collect();
    let mut y: Vec<f64> = points.iter().map(|point| point.y).collect();
    grid.convert_columns(&mut x, &mut y).unwrap();
    for (index, point) in points.iter().enumerate() {
        let exact = transform.convert(*point).unwrap();
        let distance = (x[index] - exact.x).hypot(y[index] - exact.y);
        assert!(
            distance <= maximum_error,
            "{point:?}: grid gives {} {}, convert gives {exact:?}, {distance} apart",
            x[index],
            y[index]
        );
        assert_eq!(
            grid.convert(*point).unwrap(),
            Coord3d::new(x[index], y[index], 0.0)
        );
    }
}

#[test]
fn geographic_to_web_mercator_interpolates_within_a_centimetre() {
    let transform = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
    let bounds = Bounds {
        min_x: 5.0,
        min_y: 45.0,
        max_x: 10.0,
        max_y: 50.0,
    };
    assert_within(&transform, bounds, 0.01);
}

#[test]
fn utm_to_geographic_interpolates_within_a_ten_millionth_of_a_degree() {
    let transform = Transform::new("EPSG:32632", "EPSG:4326").unwrap();
    let bounds = Bounds {
        min_x: 400_000.0,
        min_y: 5_000_000.0,
        max_x: 500_000.0,
        max_y: 5_100_000.0,
    };
    assert_within(&transform, bounds, 1e-7);
}

#[test]
fn a_box_across_two_areas_of_use_raises() {
    // ED50 to WGS 84 (6) covers latitudes up to 60.9 and convert takes ED50 to WGS 84 (7) just north of it
    let transform = Transform::new("EPSG:4230", "EPSG:4326").unwrap();
    let bounds = Bounds {
        min_x: -9.5,
        min_y: 60.5,
        max_x: -8.5,
        max_y: 61.2,
    };
    let error = transform.approximation_grid(bounds, 1e-7).unwrap_err();
    let Error::ApproximationGridCellFailed { cell, reason } = &error else {
        panic!("{error}");
    };
    assert!(reason.contains("different operations"), "{error}");
    assert!(cell.min_y <= 60.9 && cell.max_y >= 60.9, "{error}");
}

#[test]
fn a_box_reaching_the_pole_raises() {
    let transform = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
    let bounds = Bounds {
        min_x: 0.0,
        min_y: 89.0,
        max_x: 1.0,
        max_y: 90.0,
    };
    let error = transform.approximation_grid(bounds, 1.0).unwrap_err();
    let Error::ApproximationGridCellFailed { cell, .. } = error else {
        panic!("{error}");
    };
    assert!(cell.max_y > 89.99, "{cell:?}");
}

#[test]
fn a_point_outside_the_box_raises() {
    let transform = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
    let bounds = Bounds {
        min_x: 5.0,
        min_y: 45.0,
        max_x: 10.0,
        max_y: 50.0,
    };
    let grid = transform.approximation_grid(bounds, 0.01).unwrap();
    let point = Coord3d::new(10.001, 47.0, 0.0);
    let error = grid.convert(point).unwrap_err();
    assert!(
        matches!(error, Error::PointOutsideApproximationGrid { point: outside, .. } if outside == point),
        "{error}"
    );
}
